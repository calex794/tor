'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const { executedRanges, unionRanges, pageEvidence, combine } = require('./global_browser_coverage.cjs');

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
