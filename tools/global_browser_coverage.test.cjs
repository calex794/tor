'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const { start, executedRanges, unionRanges, pageEvidence, combine } = require('./global_browser_coverage.cjs');

const fn = (...ranges) => ({ ranges: ranges.map(([startOffset, endOffset, count]) => ({ startOffset, endOffset, count })) });
const source = '0123456789abcdefghij';
const name = 'crates/web/assets/example.js';
const missing = 'crates/web/assets/unseen.js';
const asset = { source, sha256: createHash('sha256').update(source).digest('hex'), units: source.length };
const assets = new Map([[name, asset], [missing, asset]]);

test('inner zero-count blocks are not covered by script wrapper', () => {
  assert.deepEqual(executedRanges([fn([0, 20, 1], [4, 8, 0]), fn([10, 16, 0], [12, 14, 1])], 20),
    [[0, 4], [8, 10], [12, 14], [16, 20]]);
  assert.deepEqual(executedRanges([fn([0, 20, 0]), fn([2, 4, 1])], 20), [[2, 4]]);
});

test('reject invalid bounds and conservatively handle identical ranges', () => {
  assert.throws(() => executedRanges([fn([0, 21, 1])], 20));
  assert.throws(() => executedRanges([fn([4, 2, 1])], 20));
  assert.deepEqual(executedRanges([fn([0, 4, 1]), fn([0, 4, 0])], 20), []);
  assert.deepEqual(unionRanges([[1, 4], [2, 5], [5, 6]], 20), [[1, 6]]);
});

test('only exact tracked asset bytes from loopback origin are recorded', () => {
  const entry = { url: 'http://127.0.0.1:3098/assets/example.js?version=1', source, functions: [fn([0, 4, 1])] };
  const result = pageEvidence([entry, { ...entry, url: 'https://external.invalid/assets/example.js' },
    { url: 'http://127.0.0.1:3098/assets/unseen.js' }], assets);
  assert.deepEqual(result.files.map(row => [row.path, row.ranges]), [[name, [[0, 4]]]]);
  assert.deepEqual(result.unresolved, [missing]);
  assert.ok(!JSON.stringify(result).includes('version=1'));
  assert.throws(() => pageEvidence([{ ...entry, source: 'changed' }], assets));
});

test('same-source page union keeps missing files and rejects stale identity', () => {
  const sha = 'a'.repeat(40);
  const row = { path: name, sha256: asset.sha256, units: 20, ranges: [[0, 4]] };
  const snapshot = { schema: 'tor_browser_asset_ranges_v1', source_sha: sha,
    scenario: 'test.cjs', files: [row], unresolved: [] };
  const combined = combine([snapshot, { ...snapshot, files: [{ ...row, ranges: [[2, 6]] }] }], assets, sha);
  assert.equal(combined.covered_utf16_units, 6);
  assert.equal(combined.observed_assets, 1);
  assert.equal(combined.unobserved_assets, 1);
  assert.equal(combined.files.find(file => file.path === missing).covered, null);
  assert.throws(() => combine([{ ...snapshot, source_sha: 'b'.repeat(40) }], assets, sha));
});

test('script-disabled fallback never starts the Chromium debugger', async () => {
  await start({ coverage: { startJSCoverage() { throw Error('debugger must not start'); } } },
    { javascriptEnabled: false });
});

function trackedSources(sources) {
  return new Map(Object.entries(sources).map(([file, source]) => [
    'crates/web/assets/' + file,
    { source, units: source.length, sha256: createHash('sha256').update(source).digest('hex') },
  ]));
}

test('exact free reader bundle projects ranges to original files without wrappers', () => {
  const tracked = trackedSources({
    'newboo-free-progress.js': 'progress',
    'newboo-toc-dialog.js': 'dialog',
    'newboo-free-toc.js': 'toc',
    'newboo-free-issues.js': 'issues',
    'newboo-free-comments.js': 'comments',
  });
  const bundled = 'progress\n\n(() => {\n"use strict";\ndialog\ntoc\n})();\n\nissues\ncomments';
  const dialogOffset = bundled.indexOf('dialog');
  const progressOffset = bundled.indexOf('progress');
  const entry = {
    url: 'http://127.0.0.1:3098/assets/free-reader.js',
    source: bundled, functions: [fn([0, bundled.length, 1],
      [progressOffset + 2, dialogOffset + 2, 0])],
  };
  const result = pageEvidence([entry], tracked);
  assert.equal(result.files.length, 5);
  const ranges = Object.fromEntries(result.files.map(row => [row.path.split('/').pop(), row.ranges]));
  assert.deepEqual(ranges['newboo-free-progress.js'], [[0, 2]]);
  assert.deepEqual(ranges['newboo-toc-dialog.js'], [[2, 6]]);
  assert.deepEqual(ranges['newboo-free-toc.js'], [[0, 3]]);
  assert.deepEqual(ranges['newboo-free-comments.js'], [[0, 8]]);
  assert.throws(() => pageEvidence([{ ...entry, source: bundled.replace('dialog', 'DIALOG') }], tracked));
  assert.throws(() => pageEvidence([{ ...entry, source: 'reader\n' + bundled }], tracked));
  const unavailable = pageEvidence([{ url: entry.url }], tracked);
  assert.equal(unavailable.unresolved.length, 5);
});

