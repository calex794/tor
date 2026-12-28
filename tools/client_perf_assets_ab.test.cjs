'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { buildBundles, usedUnits, compare } = require('./client_perf_assets_ab.cjs');

test('bundle preserves source cascade order and removes exactly three parts', () => {
  const b = buildBundles();
  assert.equal(b.original, b.parts.map(p => p.source).join('\n'));
  assert.equal(b.candidate, b.parts.filter(p => ![
    'admin-reports.css', 'author-layers.css', 'newboo-cover-picker.css',
  ].includes(p.name)).map(p => p.source).join('\n'));
  for (const part of b.parts) assert.equal(b.original.slice(part.start, part.end), part.source);
  assert(b.candidate.length < b.original.length);
});

test('coverage intersections use UTF-16 ranges, exclude adjacent sources', () => {
  assert.equal(usedUnits([{start: 0, end: 4}, {start: 6, end: 10}], 3, 8), 3);
  assert.equal(usedUnits([{start: 0, end: 4}], 4, 8), 0);
});

test('visual difference is retained as negative evidence', () => {
  const state = { label: 'initial', elements: 1, stylesSha256: 'a', viewportSha256: 'b' };
  const result = compare({ states: [state] }, { states: [{ ...state, stylesSha256: 'x' }] });
  assert.deepEqual(result, [{ label: 'initial', elementsMatch: true, stylesMatch: false, viewportMatch: true }]);
});
