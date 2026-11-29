//! Explicit operator-only preparation; the reader mode remains inactive.
use std::{env, error::Error};
use tokio::task::JoinHandle;
use tor_books::repositories::PgCatalog;

pub enum Pending {
    #[cfg(feature = "s3-free")]
    Verified(PgCatalog, tor_web::free_author_publish::S3FreeAuthor),
}

fn opt_in(
    setting: Option<&str>,
    demo: bool,
    postgres: bool,
    auth: bool,
    s3_free: bool,
) -> Result<bool, &'static str> {
    match setting {
        None | Some("0") => Ok(false),
        Some("1") if !demo && postgres && auth && s3_free => Ok(true),
        Some("1") => Err("AUTH-READ worker requires authenticated PostgreSQL and s3-free"),
        _ => Err("TOR_GUEST_PREFIX_WORKER_ENABLED must be 0 or 1"),
    }
}

pub fn enabled(demo: bool) -> Result<bool, Box<dyn Error>> {
    let setting = match env::var("TOR_GUEST_PREFIX_WORKER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(error.into()),
    };
    Ok(opt_in(
        setting.as_deref(),
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
        cfg!(feature = "s3-free"),
    )?)
}

pub async fn prepare(
    enabled: bool,
    catalog: &PgCatalog,
    #[cfg(feature = "s3-free")] author: Option<&tor_web::free_author_publish::S3FreeAuthor>,
) -> Result<Option<Pending>, Box<dyn Error>> {
    if !enabled {
        return Ok(None);
    }
    #[cfg(feature = "s3-free")]
    {
        let author = author.ok_or("AUTH-READ worker requires configured TOR_FREE_S3_BUCKET")?;
        tor_books::repositories::guest_prefix::PgGuestPrefix::new(catalog.pool())
            .probe_sweep_checkpoint()
            .await
            .map_err(|_| "AUTH-READ sweep checkpoint unavailable")?;
        Ok(Some(Pending::Verified(catalog.clone(), author.clone())))
    }
    #[cfg(not(feature = "s3-free"))]
    {
        let _ = catalog;
        Err("AUTH-READ worker requires s3-free".into())
    }
}

/// Called after the listener binds, and joined by the existing HTTP lifecycle.
pub fn start(pending: Pending) -> JoinHandle<()> {
    match pending {
        #[cfg(feature = "s3-free")]
        Pending::Verified(catalog, author) => {
            let (store, bucket) = author.reader_store();
            println!("TOR opt-in guest-prefix preparation worker enabled");
            tor_web::guest_prefix_worker::start_verified(&catalog, store, bucket)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::opt_in;

    #[test]
    fn guest_prefix_worker_is_explicit_and_requires_verified_runtime() {
        assert_eq!(opt_in(None, false, true, true, true), Ok(false));
        assert_eq!(opt_in(Some("0"), true, false, false, false), Ok(false));
        assert!(opt_in(Some("yes"), false, true, true, true).is_err());
        assert!(opt_in(Some("1"), true, true, true, true).is_err());
        assert!(opt_in(Some("1"), false, false, true, true).is_err());
        assert!(opt_in(Some("1"), false, true, false, true).is_err());
        assert!(opt_in(Some("1"), false, true, true, false).is_err());
        assert_eq!(opt_in(Some("1"), false, true, true, true), Ok(true));
    }
}
