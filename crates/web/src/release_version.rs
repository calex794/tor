//! Build identity of the running executable; never read it from runtime settings.

pub const PACKAGE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn git_sha() -> Option<&'static str> {
    validated_sha(option_env!("TOR_BUILD_SHA"))
}

/// The UTC minute at which the production build was started. No runtime override.
pub fn build_started_at() -> Option<&'static str> {
    option_env!("TOR_BUILD_STARTED_AT").filter(|value| parse_build_time(value).is_some())
}

fn parse_build_time(value: &str) -> Option<time::OffsetDateTime> {
    let format = time::format_description::well_known::Rfc3339;
    let stamp = time::OffsetDateTime::parse(value, &format).ok()?;
    if !(1970..=9998).contains(&stamp.year())
        || !stamp.offset().is_utc()
        || stamp.second() != 0
        || stamp.nanosecond() != 0
        || stamp.format(&format).ok().as_deref() != Some(value)
    {
        return None;
    }
    Some(stamp)
}

pub(crate) fn build_time_msk(value: &str) -> Option<String> {
    let local = parse_build_time(value)?.to_offset(time::macros::offset!(+3));
    let format = time::macros::format_description!("[day].[month].[year] в [hour]:[minute] МСК");
    local.format(format).ok()
}

pub(crate) fn build_age_seconds(value: &str, now: time::OffsetDateTime) -> Option<i64> {
    Some(now.unix_timestamp() - parse_build_time(value)?.unix_timestamp())
}

pub(crate) fn build_age_text(seconds: i64) -> String {
    if seconds < 0 {
        return "Дата сборки в будущем".to_owned();
    }
    let minutes = seconds / 60;
    if minutes == 0 {
        return "С момента сборки: только что".to_owned();
    }
    let units = [
        (10080, ["неделя", "недели", "недель"]),
        (1440, ["день", "дня", "дней"]),
        (60, ["час", "часа", "часов"]),
        (1, ["минута", "минуты", "минут"]),
    ];
    let mut remaining = minutes;
    let mut parts = Vec::new();
    for (size, forms) in units
        .into_iter()
        .skip_while(|(size, _)| minutes < *size)
        .take(2)
    {
        let count = remaining / size;
        remaining %= size;
        if count == 0 {
            continue;
        }
        let form = match (count % 100, count % 10) {
            (11..=14, _) => forms[2],
            (_, 1) => forms[0],
            (_, 2..=4) => forms[1],
            _ => forms[2],
        };
        parts.push(format!("{count} {form}"));
    }
    format!("С момента сборки: {}", parts.join(" "))
}

/// Handle release inspection before credentials, database or HTTP startup.
pub fn print_cli_information(argument: Option<&str>) -> bool {
    match argument {
        Some("--release-sha") => println!("{}", git_sha().unwrap_or("unknown")),
        Some("--release-build-time") => println!("{}", build_started_at().unwrap_or("unknown")),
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
    fn build_time_is_canonical_utc_and_rolls_over_to_moscow_date() {
        let stamp = "2026-12-31T21:59:00Z";
        assert!(parse_build_time(stamp).is_some());
        assert_eq!(
            build_time_msk(stamp).as_deref(),
            Some("01.01.2027 в 00:59 МСК")
        );
        for invalid in [
            "",
            "2026-02-30T12:00:00Z",
            "2026-12-31T21:59:01Z",
            "2026-12-31T21:59:00+00:00",
            "2026-12-31T21:59:00+03:00",
            "2026-12-31T21:59:00Z<script>",
        ] {
            assert!(parse_build_time(invalid).is_none());
            assert!(build_time_msk(invalid).is_none());
        }
    }

    #[test]
    fn build_age_handles_boundaries_and_russian_plural_forms() {
        for (seconds, expected) in [
            (-1, "Дата сборки в будущем"),
            (0, "С момента сборки: только что"),
            (59, "С момента сборки: только что"),
            (60, "С момента сборки: 1 минута"),
            (120, "С момента сборки: 2 минуты"),
            (300, "С момента сборки: 5 минут"),
            (660, "С момента сборки: 11 минут"),
            (1260, "С момента сборки: 21 минута"),
            (1320, "С момента сборки: 22 минуты"),
            (3599, "С момента сборки: 59 минут"),
            (3600, "С момента сборки: 1 час"),
            (19200, "С момента сборки: 5 часов 20 минут"),
            (86399, "С момента сборки: 23 часа 59 минут"),
            (86400, "С момента сборки: 1 день"),
            (97200, "С момента сборки: 1 день 3 часа"),
            (604799, "С момента сборки: 6 дней 23 часа"),
            (604800, "С момента сборки: 1 неделя"),
            (691200, "С момента сборки: 1 неделя 1 день"),
            (1382400, "С момента сборки: 2 недели 2 дня"),
            (6652800, "С момента сборки: 11 недель"),
        ] {
            assert_eq!(build_age_text(seconds), expected);
        }
        let now = time::macros::datetime!(2027-01-01 00:00 UTC);
        assert_eq!(build_age_seconds("2026-12-31T21:59:00Z", now), Some(7260));
        assert_eq!(build_age_seconds("2027-01-01T00:01:00Z", now), Some(-60));
        assert_eq!(build_age_seconds("invalid", now), None);
    }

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
