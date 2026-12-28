//! R4b3/S023: private worker startup, isolated from HTTP routes.
#[cfg(feature = "s3-free")]
use super::auth_startup::FreeS3Startup;
use std::env;
#[cfg(feature = "s3-free")]
use std::error::Error;
use tor_web::worker_runtime::{self, Worker};

/// Return the requested worker mode and whether the operator explicitly
/// requested it. PACK-direct selection is still validated separately.
pub fn chapter_import_enabled(demo: bool, storage: bool) -> Result<(bool, bool), &'static str> {
    let setting = match env::var("TOR_CHAPTER_IMPORT_WORKER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("Invalid S023 worker setting"),
    };
    let enabled = tor_web::chapter_import_worker::worker_enabled(
        setting.as_deref(),
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
        storage,
        !cfg!(feature = "s3-free") || env::var_os("TOR_FREE_S3_BUCKET").is_some(),
    )?;
    Ok((enabled, setting.as_deref() == Some("1")))
}

/// Probe the private queue and the build's actual publication destination
/// before mounting the owner queue endpoints or starting a consumer.
pub async fn prepare_chapter_import(
    requested: bool,
    required: bool,
    catalog: &tor_books::repositories::PgCatalog,
    #[cfg(feature = "s3-free")] writer: Option<&tor_web::free_author_publish::S3FreeAuthor>,
) -> Result<bool, &'static str> {
    if !requested {
        return Ok(false);
    }
    let probe = async {
        tor_imports::repositories::postgres::PgImportJobs::new(catalog.pool())
            .probe()
            .await
            .map_err(|_| "S023 chapter import migration is not applied")?;
        #[cfg(feature = "s3-free")]
        writer
            .ok_or("S023 import requires FREE S3 publisher")?
            .probe_queued_import_schema()
            .await
            .map_err(|_| "DROP queued import transport migration not applied")?;
        Ok(())
    }
    .await;
    tor_web::chapter_import_worker::schema_ready(probe, required)
}

/// DROP-04d: publishing PACK-only chapters requires its reader as well as
/// the existing authenticated, private S023 worker. Default OFF.
pub fn import_enabled(demo: bool, worker: bool) -> Result<bool, &'static str> {
    let setting = match env::var("TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("Invalid PACK-direct import setting"),
    };
    tor_web::chapter_import_worker::direct_pack_opt_in(
        setting.as_deref(),
        demo,
        worker,
        env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1"),
        env::var_os("TOR_FREE_S3_BUCKET").is_some(),
    )
}

#[cfg(feature = "s3-free")]
pub fn configure_import(
    writer: Option<tor_web::free_author_publish::S3FreeAuthor>,
    snapshot: Option<&FreeS3Startup>,
    enabled: bool,
) -> Result<Option<tor_web::free_author_publish::S3FreeAuthor>, Box<dyn Error>> {
    if !enabled && env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() != Ok("1") {
        return Ok(writer);
    }
    if writer.is_none() && !enabled {
        return Ok(None);
    }
    let writer = writer.ok_or("PACK-direct import requires FREE S3 publisher")?;
    let snapshot = snapshot.ok_or("PACK-direct import requires FREE S3 startup configuration")?;
    let (_, bucket) = writer.reader_store();
    snapshot.require_bucket(&bucket)?;
    Ok(Some(
        writer.with_pack_import_policy(snapshot.client(), enabled),
    ))
}

#[cfg(feature = "s3-free")]
pub fn start_import(
    catalog: tor_books::repositories::PgCatalog,
    storage: std::sync::Arc<dyn tor_imports::services::ChapterImportObjectStore>,
    writer: Option<tor_web::free_author_publish::S3FreeAuthor>,
) -> tokio::task::JoinHandle<()> {
    match writer {
        Some(writer) => tor_web::chapter_import_worker::start_chapter_import_worker_with_free(
            catalog, storage, writer,
        ),
        None => {
            tor_web::chapter_import_worker::start_chapter_import_worker_background(catalog, storage)
        }
    }
}

// Explicit planning or activation already requires the candidate worker.
// Infer only that prerequisite, never planning, activation or the reader.
fn worker_selection(setting: Option<&str>, planner: bool, cutover: bool) -> Option<&str> {
    setting.or((planner || cutover).then_some("1"))
}

