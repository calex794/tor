//! Startup composition for authenticated PG, paid and S3-only free chapters.
//! Author content is never persisted here. No startup S3 or PG migrations.
use std::{env, error::Error, sync::Arc};
use tor_accounts::repositories::PgAccounts;
use tor_books::repositories::PgCatalog;
use tor_contracts::paid_delivery::PrivateObjectDeliveryPort;
use tor_reading::repositories::PgReader;

type Cover = Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>;

pub struct AuthInputs {
    pub catalog: PgCatalog,
    pub reader: PgReader,
    pub accounts: PgAccounts,
    pub secure: bool,
    pub origin: String,
    pub covers: Option<Cover>,
    pub cover_worker_enabled: bool,
    pub paid_storage: Option<Arc<dyn PrivateObjectDeliveryPort>>,
    #[cfg(feature = "s3-paid")]
    pub paid_author:
        Option<tor_web::PgPaidAuthorPublisher<tor_storage::repositories::s3::S3PrivateStore>>,
    #[cfg(feature = "s3-free")]
    pub free_author: Option<
        tor_web::free_author_publish::PgFreeAuthorPublisher<
            tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
        >,
    >,
    #[cfg(feature = "s3-free")]
    pub free_s3: Option<FreeS3Startup>,
    #[cfg(all(feature = "s3-paid", feature = "s3-free"))]
    pub verified_readers: Option<tor_web::free_reader_http::VerifiedReaderRuntime>,
}

/// DROP-06b runtime composition stays outside the 600-line main entrypoint.
/// Default OFF; no background worker, live migration, or unpublished PACK grant.
#[cfg(feature = "s3-free")]
fn configured_pack_reader_routes(
    input: &AuthInputs,
) -> Result<Option<axum::Router>, Box<dyn Error>> {
    let enabled = match env::var("TOR_FREE_PACK_READER_ENABLED") {
        Ok(value) if value == "1" => true,
        Ok(value) if value == "0" => false,
        Err(env::VarError::NotPresent) => false,
        _ => return Err("TOR_FREE_PACK_READER_ENABLED must be 0 or 1".into()),
    };
    if !enabled {
        return Ok(None);
    }
    if env::var_os("DATABASE_URL").is_none()
        || env::var("TOR_AUTH_ENABLED").as_deref() != Ok("1")
        || env::var("TOR_DEMO_MODE").as_deref() == Ok("1")
    {
        return Err("DROP-06b reader requires authenticated PostgreSQL".into());
    }
    let author = input
        .free_author
        .as_ref()
        .ok_or("DROP-06b reader requires configured FREE S3 publisher")?;
    let (_, bucket) = author.reader_store();
    let snapshot = input
        .free_s3
        .as_ref()
        .ok_or("DROP-06b reader requires FREE S3 startup configuration")?;
    snapshot.require_bucket(&bucket)?;
    let client = snapshot.client();
    Ok(Some(tor_web::free_pack_http::router(
        input.accounts.clone(),
        input.secure,
        input.origin.clone(),
        client,
        bucket,
    )?))
}

