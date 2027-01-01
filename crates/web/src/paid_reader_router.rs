//! S034 grant/paid reader router integration; keeps the web shell compact.
use super::{
    auth, auth_cookies, make_router_with_paid_checkout, paid_grants_http, ril, ReaderModes,
};
use axum::Router;
use std::sync::Arc;
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::PgReader;

/// Internal account, cover and author wiring. Keep the route constructor
/// small without relaxing Clippy's argument-count/type-complexity policies.
struct PaidRouterExtras {
    cover: Option<(
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
        bool,
    )>,
    author: Option<Arc<dyn crate::author_chapter_http::PaidChapterPublisher>>,
    free_author: Option<Arc<dyn crate::author_chapter_http::FreeChapterPublisher>>,
}

/// S034 opt-in: the grant API remains independent from the browser reader.
/// Other demo/PG constructors remain default-off.
pub fn router_with_postgres_reading_auth_paid_grants(
    catalog: PgCatalog,
    reader: PgReader,
    accounts: tor_accounts::repositories::PgAccounts,
    secure: bool,
    public_origin: String,
    paid_storage: Arc<dyn tor_contracts::paid_delivery::PrivateObjectDeliveryPort>,
    cover: Option<(
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
        bool,
    )>,
) -> Router {
    paid_grants_router(
        catalog,
        reader,
        accounts,
        secure,
        public_origin,
        (paid_storage, None),
        PaidRouterExtras {
            cover,
            author: None,
            free_author: None,
        },
    )
    .expect("API-only grant constructor has no browser S3 origin")
}

/// Enable the actual H reader only with an explicitly validated S3 origin.
/// It shares the same rights and signed-grant route as the API-only variant.
pub fn router_with_postgres_reading_auth_paid_grants_browser(
    catalog: PgCatalog,
    reader: PgReader,
    accounts: tor_accounts::repositories::PgAccounts,
    secure: bool,
    public_origin: String,
    paid: (
        Arc<dyn tor_contracts::paid_delivery::PrivateObjectDeliveryPort>,
        String,
    ),
    cover: Option<(
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
        bool,
    )>,
) -> Result<Router, &'static str> {
    paid_grants_router(
        catalog,
        reader,
        accounts,
        secure,
        public_origin,
        (paid.0, Some(paid.1)),
        PaidRouterExtras {
            cover,
            author: None,
            free_author: None,
        },
    )
}

/// Fully opt-in writer: HTTP author Save is enabled only when the caller
/// supplies a real configured private S3 store and a versioned KEK.
#[cfg(feature = "s3-paid")]
pub fn router_with_postgres_reading_auth_paid_grants_browser_author(
    catalog: PgCatalog,
    reader: PgReader,
    accounts: tor_accounts::repositories::PgAccounts,
    origin: (bool, String),
    paid: (
        Arc<dyn tor_contracts::paid_delivery::PrivateObjectDeliveryPort>,
        String,
    ),
    cover: Option<(
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
        bool,
    )>,
    author: crate::paid_author_publish::PgPaidAuthorPublisher<
        tor_storage::repositories::s3::S3PrivateStore,
    >,
) -> Result<Router, &'static str> {
    let (secure, public_origin) = origin;
    paid_grants_router(
        catalog,
        reader,
        accounts,
        secure,
        public_origin,
        (paid.0, Some(paid.1)),
        PaidRouterExtras {
            cover,
            author: Some(Arc::new(author)),
            free_author: None,
        },
    )
}

/// Paid signed reading plus fresh free S3 author Save (paid author is disabled).
#[cfg(feature = "s3-free")]
pub fn router_with_postgres_reading_auth_paid_grants_browser_free_author(
    catalog: PgCatalog,
    reader: PgReader,
    accounts: tor_accounts::repositories::PgAccounts,
    origin: (bool, String),
    paid: (
        Arc<dyn tor_contracts::paid_delivery::PrivateObjectDeliveryPort>,
        String,
    ),
    cover: Option<(
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
        bool,
    )>,
    free: crate::free_author_publish::PgFreeAuthorPublisher<
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
    >,
) -> Result<Router, &'static str> {
    let (secure, public_origin) = origin;
    paid_grants_router(
        catalog,
        reader,
        accounts,
        secure,
        public_origin,
        (paid.0, Some(paid.1)),
        PaidRouterExtras {
            cover,
            author: None,
            free_author: Some(Arc::new(free)),
        },
    )
}

#[cfg(all(feature = "s3-paid", feature = "s3-free"))]
pub type S3ChapterAuthors = (
    crate::paid_author_publish::PgPaidAuthorPublisher<
        tor_storage::repositories::s3::S3PrivateStore,
    >,
    crate::free_author_publish::PgFreeAuthorPublisher<
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
    >,
);

