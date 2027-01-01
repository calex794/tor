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