impl AuthInputs {
    pub fn router(self) -> Result<axum::Router, Box<dyn Error>> {
        #[cfg(feature = "s3-free")]
        {
            #[cfg(feature = "s3-paid")]
            let readers = self.verified_readers.clone().map(|runtime| {
                (
                    runtime,
                    self.accounts.clone(),
                    self.secure,
                    self.origin.clone(),
                )
            });
            #[cfg(feature = "s3-paid")]
            if readers.is_some() && (self.free_author.is_none() || self.paid_storage.is_none()) {
                return Err("DROP-U selected reader requires both configured reader routes".into());
            }
            #[cfg(feature = "s3-paid")]
            let cached_presign = self
                .verified_readers
                .as_ref()
                .is_some_and(|runtime| runtime.direct_single_enabled());
            #[cfg(not(feature = "s3-paid"))]
            let cached_presign = false;
            let free_routes = self
                .free_author
                .as_ref()
                .map(|publisher| {
                    let (store, bucket) = publisher.reader_store();
                    let store = if cached_presign {
                        store.with_cached_presign()
                    } else {
                        store
                    };
                    let s3_origin = env::var("TOR_FREE_S3_PUBLIC_ORIGIN")
                        .map_err(|_| "Missing or invalid TOR_FREE_S3_PUBLIC_ORIGIN")?;
                    tor_web::free_reader_http::router(
                        self.accounts.clone(),
                        self.secure,
                        self.origin.clone(),
                        store,
                        bucket,
                        s3_origin,
                    )
                    .map_err(|error| -> Box<dyn Error> { error.into() })
                })
                .transpose()?;
            let pack_routes = configured_pack_reader_routes(&self)?;
            let base = self.router_base()?;
            let app = match free_routes {
                Some(routes) => base.merge(tor_web::instrument_additional_routes(routes)),
                None => base,
            };
            let app = match pack_routes {
                Some(routes) => app.merge(tor_web::instrument_additional_routes(routes)),
                None => app,
            };
            #[cfg(feature = "s3-paid")]
            if let Some((runtime, accounts, secure, origin)) = readers {
                return Ok(runtime.attach_configured(app, accounts, (secure, origin))?);
            }
            Ok(app)
        }
        #[cfg(not(feature = "s3-free"))]
        {
            if env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1") {
                return Err("DROP-06b reader requires --features s3-free".into());
            }
            self.router_base()
        }
    }

    fn router_base(self) -> Result<axum::Router, Box<dyn Error>> {
        let catalog = self.catalog;
        let reader = self.reader;
        let accounts = self.accounts;
        let secure = self.secure;
        let origin = self.origin;
        let covers = self.covers.map(|store| (store, self.cover_worker_enabled));
        if let Some(paid) = self.paid_storage {
            let s3_origin = env::var("TOR_PAID_S3_PUBLIC_ORIGIN")
                .map_err(|_| "Missing or invalid TOR_PAID_S3_PUBLIC_ORIGIN")?;
            #[cfg(all(feature = "s3-paid", feature = "s3-free"))]
            {
                let result = match (self.paid_author, self.free_author) {
                    (Some(author), Some(free)) => {
                        tor_web::router_with_postgres_reading_auth_paid_grants_browser_author_free(
                            catalog,
                            reader,
                            accounts,
                            (secure, origin),
                            (paid, s3_origin),
                            covers,
                            (author, free),
                        )
                    }
                    (Some(author), None) => {
                        tor_web::router_with_postgres_reading_auth_paid_grants_browser_author(
                            catalog,
                            reader,
                            accounts,
                            (secure, origin),
                            (paid, s3_origin),
                            covers,
                            author,
                        )
                    }
                    (None, Some(free)) => {
                        tor_web::router_with_postgres_reading_auth_paid_grants_browser_free_author(
                            catalog,
                            reader,
                            accounts,
                            (secure, origin),
                            (paid, s3_origin),
                            covers,
                            free,
                        )
                    }
                    (None, None) => tor_web::router_with_postgres_reading_auth_paid_grants_browser(
                        catalog,
                        reader,
                        accounts,
                        secure,
                        origin,
                        (paid, s3_origin),
                        covers,
                    ),
                };
                return result.map_err(Into::into);
            }
            #[cfg(all(feature = "s3-paid", not(feature = "s3-free")))]
            {
                let result = if let Some(author) = self.paid_author {
                    tor_web::router_with_postgres_reading_auth_paid_grants_browser_author(
                        catalog,
                        reader,
                        accounts,
                        (secure, origin),
                        (paid, s3_origin),
                        covers,
                        author,
                    )
                } else {
                    tor_web::router_with_postgres_reading_auth_paid_grants_browser(
                        catalog,
                        reader,
                        accounts,
                        secure,
                        origin,
                        (paid, s3_origin),
                        covers,
                    )
                };
                return result.map_err(|reason| reason.into());
            }
            #[cfg(not(feature = "s3-paid"))]
            {
                return tor_web::router_with_postgres_reading_auth_paid_grants_browser(
                    catalog,
                    reader,
                    accounts,
                    secure,
                    origin,
                    (paid, s3_origin),
                    covers,
                )
                .map_err(|reason| reason.into());
            }
        }
        #[cfg(feature = "s3-free")]
        if let Some(free) = self.free_author {
            return Ok(tor_web::router_with_postgres_reading_auth_free_s3(
                catalog,
                reader,
                accounts,
                (secure, origin),
                covers,
                free,
            ));
        }
        if let Some((store, enabled)) = covers {
            return Ok(if enabled {
                tor_web::router_with_postgres_reading_auth_cover_uploads(
                    catalog, reader, accounts, secure, origin, store,
                )
            } else {
                tor_web::router_with_postgres_reading_auth_covers(
                    catalog, reader, accounts, secure, origin, store,
                )
            });
        }
        Ok(tor_web::router_with_postgres_reading_auth(
            catalog, reader, accounts, secure, origin,
        ))
    }
}

