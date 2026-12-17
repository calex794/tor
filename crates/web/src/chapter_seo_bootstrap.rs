//! Explicit operator-only chapter SEO preparation, independent of HTTP activation.
use std::{env, error::Error};
use tokio::task::JoinHandle;
use tor_books::repositories::PgCatalog;
use tor_search::domain::seo_urls::TrustedSeoOrigin;
#[cfg(feature = "s3-free")]
use {std::sync::Arc, tor_contracts::paid_delivery::VerifiedChapterSourcePort};

type Config = (i64, TrustedSeoOrigin);

pub enum Pending {
    #[cfg(feature = "s3-free")]
    Verified(
        PgCatalog,
        tor_web::free_author_publish::S3FreeAuthor,
        Config,
        Option<Arc<dyn VerifiedChapterSourcePort>>,
    ),
}

#[cfg(all(feature = "s3-paid", feature = "s3-free"))]
impl Pending {
    pub fn attach_encrypted(&mut self, source: Arc<dyn VerifiedChapterSourcePort>) {
        let Self::Verified(_, _, _, encrypted) = self;
        *encrypted = Some(source);
    }
}

fn selection(
    setting: Option<&str>,
    ready: bool,
    mode: Option<&str>,
    origin: Option<&str>,
    generation: Option<&str>,
) -> Result<Option<Config>, &'static str> {
    match setting {
        None | Some("0") => return Ok(None),
        Some("1") if ready && mode == Some("public") => {}
        Some("1") => {
            return Err(
                "Chapter SEO preparation requires authenticated PG, FREE S3 and public SEO policy",
            )
        }
        _ => return Err("TOR_CHAPTER_SEO_WORKER_ENABLED must be 0 or 1"),
    }
    let origin = origin
        .and_then(TrustedSeoOrigin::from_config)
        .ok_or("Chapter SEO preparation requires trusted TOR_PUBLIC_ORIGIN")?;
    let generation = generation
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .ok_or("Chapter SEO preparation requires reviewed TOR_CHAPTER_SEO_RENDER_GENERATION")?;
    Ok(Some((generation, origin)))
}

pub fn requested(demo: bool, tariff_requested: bool) -> Result<Option<Config>, Box<dyn Error>> {
    let policy = tor_web::seo_http::runtime_policy::SeoRuntimePolicy::from_environment(
        tariff_requested,
    )?;
    // One explicit scope can request preparation, but it does not bypass
    // the existing runtime, provider, schema or render-generation checks.
    let setting = Some(if policy.preparation { "1" } else { "0" });
    if env::var("TOR_SEO_MODE").as_deref() == Ok("public-chapters")
        && env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() != Ok("1")
    {
        return Err("Public chapter SEO requires explicit PACK reader".into());
    }
    Ok(selection(
        setting,
        !demo
            && env::var_os("DATABASE_URL").is_some()
            && env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1")
            && cfg!(feature = "s3-free"),
        policy.public_policy.then_some("public"),
        env::var("TOR_PUBLIC_ORIGIN").ok().as_deref(),
        env::var("TOR_CHAPTER_SEO_RENDER_GENERATION")
            .ok()
            .as_deref(),
    )?)
}

pub async fn prepare(
    config: Option<Config>,
    catalog: &PgCatalog,
    #[cfg(feature = "s3-free")] author: Option<&tor_web::free_author_publish::S3FreeAuthor>,
) -> Result<Option<Pending>, Box<dyn Error>> {
    let Some(config) = config else {
        return Ok(None);
    };
    #[cfg(feature = "s3-free")]
    {
        let author = author.ok_or("Chapter SEO preparation requires configured FREE S3")?;
        let search = tor_search::PgSearch::new(catalog.pool());
        if !matches!(
            tokio::time::timeout(
                std::time::Duration::from_secs(4),
                search.probe_seo_sweep_schema(),
            )
            .await,
            Ok(Ok(true))
        ) {
            return Err("Chapter SEO preparation schema unavailable".into());
        }
        Ok(Some(Pending::Verified(
            catalog.clone(),
            author.clone(),
            config,
            None,
        )))
    }
    #[cfg(not(feature = "s3-free"))]
    {
        let _ = (catalog, config);
        Err("Chapter SEO preparation requires s3-free".into())
    }
}

pub fn start(pending: Pending) -> JoinHandle<()> {
    match pending {
        #[cfg(feature = "s3-free")]
        Pending::Verified(catalog, author, (generation, origin), encrypted) => {
            let pool = catalog.pool();
            let search = tor_search::PgSearch::new(pool.clone());
            let reader = tor_reading::repositories::PgReader::new(pool.clone());
            match encrypted {
                Some(source) => tor_web::seo_http::chapter_runtime::start_with_encrypted(
                    search,
                    reader,
                    author,
                    origin,
                    generation,
                    (
                        tor_reading::repositories::free_s3_ref::PgFreeS3Ref::new(pool),
                        source,
                    ),
                ),
                None => tor_web::seo_http::chapter_runtime::start(
                    search, reader, author, origin, generation,
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::selection;

    #[test]
    fn chapter_seo_preparation_is_explicit_and_fail_closed() {
        for setting in [None, Some("0")] {
            assert!(selection(setting, true, Some("public"), None, None)
                .unwrap()
                .is_none());
        }
        let origin = Some("https://pandaolate.ru");
        let generation = Some("1");
        assert!(selection(Some("1"), false, Some("public"), origin, generation).is_err());
        assert!(selection(Some("1"), true, Some("pilot"), origin, generation).is_err());
        assert!(selection(Some("1"), true, Some("public"), None, generation).is_err());
        assert!(selection(Some("1"), true, Some("public"), origin, Some("0")).is_err());
        assert!(selection(Some("1"), true, Some("public"), origin, None).is_err());
        assert!(selection(Some("yes"), true, Some("public"), origin, generation).is_err());
        assert!(
            selection(Some("1"), true, Some("public"), origin, generation)
                .unwrap()
                .is_some()
        );
    }
}
