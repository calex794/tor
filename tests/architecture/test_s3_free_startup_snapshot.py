"""Guard the common FREE startup composition; no live profile activation."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


class FreeStartupSnapshot(unittest.TestCase):
    def test_single_configuration_for_all_free_adapters(self):
        main = (ROOT / "crates/web/src/main.rs").read_text()
        auth = (ROOT / "crates/web/src/auth_startup.rs").read_text()
        drop = (ROOT / "crates/web/src/drop_pack_bootstrap.rs").read_text()
        guest = (ROOT / "crates/web/src/guest_prefix_bootstrap.rs").read_text()
        self.assertEqual(auth.count("aws_config::load_defaults("), 1)
        self.assertNotIn("aws_config::load_defaults(", drop)
        self.assertNotIn('env::var("TOR_FREE_S3_BUCKET")', drop)
        self.assertEqual(main.count("FreeS3Startup::from_environment()"), 1)
        self.assertIn("configured_free_publisher(&catalog, free_s3.as_ref())", main)
        self.assertIn("snapshot.require_bucket(&bucket)?", auth)
        self.assertIn("snapshot.require_bucket(&bucket)?", drop)
        for service in ("configure", "configure_planner", "configure_cutover"):
            self.assertIn(f"{service}(catalog, snapshot).await?", drop)
        self.assertIn("writer.with_pack_import_policy(snapshot.client()", drop)
        self.assertIn("author.reader_store()", guest)
        # Keep every existing default-off opt-in separate from the SDK snapshot.
        for flag in (
            "TOR_DROP_PACK_WORKER_ENABLED",
            "TOR_DROP_PACK_PLANNER_ENABLED",
            "TOR_DROP_PACK_CUTOVER_ENABLED",
            "TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED",
            "TOR_CHAPTER_IMPORT_WORKER_ENABLED",
        ):
            self.assertIn(flag, drop)
        self.assertIn("TOR_FREE_PACK_READER_ENABLED", auth)
        self.assertNotIn("PgAdminS3Profiles", auth)
        self.assertNotIn("review_generation", drop)


class PaidStartupSnapshot(unittest.TestCase):
    def test_paid_grants_and_g09_share_store_without_sharing_authority(self):
        main = (ROOT / "crates/web/src/main.rs").read_text()
        paid = (ROOT / "crates/web/src/paid_author_bootstrap/runtime.rs").read_text()
        flags = (ROOT / "crates/web/src/paid_author_bootstrap.rs").read_text()
        g09 = (ROOT / "crates/web/src/g09_bootstrap.rs").read_text()
        self.assertEqual(paid.count("aws_config::load_defaults("), 1)
        self.assertNotIn("aws_config::load_defaults(", g09)
        self.assertNotIn('env::var("TOR_PAID_S3_BUCKET")', main)
        self.assertIn("paid_flags.grants || g09_operator_enabled", main)
        self.assertIn("runtime::configure_delivery(", main)
        self.assertIn("let store = snapshot.store();", g09)
        self.assertNotIn("ContentKeyring", g09)
        self.assertLess(paid.index("if !required"), paid.index("aws_config::load_defaults("))
        self.assertLess(paid.index("if !flags.grants"), paid.index("ContentKeyring::from_environment()"))
        self.assertIn("if flags.author", paid)
        self.assertIn("if flags.s3_only", paid)
        for flag in (
            "TOR_PAID_GRANTS_ENABLED",
            "TOR_PAID_AUTHOR_PUBLISH_ENABLED",
            "TOR_PAID_AUTHOR_S3_ONLY_ENABLED",
        ):
            self.assertIn(flag, flags)
        self.assertIn("TOR_G09_OPERATOR_ENABLED", g09)
        self.assertIn("TOR_G09_SCHEDULE_ENABLED", g09)
        self.assertNotIn("PgAdminS3Profiles", paid)


class VerifiedPreparationStartup(unittest.TestCase):
    def test_selected_source_is_shared_only_with_prepared_jobs(self):
        main = (ROOT / "crates/web/src/main.rs").read_text()
        paid = (ROOT / "crates/web/src/paid_author_bootstrap/runtime.rs").read_text()
        guest = (ROOT / "crates/web/src/guest_prefix_bootstrap.rs").read_text()
        seo = (ROOT / "crates/web/src/chapter_seo_bootstrap.rs").read_text()
        self.assertIn("(&mut pending_guest_prefix, &mut pending_seo_worker)", main)
        assembly = paid.split("let (scheduled_tariff, readers) = if flags.selected_reader {", 1)[1]
        assembly = assembly.split("Ok(PreparedDelivery {", 1)[0]
        self.assertIn("prepare_selected_workers(catalog, &source, flags.scheduled_tariff, preparation)", assembly)
        self.assertIn("prepare_public_reader(source, signer.clone(), flags.direct_single_reader)", assembly)
        verified = paid.split("async fn prepare_selected_workers(", 1)[1].split("fn prepare_public_reader(", 1)[0]
        self.assertIn("if let Some(prefix) = preparation.0.as_mut()", verified)
        self.assertIn("prefix.attach_encrypted(source.clone())", verified)
        self.assertIn("if let Some(seo) = preparation.1.as_mut()", verified)
        self.assertIn("seo.attach_encrypted(source.clone())", verified)
        self.assertNotIn("direct_single", verified)
        self.assertNotIn("with_direct_single", verified)
        reader = paid.split("fn prepare_public_reader(", 1)[1]
        self.assertRegex(reader, r"VerifiedReaderRuntime::new\(\(\s*source,\s*signer\.clone\(\),?\s*\)\)")
        self.assertIn("if !direct_single", reader)
        self.assertIn("readers.with_direct_single(", reader)
        self.assertNotIn("PendingTariff::", reader)
        runtime = (ROOT / "crates/web/src/free_reader_http/runtime.rs").read_text()
        flags = (ROOT / "crates/web/src/paid_author_bootstrap.rs").read_text()
        self.assertIn("TOR_DROP_U_SELECTED_READER_ENABLED", flags)
        self.assertNotIn("TOR_DROP_U_VERIFIED_READER_ENABLED", flags)
        self.assertRegex(runtime, r"with_selected_reader_and_assets\(\s*app,\s*accounts,\s*secure,\s*origin,")
        self.assertNotIn("with_encrypted_single_reader_and_assets", runtime)
        self.assertNotIn("tokio::spawn", paid)
        self.assertIn("Some(source) => tor_web::guest_prefix_worker::start_verified_with_encrypted", guest)
        self.assertIn("None => tor_web::guest_prefix_worker::start_verified", guest)
        self.assertIn("Some(source) => tor_web::seo_http::chapter_runtime::start_with_encrypted", seo)
        self.assertIn("None => tor_web::seo_http::chapter_runtime::start(", seo)
        for name in ("guest_prefix", "chapter_seo"):
            self.assertEqual(main.count(f".map({name}_bootstrap::start)"), 1)


class ScheduledTariffStartup(unittest.TestCase):
    def test_explicit_worker_uses_shared_source_and_managed_shutdown(self):
        main = (ROOT / "crates/web/src/main.rs").read_text()
        paid = (ROOT / "crates/web/src/paid_author_bootstrap/runtime.rs").read_text()
        flags = (ROOT / "crates/web/src/paid_author_bootstrap.rs").read_text()
        self.assertIn("TOR_DROP_U_SCHEDULED_TARIFF_ENABLED", flags)
        self.assertIn("flags.scheduled_tariff && !(flags.selected_reader && flags.s3_only)", flags)
        worker = paid.split("async fn prepare_selected_workers(", 1)[1].split("fn prepare_public_reader(", 1)[0]
        self.assertIn("if !scheduled {", worker)
        self.assertLess(worker.index("if !scheduled {"), worker.index("authoring.probe_paid_opening_worker()"))
        self.assertIn("preparation.0.is_none() || preparation.1.is_none()", worker)
        self.assertIn("authoring.probe_paid_opening_worker()", worker)
        self.assertRegex(worker, r"PendingTariff::Verified\(\s*catalog\.clone\(\),\s*source\.clone\(\),?\s*\)")
        start = "backgrounds.extend(pending_tariff.map(paid_author_bootstrap::runtime::start_tariff));"
        self.assertEqual(main.count(start), 1)
        self.assertLess(main.index("TcpListener::bind(address).await?"), main.index(start))
        self.assertLess(main.index(start), main.index("flow_runtime::serve(listener"))
        self.assertNotIn("tokio::spawn", paid)


class AuxiliaryStartupSnapshot(unittest.TestCase):
    def test_cover_and_import_constructors_keep_capability_boundaries(self):
        main = (ROOT / "crates/web/src/main.rs").read_text()
        aux = (ROOT / "crates/web/src/s3_auxiliary_bootstrap.rs").read_text()
        self.assertNotIn("aws_config::load_defaults(", main)
        self.assertEqual(aux.count("aws_config::load_defaults("), 1)
        self.assertEqual(aux.count("client().await"), 2)
        self.assertIn("s3_auxiliary_bootstrap::covers(bucket, cdn_config.as_ref())", main)
        self.assertIn("s3_auxiliary_bootstrap::chapter_import(bucket)", main)
        self.assertIn("S3CoverStore::new(client().await, bucket)", aux)
        self.assertIn("S3ChapterImportStore::new(client().await, bucket)", aux)
        self.assertIn("with_public_cdn(cdn.bucket.clone(), cdn.origin.clone())", aux)
        for flag in (
            "TOR_COVER_S3_BUCKET",
            "TOR_CHAPTER_IMPORT_S3_BUCKET",
            "TOR_COVER_WORKER_ENABLED",
            "TOR_CDN_COVER_LIFECYCLE_WORKER_ENABLED",
        ):
            self.assertIn(flag, main)
        self.assertNotIn("PgAdminS3Profiles", aux)
        self.assertNotIn("ContentKeyring", aux)


if __name__ == "__main__":
    unittest.main()
