"""Provider observations are opt-in, daily bounded, and not full map coverage."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


class IndexObservations(unittest.TestCase):
    def test_existing_flow_worker_and_no_provider_write(self):
        worker = (ROOT / "crates/web/src/seo_analytics_worker/indexing.rs").read_text()
        client = (ROOT / "crates/search/src/repositories/seo_provider/indexing.rs").read_text()
        parent = (ROOT / "crates/web/src/seo_analytics_worker.rs").read_text()
        self.assertIn('TOR_FLOW_SEO_INDEX_IMPORT', worker)
        self.assertIn('TOR_FLOW_SEO_IMPORT', parent)
        self.assertIn('indexing::poll', parent)
        self.assertIn('claim_index_observation', worker)
        self.assertLess(worker.index('claim_index_observation'), worker.index('collect(search, client, &claim'))
        self.assertIn('seo_inspection_current', worker)
        self.assertIn('chapter_source_ready', worker)
        self.assertIn('https://searchconsole.googleapis.com/v1/urlInspection/index:inspect', client)
        self.assertIn('search-urls/in-search/history', client)
        for banned in ('urlNotifications', 'indexing.googleapis.com', 'indexnow', 'tokio::spawn'):
            self.assertNotIn(banned, worker + client)

    def test_budget_and_public_gate(self):
        schema = (ROOT / "migrations/202999221183_flow_seo_index_observations.sql").read_text()
        store = (ROOT / "crates/search/src/repositories/seo_analytics/index_observations.rs").read_text()
        sample = (ROOT / "crates/search/src/repositories/seo_analytics/index_sample.rs").read_text()
        for fragment in ('PRIMARY KEY(provider,day)', 'octet_length(observation::text)<=2048'):
            self.assertIn(fragment, schema)
        self.assertIn('ON CONFLICT(provider,day) DO NOTHING', store)
        self.assertIn('started_at>clock_timestamp()-interval', store)
        self.assertIn('active_verified_from("$1")', sample)
        self.assertIn('LIMIT 32', sample)
        self.assertIn('LIMIT 3', sample)
        for banned in ('session_id', 'user_id', 'cookie', 'body_markdown', 'wallet', 'outbox_events'):
            self.assertNotIn(banned, schema)
        self.assertIn('mod index_observations;', (ROOT / 'crates/search/tests/seo_pg.rs').read_text())
        panel = (ROOT / 'crates/web/src/auth/audience_http/seo_panel.rs').read_text()
        self.assertIn('reports::coverage(out, evidence.as_ref(), provider)', panel)
        self.assertIn('indexing::render(out, provider, external)', panel)
        self.assertNotIn('ProviderClient', panel)


if __name__ == "__main__":
    unittest.main()
