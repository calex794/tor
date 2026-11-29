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


if __name__ == "__main__":
    unittest.main()