/// One client configuration and exact bucket for every FREE adapter at startup.
/// Client clones share the SDK's configuration/credential provider; this is
/// not a credential pin, admin selection, or live runtime switch.
#[cfg(feature = "s3-free")]
pub struct FreeS3Startup {
    client: aws_sdk_s3::Client,
    bucket: String,
}

#[cfg(feature = "s3-free")]
impl FreeS3Startup {
    pub async fn from_environment() -> Result<Option<Self>, Box<dyn Error>> {
        let bucket = match env::var("TOR_FREE_S3_BUCKET") {
            Ok(bucket) => bucket,
            Err(env::VarError::NotPresent) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
        Ok(Some(Self {
            client: aws_sdk_s3::Client::new(&config),
            bucket,
        }))
    }

    pub fn client(&self) -> aws_sdk_s3::Client {
        self.client.clone()
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    pub fn require_bucket(&self, bucket: &str) -> Result<(), &'static str> {
        if self.bucket != bucket {
            return Err("FREE S3 startup bucket mismatch");
        }
        Ok(())
    }

    pub fn single_store(
        &self,
    ) -> Result<
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
        tor_storage::domain::provider::StorageError,
    > {
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore::new(
            self.client(),
            self.bucket.clone(),
        )
    }
}

#[cfg(feature = "s3-free")]
pub fn configured_free_publisher(
    catalog: &PgCatalog,
    snapshot: Option<&FreeS3Startup>,
) -> Result<
    Option<
        tor_web::free_author_publish::PgFreeAuthorPublisher<
            tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
        >,
    >,
    Box<dyn Error>,
> {
    let Some(snapshot) = snapshot else {
        return Ok(None);
    };
    let bucket = snapshot.bucket().to_owned();
    let store = snapshot
        .single_store()
        .map_err(|_| "Invalid TOR_FREE_S3_BUCKET")?;
    let publisher = tor_web::free_author_publish::PgFreeAuthorPublisher::new(
        tor_books::repositories::free_s3_publish::PgFreeS3Publication::new(catalog.pool()),
        store,
        bucket,
    )?;
    Ok(Some(publisher))
}

#[cfg(all(test, feature = "s3-free"))]
mod snapshot_tests {
    use super::*;
    use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};

    #[tokio::test]
    async fn free_startup_snapshot_keeps_exact_bucket_and_explicit_client() {
        let config = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new("us-east-1"))
            .credentials_provider(Credentials::new(
                "ci-access",
                "ci-secret",
                None,
                None,
                "isolated-startup-test",
            ))
            .endpoint_url("http://127.0.0.1:1")
            .force_path_style(true)
            .build();
        let snapshot = FreeS3Startup {
            client: aws_sdk_s3::Client::from_conf(config),
            bucket: "ci-free-bucket".into(),
        };
        assert_eq!(snapshot.require_bucket("ci-free-bucket"), Ok(()));
        assert!(snapshot.require_bucket("ci-other-bucket").is_err());
        assert_eq!(snapshot.bucket(), "ci-free-bucket");
        assert!(snapshot.single_store().is_ok());
        assert_eq!(
            snapshot.client().config().region().unwrap().as_ref(),
            "us-east-1"
        );
        let invalid = FreeS3Startup {
            client: snapshot.client(),
            bucket: "invalid/bucket".into(),
        };
        assert!(invalid.single_store().is_err());
    }
}