/// Combined paid and free S3 writers, sharing one authenticated author router.
#[cfg(all(feature = "s3-paid", feature = "s3-free"))]
pub fn router_with_postgres_reading_auth_paid_grants_browser_author_free(
    catalog: PgCatalog,
    reader: PgReader,
    accounts: tor_accounts::repositories::PgAccounts,
    origin: (bool, String),
    paid: (
        Arc<dyn tor_contracts::paid_delivery::PrivateObjectDeliveryPort>,
        String,
    ),
    cover: Option<(
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
        bool,
    )>,
    authors: S3ChapterAuthors,
) -> Result<Router, &'static str> {
    let (author, free) = authors;
    let (secure, public_origin) = origin;
    paid_grants_router(
        catalog,
        reader,
        accounts,
        secure,
        public_origin,
        (paid.0, Some(paid.1)),
        PaidRouterExtras {
            cover,
            author: Some(Arc::new(author)),
            free_author: Some(Arc::new(free)),
        },
    )
}

fn paid_grants_router(
    catalog: PgCatalog,
    reader: PgReader,
    accounts: tor_accounts::repositories::PgAccounts,
    secure: bool,
    public_origin: String,
    paid: (
        Arc<dyn tor_contracts::paid_delivery::PrivateObjectDeliveryPort>,
        Option<String>,
    ),
    extras: PaidRouterExtras,
) -> Result<Router, &'static str> {
    let PaidRouterExtras {
        cover,
        author,
        free_author,
    } = extras;
    #[cfg(not(feature = "s3-free"))]
    let _ = free_author;
    let (cover_storage, enable_cover_uploads) = match cover {
        Some((store, enabled)) => (Some(store), enabled),
        None => (None, false),
    };
    let follows = super::book_follow_page::FollowBookControl::new(
        accounts.clone(),
        secure,
        public_origin.clone(),
    )
    .with_paid_author(paid.1.is_some() && author.is_some())
    .with_cover_uploads(enable_cover_uploads && cover_storage.is_some());
    let auth_reader = reader.clone();
    let navigation_accounts = accounts.clone();
    let navigation_cookies = auth_cookies::CookiePolicy {
        secure,
        origin: public_origin.clone(),
    };
    let cookies = auth_cookies::CookiePolicy {
        secure,
        origin: public_origin.clone(),
    };
    let browser_enabled = paid.1.is_some();
    let admin_origin = paid
        .1
        .clone()
        .map(paid_grants_http::admin_reader::AdminReaderOrigin);
    let flow = crate::recommendation_http::visits::Context::new(accounts.clone(), cookies.clone());
    let grants = if let Some(s3_origin) = paid.1 {
        paid_grants_http::router_with_reader(accounts.clone(), cookies, paid.0, s3_origin)?
    } else {
        paid_grants_http::router(accounts.clone(), cookies, paid.0)
    };
    let free_content = free_author
        .clone()
        .map(crate::author_chapter_http::FreeContent);
    let author_router = if browser_enabled {
        let covers = if enable_cover_uploads {
            cover_storage.clone()
        } else {
            None
        };
        if let Some(publisher) = author {
            #[cfg(feature = "s3-free")]
            if let Some(free) = free_author {
                auth::router_with_paid_and_free_author(
                    accounts,
                    auth_reader,
                    secure,
                    public_origin,
                    covers,
                    publisher,
                    free,
                )
            } else {
                auth::router_with_paid_reader_author(
                    accounts,
                    auth_reader,
                    secure,
                    public_origin,
                    covers,
                    publisher,
                )
            }
            #[cfg(not(feature = "s3-free"))]
            auth::router_with_paid_reader_author(
                accounts,
                auth_reader,
                secure,
                public_origin,
                covers,
                publisher,
            )
        } else {
            #[cfg(feature = "s3-free")]
            if let Some(free) = free_author {
                auth::router_with_paid_reader_free_author(
                    accounts,
                    auth_reader,
                    secure,
                    public_origin,
                    covers,
                    free,
                )
            } else {
                auth::router_with_paid_reader(accounts, auth_reader, secure, public_origin, covers)
            }
            #[cfg(not(feature = "s3-free"))]
            auth::router_with_paid_reader(accounts, auth_reader, secure, public_origin, covers)
        }
    } else if enable_cover_uploads {
        match cover_storage.as_ref() {
            Some(store) => auth::router_with_cover_uploads(
                accounts,
                auth_reader,
                secure,
                public_origin,
                store.clone(),
            ),
            None => auth::router(accounts, auth_reader, secure, public_origin),
        }
    } else {
        auth::router(accounts, auth_reader, secure, public_origin)
    };
    let app = make_router_with_paid_checkout(
        Arc::new(catalog.clone()),
        Some(catalog),
        Some(reader),
        true,
        cover_storage,
        Some(follows),
        ReaderModes {
            paid_browser: browser_enabled,
            admin_reader: true,
        },
    )
    .merge(author_router)
    .merge(grants);
    let app = match free_content {
        Some(content) => app.layer(axum::Extension(content)),
        None => app,
    };
    let app = match admin_origin {
        Some(origin) => app.layer(axum::Extension(origin)),
        None => app,
    };
    let app = crate::header_nav::instrument(app, navigation_accounts, navigation_cookies);
    Ok(ril::instrument(
        crate::recommendation_http::visits::instrument(app, flow),
    ))
}
