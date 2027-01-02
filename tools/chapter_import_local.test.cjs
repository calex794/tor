'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { scanSource, MAX_SOURCE_BYTES, CHUNK_BYTES } = require('../crates/web/assets/chapter-import-local.js');

function boundedBlob(blob) {
  let reads = 0;
  return {
    size: blob.size,
    slice(start, end) {
      reads++;
      assert(end - start <= CHUNK_BYTES, 'scanner attempted an unbounded file read');
      return blob.slice(start, end);
    },
    reads: () => reads,
  };
}

test('30 MB raw limit and a bounded read for a pathological long line', async () => {
  const file = boundedBlob(new Blob([new Uint8Array(MAX_SOURCE_BYTES).fill(120)]));
  const result = await scanSource(file, 'utf-8');
  assert.equal(result.count, 1);
  assert.equal(result.range(0).characters, MAX_SOURCE_BYTES);
  assert(file.reads() > 400);
  const preview = await result.body(0);
  assert.equal(preview.text.length, 6000);
  assert.equal(preview.truncated, true);
  await assert.rejects(() => result.body(0, false), /50 000/);
  await assert.rejects(
    () => scanSource({ size: MAX_SOURCE_BYTES + 1 }, 'utf-8'), /30 МБ/,
  );
});

test('UTF-8 BOM, CRLF across chunks, lone CR and astral Unicode counts', async () => {
  const prefix = '\uFEFF' + 'x'.repeat(CHUNK_BYTES - 1) + '\r\n';
  // With the three-byte BOM skipped, CR is the last byte in a scan chunk.
  const text = prefix + 'Глава 7: Название\rА😀\r\nБ\nChapter 8\nКонец';
  const file = new Blob([text]);
  const index = await scanSource(file, 'utf-8');
  assert.equal(index.count, 3);
  assert.equal(index.range(0).start, 0);
  assert.equal(index.range(0).end, new TextEncoder().encode(prefix).length);
  assert.equal(index.range(0).characters, CHUNK_BYTES);
  const first = await index.row(1);
  assert.equal(first.number, 7);
  assert.equal(first.title, 'Глава 7: Название');
  assert.equal(first.characters, 5);
  assert.equal((await index.body(1, false)).text, 'А😀\nБ\n');
  assert.equal(index.range(1).end, index.range(2).start);
  assert.equal(index.range(2).end, file.size);
});

test('a UTF-8 scalar divided between chunks remains valid and is counted once', async () => {
  const prefix = 'Глава 1\n';
  const count = CHUNK_BYTES - new TextEncoder().encode(prefix).length - 1;
  const text = prefix + 'x'.repeat(count) + '😀\nГлава 2\nТекст';
  const index = await scanSource(new Blob([text]), 'utf-8');
  assert.equal(index.count, 2);
  assert.equal(index.range(0).characters, count + 2);
});

test('legacy Windows-1251 and invalid UTF-8', async () => {
  const bytes = Uint8Array.of(0xc3, 0xeb, 0xe0, 0xe2, 0xe0, 32, 49, 10, 0xc0, 0xe1);
  const index = await scanSource(new Blob([bytes]), 'windows-1251');
  assert.equal((await index.row(0)).title, 'Глава 1');
  assert.equal((await index.body(0, false)).text, 'Аб');
  await assert.rejects(() => scanSource(new Blob([bytes]), 'utf-8'));
  await assert.rejects(() => scanSource(new Blob([Uint8Array.of(0xe2, 0x82)]), 'utf-8'));
  await assert.rejects(() => scanSource(new Blob(['text\0']), 'utf-8'), /Повреждённый/);
});

test('full source 1500 chapters, 1200 existing, 300 selected, paged without truncation', async () => {
  const file = new Blob([Array.from({ length: 1500 }, (_, i) =>
    'Глава ' + (i + 1) + '\nТекст ' + (i + 1) + '\n').join('')]);
  const index = await scanSource(file, 'utf-8');
  assert.equal(index.count, 1500);
  index.setOccupied(Array.from({ length: 1200 }, (_, i) => i + 1));
  assert.equal(index.stats().conflicts, 1200);
  assert.equal(index.stats().selected, 300);
  const rows = (await index.page(1199, 3)).rows;
  assert.equal(rows[0].number, 1200);
  assert.equal(rows[0].selected, false);
  assert.equal(rows[1].number, 1201);
  assert.equal(rows[1].selected, true);
  assert.equal((await index.body(1200, false)).text, 'Текст 1201\n');
  await assert.rejects(() => index.page(0, 101));
});

