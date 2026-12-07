mod auth_startup;
mod book_schedule_worker;
mod chapter_seo_bootstrap;
mod drop_pack_bootstrap;
mod g09_bootstrap;
mod guest_prefix_bootstrap;
mod moderation_overdue_bell_worker;
mod moderation_overdue_worker;
mod paid_author_bootstrap;
#[cfg(any(feature = "s3-covers", feature = "s3-chapter-import"))]
mod s3_auxiliary_bootstrap;
mod social_notification_consumer;
mod support_cleanup;
use std::{env, error::Error, net::SocketAddr, sync::Arc};
use tor_accounts::repositories::PgAccounts;
use tor_books::{
    repositories::{InMemoryCatalog, PgCatalog},
    services::PublicBookRepository,
};
#[cfg(not(feature = "s3-paid"))]
use tor_contracts::paid_delivery::PrivateObjectDeliveryPort;
use tor_reading::repositories::PgReader;
use tor_web::worker_runtime::{self, Worker};
/// No schema changes happen during HTTP startup.
#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // Read the actual compiled profile without loading credentials or services.
    if env::args().nth(1).as_deref() == Some("--release-capabilities") {
        println!(
            "TOR_RELEASE_CAPABILITIES s3-covers={} s3-free={} s3-paid={} s3-chapter-import={}",
            cfg!(feature = "s3-covers"),
            cfg!(feature = "s3-free"),
            cfg!(feature = "s3-paid"),
            cfg!(feature = "s3-chapter-import"),
        );
        return Ok(());
    }
    let bind = env::var("TOR_LISTEN_ADDR").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
    let address: SocketAddr = bind.parse()?;
    if !address.ip().is_loopback() {
        return Err("TOR must bind to loopback behind HTTPS reverse proxy".into());
    }
    let demo = env::var("TOR_DEMO_MODE").as_deref() == Ok("1");
    let drop_pack_worker_enabled = drop_pack_bootstrap::enabled(demo)?;
    let drop_pack_planner_enabled =
        drop_pack_bootstrap::planner_enabled(demo, drop_pack_worker_enabled)?;
    let drop_pack_cutover_enabled =
        drop_pack_bootstrap::cutover_enabled(demo, drop_pack_worker_enabled)?;
    // S3-only paid author writes require explicit independent operator consent.
    // This does not modify any deployed flag or production storage.
    let paid_flags = paid_author_bootstrap::from_environment(demo)?;
    #[cfg(not(feature = "s3-paid"))]
    let _ = paid_flags;
    let g09_operator_enabled = g09_bootstrap::enabled(demo)?;
    let guest_prefix_mode = guest_prefix_bootstrap::requested(demo)?;
    let mut pending_guest_prefix = None;
    let seo_worker_config = chapter_seo_bootstrap::requested(demo)?;
    let seo_worker_requested = seo_worker_config.is_some();
    let mut pending_seo_worker = None;
    let guest_pilot_id = tor_web::guest_reading_pilot::requested()?;
    let mut pending_guest_pilot = None;
    // Optional numeric-only SQLx telemetry. Never enables raw SQL logs.
    if !demo && env::var("DATABASE_URL").is_ok() && !tor_web::activate_ril_sqlx_observation() {
        eprintln!("RIL SQLx completion telemetry disabled (subscriber unavailable)");
    }
    // CDN public bucket is a separate explicit opt-in. This only configures
    // the adapter: it does not publish, delete, purge, or start any worker.
    let cdn_config = tor_web::cover_cdn_config::from_environment(
        demo,
        env::var_os("DATABASE_URL").is_some(),
        cfg!(feature = "s3-covers"),
    )?;
    #[cfg(not(feature = "s3-covers"))]
    let _ = &cdn_config;
    // Private cover S3 is an explicit operator-owned opt-in. A deployment
    // without S3 continues serving books, but never invents image URLs.
    #[cfg(feature = "s3-covers")]
    let cover_store: Option<Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>> =
        match env::var("TOR_COVER_S3_BUCKET") {
            Ok(bucket) => Some(s3_auxiliary_bootstrap::covers(bucket, cdn_config.as_ref()).await?),
            Err(env::VarError::NotPresent) => None,
            Err(error) => return Err(error.into()),
        };
    #[cfg(not(feature = "s3-covers"))]
    let cover_store: Option<Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>> = {
        if env::var_os("TOR_COVER_S3_BUCKET").is_some() {
            return Err("TOR_COVER_S3_BUCKET requires a build with --features s3-covers".into());
        }
        None
    };
    // Chapter-import staging is a separate private S3 capability. It stores
    // only the author's already-reviewed canonical UTF-8 text.
    #[cfg(feature = "s3-chapter-import")]
    let chapter_import_store: Option<Arc<dyn tor_imports::services::ChapterImportObjectStore>> =
        match env::var("TOR_CHAPTER_IMPORT_S3_BUCKET") {
            Ok(bucket) => Some(s3_auxiliary_bootstrap::chapter_import(bucket).await?),
            Err(env::VarError::NotPresent) => None,
            Err(error) => return Err(error.into()),
        };
    #[cfg(not(feature = "s3-chapter-import"))]
    let chapter_import_store: Option<Arc<dyn tor_imports::services::ChapterImportObjectStore>> = {
        if env::var_os("TOR_CHAPTER_IMPORT_S3_BUCKET").is_some() {
            return Err(
                "TOR_CHAPTER_IMPORT_S3_BUCKET requires a build with --features s3-chapter-import"
                    .into(),
            );
        }
        None
    };
    // Automatic private image processing in authenticated PostgreSQL with S3.
    // Preserve the explicit stop and validate all explicit operator settings.
    let worker_setting = match env::var("TOR_COVER_WORKER_ENABLED") {
        Ok(setting) => Some(setting),
        Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(error.into()),
    };
    let cover_worker_enabled = match tor_web::cover_worker::worker_enabled(
        worker_setting.as_deref(),
        demo,
        env::var_os("DATABASE_URL").is_some(),
        cover_store.is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
    ) {
        Ok(enabled) => enabled,
        Err(reason) => return Err(reason.into()),
    };
    // Separate explicit operator approval. Configuring the CDN bucket/HTML
    // does not publish covers or start an external Yandex purge worker.
    let cdn_worker_setting = match env::var("TOR_CDN_COVER_LIFECYCLE_WORKER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(error.into()),
    };
    let cdn_worker_enabled = tor_web::cover_cdn_lifecycle::worker_opt_in(
        cdn_worker_setting.as_deref(),
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
        cover_store.is_some(),
        cdn_config.is_some(),
    )
    .map_err(|reason| -> Box<dyn Error> { reason.into() })?;
    // Validate the resource and bearer before binding HTTP. Never print secrets
    // or redirect the management client to a user/environment-supplied host.
    let cdn_credentials = if cdn_worker_enabled {
        let resource = env::var("TOR_CDN_COVER_YANDEX_RESOURCE_ID")
            .map_err(|_| "missing S025 CDN resource ID")?;
        let bearer =
            env::var("TOR_CDN_COVER_YANDEX_BEARER").map_err(|_| "missing S025 CDN bearer")?;
        Some((resource, bearer))
    } else {
        None
    };
    let (chapter_import_requested, chapter_import_required) =
        drop_pack_bootstrap::chapter_import_enabled(demo, chapter_import_store.is_some())?;
    let pack_direct_import_enabled =
        drop_pack_bootstrap::import_enabled(demo, chapter_import_requested)?;
    // Do not start jobs until the HTTP application and listener have passed
    // their own readiness checks. No second database pool is opened.
    let mut pending_cover_worker: Option<(
        PgCatalog,
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
    )> = None;
    let mut pending_cdn_lifecycle: Option<(
        PgCatalog,
        Arc<dyn tor_ingest::services::cover_jobs::CoverObjectStore>,
    )> = None;
    // These are scoped across the runtime branches and only populated after
    // PostgreSQL, authenticated HTTP and the import-object store are available.
    let mut pending_chapter_import_worker: Option<(
        PgCatalog,
        Arc<dyn tor_imports::services::ChapterImportObjectStore>,
    )> = None;
    #[cfg(feature = "s3-free")]
    let mut pending_free_import_author: Option<tor_web::free_author_publish::S3FreeAuthor> = None;
    #[cfg(feature = "s3-free")]
    let mut pending_drop_pack_services = None;
    #[cfg(not(feature = "s3-free"))]
    let _ = (
        drop_pack_worker_enabled,
        drop_pack_planner_enabled,
        drop_pack_cutover_enabled,
        pack_direct_import_enabled,
    );
    let mut pending_chapter_import_routes: Option<axum::Router> = None;
    let mut pending_g09_routes: Option<axum::Router> = None;
    let mut pending_ranking_consumer: Option<tor_recommendations::repositories::PgRanking> = None;
    let mut pending_achievements_consumer: Option<
        tor_recommendations::repositories::PgAchievements,
    > = None;
    let mut pending_referral_consumer: Option<tor_referrals::repositories::PgReferrals> = None;
    // The product switch still controls the catalogue recommendation surface.
    // Retired collection flags cannot enable identity capture or block AUTH=0.
    if let Ok(value) = env::var("TOR_RECOMMENDATIONS_ENABLED") {
        if !matches!(value.as_str(), "0" | "1") {
            return Err("invalid boolean flag TOR_RECOMMENDATIONS_ENABLED".into());
        }
    }
    let mut pending_social_notifications = None;
    let mut pending_support_cleanup = None;
    let mut pending_security_retention: Option<PgAccounts> = None;
    let schedule_mode = book_schedule_worker::requested(demo)?;
    // Internal observation starts automatically when authenticated PG and its
    // ledger are ready. No notification delivery is activated by this default.
    let overdue_setting = match env::var("TOR_MOD_OVERDUE_OBSERVER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(error.into()),
    };
    let overdue_observer_enabled = moderation_overdue_worker::worker_opt_in(
        overdue_setting.as_deref(),
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
    )
    .map_err(|reason| -> Box<dyn Error> { reason.into() })?;
    // The bell is a distinct explicit opt-in: enabling observation alone
    // must never start recipient-facing delivery.
    let bell_setting =
        moderation_overdue_bell_worker::read_setting("TOR_MOD_OVERDUE_BELL_DELIVERY_ENABLED")?;
    let bell_recipients =
        moderation_overdue_bell_worker::read_setting("TOR_MOD_OVERDUE_BELL_RECIPIENT_POLICY")?;
    let bell_thresholds =
        moderation_overdue_bell_worker::read_setting("TOR_MOD_OVERDUE_BELL_SLA_POLICY")?;
    let bell_delivery_enabled = moderation_overdue_bell_worker::worker_opt_in(
        bell_setting.as_deref(),
        bell_recipients.as_deref(),
        bell_thresholds.as_deref(),
        overdue_observer_enabled,
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
    )
    .map_err(|reason| -> Box<dyn Error> { reason.into() })?;
    let mut pending_overdue_bell: Option<tor_social::repositories::notifications::PgNotifications> =
        None;
    let mut pending_overdue_observer: Option<PgAccounts> = None;
    let mut pending_scheduled_release_worker = None;
    let mut html_collector = None;
    let app = match env::var("DATABASE_URL") {
        Ok(url) if !demo => {
            let catalog = PgCatalog::connect(&url).await?;
            // Share one bounded pool across the catalog, reader and accounts,
            // respecting tor_app's six-connection server limit.
            let pool = catalog.pool();
            pending_security_retention = Some(PgAccounts::from_pool(pool.clone()));
            if env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1") {
                pending_support_cleanup = Some(
                    tor_support::repositories::postgres::PgSupport::new(pool.clone()),
                );
                pending_ranking_consumer = Some(tor_recommendations::repositories::PgRanking::new(
                    pool.clone(),
                ));
                pending_achievements_consumer = Some(
                    tor_recommendations::repositories::PgAchievements::new(pool.clone()),
                );
                pending_referral_consumer =
                    Some(tor_referrals::repositories::PgReferrals::new(pool.clone()));
                pending_social_notifications = Some(
                    tor_social::repositories::notifications::PgNotifications::new(pool.clone()),
                );
            }
            // Optional RIL telemetry uses the same restricted connection pool.
            // PG outage or unapplied RIL migration never blocks core HTTP routes.
            html_collector = Some(tor_web::flow_runtime::HtmlCollector::start(&catalog));
            let reader = PgReader::new(pool.clone());
            reader.probe().await?;
            // Share the resolved readiness with HTTP so it cannot enqueue
            // author jobs into a worker deliberately skipped at startup.
            let cover_worker_enabled = if cover_worker_enabled {
                tor_web::cover_worker::schema_ready(
                    tor_web::cover_worker::probe_worker_schema(&catalog).await,
                    worker_setting.as_deref() == Some("1"),
                )?
            } else {
                false
            };
            if cover_worker_enabled {
                pending_cover_worker = cover_store
                    .as_ref()
                    .map(|storage| (catalog.clone(), storage.clone()));
            }
            if cdn_worker_enabled {
                pending_cdn_lifecycle = cover_store
                    .as_ref()
                    .map(|storage| (catalog.clone(), storage.clone()));
            }
            println!("TOR PostgreSQL catalogue and public reading on {address}");
            if env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1") {
                let origin = env::var("TOR_PUBLIC_ORIGIN")
                    .map_err(|_| "Missing or invalid TOR_PUBLIC_ORIGIN")?;
                let secure = origin.starts_with("https://");
                let uri: axum::http::Uri = origin.parse()?;
                let host = uri.host().unwrap_or("");
                let local = host == "localhost" || host == "127.0.0.1";
                let scheme_ok = uri.scheme_str() == Some("https")
                    || (uri.scheme_str() == Some("http") && local);
                if !scheme_ok
                    || uri.authority().is_none()
                    || uri.authority().is_some_and(|a| a.as_str().contains('@'))
                    || uri.path_and_query().is_some_and(|p| p.as_str() != "/")
                    || origin.ends_with('/')
                {
                    return Err(
                        "TOR_PUBLIC_ORIGIN requires an HTTPS origin (HTTP only for localhost)"
                            .into(),
                    );
                }
                let accounts = PgAccounts::from_pool(pool.clone());
                accounts.probe().await?;
                #[cfg(feature = "s3-paid")]
                let paid_s3 = paid_author_bootstrap::runtime::PaidS3Startup::from_environment(
                    paid_flags.grants || g09_operator_enabled,
                )
                .await?;
                if g09_operator_enabled {
                    pending_g09_routes = Some(
                        g09_bootstrap::routes(
                            accounts.clone(),
                            secure,
                            origin.clone(),
                            #[cfg(feature = "s3-paid")]
                            paid_s3.as_ref().ok_or("Missing G-09 S3 configuration")?,
                        )
                        .await?,
                    );
                }
                if overdue_observer_enabled {
                    let available = accounts
                        .probe_moderation_overdue_observations()
                        .await
                        .is_ok();
                    let required = overdue_setting.as_deref() == Some("1") || bell_delivery_enabled;
                    if moderation_overdue_worker::schema_ready(available, required)? {
                        pending_overdue_observer = Some(accounts.clone());
                    } else {
                        tracing::warn!(
                            "MOD overdue observation unavailable; restart after schema is ready"
                        );
                    }
                }
                if bell_delivery_enabled {
                    // This path is allowed only after the live authenticated
                    // ledger probe; no new pool or migration is created.
                    pending_overdue_bell = Some(
                        tor_social::repositories::notifications::PgNotifications::new(pool.clone()),
                    );
                }
                #[cfg(feature = "s3-free")]
                let free_s3 = auth_startup::FreeS3Startup::from_environment().await?;
                #[cfg(feature = "s3-free")]
                let free_author =
                    auth_startup::configured_free_publisher(&catalog, free_s3.as_ref())?;
                let chapter_import_worker_enabled = drop_pack_bootstrap::prepare_chapter_import(
                    chapter_import_requested,
                    chapter_import_required || pack_direct_import_enabled,
                    &catalog,
                    #[cfg(feature = "s3-free")]
                    free_author.as_ref(),
                )
                .await?;
                if chapter_import_worker_enabled {
                    let storage = chapter_import_store
                        .as_ref()
                        .expect("validated chapter import S3 configuration")
                        .clone();
                    pending_chapter_import_worker = Some((catalog.clone(), storage.clone()));
                    pending_chapter_import_routes =
                        Some(tor_web::chapter_import_queue_http::router(
                            accounts.clone(),
                            secure,
                            origin.clone(),
                            storage,
                        ));
                }
                pending_seo_worker = chapter_seo_bootstrap::prepare(
                    seo_worker_config,
                    &catalog,
                    #[cfg(feature = "s3-free")]
                    free_author.as_ref(),
                )
                .await?;
                pending_guest_prefix = guest_prefix_bootstrap::prepare(
                    guest_prefix_mode,
                    &catalog,
                    #[cfg(feature = "s3-free")]
                    free_author.as_ref(),
                )
                .await?;
                if let Some(book_id) = guest_pilot_id {
                    let ready = secure
                        && pending_guest_prefix.is_some()
                        && env::var("TOR_GUEST_PREFIX_WORKER_ENABLED").as_deref() == Ok("1")
                        && pending_seo_worker.is_some()
                        && env::var("TOR_SEO_HTTP_READY").as_deref() == Ok("1")
                        && env::var("TOR_CHAPTER_SEO_HTTP_READY").as_deref() == Ok("1")
                        && env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1");
                    pending_guest_pilot = Some(
                        tor_web::guest_reading_pilot::GuestReadingPilot::prepare(
                            &catalog, book_id, ready,
                        )
                        .await?,
                    );
                }
                #[cfg(feature = "s3-free")]
                if drop_pack_worker_enabled
                    || drop_pack_planner_enabled
                    || drop_pack_cutover_enabled
                {
                    pending_drop_pack_services = Some(
                        drop_pack_bootstrap::configure_services(
                            &catalog,
                            free_s3
                                .as_ref()
                                .ok_or("DROP requires FREE S3 configuration")?,
                            drop_pack_worker_enabled,
                            drop_pack_planner_enabled,
                            drop_pack_cutover_enabled,
                        )
                        .await?,
                    );
                }
                #[cfg(feature = "s3-free")]
                if chapter_import_worker_enabled {
                    pending_free_import_author = drop_pack_bootstrap::configure_import(
                        free_author.clone(),
                        free_s3.as_ref(),
                        pack_direct_import_enabled,
                    )?;
                }

                #[cfg(not(feature = "s3-free"))]
                if env::var_os("TOR_FREE_S3_BUCKET").is_some() {
                    return Err("TOR_FREE_S3_BUCKET requires --features s3-free".into());
                }
                #[cfg(feature = "s3-paid")]
                let (paid_storage, paid_author) =
                    paid_author_bootstrap::runtime::configure_delivery(
                        &catalog,
                        paid_flags,
                        paid_s3.as_ref(),
                    )?;
                #[cfg(not(feature = "s3-paid"))]
                let paid_storage: Option<Arc<dyn PrivateObjectDeliveryPort>> = None;
                #[cfg(feature = "s3-paid")]
                let scheduled_paid = paid_storage.is_some() && paid_author.is_some();
                #[cfg(not(feature = "s3-paid"))]
                let scheduled_paid = false;
                #[cfg(feature = "s3-free")]
                let scheduled_destination = free_author.is_some();
                #[cfg(not(feature = "s3-free"))]
                let scheduled_destination = true;
                pending_scheduled_release_worker = book_schedule_worker::prepare(
                    schedule_mode,
                    tor_books::repositories::postgres::PgAuthoring::new(pool.clone()),
                    scheduled_destination,
                    scheduled_paid,
                )
                .await?;
                auth_startup::AuthInputs {
                    catalog,
                    reader,
                    accounts,
                    secure,
                    origin,
                    covers: cover_store,
                    cover_worker_enabled,
                    paid_storage,
                    #[cfg(feature = "s3-paid")]
                    paid_author,
                    #[cfg(feature = "s3-free")]
                    free_author,
                    #[cfg(feature = "s3-free")]
                    free_s3,
                }
                .router()?
            } else {
                if let Some(store) = cover_store {
                    tor_web::router_with_postgres_reading_covers(catalog, reader, store)
                } else {
                    tor_web::router_with_postgres_reading(catalog, reader)
                }
            }
        }
        Ok(_) => return Err("Use either DATABASE_URL or TOR_DEMO_MODE=1".into()),
        Err(env::VarError::NotPresent) if demo => {
            let catalog: Arc<dyn PublicBookRepository> = Arc::new(InMemoryCatalog::demo());
            println!("tor S0 demo listening at {address}");
            tor_web::router(catalog)
        }
        Err(env::VarError::NotPresent) => {
            return Err("Set DATABASE_URL for PostgreSQL, or TOR_DEMO_MODE=1 for demo".into());
        }
        Err(error) => return Err(error.into()),
    };
    let app = [pending_g09_routes, pending_chapter_import_routes]
        .into_iter()
        .flatten()
        .fold(app, |app, routes| {
            // The base router already has RIL instrumentation. Instrument each
            // late-bound route group with the same process recorder before merge.
            app.merge(tor_web::instrument_additional_routes(routes))
        });
    let app = match pending_guest_pilot {
        Some(pilot) => app.layer(axum::Extension(pilot)),
        None if guest_pilot_id.is_some() => {
            return Err(
                "Guest reading pilot requires authenticated PostgreSQL and verified runtime".into(),
            )
        }
        None => app,
    };
    worker_runtime::record_startup(
        Worker::Moderation,
        overdue_setting.as_deref() == Some("0"),
        overdue_observer_enabled,
        pending_overdue_observer.is_some(),
    );
    worker_runtime::record_startup(
        Worker::Covers,
        worker_setting.as_deref() == Some("0"),
        cover_worker_enabled,
        pending_cover_worker.is_some(),
    );
    worker_runtime::record_startup(
        Worker::Import,
        env::var("TOR_CHAPTER_IMPORT_WORKER_ENABLED").as_deref() == Ok("0"),
        chapter_import_requested,
        pending_chapter_import_worker.is_some(),
    );
    worker_runtime::record_startup(
        Worker::Schedule,
        env::var("TOR_SCHEDULED_RELEASE_WORKER_ENABLED").as_deref() == Ok("0"),
        schedule_mode.0,
        pending_scheduled_release_worker.is_some(),
    );
    worker_runtime::record_startup(
        Worker::GuestPrefix,
        env::var("TOR_GUEST_PREFIX_WORKER_ENABLED").as_deref() == Ok("0"),
        guest_prefix_mode.0,
        pending_guest_prefix.is_some(),
    );
    worker_runtime::record_chapter_seo_startup(seo_worker_requested, pending_seo_worker.is_some());
    let listener = tokio::net::TcpListener::bind(address).await?;
    // Bounded background task, fenced by PostgreSQL SKIP LOCKED and lease_epoch.
    let _cover_worker = if let Some((catalog, storage)) = pending_cover_worker {
        let started = tor_web::cover_worker::start_cover_worker_background(catalog, storage)
            .map_err(|reason| -> Box<dyn Error> { reason.into() })?;
        worker_runtime::started(Worker::Covers);
        println!("TOR private cover worker enabled");
        Some(started)
    } else {
        None
    };
    let _cdn_lifecycle_worker = if let Some((catalog, storage)) = pending_cdn_lifecycle {
        let (resource, bearer) = cdn_credentials.expect("validated opt-in credentials");
        let worker = tor_web::cover_cdn_lifecycle::start(catalog, storage, resource, bearer)
            .map_err(|_| "invalid S025 CDN provider configuration")?;
        println!("TOR opt-in S025 approved-cover CDN lifecycle worker enabled");
        Some(worker)
    } else {
        None
    };
    let _overdue_observer = pending_overdue_observer.map(|accounts| {
        println!("TOR moderation overdue observation enabled");
        moderation_overdue_worker::start(accounts)
    });
    let _overdue_bell_worker = pending_overdue_bell.map(|notifications| {
        println!("TOR moderation overdue in-app admin bell enabled (no external delivery)");
        moderation_overdue_bell_worker::start(notifications)
    });
    let _scheduled_release_worker =
        pending_scheduled_release_worker.map(book_schedule_worker::start);
    #[cfg(feature = "s3-free")]
    let _drop_pack_services = pending_drop_pack_services.map(drop_pack_bootstrap::start_services);
    let _chapter_import_worker = pending_chapter_import_worker.map(|(catalog, storage)| {
        println!("TOR private chapter import worker enabled");
        #[cfg(feature = "s3-free")]
        {
            drop_pack_bootstrap::start_import(catalog, storage, pending_free_import_author)
        }
        #[cfg(not(feature = "s3-free"))]
        {
            tor_web::chapter_import_worker::start_chapter_import_worker_background(catalog, storage)
        }
    });
    // C completion events remain durable if the server restarts.
    // Only the authenticated PostgreSQL runtime consumes them.
    let _ranking_consumer =
        pending_ranking_consumer.map(tor_web::ranking_consumer::start_rankings_consumer);
    let _achievements_consumer = pending_achievements_consumer
        .map(tor_web::achievement_consumer::start_achievements_consumer);
    // Registrations and their outbox facts were committed atomically.
    // Replay pending facts after restart; only the authenticated PG runtime runs this.
    let _referral_consumer =
        pending_referral_consumer.map(tor_web::referral_consumer::start_referral_consumer);
    let _social_notification_consumer =
        pending_social_notifications.map(social_notification_consumer::start);
    let _support_cleanup = pending_support_cleanup.map(support_cleanup::start);
    // Every PostgreSQL server retains cleanup, including public AUTH=0 mode.
    let contextual_builder =
        tor_web::recommendation_worker::start_contextual(pending_security_retention.clone());
    let seo_import = tor_web::seo_analytics_worker::start(pending_security_retention.clone());
    let mut backgrounds =
        tor_web::flow_runtime::Backgrounds::start(pending_security_retention.clone())?;
    backgrounds.extend(pending_guest_prefix.map(guest_prefix_bootstrap::start));
    backgrounds.extend(pending_seo_worker.map(chapter_seo_bootstrap::start));
    let (app, observations) =
        tor_web::flow_exposure::start_managed(app, pending_security_retention.clone()).await;
    let account_retention =
        tor_web::start_account_security_retention(pending_security_retention).await;
    backgrounds.extend(
        [account_retention, contextual_builder, seo_import]
            .into_iter()
            .flatten(),
    );
    // Current VPS releases replace the TOR binary, not Nginx configuration.
    // Apply the cheap scanner guard after all routes and FLOW wrappers merge.
    let app = tor_web::flow_runtime::scanner_guard::protect(app);
    tor_web::flow_runtime::serve(listener, app, html_collector, observations, backgrounds).await?;
    Ok(())
}
