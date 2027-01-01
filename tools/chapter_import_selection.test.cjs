'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { scanSource } = require('../crates/web/assets/chapter-import-local.js');
const { ExistingImportToc, FinalImportToc } = require('../crates/web/assets/chapter-import-toc.js');
const { SelectedChapterStream } = require('../crates/web/assets/chapter-import-selection.js');

function decode(bytes) {
  assert.deepEqual(Array.from(bytes.subarray(0, 8)), [84, 79, 82, 73, 77, 80, 50, 0]);
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const count = data.getUint32(8);
  const result = [];
  let pos = 12;
  for (let n = 0; n < count; n++) {
    const number = data.getInt32(pos);
    const titleSize = data.getUint16(pos + 4);
    const bodySize = data.getUint32(pos + 6);
    pos += 10;
    const title = new TextDecoder('utf-8', { fatal: true }).decode(bytes.subarray(pos, pos + titleSize));
    pos += titleSize;
    const body = new TextDecoder('utf-8', { fatal: true }).decode(bytes.subarray(pos, pos + bodySize));
    pos += bodySize;
    result.push({ number, title, body });
  }
  assert.equal(pos, bytes.length);
  return result;
}

function source(rows, chosen) {
  const calls = [];
  return {
    calls, count: rows.length,
    range(i) { return { number: rows[i].number }; },
    selected(row) { return chosen.has(row.number); },
    async row(i) { calls.push(['title', i]); return rows[i]; },
    async body(i, preview) { assert.equal(preview, false); calls.push(['body', i]); return { text: rows[i].body }; },
  };
}

test('stream only selected rows in source order; never read excluded titles or bodies', async () => {
  const rows = Array.from({ length: 1501 }, (_, i) => ({
    number: i + 1, title: 'Глава ' + (i + 1),
    body: '  Начало 😀\nГлава 999: ложная граница\nКонец\n',
  }));
  const selected = rows.slice(1000);
  const index = source(rows, new Set(selected.map(r => r.number)));
  const stream = new SelectedChapterStream(index, { canProject: true, selected: selected.length, oversized: 0 });
  const part = await stream.next();
  assert.equal(part.done, true);
  assert.equal(part.count, 501);
  assert.deepEqual(decode(part.bytes), selected);
  assert.equal(await stream.next(), null);
  assert.equal(index.calls.length, 1002);
  assert(index.calls.every(([, i]) => i >= 1000));
});

test('record boundaries stay intact across bounded portions, including Unicode and whitespace', async () => {
  const rows = Array.from({ length: 25 }, (_, i) => ({
    number: i + 1, title: 'Глава ' + (i + 1),
    body: '  Привет 😀\n' + 'x'.repeat(20) + '\n',
  }));
  const index = source(rows, new Set(rows.map(r => r.number)));
  const stream = new SelectedChapterStream(index, { canProject: true, selected: 25, oversized: 0 }, 256);
  const result = [];
  let parts = 0;
  let part;
  while ((part = await stream.next()) !== null) {
    assert.equal(part.index, parts++);
    assert(part.bytes.byteLength <= 256);
    result.push(...decode(part.bytes));
    assert.equal(part.written, result.length);
  }
  assert(parts > 1);
  assert.deepEqual(result, rows);
  assert.equal(index.calls.length, 50);
});

test('real local merge preserves a false heading through exact selected serialization', async () => {
  const file = new Blob(['Глава 1: Уже есть\nOld\nГлава 2: Новая\nНачало\nГлава 99: Ложная\nКонец\n']);
  const local = await scanSource(file, 'utf-8');
  local.merge(local.range(2).start);
  const toc = new ExistingImportToc();
  toc.accept(null, {
    entries: [{ number: 1, title: 'Existing', state: 'published', order_key: '4294967296' }],
    highest_number: 1, next: null, public_book: true,
    reader_visible_book: true, display_order_revision: '0',
  });
  toc.bind(local);
  const projection = new FinalImportToc(toc, local);
  const stream = new SelectedChapterStream(local, projection.summary);
  const part = await stream.next();
  assert.equal(part.count, 1);
  const rows = decode(part.bytes);
  assert.equal(rows[0].number, 2);
  assert.equal(rows[0].body, 'Начало\nГлава 99: Ложная\nКонец\n');
});

test('empty bodies, invalid titles, oversized and changed selections cannot serialize', async () => {
  const summary = { canProject: true, selected: 1, oversized: 0 };
  for (const row of [
    { number: 1, title: 'Title', body: ' \n' },
    { number: 1, title: 'Bad\nTitle', body: 'body' },
    { number: 1, title: 'Title', body: 'x'.repeat(50001) },
    { number: 1000001, title: 'Title', body: 'body' },
  ]) {
    await assert.rejects(() => new SelectedChapterStream(source([row], new Set([row.number])), summary).next());
  }
  const index = source([{ number: 1, title: 'A', body: 'body' }], new Set());
  assert.throws(() => new SelectedChapterStream(index, { ...summary, oversized: 1 }));
  await assert.rejects(() => new SelectedChapterStream(index, summary).next(), /Выбор глав изменился/);
});
