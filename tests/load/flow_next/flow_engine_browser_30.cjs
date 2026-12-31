'use strict';
// Standalone FLOW acceptance. The independent oracle is the browser's actual
// DOM roster and acknowledged binary frames, not the former JSON collector.
const assert = require('node:assert/strict');
const {performance} = require('node:perf_hooks');
const {createHash} = require('node:crypto');
const {chromium} = require(process.env.TOR_SCALE_PLAYWRIGHT || 'playwright');
const origin = process.env.TOR_SCALE_ORIGIN;
const n = Number(process.env.TOR_SCALE_TICKS || 1800);
assert.equal(origin, 'http://127.0.0.1:3089');
assert.equal(process.env.GITHUB_ACTIONS, 'true');
assert.equal(process.env.TOR_SCALE_FIXTURE_ACK, 'synthetic-only');
assert.ok([30, 180, 1800].includes(n));
const endpoint = origin + '/api/v1/flow/observations';
const pause = ms => new Promise(resolve => setTimeout(resolve, Math.max(0, ms)));
const hash = data => createHash('sha256').update(data).digest('hex');
const rows = [];
const frames = new Map(), acknowledged = new Set(), sequences = new Map();
const observed = {legacyRequests: 0, compactRequests: 0, compactAcks: 0,
  heartbeatRequests: 0, malformed: 0, status: Object.create(null)};
