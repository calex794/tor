//! Compose verified reader and guest-prefix preparation before enabling the owner editor.
//! SEO publication is independent of ordinary owner policy admission.
use crate::{chapter_seo_bootstrap, guest_prefix_bootstrap};
use std::{env, error::Error};
use tor_books::repositories::PgCatalog;
use tor_search::domain::seo_urls::TrustedSeoOrigin;
use tor_web::guest_reading_pilot::GuestReadingPilot;

type Prepared = (
    Option<chapter_seo_bootstrap::Pending>,
    Option<guest_prefix_bootstrap::Pending>,
    Option<GuestReadingPilot>,
);

pub async fn prepare(
    catalog: &PgCatalog,
    secure: bool,
    seo_config: Option<(i64, TrustedSeoOrigin)>,
    prefix_mode: (bool, bool),
    book_id: Option<i64>,
    #[cfg(feature = "s3-free")] author: Option<&tor_web::free_author_publish::S3FreeAuthor>,
) -> Result<Prepared, Box<dyn Error>> {
    let seo = chapter_seo_bootstrap::prepare(
        seo_config,
        catalog,
        #[cfg(feature = "s3-free")]
        author,
    )
    .await?;
    let prefix = guest_prefix_bootstrap::prepare(
        prefix_mode,
        catalog,
        #[cfg(feature = "s3-free")]
        author,
    )
    .await?;
    let ready = secure
        && prefix.is_some()
        && env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1");
    let pilot = if let Some(book_id) = book_id {
        // The historic isolated pilot keeps its original stricter admission.
        let ready = ready
            && seo.is_some()
            && tor_web::seo_http::runtime_policy::SeoRuntimePolicy::from_environment(false)
                .is_ok_and(|policy| policy.chapters)
            && env::var("TOR_GUEST_PREFIX_WORKER_ENABLED").as_deref() == Ok("1");
        Some(GuestReadingPilot::prepare(catalog, book_id, ready).await?)
    } else {
        GuestReadingPilot::prepare_general(catalog, ready).await?
    };
    Ok((seo, prefix, pilot))
}

pub fn attach(
    app: axum::Router,
    book_id: Option<i64>,
    pilot: Option<GuestReadingPilot>,
) -> Result<axum::Router, Box<dyn Error>> {
    match pilot {
        Some(pilot) => Ok(app.layer(axum::Extension(pilot))),
        None if book_id.is_some() => {
            Err("Guest reading pilot requires authenticated PostgreSQL and verified runtime".into())
        }
        None => Ok(app),
    }
}