test('allocation boundary is not a count cap and progress ends at raw length', async () => {
  const file = new Blob([Array.from({ length: 4200 }, (_, i) =>
    'Chapter ' + (i + 1) + '\nbody\n').join('')]);
  const progress = [];
  const index = await scanSource(file, 'utf-8', 'auto', n => progress.push(n));
  assert.equal(index.count, 4200);
  const rows = (await index.page(4095, 2)).rows;
  assert.equal(rows[0].number, 4096);
  assert.equal(rows[0].end, rows[1].start);
  assert.equal(rows[1].number, 4097);
  assert.equal(progress.at(-1), file.size);
});

test('numbered prose is not a default heading and unrecognized text stays visible', async () => {
  const source = new Blob(['Введение\n1. Список\nГлава 2\nТекст\nChapter 3\nMore']);
  const auto = await scanSource(source, 'utf-8');
  assert.equal(auto.count, 3);
  assert.equal((await auto.body(0, false)).text, 'Введение\n1. Список\n');
  const numbered = await scanSource(source, 'utf-8', 'numbered');
  assert.equal(numbered.count, 2);
  const unrecognized = await scanSource(new Blob(['No headings']), 'utf-8');
  assert.equal((await unrecognized.row(0)).selected, false);
  assert.equal((await unrecognized.body(0)).text, 'No headings');
  await assert.rejects(() => scanSource(new Blob(['\r\n ']), 'utf-8'), /не содержит/);
});

function assertCoverage(index, size) {
  let cursor = 0;
  for (let i = 0; i < index.count; i++) {
    const row = index.range(i);
    assert.equal(row.start, cursor);
    assert(row.bodyStart >= row.start && row.bodyStart <= row.end);
    assert(row.characters >= 0);
    cursor = row.end;
  }
  assert.equal(cursor, size);
}

test('sorting is a view; merging a false heading and undo preserve text and other edits', async () => {
  const blob = new Blob(['Вступление\r\nГлава 4: Длинная\r\nНачало\nГлава 99: Ложная\rПродолжение\nГлава 5\nКонец']);
  const index = await scanSource(blob, 'utf-8');
  const first = index.range(1).start;
  const fake = index.range(2).start;
  const final = index.range(3).start;
  index.edit(first, { title: 'Новое название' });
  const sorted = await index.page(0, 4, 'all', 'number', true);
  assert.equal(sorted.rows.find(row => row.number === 99).start, fake);
  index.merge(fake);
  assert.equal(index.count, 3);
  assert.equal(index.range(2).start, final);
  assert.match((await index.body(1, false)).text, /Глава 99: Ложная\nПродолжение/);
  assert.equal((await index.row(1)).title, 'Новое название');
  assertCoverage(index, blob.size);
  index.undo();
  assert.equal(index.count, 4);
  assert.equal(index.range(2).start, fake);
  assert.equal((await index.row(1)).title, 'Новое название');
  assertCoverage(index, blob.size);
  assert.throws(() => index.merge(0), /Первую/);
});

test('split uses physical CRLF/Unicode line offsets; no body text is dropped by manual title', async () => {
  const blob = new Blob(['\uFEFFГлава 1\r\nА😀\r\nВторая часть\rТретья часть\nКонец']);
  const index = await scanSource(blob, 'utf-8');
  const first = await index.lines(0, undefined, 2);
  assert.deepEqual(first.rows.map(row => row.text), ['А😀', 'Вторая часть']);
  const start = first.rows[1].start;
  assert.equal((await index.lines(0, first.next)).rows[0].text, 'Третья часть');
  await assert.rejects(() => index.split(0, start - 1, 2, 'Глава 2'), /строки/);
  await assert.rejects(() => index.split(0, start + 1, 2, 'Глава 2'), /строки/);
  await index.split(0, start, 2, 'Глава 2');
  assert.equal((await index.body(0, false)).text, 'А😀\n');
  assert.equal(index.range(0).characters, 3);
  assert.equal((await index.row(1)).title, 'Глава 2');
  assert.equal((await index.body(1, false)).text, 'Вторая часть\nТретья часть\nКонец');
  assertCoverage(index, blob.size);
  index.undo();
  assert.equal(index.count, 1);
  assert.equal((await index.body(0, false)).text, 'А😀\nВторая часть\nТретья часть\nКонец');
});