test('S3 progress bundle uses its original assets rather than the synthetic URL', () => {
  const tracked = trackedSources({
    'newboo-free-progress.js': 'progress',
    'newboo-free-issues.js': 'issues',
    'newboo-free-comments.js': 'comments',
  });
  const bundled = 'progress\nissues\ncomments';
  const result = pageEvidence([{ url: 'http://127.0.0.1:3098/assets/free-progress-s3.js',
    source: bundled, functions: [fn([0, bundled.length, 1])] }], tracked);
  assert.equal(result.files.length, 3);
  assert.equal(result.files.reduce((sum, row) => sum + row.ranges[0][1], 0), 22);
});

test('paid reader bundle maps shared TOC and module sources', () => {
  const tracked = trackedSources({
    'newboo-paid-reader.mjs': 'reader',
    'newboo-paid-source.mjs': 'source',
    'newboo-toc-dialog.js': 'dialog',
    'newboo-paid-toc.js': 'toc',
  });
  const bundled = 'reader\nsource\n\n(() => {\n"use strict";\ndialog\ntoc\n})();\n';
  const result = pageEvidence([{ url: 'http://127.0.0.1:3099/assets/paid-reader.mjs',
    source: bundled, functions: [fn([0, bundled.length, 1])] }], tracked);
  assert.equal(result.files.length, 4);
  assert.equal(result.files.reduce((sum, row) => sum + row.ranges[0][1], 0), 21);
});

test('reader appearance uses the exact server query and never substitutes the site script', () => {
  const tracked = trackedSources({ 'tor-appearance.js': 'site', 'newboo-free-reader.js': 'reader' });
  const base = 'http://127.0.0.1:3098/assets/appearance.js?';
  const version = 'aB09'.repeat(10);
  for (const query of ['reader=1', 'reader=1&v=' + version]) {
    const entry = { url: base + query, source: 'reader', functions: [fn([0, 6, 1])] };
    const result = pageEvidence([entry], tracked);
    assert.deepEqual(result.files.map(row => [row.path, row.ranges]),
      [['crates/web/assets/newboo-free-reader.js', [[0, 6]]]]);
    assert.deepEqual(pageEvidence([{ url: entry.url }], tracked).unresolved,
      ['crates/web/assets/newboo-free-reader.js']);
    assert.throws(() => pageEvidence([{ ...entry, source: 'site' }], tracked), /differs/);
    assert.ok(!JSON.stringify(result).includes(version));
  }
  for (const query of ['reader=0', 'reader=%31', 'reader=1&v=abc', 'v=' + version + '&reader=1',
    'reader=1&v=' + 'g'.repeat(40), 'reader=1&extra=1']) {
    const entry = { url: base + query, source: 'site', functions: [fn([0, 4, 1])] };
    assert.equal(pageEvidence([entry], tracked).files[0].path, 'crates/web/assets/tor-appearance.js');
    assert.throws(() => pageEvidence([{ ...entry, source: 'reader' }], tracked), /differs/);
  }
});

test('current public aliases attribute only the exact tracked source', () => {
  const tracked = trackedSources({
    'tor-appearance.js': 'appearance',
    'tor-auth-dialog.js': 'dialog',
    'newboo-cover-picker.js': 'picker',
  });
  const appearance = { url: 'http://127.0.0.1:3099/assets/appearance.js?v=1',
    source: 'appearance', functions: [fn([0, 10, 1])] };
  const result = pageEvidence([appearance,
    { url: 'http://127.0.0.1:3099/assets/auth-dialog.js' },
    { url: 'http://127.0.0.1:3099/assets/cover-picker.js',
      source: 'picker', functions: [fn([0, 6, 1])] }], tracked);
  assert.deepEqual(result.files.map(row => row.path).sort(),
    ['crates/web/assets/newboo-cover-picker.js', 'crates/web/assets/tor-appearance.js']);
  assert.deepEqual(result.unresolved, ['crates/web/assets/tor-auth-dialog.js']);
  assert.throws(() => pageEvidence([{ ...appearance, source: 'not-exact' }], tracked));
});
