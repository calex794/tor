'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { scanSource } = require('../crates/web/assets/chapter-import-local.js');
const { ExistingImportToc, FinalImportToc } = require('../crates/web/assets/chapter-import-toc.js');

const step = 4294967296n;
const existing = (number, state = 'published', key = BigInt(number) * step) => ({
  number, state, title: state === 'reserved' ? null : 'Existing ' + number, order_key: key.toString(),
});
const metadata = (entries, highest, next = null, isPublic = true, revision = '0') => ({
  entries, highest_number: highest, next, public_book: isPublic,
  reader_visible_book: isPublic, display_order_revision: revision,
});
async function source(numbers) {
  return scanSource(new Blob([numbers.map(n => 'Chapter ' + n + '\nbody\n').join('')]), 'utf-8');
}

test('full source 1500/1200/300 combines metadata without copying existing chapter bodies', async () => {
  const local = await source(Array.from({ length: 1500 }, (_, i) => i + 1));
  const toc = new ExistingImportToc();
  for (let i = 0; i < 12; i++) {
    const rows = Array.from({ length: 100 }, (_, j) => existing(i * 100 + j + 1));
    toc.accept(i === 0 ? null : String(i), metadata(rows, 1200, i === 11 ? null : String(i + 1)));
  }
  toc.bind(local);
  const plan = new FinalImportToc(toc, local);
  assert.equal(plan.summary.existing, 1200);
  assert.equal(plan.summary.conflicts, 1200);
  assert.equal(plan.summary.selected, 300);
  assert.equal(plan.summary.total, 1500);
  const page = await plan.page(1199, 3);
  assert.deepEqual(page.rows.map(r => [r.number, r.kind]), [[1200, 'existing'], [1201, 'new'], [1202, 'new']]);
  assert.equal(page.rows[1].position, 1201);
});

test('preserve rearranged existing chapters and delayed status; reserve hidden numbers', async () => {
  const toc = new ExistingImportToc();
  toc.accept(null, metadata([
    existing(2, 'published', step / 2n),
    existing(1),
    existing(3, 'delayed'),
    existing(4, 'reserved'),
  ], 4));
  const local = await source([1, 2, 3, 4, 5, 6]);
  toc.bind(local);
  const plan = new FinalImportToc(toc, local);
  assert.equal(plan.summary.reserved, 1);
  assert.equal(plan.summary.conflicts, 4);
  assert.equal(plan.summary.total, 5);
  const page = await plan.page(0, 100);
  assert.deepEqual(page.rows.map(r => r.number), [2, 1, 3, 5, 6]);
  assert.equal(page.rows[2].state, 'delayed');
  assert.equal(page.rows[3].kind, 'new');
});

test('public gap before high-water and nonmonotonic new numbers block exact projection', async () => {
  const toc = new ExistingImportToc();
  toc.accept(null, metadata([existing(1), existing(3)], 3));
  const local = await source([2, 5, 4]);
  toc.bind(local);
  const plan = new FinalImportToc(toc, local);
  assert.equal(plan.summary.beforeEnd, 1);
  assert.equal(plan.summary.invalidOrder, 1);
  assert.equal(plan.summary.canProject, false);
  assert.equal((await plan.page(0, 20)).total, null);
  local.edit(local.range(0).start, { selected: false });
  local.renumber(4);
  const fixed = new FinalImportToc(toc, local);
  assert.deepEqual((await fixed.page(0, 20)).rows.map(r => r.number), [1, 3, 4, 5]);
});

test('draft projection matches canonical order keys, including an earlier unused number', async () => {
  const toc = new ExistingImportToc();
  toc.accept(null, metadata([existing(1, 'awaiting_approval'), existing(4, 'awaiting_approval')], 4, null, false));
  const local = await source([5, 2]);
  toc.bind(local);
  const plan = new FinalImportToc(toc, local);
  assert.equal(plan.summary.canProject, true);
  assert.deepEqual((await plan.page(0, 10)).rows.map(r => r.number), [1, 2, 4, 5]);
  assert.equal(local.range(0).number, 5);
});

test('reject inconsistent pages atomically and preserve exact bigint keys', async () => {
  const toc = new ExistingImportToc();
  const key = 9007199254740993n;
  toc.accept(null, metadata([existing(1, 'published', key)], 3, 'page-2'));
  assert.throws(() => toc.accept('page-2', metadata([existing(2, 'published', key + 1n)], 3, null, true, '1')), /изменилось/);
  assert.throws(() => toc.accept('page-2', metadata([existing(2, 'published', key + 1n)], 3)), /неполное/);
  assert.throws(() => toc.accept('page-2', metadata([existing(3, 'published', key)], 3)), /Порядок/);
  assert.equal(toc.entries.length, 1);
  toc.accept('page-2', metadata([existing(3, 'published', key + 1n)], 3));
  assert.equal(toc.entries[1].orderKey, key + 1n);
  assert.equal(toc.complete, true);
});

test('a reserved display rank can collide with an otherwise unused draft number', async () => {
  const toc = new ExistingImportToc();
  toc.accept(null, metadata([existing(1, 'awaiting_approval'), existing(4, 'reserved', 2n * step)], 4, null, false));
  const local = await source([2]);
  toc.bind(local);
  const plan = new FinalImportToc(toc, local);
  assert.equal(plan.summary.conflicts, 0);
  assert.equal(plan.summary.orderCollision, 1);
  assert.equal(plan.summary.canProject, false);
});

test('technical draft is not an import TOC status; abnormal saved rows retain their positions', async () => {
  const toc = new ExistingImportToc();
  assert.throws(() => toc.accept(null, metadata([existing(1, 'draft')], 1)), /Некорректная глава/);
  toc.accept(null, metadata([existing(1, 'unavailable'), existing(2, 'delayed')], 2));
  const local = await source([1, 2, 3]);
  toc.bind(local);
  const plan = new FinalImportToc(toc, local);
  assert.deepEqual((await plan.page(0, 10)).rows.map(r => [r.number, r.state]), [
    [1, 'unavailable'], [2, 'delayed'], [3, 'new'],
  ]);
});