test('split using a real heading, rejected split rolls back, undo restores prior metadata', async () => {
  const blob = new Blob(['Глава 1\nТекст\nЭпилог\r\nПоследний текст']);
  const index = await scanSource(blob, 'utf-8');
  const line = (await index.lines(0)).rows[1];
  await assert.rejects(() => index.split(0, line.start, -1, 'Эпилог', true), /номер/);
  assert.equal(index.count, 1);
  await index.split(0, line.start, 2, 'Эпилог', true);
  assert.equal((await index.body(1, false)).text, 'Последний текст');
  index.edit(line.start, { title: 'Новый эпилог', selected: false });
  index.merge(line.start);
  assert.match((await index.body(0, false)).text, /Эпилог\nПоследний/);
  index.undo();
  assert.equal((await index.row(1)).title, 'Новый эпилог');
  assert.equal((await index.row(1)).selected, false);
  index.undo();
  assert.equal(index.count, 1);
  assertCoverage(index, blob.size);
});

test('packed blocks survive split, removal and undo across allocation boundary', async () => {
  const blob = new Blob([Array.from({ length: 4200 }, (_, i) =>
    'Chapter ' + (i + 1) + '\nbody\nsecond line\n').join('')]);
  const index = await scanSource(blob, 'utf-8');
  const before = index.range(4095).start;
  const after = index.range(4096).start;
  const line = (await index.lines(before)).rows[1];
  await index.split(before, line.start, 9000, 'Manual');
  assert.equal(index.range(4096).start, line.start);
  assert.equal(index.range(4097).start, after);
  assertCoverage(index, blob.size);
  index.merge(after);
  assert.equal(index.count, 4200);
  assertCoverage(index, blob.size);
  index.undo();
  index.undo();
  assert.equal(index.count, 4200);
  assert.equal(index.range(4096).start, after);
  assert.equal(index.range(4199).number, 4200);
  assertCoverage(index, blob.size);
});

test('conflicts, selected filters, gaps and atomic renumber preserve explicit exclusions', async () => {
  const blob = new Blob(['Chapter 1\none\nChapter 2\ntwo\nChapter 4\nfour\nChapter 4\nagain\nChapter 7\nlast']);
  const index = await scanSource(blob, 'utf-8');
  index.setOccupied([1, 2]);
  assert.equal(index.stats().selected, 3);
  assert.equal(index.stats().duplicates, 1);
  assert.equal(index.stats().gaps, 2);
  assert.equal((await index.page(0, 10, 'conflict')).total, 2);
  const last = index.range(4).start;
  index.edit(last, { selected: false });
  assert.equal((await index.page(0, 10, 'selected')).total, 2);
  assert.throws(() => index.renumber(2), /занятыми/);
  assert.equal(index.range(2).number, 4);
  index.renumber(3);
  assert.equal(index.range(2).number, 3);
  assert.equal(index.range(3).number, 4);
  assert.equal(index.range(4).number, 7);
  assert.equal(index.stats().duplicates, 0);
  assert.equal(index.stats().selected, 2);
  assert.throws(() => index.edit(0, { selected: true }), /занят/);
  assertCoverage(index, blob.size);
});

test('long-line previews are bounded yet advance to the next physical line', async () => {
  const blob = new Blob(['Chapter 1\n', 'я'.repeat(CHUNK_BYTES), '\r\nNext line\nLast']);
  const file = boundedBlob(blob);
  const index = await scanSource(file, 'utf-8');
  assert(index.stats().oversized);
  const page = await index.lines(0, undefined, 1);
  assert(page.rows[0].truncated);
  assert(page.rows[0].text.length <= 4096);
  assert.equal((await index.lines(0, page.next, 1)).rows[0].text, 'Next line');
  await index.split(0, page.next, 2, 'Next chapter');
  assert.equal((await index.body(1, false)).text, 'Next line\nLast');
  assertCoverage(index, blob.size);
});
