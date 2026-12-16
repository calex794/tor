//! Build identity of the running executable; never read it from runtime settings.

pub const PACKAGE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn git_sha() -> Option<&'static str> {
    validated_sha(option_env!("TOR_BUILD_SHA"))
}

/// Handle release inspection before credentials, database or HTTP startup.
pub fn print_cli_information(argument: Option<&str>) -> bool {
    match argument {
        Some("--release-sha") => println!("{}", git_sha().unwrap_or("unknown")),
        Some("--release-capabilities") => println!(
            "TOR_RELEASE_CAPABILITIES s3-covers={} s3-free={} s3-paid={} s3-chapter-import={}",
            cfg!(feature = "s3-covers"),
            cfg!(feature = "s3-free"),
            cfg!(feature = "s3-paid"),
            cfg!(feature = "s3-chapter-import"),
        ),
        _ => return false,
    }
    true
}

fn validated_sha(value: Option<&str>) -> Option<&str> {
    value.filter(|sha| {
        sha.len() == 40
            && sha
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_full_lowercase_git_sha() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(validated_sha(Some(sha)), Some(sha));
        assert_eq!(validated_sha(None), None);
        assert_eq!(validated_sha(Some("")), None);
        assert_eq!(validated_sha(Some("01234567")), None);
        assert_eq!(validated_sha(Some(&sha.to_uppercase())), None);
        assert_eq!(validated_sha(Some(&format!("<{}", &sha[1..]))), None);
    }
}
