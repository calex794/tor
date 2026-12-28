"""Guard the automatic browser gate against unassessed raster output."""
from pathlib import Path
import re
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class BrowserCapturePolicy(unittest.TestCase):
    def test_explicit_visual_review_only(self):
        subprocess.run(["node", "-e", """
const assert = require('node:assert/strict');
const {manualVisualReviewEnabled: enabled} = require('./tools/manual_visual_review.cjs');
assert.equal(enabled({}), false);
assert.equal(enabled({TOR_VISUAL_REVIEW:'1'}), true);
for (const event of ['push','pull_request','schedule','workflow_call']) {
  assert.equal(enabled({TOR_VISUAL_REVIEW:'1',GITHUB_ACTIONS:'true',
    GITHUB_EVENT_NAME:event}), false);
}
assert.equal(enabled({GITHUB_ACTIONS:'true',GITHUB_EVENT_NAME:'workflow_dispatch'}), false);
assert.equal(enabled({TOR_VISUAL_REVIEW:'1',GITHUB_ACTIONS:'true',
  GITHUB_EVENT_NAME:'workflow_dispatch'}), true);
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tor-visual-review-'));
try {
  const eventPath = path.join(dir, 'event.json');
  const repo = 'calex794/tor';
  const env = {TOR_VISUAL_REVIEW:'1', GITHUB_ACTIONS:'true',
    GITHUB_EVENT_NAME:'pull_request', GITHUB_REPOSITORY:repo,
    GITHUB_EVENT_PATH:eventPath};
  function event(head, base, labels) {
    fs.writeFileSync(eventPath, JSON.stringify({pull_request:{
      head:{repo:{full_name:head}}, base:{repo:{full_name:base}}, labels
    }}));
  }
  event(repo,repo,[{name:'visual-review'}]);
  assert.equal(enabled(env),true);
  assert.equal(enabled({...env,TOR_VISUAL_REVIEW:'0'}),false);
  assert.equal(enabled({...env,GITHUB_EVENT_NAME:'push'}),false);
  event(repo,repo,[]);
  assert.equal(enabled(env),false);
  event('fork/tor',repo,[{name:'visual-review'}]);
  assert.equal(enabled(env),false);
  event(repo,'other/tor',[{name:'visual-review'}]);
  assert.equal(enabled(env),false);
  fs.writeFileSync(eventPath,'invalid json');
  assert.equal(enabled(env),false);
} finally {
  fs.rmSync(dir,{recursive:true,force:true});
}
const {captureManualReview} = require('./tools/manual_visual_review.cjs');
delete process.env.TOR_VISUAL_REVIEW;
captureManualReview({screenshot(){throw new Error('automatic capture attempted');}},
  '/not-used', 'disabled.png').then(result => assert.equal(result,false))
  .catch(error => { console.error(error); process.exitCode = 1; });
"""], cwd=ROOT, check=True)

    def test_direct_capture_requires_an_explicit_purpose(self):
        # The one raster comparison uses the image bytes, not an output file.
        ab = (ROOT / "tools/client_perf_assets_ab.cjs").read_text()
        self.assertIn("viewportSha256: hash(image)", ab)
        self.assertIn("viewportMatch: state.viewportSha256 === next.viewportSha256", ab)
        for directory in ("tools", "tests", "scripts"):
            for file in (ROOT / directory).rglob("*"):
                if not file.is_file() or file.suffix not in {".js", ".cjs", ".mjs", ".ts"}:
                    continue
                source = file.read_text(encoding="utf-8")
                relative = file.relative_to(ROOT).as_posix()
                self.assertNotIn("ci_browser_preview.cjs", source, relative)
                self.assertNotIn("TOR_BROWSER_PROOF_IMAGES", source, relative)
                for number, line in enumerate(source.splitlines(), 1):
                    if not re.search(r"\.screenshot\s*\(", line):
                        continue
                    if relative == "tools/client_perf_assets_ab.cjs":
                        self.assertIn("const image = await page.screenshot(", line)
                    elif relative == "tools/surprise_pg_browser.cjs":
                        self.assertIn("surprise-missing-icon.png", line)
                        self.assertIn(".catch(", line)
                    elif relative == "tools/manual_visual_review.cjs":
                        self.assertLess(source.index("if (!manualVisualReviewEnabled()) return false;"),
                                        source.index("await page.screenshot("))
                    elif relative == "tools/reader_visual_smoke.cjs":
                        self.assertIn("if (manualVisualReviewEnabled()) {\n"
                                      "    const screenshotStarted", source)
                        self.assertEqual(source.count("await page.screenshot("), 1)
                    else:
                        self.assertIn("manualVisualReviewEnabled()", line,
                                      f"{relative}:{number}: unassessed capture")

    def test_workflows_require_explicit_capture_opt_in(self):
        workflows = ROOT / ".github/workflows"
        approved = {"visual-smoke.yml", "tor-reader-visual.yml", "tor-cover-browser.yml"}
        for file in workflows.glob("*.yml"):
            source = file.read_text(encoding="utf-8")
            if re.search(r"(?m)^\s*TOR_VISUAL_REVIEW:\s*['\"]?1", source):
                self.assertIn(file.name, approved)
                self.assertIn("  workflow_dispatch:", source)
                self.assertNotIn("  pull_request:", source)
                self.assertNotIn("  push:", source)
        for name in approved:
            self.assertIn("TOR_VISUAL_REVIEW: '1'", (workflows / name).read_text())
        opt_in = {"tor-integration.yml", "tor-pg-rec-browser.yml", "tor-pg-runtime.yml",
                  "tor-paid-grant-e2e.yml"}
        guard = "TOR_VISUAL_REVIEW: ${{ github.event_name == 'workflow_dispatch' && inputs.visual_review && '1' || '0' }}"
        pr_guard = (
            "TOR_VISUAL_REVIEW: ${{ ((github.event_name == 'workflow_dispatch' && inputs.visual_review) || "
            "(github.event_name == 'pull_request' && "
            "github.event.pull_request.head.repo.full_name == github.repository && "
            "github.event.pull_request.base.repo.full_name == github.repository && "
            "contains(github.event.pull_request.labels.*.name, 'visual-review'))) && '1' || '0' }}"
        )
        for file in workflows.glob("*.yml"):
            source = file.read_text(encoding="utf-8")
            if file.name in opt_in:
                self.assertIn(pr_guard if file.name == "tor-integration.yml" else guard, source)
                self.assertIn("      visual_review:\n", source)
                mode = source.split("      visual_review:\n", 1)[1].split("permissions:", 1)[0]
                self.assertIn("        type: boolean\n", mode)
                self.assertIn("        default: false\n", mode)
            elif file.name not in approved:
                self.assertNotRegex(source, r"(?m)^\s*TOR_VISUAL_REVIEW:")


if __name__ == "__main__":
    unittest.main()