function frameInfo(bytes) {
  assert.ok(bytes && bytes.length >= 36 && bytes[0] === 1);
  const count = bytes[1], width = Math.ceil(count / 8);
  assert.ok(count >= 1 && count <= 128 && bytes.length >= 36 + 3 * width);
  const seq = bytes.readUInt16LE(2);
  assert.ok(seq >= 1 && seq <= count * 3);
  const page = hash(bytes.subarray(4, 36));
  const masks = Array.from({length: 3}, (_, kind) => {
    let mask = 0n;
    for (let b = 0; b < width; b++) mask |= BigInt(bytes[36 + kind * width + b]) << BigInt(8 * b);
    assert.ok(mask < (1n << BigInt(count)));
    return mask;
  });
  return {key: hash(bytes), page, seq, count, masks};
}
function track(page) {
  page.on('request', request => {
    if (request.url() !== endpoint) return;
    if (request.headers()['content-type'] !== 'application/octet-stream') {
      observed.legacyRequests++;
      return;
    }
    observed.compactRequests++;
    try {
      const bytes = request.postDataBuffer();
      if (bytes?.[0] === 2) { observed.heartbeatRequests++; return; }
      const frame = frameInfo(bytes);
      const seq = frame.page + ':' + frame.seq;
      if (sequences.has(seq)) assert.equal(sequences.get(seq), frame.key);
      sequences.set(seq, frame.key);
      frames.set(frame.key, frame);
    } catch (_) { observed.malformed++; }
  });
  page.on('response', response => {
    if (response.url() !== endpoint || response.request().headers()['content-type'] !== 'application/octet-stream') return;
    observed.status[response.status()] = (observed.status[response.status()] || 0) + 1;
    if (response.status() !== 204) return;
    observed.compactAcks++;
    try {
      const bytes = response.request().postDataBuffer();
      if (bytes?.[0] === 2) return;
      acknowledged.add(frameInfo(bytes).key);
    } catch (_) { observed.malformed++; }
  });
}
async function prepare(browser, index) {
  const page = await browser.newPage({viewport: {width: 1360, height: 960}});
  if (process.env.TOR_FLOW_REACH_ENABLED === '1') {
    const form = await page.request.get(origin + '/register');
    const csrf = (await form.text()).match(/name="csrf_token" value="([^"]+)"/)?.[1];
    if (form.status() !== 200 || !csrf) throw new Error('registration form unavailable');
    // Match the native registration contract; no direct SQL session grants.
    const password = require('node:crypto').randomBytes(20).toString('hex') + 'Z!';
    const reply = await page.request.post(origin + '/register', {
      form: {email: 'flow-reach-' + index + '@example.invalid',
        password, confirm_password: password, csrf_token: csrf},
      headers: {Origin: origin}, maxRedirects: 0,
    });
    const authenticated = (await page.context().cookies()).some(c => c.name === 'tor-dev-session');
    if (reply.status() !== 303 || !authenticated) {
      // Report status only, never registration data, cookies or response HTML.
      throw new Error('authenticated reach fixture unavailable (HTTP ' + reply.status() + ')');
    }
  }
  return page;
}
async function lane(page, index, start) {
  track(page);
  for (let second = index; second < n; second += 2) {
    const due = start + 1000 * second;
    await pause(due - performance.now());
    if (performance.now() - due > 500) { rows.push({second, status: 'not_started_late'}); continue; }
    const before = performance.now(), startedAtMs = Date.now();
    try {
      const answer = await page.goto(origin + '/', {waitUntil: 'domcontentloaded', timeout: 4500});
      if (!answer || answer.status() !== 200) {
        rows.push({second, startedAtMs, status: answer?.status() || 'no_response'}); continue;
      }
      const state = await page.evaluate(() => {
        const markers = document.querySelectorAll('meta[name="tor-flow-page"]');
        const cards = document.querySelectorAll('[data-flow-index]');
        const ordinals = Array.from(cards, c => c.getAttribute('data-flow-index'));
        return {count: markers.length, cards: cards.length,
          oldProofs: document.querySelectorAll('[data-flow-proof]').length,
          promoCards: document.querySelectorAll('[data-promo-strip] [data-flow-index]').length,
          ordinalsValid: ordinals.every(i => /^(0|[1-9][0-9]*)$/.test(i ?? '') && Number(i) < ordinals.length) &&
            new Set(ordinals).size === ordinals.length,
          stated: Number(markers[0]?.dataset.cards),
          mode: markers[0]?.dataset.mode, token: markers[0]?.content,
          heartbeat: markers[0]?.dataset.heartbeat,
          foreground: document.visibilityState === 'visible'};
      });
      const {count, cards, stated, token, foreground, ordinalsValid, oldProofs} = state;
      const markerState = count === 0 ? 'missing' : count !== 1 ? 'duplicate' :
        !/^[A-Za-z0-9_-]{43}$/.test(token || '') ? 'malformed' :
        state.mode !== 'compact' || oldProofs !== 0 || state.heartbeat !== '1' ? 'wrong_mode' :
        stated !== cards || cards < 1 || cards > 128 ? 'roster_mismatch' : !ordinalsValid ? 'ordinal_mismatch' : 'signed';
      const valid = markerState === 'signed';
      rows.push({second, startedAtMs, completedAtMs: Date.now(), status: 200,
        latencyMs: Math.round(performance.now() - before), cards, stated, oldProofs,
        promoCards: state.promoCards,
        foreground, markerState, marker: valid ? hash(Buffer.from(token, 'base64url')) : null,
        consistent: valid});
      if (cards > 0) await page.locator('[data-flow-index]').first().scrollIntoViewIfNeeded({timeout: 750}).catch(() => {});
      await pause(Math.max(0, 1100 - (performance.now() - before)));
    } catch (error) { rows.push({second, startedAtMs, status: 'navigation_uncertain', kind: error.name}); }
  }
}
function popcount(mask) {
  let total = 0;
  while (mask) { mask &= mask - 1n; total++; }
  return total;
}
function oracle(valid) {
  const pages = new Map();
  for (const row of valid) {
    assert.ok(!pages.has(row.marker), 'page witness reused across navigations');
    pages.set(row.marker, {count: row.cards, masks: [0n, 0n, 0n]});
  }
  let unknown = 0;
  for (const key of acknowledged) {
    const frame = frames.get(key), page = frame && pages.get(frame.page);
    if (!page || page.count !== frame.count) { unknown++; continue; }
    for (let k = 0; k < 3; k++) page.masks[k] |= frame.masks[k];
  }
  const totals = {opportunities: 0, rendered: 0, views: 0, clicks: 0};
  let incompletePages = 0;
  for (const {count, masks} of pages.values()) {
    totals.opportunities += count;
    const rendered = popcount(masks[0] | masks[1] | masks[2]);
    totals.rendered += rendered;
    totals.views += popcount(masks[1]);
    totals.clicks += popcount(masks[2]);
    if (rendered !== count) incompletePages++;
  }
  return {totals, unknown, incompletePages, sentFrames: frames.size, acknowledgedFrames: acknowledged.size,
    unacknowledgedFrames: [...frames.keys()].filter(key => !acknowledged.has(key)).length};
}
(async () => {
  const browsers = await Promise.all([0, 1].map(() => chromium.launch({headless: true})));
  try {
    const pages = await Promise.all(browsers.map(prepare));
    const start = performance.now() + 2000;
    await Promise.all(pages.map((page, index) => lane(page, index, start)));
    // Include the bounded retry tail, without counting retries as new events.
    await pause(Math.max(0, start + 1000 * n + 3500 - performance.now()));
    const seen = new Set(rows.filter(row => row.status === 200).map(row => row.second));
    const valid = rows.filter(row => row.status === 200 && row.consistent);
    const expected = oracle(valid);
    const summary = {mode: 'standalone', planned: n, unique200: seen.size, consistent: valid.length,
      foreground: valid.filter(row => row.foreground).length,
      populatedPromoPages: valid.filter(row => row.promoCards > 0).length,
      promoCards: valid.reduce((total,row) => total + row.promoCards, 0),
      timingMetrics: observed, expected,
      samples: rows.sort((a,b) => a.second - b.second)};
    console.log(JSON.stringify(summary));
    if (seen.size !== n || valid.length !== n || summary.foreground !== n ||
        summary.populatedPromoPages !== n ||
        observed.legacyRequests !== 0 || observed.malformed !== 0 ||
        expected.unknown !== 0 || expected.incompletePages !== 0 ||
        expected.unacknowledgedFrames !== 0 || expected.sentFrames === 0 ||
        expected.totals.views === 0) process.exitCode = 1;
  } finally { await Promise.allSettled(browsers.map(browser => browser.close())); }
})().catch(err => { console.error(err.name + ': ' + err.message); process.exitCode = 1; });
