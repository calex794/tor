'use strict';
// A separate real foreground slot; request counts in the paired load are unchanged.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const { chromium } = require(process.env.TOR_SCALE_PLAYWRIGHT);
const origin = process.env.TOR_SCALE_ORIGIN;
const database = process.env.TOR_TEST_PROOF_DB;
assert.equal(process.env.GITHUB_ACTIONS, 'true');
assert.equal(process.env.TOR_SCALE_FIXTURE_ACK, 'synthetic-only');
assert.equal(origin, 'http://127.0.0.1:3089');
assert.match(database, /^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_scale_probe$/);
const sql = query => execFileSync('psql', ['-XqAt', '-v', 'ON_ERROR_STOP=1', database, '-c', query],
  { encoding:'utf8',timeout:3000 }).trim();
(async () => {
  assert.equal(sql('SELECT current_database(),current_user'), 'tor_scale_probe|tor_app');
  const browser = await chromium.launch({headless:true});
  try {
    const page = await browser.newPage();
    await page.bringToFront();
    const response = await page.goto(origin + '/', {waitUntil:'domcontentloaded',timeout:5000});
    assert.equal(response.status(), 200);
    assert.equal(await page.evaluate(() => document.visibilityState), 'visible');
    const marker = page.locator('meta[name="tor-flow-page"]');
    assert.equal(await marker.getAttribute('data-heartbeat'), '1');
    const token = await marker.getAttribute('content');
    assert.match(token, /^[A-Za-z0-9_-]{43}$/);
    const digest = createHash('sha256').update(Buffer.from(token, 'base64url')).digest('hex');
    const mask = () => sql("SELECT heartbeat_mask FROM flow_engine_pages WHERE digest=decode('" + digest + "','hex')");
    assert.equal(mask(), '0');
    await page.waitForResponse(res => {
      const bytes = res.request().postDataBuffer();
      return res.url() === origin + '/api/v1/flow/observations' && res.status() === 204 &&
        bytes?.length === 34 && bytes[0] === 2 && bytes[1] === 1 &&
        createHash('sha256').update(bytes.subarray(2)).digest('hex') === digest;
    }, {timeout:50000});
    assert.equal(mask(), '1');
    console.log('FLOW_SCALE_INTELLIGENCE_HEARTBEAT_OK source=chromium foreground=true mask=1');
  } finally { await browser.close(); }
})().catch(err => { console.error(err.name + ': ' + err.message); process.exitCode = 1; });