pub fn enabled(demo: bool) -> Result<bool, &'static str> {
    let setting = match env::var("TOR_DROP_PACK_WORKER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("Invalid DROP worker setting"),
    };
    let setting = worker_selection(
        setting.as_deref(),
        env::var("TOR_DROP_PACK_PLANNER_ENABLED").as_deref() == Ok("1"),
        env::var("TOR_DROP_PACK_CUTOVER_ENABLED").as_deref() == Ok("1"),
    );
    #[cfg(feature = "s3-free")]
    let result = {
        tor_web::free_pack_worker::runner::worker_opt_in(
            setting,
            demo,
            env::var_os("DATABASE_URL").is_some(),
            env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
            env::var_os("TOR_FREE_S3_BUCKET").is_some(),
        )
    };
    #[cfg(not(feature = "s3-free"))]
    let result = {
        let _ = demo;
        match setting {
            None | Some("0") => Ok(false),
            Some("1") => Err("DROP worker requires --features s3-free"),
            Some(_) => Err("TOR_DROP_PACK_WORKER_ENABLED must be 0 or 1"),
        }
    };
    if result == Ok(false) {
        worker_runtime::record_startup(Worker::DropPack, true, false, false);
    }
    result
}

#[cfg(feature = "s3-free")]
pub async fn configure(
    catalog: &tor_books::repositories::PgCatalog,
    snapshot: &FreeS3Startup,
) -> Result<
    tor_web::free_pack_worker::runner::DropPackWorker<
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
    >,
    Box<dyn Error>,
> {
    use tor_books::repositories::free_pack_attach::PgFreePackCatalog;
    use tor_storage::repositories::free_pack_write_s3::S3FreePackWriter;

    let bucket = snapshot.bucket().to_owned();
    let client = snapshot.client();
    let single = snapshot
        .single_store()
        .map_err(|_| "Invalid private DROP FREE S3 bucket")?;
    let b = PgFreePackCatalog::new(catalog.pool());
    b.probe_pack_worker_schema()
        .await
        .map_err(|_| "DROP PACK job schema not migrated")?;
    Ok(tor_web::free_pack_worker::runner::DropPackWorker::new(
        b,
        single,
        S3FreePackWriter::new(client),
        bucket,
        120,
    )?)
}

/// Planning is a separate operator opt-in. Running the R4b3 worker alone
/// never scans, imports or preapproves the catalogue.
pub fn planner_enabled(demo: bool, worker_enabled: bool) -> Result<bool, &'static str> {
    let setting = match env::var("TOR_DROP_PACK_PLANNER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("Invalid DROP planner setting"),
    };
    let result = match setting.as_deref() {
        None | Some("0") => Ok(false),
        Some("1") if !demo && worker_enabled => Ok(true),
        Some("1") => Err("DROP planner requires the authenticated private PACK worker"),
        Some(_) => Err("TOR_DROP_PACK_PLANNER_ENABLED must be 0 or 1"),
    };
    if result == Ok(false) {
        worker_runtime::record_startup(Worker::DropPlanner, true, false, false);
    }
    result
}

#[cfg(feature = "s3-free")]
pub async fn configure_planner(
    catalog: &tor_books::repositories::PgCatalog,
    snapshot: &FreeS3Startup,
) -> Result<
    tor_web::free_pack_planner::DropPackPlanner<
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
    >,
    Box<dyn Error>,
> {
    use tor_books::repositories::{
        free_pack_attach::PgFreePackCatalog, free_pack_planner::PackPlannerPolicy,
    };

    let bucket = snapshot.bucket().to_owned();
    let single = snapshot
        .single_store()
        .map_err(|_| "Invalid DROP planner FREE S3 bucket")?;
    let b = PgFreePackCatalog::new(catalog.pool());
    b.probe_pack_planner_schema()
        .await
        .map_err(|_| "DROP pack planner migration not applied")?;
    Ok(tor_web::free_pack_planner::DropPackPlanner::new(
        b,
        single,
        bucket,
        PackPlannerPolicy::default(),
    )?)
}

/// DROP-05b: only an independently opted-in authenticated runtime may
/// start the queued active-placement cutover. Separate from the planner,
/// R4b3 candidate builder and PACK-direct import. Default OFF.
pub fn cutover_enabled(demo: bool, worker_enabled: bool) -> Result<bool, &'static str> {
    let setting = match env::var("TOR_DROP_PACK_CUTOVER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("Invalid DROP cutover setting"),
    };
    #[cfg(feature = "s3-free")]
    let result = {
        tor_web::free_pack_worker::activation::cutover_opt_in(
            setting.as_deref(),
            demo,
            env::var_os("DATABASE_URL").is_some(),
            env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
            env::var_os("TOR_FREE_S3_BUCKET").is_some(),
            env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1"),
            worker_enabled,
        )
    };
    #[cfg(not(feature = "s3-free"))]
    let result = {
        let _ = (demo, worker_enabled);
        match setting.as_deref() {
            None | Some("0") => Ok(false),
            Some("1") => Err("DROP cutover requires --features s3-free"),
            Some(_) => Err("TOR_DROP_PACK_CUTOVER_ENABLED must be 0 or 1"),
        }
    };
    if result == Ok(false) {
        worker_runtime::record_startup(Worker::DropActivation, true, false, false);
    }
    result
}

