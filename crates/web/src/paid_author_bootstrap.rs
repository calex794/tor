//! FND-00: explicit, default-off paid author S3-only cutover gates.
//! Validate configuration before opening PostgreSQL or S3 connections.
use std::env;

#[cfg(feature = "s3-paid")]
pub(super) mod runtime;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PaidFlags {
    pub grants: bool,
    pub author: bool,
    pub s3_only: bool,
    pub selected_reader: bool,
    pub scheduled_tariff: bool,
}

fn optional_flag(name: &str, invalid: &'static str) -> Result<Option<bool>, &'static str> {
    match env::var(name) {
        Ok(value) if value == "1" => Ok(Some(true)),
        Ok(value) if value == "0" => Ok(Some(false)),
        Err(env::VarError::NotPresent) => Ok(None),
        _ => Err(invalid),
    }
}

fn flag(name: &str, invalid: &'static str) -> Result<bool, &'static str> {
    Ok(optional_flag(name, invalid)?.unwrap_or(false))
}

fn author_selection(explicit: Option<bool>, s3_only: bool) -> bool {
    explicit.unwrap_or(s3_only)
}

fn validate(
    flags: PaidFlags,
    demo: bool,
    has_database: bool,
    auth_enabled: bool,
    compiled_s3_paid: bool,
) -> Result<PaidFlags, &'static str> {
    if flags.author && !flags.grants {
        return Err("Paid author publication requires enabled paid grants");
    }
    if flags.s3_only && !flags.author {
        return Err("Paid author S3-only mode requires enabled paid author publication");
    }
    if flags.author && !compiled_s3_paid {
        return Err("Paid author publication requires a build with --features s3-paid");
    }
    if flags.grants && (demo || !has_database || !auth_enabled) {
        return Err("Paid grants require PostgreSQL and enabled cookie authentication");
    }
    if flags.grants && !compiled_s3_paid {
        return Err("Paid grants require a build with --features s3-paid");
    }
    if flags.scheduled_tariff && !(flags.selected_reader && flags.s3_only) {
        return Err("DROP-U tariff worker requires selected reader and S3-only PAID author mode");
    }
    Ok(flags)
}

fn validate_selected_reader(
    enabled: bool,
    grants: bool,
    compiled_s3_free: bool,
    free_bucket: bool,
) -> Result<(), &'static str> {
    if enabled && !(grants && compiled_s3_free && free_bucket) {
        return Err("DROP-U selected reader requires PAID grants and configured FREE S3");
    }
    Ok(())
}

pub(super) fn from_environment(demo: bool) -> Result<PaidFlags, &'static str> {
    let s3_only = flag(
        "TOR_PAID_AUTHOR_S3_ONLY_ENABLED",
        "TOR_PAID_AUTHOR_S3_ONLY_ENABLED must be 0 or 1",
    )?;
    let author = optional_flag(
        "TOR_PAID_AUTHOR_PUBLISH_ENABLED",
        "TOR_PAID_AUTHOR_PUBLISH_ENABLED must be 0 or 1",
    )?;
    let flags = PaidFlags {
        grants: flag(
            "TOR_PAID_GRANTS_ENABLED",
            "TOR_PAID_GRANTS_ENABLED must be 0 or 1",
        )?,
        // S3-only explicitly requests the modern write path. Never infer
        // paid grants from this choice; existing readers are independent.
        author: author_selection(author, s3_only),
        s3_only,
        selected_reader: flag(
            "TOR_DROP_U_SELECTED_READER_ENABLED",
            "TOR_DROP_U_SELECTED_READER_ENABLED must be 0 or 1",
        )?,
        scheduled_tariff: flag(
            "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED",
            "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED must be 0 or 1",
        )?,
    };
    validate_selected_reader(
        flags.selected_reader,
        flags.grants,
        cfg!(feature = "s3-free"),
        env::var_os("TOR_FREE_S3_BUCKET").is_some(),
    )?;
    validate(
        flags,
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
        cfg!(feature = "s3-paid"),
    )
}

