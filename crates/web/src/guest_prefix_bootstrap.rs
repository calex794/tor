//! Automatic internal preparation; independent of reader-mode activation.
use std::{env, error::Error};
use tokio::task::JoinHandle;
use tor_books::repositories::PgCatalog;
#[cfg(feature = "s3-free")]
use {std::sync::Arc, tor_contracts::paid_delivery::VerifiedChapterSourcePort};

pub enum Pending {
    #[cfg(feature = "s3-free")]
    Verified(
        PgCatalog,
        tor_web::free_author_publish::S3FreeAuthor,
        Option<Arc<dyn VerifiedChapterSourcePort>>,
    ),
}

#[cfg(all(feature = "s3-paid", feature = "s3-free"))]
impl Pending {
    pub fn attach_encrypted(&mut self, source: Arc<dyn VerifiedChapterSourcePort>) {
        let Self::Verified(_, _, encrypted) = self;
        *encrypted = Some(source);
    }
}

/// Return (requested, required). Explicit requests preserve strict validation.
fn selection(
    setting: Option<&str>,
    demo: bool,
    postgres: bool,
    auth: bool,
    s3_free: bool,
) -> Result<(bool, bool), &'static str> {
    let ready = !demo && postgres && auth && s3_free;
    match setting {
        None => Ok((ready, false)),
        Some("0") => Ok((false, false)),
        Some("1") if ready => Ok((true, true)),
        Some("1") => Err("AUTH-READ worker requires authenticated PostgreSQL and s3-free"),
        _ => Err("TOR_GUEST_PREFIX_WORKER_ENABLED must be 0 or 1"),
    }
}

pub fn requested(demo: bool, tariff_requested: bool) -> Result<(bool, bool), Box<dyn Error>> {
    let setting = match env::var("TOR_GUEST_PREFIX_WORKER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(error.into()),
    };
    // DROP-U explicitly requires verified derivative preparation.
    // Omission becomes a strict request, never a best-effort automatic start.
    let setting = setting.as_deref().or(tariff_requested.then_some("1"));
    Ok(selection(
        setting,
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
        cfg!(feature = "s3-free"),
    )?)
}

pub fn record_startup(mode: (bool, bool), ready: bool) {
    use tor_web::worker_runtime::{self, Worker};
    worker_runtime::record_startup(
        Worker::GuestPrefix,
        env::var("TOR_GUEST_PREFIX_WORKER_ENABLED").as_deref() == Ok("0"),
        mode.0,
        ready,
    );
}

#[cfg(any(feature = "s3-free", test))]
fn unavailable(required: bool, reason: &'static str) -> Result<Option<Pending>, Box<dyn Error>> {
    if required {
        return Err(reason.into());
    }
    tracing::warn!(reason, "automatic guest-prefix preparation unavailable");
    Ok(None)
}

pub async fn prepare(
    mode: (bool, bool),
    catalog: &PgCatalog,
    #[cfg(feature = "s3-free")] author: Option<&tor_web::free_author_publish::S3FreeAuthor>,
) -> Result<Option<Pending>, Box<dyn Error>> {
    let (requested, required) = mode;
    if !requested {
        return Ok(None);
    }
    #[cfg(feature = "s3-free")]
    {
        let Some(author) = author else {
            return unavailable(
                required,
                "AUTH-READ worker requires configured TOR_FREE_S3_BUCKET",
            );
        };
        if tor_books::repositories::guest_prefix::PgGuestPrefix::new(catalog.pool())
            .probe_preparation_schema()
            .await
            .is_err()
        {
            return unavailable(required, "AUTH-READ preparation schema unavailable");
        }
        Ok(Some(Pending::Verified(
            catalog.clone(),
            author.clone(),
            None,
        )))
    }
    #[cfg(not(feature = "s3-free"))]
    {
        let _ = (catalog, required);
        Err("AUTH-READ worker requires s3-free".into())
    }
}

/// Called after the listener binds, and joined by the existing HTTP lifecycle.
pub fn start(pending: Pending) -> JoinHandle<()> {
    match pending {
        #[cfg(feature = "s3-free")]
        Pending::Verified(catalog, author, encrypted) => {
            let (store, bucket) = author.reader_store();
            println!("TOR guest-prefix preparation worker enabled");
            match encrypted {
                Some(source) => tor_web::guest_prefix_worker::start_verified_with_encrypted(
                    &catalog, store, bucket, source,
                ),
                None => tor_web::guest_prefix_worker::start_verified(&catalog, store, bucket),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{selection, unavailable};

    #[test]
    fn guest_prefix_automatic_selection_requires_verified_runtime() {
        for demo in [false, true] {
            for database in [false, true] {
                for auth in [false, true] {
                    for s3_free in [false, true] {
                        let ready = !demo && database && auth && s3_free;
                        let select = |setting| selection(setting, demo, database, auth, s3_free);
                        assert_eq!(select(None), Ok((ready, false)));
                        assert_eq!(select(Some("0")), Ok((false, false)));
                        assert_eq!(select(Some("1")).is_ok(), ready);
                        assert!(select(Some("yes")).is_err());
                    }
                }
            }
        }
        assert_eq!(
            selection(Some("1"), false, true, true, true),
            Ok((true, true))
        );
    }

    #[test]
    fn missing_provider_or_schema_skips_only_automatic_mode() {
        for reason in [
            "AUTH-READ worker requires configured TOR_FREE_S3_BUCKET",
            "AUTH-READ preparation schema unavailable",
        ] {
            assert!(matches!(unavailable(false, reason), Ok(None)));
            assert_eq!(unavailable(true, reason).err().unwrap().to_string(), reason);
        }
    }
}
