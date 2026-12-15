'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { parseSmaps, summarizeResources } = require('./client_perf_metrics.cjs');

test('smaps bytes, missing fields remain unknown', () => {
  assert.deepEqual(parseSmaps('Rss:  100 kB\nPss:  42 kB\n'), { rssBytes: 102400, pssBytes: 43008 });
  assert.deepEqual(parseSmaps('Rss:  7 kB\n'), { rssBytes: 7168, pssBytes: null });
});

test('resource counts and transfer sizes are distinct and never log URLs', () => {
  const result = summarizeResources([
    { initiatorType: 'link', transferSize: 300, encodedBodySize: 200, decodedBodySize: 800, name: 'secret' },
    { initiatorType: 'link', transferSize: 0, encodedBodySize: 200, decodedBodySize: 800 },
  ]);
  assert.deepEqual(result, { link: { count: 2, transferBytes: 300, encodedBodyBytes: 400,
    decodedBodyBytes: 1600, zeroTransfer: 1 } });
  assert(!JSON.stringify(result).includes('secret'));
});