pub(super) fn record_tariff_startup(requested: bool, ready: bool) {
    use tor_web::worker_runtime::{self, Worker};
    worker_runtime::record_startup(Worker::ScheduledTariff, !requested, requested, ready);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(grants: bool, author: bool, s3_only: bool) -> PaidFlags {
        PaidFlags {
            grants,
            author,
            s3_only,
            selected_reader: false,
            scheduled_tariff: false,
        }
    }

    #[test]
    fn selected_reader_is_independent_default_off_and_requires_both_readers() {
        for grants in [false, true] {
            for free_feature in [false, true] {
                for free_bucket in [false, true] {
                    assert!(
                        validate_selected_reader(false, grants, free_feature, free_bucket).is_ok()
                    );
                    assert_eq!(
                        validate_selected_reader(true, grants, free_feature, free_bucket).is_ok(),
                        grants && free_feature && free_bucket,
                    );
                }
            }
        }
    }

    #[test]
    fn scheduled_tariff_requires_explicit_reader_and_bodyless_author() {
        for selected_reader in [false, true] {
            for s3_only in [false, true] {
                let mut config = flags(true, true, s3_only);
                config.selected_reader = selected_reader;
                assert!(validate(config, false, true, true, true).is_ok());
                config.scheduled_tariff = true;
                assert_eq!(
                    validate(config, false, true, true, true).is_ok(),
                    selected_reader && s3_only,
                );
            }
        }
    }

    #[test]
    fn all_off_is_backward_compatible() {
        assert_eq!(
            validate(flags(false, false, false), false, false, false, false),
            Ok(flags(false, false, false))
        );
    }

    #[test]
    fn paid_grants_do_not_implicitly_enable_writes_or_bodyless() {
        assert_eq!(
            validate(flags(true, false, false), false, true, true, true),
            Ok(flags(true, false, false))
        );
        assert_eq!(
            validate(flags(true, true, false), false, true, true, true),
            Ok(flags(true, true, false))
        );
    }

    #[test]
    fn bodyless_requires_both_explicit_parent_gates() {
        assert!(validate(flags(true, false, true), false, true, true, true).is_err());
        assert!(validate(flags(false, true, true), false, true, true, true).is_err());
        assert_eq!(
            validate(flags(true, true, true), false, true, true, true),
            Ok(flags(true, true, true))
        );
    }

    #[test]
    fn modern_author_shorthand_preserves_read_only_and_explicit_legacy_choices() {
        for grants in [false, true] {
            for s3_only in [false, true] {
                for explicit in [None, Some(false), Some(true)] {
                    let author = author_selection(explicit, s3_only);
                    assert_eq!(author, explicit.unwrap_or(s3_only));
                    let config = flags(grants, author, s3_only);
                    let accepted = validate(config, false, true, true, true);
                    if (author && !grants) || (s3_only && !author) {
                        assert!(accepted.is_err());
                    } else {
                        assert_eq!(accepted, Ok(config));
                    }
                }
            }
        }
        let read_only = flags(true, author_selection(None, false), false);
        assert!(read_only.grants && !read_only.author && !read_only.s3_only);
        let modern = flags(true, author_selection(None, true), true);
        assert!(modern.author && modern.s3_only);
        assert!(validate(modern, false, true, true, false).is_err());
    }

    #[test]
    fn refuses_demo_missing_database_auth_or_s3_feature() {
        for (demo, database, auth, compiled) in [
            (true, true, true, true),
            (false, false, true, true),
            (false, true, false, true),
            (false, true, true, false),
        ] {
            assert!(validate(flags(true, true, true), demo, database, auth, compiled).is_err());
        }
    }

    #[test]
    fn no_author_writes_without_paid_grants_and_compiled_s3() {
        assert!(validate(flags(false, true, false), false, true, true, true).is_err());
        assert!(validate(flags(true, true, false), false, true, true, false).is_err());
    }
}