/// Only when separately opted in. Do not apply database migrations at startup.
#[cfg(feature = "s3-free")]
pub async fn configure_cutover(
    catalog: &tor_books::repositories::PgCatalog,
    snapshot: &FreeS3Startup,
) -> Result<
    tor_web::free_pack_worker::activation::DropPackActivationWorker<
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
    >,
    Box<dyn Error>,
> {
    use tor_books::repositories::free_pack_attach::PgFreePackCatalog;
    use tor_storage::repositories::free_pack_proof_s3::S3PackProofStore;

    let bucket = snapshot.bucket().to_owned();
    let client = snapshot.client();
    let single = snapshot
        .single_store()
        .map_err(|_| "Invalid private DROP activation bucket")?;
    let b = PgFreePackCatalog::new(catalog.pool());
    b.probe_pack_worker_schema()
        .await
        .map_err(|_| "DROP PACK worker schema not migrated")?;
    b.probe_pack_activation_schema()
        .await
        .map_err(|_| "DROP PACK activation schema not migrated")?;
    Ok(
        tor_web::free_pack_worker::activation::DropPackActivationWorker::new(
            b,
            single,
            S3PackProofStore::new(client),
            bucket,
            120,
        )?,
    )
}

/// Configure all optional DROP background services at the same authenticated
/// PG readiness boundary. The independent cutover flag remains default OFF.
#[cfg(feature = "s3-free")]
pub struct PreparedDropServices {
    worker: Option<
        tor_web::free_pack_worker::runner::DropPackWorker<
            tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
        >,
    >,
    planner: Option<
        tor_web::free_pack_planner::DropPackPlanner<
            tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
        >,
    >,
    cutover: Option<
        tor_web::free_pack_worker::activation::DropPackActivationWorker<
            tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
        >,
    >,
}

#[cfg(feature = "s3-free")]
pub async fn configure_services(
    catalog: &tor_books::repositories::PgCatalog,
    snapshot: &FreeS3Startup,
    worker_enabled: bool,
    planner_enabled: bool,
    cutover_enabled: bool,
) -> Result<PreparedDropServices, Box<dyn Error>> {
    Ok(PreparedDropServices {
        worker: if worker_enabled {
            Some(configure(catalog, snapshot).await?)
        } else {
            None
        },
        planner: if planner_enabled {
            Some(configure_planner(catalog, snapshot).await?)
        } else {
            None
        },
        cutover: if cutover_enabled {
            Some(configure_cutover(catalog, snapshot).await?)
        } else {
            None
        },
    })
}

/// Keep handles alive without a complex nested tuple or Clippy exception.
#[cfg(feature = "s3-free")]
pub struct ActiveDropServices {
    _worker: Option<tokio::task::JoinHandle<()>>,
    _planner: Option<tokio::task::JoinHandle<()>>,
    _cutover: Option<tokio::task::JoinHandle<()>>,
}

#[cfg(feature = "s3-free")]
pub fn start_services(services: PreparedDropServices) -> ActiveDropServices {
    ActiveDropServices {
        _worker: services
            .worker
            .map(tor_web::free_pack_worker::runner::start_background),
        _planner: services
            .planner
            .map(tor_web::free_pack_planner::start_background),
        _cutover: services
            .cutover
            .map(tor_web::free_pack_worker::activation::start_background),
    }
}

#[cfg(test)]
mod tests {
    use super::worker_selection;

    #[test]
    fn pack_worker_inference_never_overrides_an_explicit_value() {
        for setting in [None, Some("0"), Some("1"), Some("invalid")] {
            for planner in [false, true] {
                for cutover in [false, true] {
                    let expected = match setting {
                        None if planner || cutover => Some("1"),
                        value => value,
                    };
                    assert_eq!(worker_selection(setting, planner, cutover), expected);
                }
            }
        }
    }

    #[cfg(feature = "s3-free")]
    #[test]
    fn inferred_worker_keeps_readiness_and_activation_fences() {
        use tor_web::free_pack_worker::{activation::cutover_opt_in, runner::worker_opt_in};
        for demo in [false, true] {
            for postgres in [false, true] {
                for auth in [false, true] {
                    for storage in [false, true] {
                        for reader in [false, true] {
                            let ready = !demo && postgres && auth && storage;
                            let worker = worker_opt_in(
                                worker_selection(None, false, true),
                                demo,
                                postgres,
                                auth,
                                storage,
                            );
                            assert_eq!(worker.is_ok(), ready);
                            let active = cutover_opt_in(
                                Some("1"),
                                demo,
                                postgres,
                                auth,
                                storage,
                                reader,
                                worker.unwrap_or(false),
                            );
                            assert_eq!(active.is_ok(), ready && reader);
                            assert_eq!(
                                cutover_opt_in(None, demo, postgres, auth, storage, reader, true),
                                Ok(false),
                            );
                        }
                    }
                }
            }
        }
    }
}
