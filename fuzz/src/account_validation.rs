//! Pure registration and password checks on synthetic input, with no network.
use tor_accounts::domain::{email::{delivery_address, registration_email}, normalize_email};
use tor_accounts::services::login_identity::{login_identity, LoginIdentity};
use tor_accounts::services::validation::{
    login, password_change, password_reset, registration, registration_confirmed,
    registration_with_optional_name,
};

fn scalar_count(text: &str) -> usize {
    text.bytes().filter(|byte| byte & 0xc0 != 0x80).count()
}

fn password_ok(password: &str) -> bool {
    (8..=128).contains(&scalar_count(password)) && password.len() <= 512
}

fn legacy_ok(password: &str) -> bool {
    !password.is_empty() && password.len() <= 512
}

fn expected_identity(raw: &str) -> Option<String> {
    // Use the standard contextual Unicode lowercase operation for identity.
    let candidate = raw.trim().to_lowercase();
    let separator = candidate.find('@')?;
    if !(3..=254).contains(&candidate.len())
        || separator == 0
        || separator + 1 == candidate.len()
        || candidate.bytes().filter(|&byte| byte == b'@').count() != 1
        || candidate.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(candidate)
}

fn check_mailbox(raw: &str) {
    let expected = expected_identity(raw);
    assert_eq!(normalize_email(raw).ok(), expected);
    if let Ok(identity) = registration_email(raw) {
        assert_eq!(expected.as_deref(), Some(identity.as_str()));
        assert!(!raw.chars().any(char::is_control));
        assert_eq!(registration_email(&identity).ok().as_deref(), Some(identity.as_str()));
        assert!(delivery_address(&identity).is_ok());
    }
    if let Ok(address) = delivery_address(raw) {
        assert!(address.is_ascii() && address.len() <= 254);
        let (local, domain) = address.split_once('@').expect("transport address");
        assert_eq!(raw.split_once('@').map(|pair| pair.0), Some(local));
        assert!((1..=64).contains(&local.len()));
        assert!(!local.starts_with('.') && !local.ends_with('.') && !local.contains(".."));
        assert!(domain.contains('.'));
        for label in domain.split('.') {
            assert!((1..=63).contains(&label.len()));
            assert!(!label.starts_with('-') && !label.ends_with('-'));
            assert!(label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        }
        let suffix = domain.rsplit('.').next().expect("suffix");
        assert!(!suffix.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(delivery_address(&address).ok().as_deref(), Some(address.as_str()));
    }
}

fn check_credentials(email: &str, name: &str, password: &str, confirmation: &str, current: &str) {
    let mailbox = registration_email(email).ok();
    let trimmed_name = name.trim();
    let expected = mailbox.as_ref().is_some_and(|identity| {
        (1..=80).contains(&scalar_count(trimmed_name))
            && !trimmed_name.chars().any(char::is_control)
            && !trimmed_name.to_ascii_lowercase().contains(&identity.to_ascii_lowercase())
            && password_ok(password)
    });
    let actual = registration(email, name, password);
    let explicit = registration_with_optional_name(email, Some(name), password);
    assert_eq!(actual.is_ok(), expected);
    assert_eq!(explicit.is_ok(), expected);
    assert_eq!(
        registration_confirmed(email, Some(name), password, Some(confirmation)).is_ok(),
        expected && password == confirmation,
    );
    assert!(registration_confirmed(email, Some(name), password, None).is_err());
    if let (Ok(account), Ok(optional)) = (actual, explicit) {
        assert_eq!(Some(account.email.as_str()), mailbox.as_deref());
        assert_eq!(account.display_name, trimmed_name);
        assert_eq!(optional.email, account.email);
        assert_eq!(optional.display_name, account.display_name);
    }
    let reset = password == confirmation && password_ok(password);
    assert_eq!(password_reset(password, confirmation).is_ok(), reset);
    assert_eq!(
        password_change(current, password, confirmation).is_ok(),
        legacy_ok(current) && reset && password != current,
    );
    let identity = expected_identity(email).filter(|_| legacy_ok(password));
    assert_eq!(login(email, password).ok(), identity);
}

fn check_ascii_boundary(local: usize, label: usize, mode: u8) {
    let local_part = "a".repeat(local);
    let host = "b".repeat(label);
    let raw = match mode % 6 {
        0 => format!("{local_part}@{host}.example"),
        1 => format!(".{local_part}@{host}.example"),
        2 => format!("{local_part}@-{host}.example"),
        3 => format!("{local_part}@{host}..example"),
        4 => format!("{local_part}@{host}.123"),
        _ => format!("{local_part}@{host}.example\n"),
    };
    let expected = mode % 6 == 0 && (1..=64).contains(&local) && (1..=63).contains(&label);
    assert_eq!(registration_email(&raw).is_ok(), expected);
    assert_eq!(delivery_address(&raw).is_ok(), expected);
    check_mailbox(&raw);
}

fn check_login_alias(raw: &str, password: &str) {
    let expected = if !legacy_ok(password) { None }
        else if raw.contains('@') { expected_identity(raw).map(LoginIdentity::Email) }
        else {
            let handle = raw.trim().to_ascii_lowercase();
            let allowed = (3..=32).contains(&handle.len())
                && handle.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.'))
                && !["admin", "odmen", "administrator", "support", "system", "moderator",
                     "root", "api", "me"].contains(&handle.as_str());
            allowed.then_some(LoginIdentity::Handle(handle))
        };
    let actual = login_identity(raw, password).ok();
    assert_eq!(actual, expected);
    if let Some(identity) = actual {
        assert_eq!(login_identity(identity.as_str(), password).ok(), Some(identity));
    }
}

pub fn check_account_validation(data: &[u8]) {
    let mut fields = data.splitn(4, |&byte| byte == 0);
    let email = String::from_utf8_lossy(fields.next().unwrap_or_default());
    let name = String::from_utf8_lossy(fields.next().unwrap_or_default());
    let password = String::from_utf8_lossy(fields.next().unwrap_or_default());
    let confirmation = String::from_utf8_lossy(fields.next().unwrap_or_default());
    check_login_alias(&email, &password);
    check_login_alias(&email, "legacy");
    check_login_alias(&name, "legacy");
    check_login_alias(" A.B_1 ", "legacy");
    check_login_alias("ADMIN", "legacy");
    check_mailbox(&email);
    check_mailbox(&String::from_utf8_lossy(data));
    check_credentials(&email, &name, &password, &confirmation, &name);
    check_credentials("reader@example.invalid", &name, &password, &password, "old");
    check_credentials(&email, "Reader", "password1234", "password1234", "old");
    let byte = |index: usize| data.get(index).copied().unwrap_or_default();
    check_ascii_boundary(usize::from(byte(0) % 66), usize::from(byte(1) % 65), byte(2));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_account_boundaries() {
        for local in [0, 1, 63, 64, 65] {
            for label in [0, 1, 62, 63, 64] {
                for mode in 0..6 {
                    check_ascii_boundary(local, label, mode);
                }
            }
        }
        let label = "b".repeat(63);
        let longest = format!("{}@{label}.{label}.{}.com", "a".repeat(64), "c".repeat(57));
        assert_eq!(longest.len(), 254);
        assert!(registration_email(&longest).is_ok());
        assert!(delivery_address(&longest).is_ok());
        assert!(registration_email(&format!("{longest}m")).is_err());
        assert!(delivery_address(&format!("{longest}m")).is_err());
        assert_eq!(
            delivery_address("A+Books@пример.рф").ok().as_deref(),
            Some("A+Books@xn--e1afmkfd.xn--p1ai"),
        );
        check_mailbox("ΟΣ@EXAMPLE.COM");
        check_mailbox("a@ΟΣ.example");
        assert!(registration_email("a@b").is_err());
        assert_eq!(login("A@B", "legacy").ok().as_deref(), Some("a@b"));
        assert!(registration("a@example.com", "A@EXAMPLE.COM", "password1234").is_err());
        for name_length in [0, 1, 80, 81] {
            let name = "😀".repeat(name_length);
            for length in [0, 1, 7, 8, 9, 127, 128, 129] {
                for scalar in ["x", "😀"] {
                    let password = scalar.repeat(length);
                    check_credentials("a@example.com", &name, &password, &password, "old");
                    check_credentials("a@example.com", &name, &password, "mismatch", &password);
                }
            }
        }
        for length in [511, 512, 513] {
            let password = "x".repeat(length);
            check_credentials("a@b", "Reader", &password, &password, "old");
            check_credentials("a@example.com", "Reader", "password1234", "password1234", &password);
        }
    }
}
