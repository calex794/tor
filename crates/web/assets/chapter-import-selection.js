'use strict';

// S023 exact selected-record stream. Each part is compatible with the Rust
// TORIMP2 reader. The worker sends at most one bounded part to the page per
// request; the page must acknowledge upload before requesting another part.
const IMPORT_PART_BYTES = 8 * 1024 * 1024;
const IMPORT_PART_COUNT = 32;
const IMPORT_SELECTED_TEXT_BYTES = 90_000_000;
const IMPORT_PART_HEADER = 12;
const IMPORT_RECORD_HEADER = 10;
const IMPORT_MAGIC = Uint8Array.of(84, 79, 82, 73, 77, 80, 50, 0);

class SelectedChapterStream {
  constructor(source, summary, partBytes = IMPORT_PART_BYTES) {
    if (!summary.canProject || !summary.selected || summary.oversized) {
      throw new Error('Исправьте выбранные главы перед импортом.');
    }
    if (!Number.isSafeInteger(partBytes) || partBytes < 64 || partBytes > IMPORT_PART_BYTES) {
      throw new Error('Некорректный размер части.');
    }
    this.source = source;
    this.expected = summary.selected;
    this.partBytes = partBytes;
    this.position = 0;
    this.written = 0;
    this.textBytes = 0;
    this.parts = 0;
    this.pending = null;
    this.encoder = new TextEncoder();
    this.finished = false;
  }

  async nextRecord() {
    while (this.position < this.source.count) {
      const index = this.position++;
      const range = this.source.range(index);
      // Do not decode a title or a body for a deselected/existing chapter.
      if (!this.source.selected(range)) continue;
      const row = await this.source.row(index);
      if (!Number.isSafeInteger(row.number) || row.number < 1 || row.number > 1_000_000) {
        throw new Error('Некорректный номер главы.');
      }
      const title = row.title;
      if (!title.trim() || Array.from(title).length > 200
        || /[\u0000-\u001f\u007f-\u009f\ufffd]/u.test(title)) {
        throw new Error('Некорректное название главы ' + row.number + '.');
      }
      const { text } = await this.source.body(index, false);
      if (!text.trim() || Array.from(text).length > 50_000 || /[\u0000\ufffd\r]/u.test(text)) {
        throw new Error('Некорректный текст главы ' + row.number + '.');
      }
      const titleBytes = this.encoder.encode(title);
      const bodyBytes = this.encoder.encode(text);
      const size = IMPORT_RECORD_HEADER + titleBytes.length + bodyBytes.length;
      if (size + IMPORT_PART_HEADER > this.partBytes) throw new Error('Глава не помещается в часть.');
      this.textBytes += titleBytes.length + bodyBytes.length;
      if (this.textBytes > IMPORT_SELECTED_TEXT_BYTES) {
        throw new Error('Выбранный текст превышает допустимый объём.');
      }
      return { number: row.number, titleBytes, bodyBytes, size };
    }
    return null;
  }

  async next() {
    if (this.finished) return null;
    if (this.parts >= IMPORT_PART_COUNT) throw new Error('Слишком много частей импорта.');
    const buffer = new Uint8Array(this.partBytes);
    buffer.set(IMPORT_MAGIC);
    const data = new DataView(buffer.buffer);
    let offset = IMPORT_PART_HEADER;
    let count = 0;
    while (true) {
      const record = this.pending || await this.nextRecord();
      this.pending = null;
      if (!record) {
        this.finished = true;
        break;
      }
      if (offset + record.size > buffer.length) {
        this.pending = record;
        break;
      }
      data.setInt32(offset, record.number, false);
      data.setUint16(offset + 4, record.titleBytes.length, false);
      data.setUint32(offset + 6, record.bodyBytes.length, false);
      offset += IMPORT_RECORD_HEADER;
      buffer.set(record.titleBytes, offset);
      offset += record.titleBytes.length;
      buffer.set(record.bodyBytes, offset);
      offset += record.bodyBytes.length;
      count++;
      this.written++;
    }
    if (this.finished && this.written !== this.expected) {
      throw new Error('Выбор глав изменился после предпросмотра.');
    }
    if (!count) return null;
    data.setUint32(8, count, false);
    return {
      index: this.parts++,
      count,
      bytes: buffer.subarray(0, offset),
      written: this.written,
      total: this.expected,
      done: this.finished,
    };
  }
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = { SelectedChapterStream, IMPORT_PART_BYTES };
}
