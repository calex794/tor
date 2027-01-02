//! Paid author publication defaults to S3-only once paid grants are enabled.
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
    pub direct_single_reader: bool,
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

/// Existing explicit selectors keep their meaning. With only paid grants
/// enabled, use the protected S3-only writer, not the legacy writer.
fn author_mode(
    grants: bool,
    explicit_author: Option<bool>,
    explicit_s3_only: Option<bool>,
) -> (bool, bool) {
    let s3_only = explicit_s3_only.unwrap_or(grants && explicit_author.is_none());
    (explicit_author.unwrap_or(s3_only), s3_only)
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
    if flags.direct_single_reader && !(flags.selected_reader && flags.s3_only) {
        return Err("DIRECT reader requires selected reader and S3-only PAID author mode");
    }
    // Require a complete encrypted reader capability, not a particular
    // public transport. Opening a PACK/restricted edition must never leave
    // it unreadable just because ordinary SINGLE uses direct S3.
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

// DIRECT-05: do not infer that a retained edition is cold from age or
// absent analytics. Until an independently reviewed cold-placement policy
// exists, the direct-first rollout must not create/activate automatic PACKs.
// Existing PACK reads and building already approved inactive candidates
// remain independent. No live flag is silently rewritten.
fn validate_direct_pack_profile(
    direct: bool,
    planner: bool,
    cutover: bool,
    pack_import: bool,
) -> Result<(), &'static str> {
    if direct && planner {
        return Err("DIRECT reader conflicts with TOR_DROP_PACK_PLANNER_ENABLED");
    }
    if direct && cutover {
        return Err("DIRECT reader conflicts with TOR_DROP_PACK_CUTOVER_ENABLED");
    }
    if direct && pack_import {
        return Err("DIRECT reader conflicts with TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED");
    }
    Ok(())
}

pub(super) fn from_environment(demo: bool) -> Result<PaidFlags, &'static str> {
    let grants = flag(
        "TOR_PAID_GRANTS_ENABLED",
        "TOR_PAID_GRANTS_ENABLED must be 0 or 1",
    )?;
    let explicit_s3_only = optional_flag(
        "TOR_PAID_AUTHOR_S3_ONLY_ENABLED",
        "TOR_PAID_AUTHOR_S3_ONLY_ENABLED must be 0 or 1",
    )?;
    let explicit_author = optional_flag(
        "TOR_PAID_AUTHOR_PUBLISH_ENABLED",
        "TOR_PAID_AUTHOR_PUBLISH_ENABLED must be 0 or 1",
    )?;
    let (author, s3_only) = author_mode(grants, explicit_author, explicit_s3_only);
    let flags = PaidFlags {
        grants,
        author,
        s3_only,
        selected_reader: flag(
            "TOR_DROP_U_SELECTED_READER_ENABLED",
            "TOR_DROP_U_SELECTED_READER_ENABLED must be 0 or 1",
        )?,
        direct_single_reader: flag(
            "TOR_DIRECT_SINGLE_READER_ENABLED",
            "TOR_DIRECT_SINGLE_READER_ENABLED must be 0 or 1",
        )?,
        scheduled_tariff: flag(
            "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED",
            "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED must be 0 or 1",
        )?,
    };
    if flags.direct_single_reader {
        validate_direct_pack_profile(
            true,
            flag(
                "TOR_DROP_PACK_PLANNER_ENABLED",
                "TOR_DROP_PACK_PLANNER_ENABLED must be 0 or 1",
            )?,
            flag(
                "TOR_DROP_PACK_CUTOVER_ENABLED",
                "TOR_DROP_PACK_CUTOVER_ENABLED must be 0 or 1",
            )?,
            flag(
                "TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED",
                "TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED must be 0 or 1",
            )?,
        )?;
    }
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
            direct_single_reader: false,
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
    fn direct_single_requires_selected_and_s3_only_but_not_tariff_worker() {
        for selected in [false, true] {
            for s3_only in [false, true] {
                let mut config = flags(true, true, s3_only);
                config.selected_reader = selected;
                config.direct_single_reader = true;
                for scheduled in [false, true] {
                    config.scheduled_tariff = scheduled;
                    assert_eq!(
                        validate(config, false, true, true, true).is_ok(),
                        selected && s3_only
                    );
                }
            }
        }
    }

    #[test]
    fn direct_first_refuses_unmeasured_automatic_pack_paths() {
        for direct in [false, true] {
            for planner in [false, true] {
                for cutover in [false, true] {
                    for pack_import in [false, true] {
                        assert_eq!(
                            validate_direct_pack_profile(direct, planner, cutover, pack_import)
                                .is_ok(),
                            !direct || !(planner || cutover || pack_import)
                        );
                    }
                }
            }
        }
        assert_eq!(
            validate_direct_pack_profile(true, false, false, true),
            Err("DIRECT reader conflicts with TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED")
        );
    }

    #[test]
    fn all_off_is_backward_compatible() {
        assert_eq!(
            validate(flags(false, false, false), false, false, false, false),
            Ok(flags(false, false, false))
        );
    }

    #[test]
    fn explicit_read_only_and_legacy_profiles_remain_valid() {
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
    fn paid_author_defaults_to_modern_only_after_grant_admission() {
        for grants in [false, true] {
            for explicit_s3 in [None, Some(false), Some(true)] {
                for explicit_author in [None, Some(false), Some(true)] {
                    let (author, s3_only) = author_mode(grants, explicit_author, explicit_s3);
                    assert_eq!(
                        s3_only,
                        explicit_s3.unwrap_or(grants && explicit_author.is_none())
                    );
                    assert_eq!(author, explicit_author.unwrap_or(s3_only));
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
        assert_eq!(author_mode(false, None, None), (false, false));
        assert_eq!(author_mode(true, None, None), (true, true));
        assert_eq!(author_mode(true, Some(false), None), (false, false));
        assert_eq!(author_mode(true, None, Some(false)), (false, false));
        assert_eq!(author_mode(true, Some(true), None), (true, false));
        let modern = flags(true, true, true);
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
