'use strict';

// S023: local TXT analysis. No fetch, no storage upload and no full-file read.
// Keep physical byte ranges in a compact, paged index; titles and chapter
// bodies are decoded only when requested. A worker can be terminated to cancel.
const MAX_SOURCE_BYTES = 30_000_000;
const CHUNK_BYTES = 64 * 1024;
const HEADING_BYTES = 4096;
const MAX_CHAPTER_CHARS = 50_000;
const BLOCK_ROWS = 4096;
const STRIDE = 5;

function requireEncoding(encoding) {
  if (encoding !== 'utf-8' && encoding !== 'windows-1251') {
    throw new Error('Неподдерживаемая кодировка.');
  }
}

function decoder(encoding) {
  return new TextDecoder(encoding, { fatal: true, ignoreBOM: true });
}

function cleanHeading(text) {
  return text.trim().replace(/^=+|=+$/g, '').trim().replace(/^#+\s*/, '').trim();
}

function detectHeading(text, pattern) {
  const title = cleanHeading(text);
  let match;
  if (pattern === 'numbered') {
    match = /^([0-9]+)\s*[:.)\-–—]\s*\S.*$/u.exec(title);
  } else {
    const rules = {
      auto: /^(?:глава|chapter)\s+([0-9]+)(?:\s*[:.)\-–—].*)?$/iu,
      russian: /^глава\s+([0-9]+)(?:\s*[:.)\-–—].*)?$/iu,
      english: /^chapter\s+([0-9]+)(?:\s*[:.)\-–—].*)?$/iu,
    };
    if (!Object.hasOwn(rules, pattern)) throw new Error('Неизвестный шаблон.');
    match = rules[pattern].exec(title);
  }
  if (!match) return null;
  const number = Number(match[1]);
  return Number.isSafeInteger(number) && number >= 1 && number <= 1_000_000
    ? number : 0;
}

// Five unsigned integers per row; do not retain all decoded headings or prose.
// The block size is an allocation detail, not a limit on the chapter count.
class BoundaryIndex {
  constructor(file, encoding) {
    this.file = file;
    this.encoding = encoding;
    this.blocks = [];
    this.count = 0;
    this.totalChars = 0;
    this.occupied = new Set();
    this.edits = new Map();
    this.history = [];
    this.view = null;
    this.bomBytes = 0;
  }

  add(start, bodyStart, startChars, bodyChars, number) {
    const blockIndex = Math.floor(this.count / BLOCK_ROWS);
    if (!this.blocks[blockIndex]) {
      this.blocks.push(new Uint32Array(BLOCK_ROWS * STRIDE));
    }
    const offset = (this.count % BLOCK_ROWS) * STRIDE;
    this.blocks[blockIndex].set([start, bodyStart, startChars, bodyChars, number], offset);
    this.count++;
  }

  record(index) {
    if (!Number.isSafeInteger(index) || index < 0 || index >= this.count) {
      throw new Error('Глава вне оглавления.');
    }
    const offset = (index % BLOCK_ROWS) * STRIDE;
    return this.blocks[Math.floor(index / BLOCK_ROWS)].subarray(offset, offset + STRIDE);
  }

  locate(start) {
    if (!Number.isSafeInteger(start) || start < 0) throw new Error('Некорректная граница.');
    let low = 0;
    let high = this.count;
    while (low < high) {
      const mid = Math.floor((low + high) / 2);
      if (this.record(mid)[0] < start) low = mid + 1;
      else high = mid;
    }
    return { index: low, found: low < this.count && this.record(low)[0] === start };
  }

  byStart(start) {
    const location = this.locate(start);
    if (!location.found) throw new Error('Граница главы изменилась.');
    return location.index;
  }

  // Shift only packed numeric blocks, not strings or one object per chapter.
  insert(index, record) {
    if (index < 0 || index > this.count) throw new Error('Некорректная граница.');
    const last = this.count;
    this.add(...record);
    const firstBlock = Math.floor(index / BLOCK_ROWS);
    for (let b = Math.floor(last / BLOCK_ROWS); b >= firstBlock; b--) {
      const block = this.blocks[b];
      const first = b === firstBlock ? index % BLOCK_ROWS : 0;
      const end = Math.min(BLOCK_ROWS - 1, last - b * BLOCK_ROWS);
      block.copyWithin((first + 1) * STRIDE, first * STRIDE, end * STRIDE);
      const carry = b === firstBlock ? record : this.blocks[b - 1].subarray((BLOCK_ROWS - 1) * STRIDE);
      block.set(carry, first * STRIDE);
    }
    this.view = null;
  }

  remove(index) {
    const record = this.record(index).slice();
    const last = this.count - 1;
    const firstBlock = Math.floor(index / BLOCK_ROWS);
    const lastBlock = Math.floor(last / BLOCK_ROWS);
    for (let b = firstBlock; b <= lastBlock; b++) {
      const block = this.blocks[b];
      const first = b === firstBlock ? index % BLOCK_ROWS : 0;
      const end = Math.min(BLOCK_ROWS - 1, last - b * BLOCK_ROWS);
      block.copyWithin(first * STRIDE, (first + 1) * STRIDE, (end + 1) * STRIDE);
      if (b < lastBlock) block.set(this.blocks[b + 1].subarray(0, STRIDE), end * STRIDE);
    }
    this.count--;
    if (this.count % BLOCK_ROWS === 0) this.blocks.pop();
    this.view = null;
    return record;
  }

  range(index) {
    const [start, bodyStart, , bodyChars, number] = this.record(index);
    let end = this.file.size;
    let endChars = this.totalChars;
    if (index + 1 < this.count) {
      const next = index + 1;
      const nextBlock = this.blocks[Math.floor(next / BLOCK_ROWS)];
      const nextOffset = (next % BLOCK_ROWS) * STRIDE;
      end = nextBlock[nextOffset];
      endChars = nextBlock[nextOffset + 2];
    }
    return { start, bodyStart, end, number: number || null, characters: endChars - bodyChars };
  }

  setOccupied(numbers) {
    if (!Array.isArray(numbers) || numbers.some(n => !Number.isSafeInteger(n) || n <= 0)) {
      throw new Error('Некорректное оглавление книги.');
    }
    this.occupied = new Set(numbers);
    this.view = null;
  }

  selected(row) {
    return !this.occupied.has(row.number) && (this.edits.get(row.start)?.selected ?? row.number !== null);
  }

  async row(index) {
    const row = this.range(index);
    const preamble = row.start === 0 && row.bodyStart === 0;
    let title = this.edits.get(row.start)?.title;
    if (title === undefined) {
      title = 'Начало / Предисловие';
      if (row.bodyStart > row.start) {
        const raw = await this.file.slice(row.start, row.bodyStart).arrayBuffer();
        title = cleanHeading(decoder(this.encoding).decode(raw));
      }
    }
    return {
      index, ...row, title, preamble, conflict: this.occupied.has(row.number),
      selected: this.selected(row), oversized: row.characters > MAX_CHAPTER_CHARS,
    };
  }

  // A sorted/filtered view is separate from the physical chapter sequence.
  // Cache a compact permutation, never mutate the original boundary order.
  async page(start, size, filter = 'all', sort = 'source', descending = false) {
    if (!Number.isSafeInteger(start) || start < 0
      || !Number.isSafeInteger(size) || size < 1 || size > 100
      || !['all', 'selected', 'conflict', 'excluded'].includes(filter)
      || !['source', 'number', 'size'].includes(sort) || typeof descending !== 'boolean') {
      throw new Error('Некорректная страница оглавления.');
    }
    let order = null;
    if (filter !== 'all' || sort !== 'source' || descending) {
      const key = [filter, sort, descending].join(':');
      if (this.view?.key !== key) {
        const indices = new Uint32Array(this.count);
        let count = 0;
        for (let i = 0; i < this.count; i++) {
          const row = this.range(i);
          if (filter === 'all' || (filter === 'selected' && this.selected(row))
            || (filter === 'conflict' && this.occupied.has(row.number))
            || (filter === 'excluded' && !this.selected(row))) indices[count++] = i;
        }
        order = indices.subarray(0, count);
        if (sort === 'source') {
          if (descending) order.reverse();
        } else {
          const value = i => sort === 'number' ? (this.record(i)[4] || 1_000_001) : this.range(i).characters;
          order.sort((a, b) => (descending ? -1 : 1) * (value(a) - value(b)) || a - b);
        }
        this.view = { key, order };
      } else {
        order = this.view.order;
      }
    }
    const total = order ? order.length : this.count;
    if (start > total) throw new Error('Некорректная страница оглавления.');
    const rows = [];
    for (let i = start; i < Math.min(start + size, total); i++) {
      rows.push(await this.row(order ? order[i] : i));
    }
    return { total, rows };
  }

  stats() {
    let minChars = Infinity;
    let maxChars = 0;
    let selected = 0;
    let conflicts = 0;
    let totalBodyChars = 0;
    let invalid = 0;
    let duplicates = 0;
    let oversized = 0;
    let gaps = 0;
    let outOfOrder = 0;
    let previous = null;
    const seen = new Uint8Array(1_000_001);
    for (let i = 0; i < this.count; i++) {
      const row = this.range(i);
      minChars = Math.min(minChars, row.characters);
      maxChars = Math.max(maxChars, row.characters);
      totalBodyChars += row.characters;
      if (this.occupied.has(row.number)) conflicts++;
      if (!this.selected(row)) continue;
      selected++;
      if (row.characters > MAX_CHAPTER_CHARS) oversized++;
      if (row.number === null || row.characters === 0) invalid++;
      if (row.number !== null) {
        if (seen[row.number]) duplicates++;
        seen[row.number] = 1;
        if (previous !== null) {
          if (row.number <= previous) outOfOrder++;
          else gaps += row.number - previous - 1;
        }
        previous = row.number;
      }
    }
    return {
      count: this.count, selected, conflicts, invalid, duplicates, oversized, gaps, outOfOrder,
      minChars: minChars === Infinity ? 0 : minChars, maxChars, totalBodyChars,
    };
  }

  edit(start, patch) {
    const index = this.byStart(start);
    const record = this.record(index);
    const previous = this.edits.get(start) || {};
    const next = { ...previous };
    let number = record[4];
    if (Object.hasOwn(patch, 'number')) {
      number = patch.number === null ? 0 : patch.number;
      if (!Number.isSafeInteger(number) || number < 0 || number > 1_000_000) {
        throw new Error('Некорректный номер главы.');
      }
    }
    if (Object.hasOwn(patch, 'title')) {
      if (typeof patch.title !== 'string' || Array.from(patch.title).length > 200
        || !patch.title.trim() || /[\u0000-\u001f\u007f-\u009f]/u.test(patch.title)) {
        throw new Error('Название должно содержать от 1 до 200 символов.');
      }
      next.title = patch.title;
    }
    if (Object.hasOwn(patch, 'selected')) {
      if (typeof patch.selected !== 'boolean') throw new Error('Некорректный выбор главы.');
      if (patch.selected && this.occupied.has(number)) throw new Error('Номер уже занят.');
      next.selected = patch.selected;
    }
    record[4] = number;
    this.edits.set(start, next);
    this.view = null;
  }

  renumber(first) {
    if (!Number.isSafeInteger(first) || first < 1 || first > 1_000_000) {
      throw new Error('Некорректный начальный номер.');
    }
    const selected = new Uint32Array(this.count);
    let count = 0;
    for (let i = 0; i < this.count; i++) {
      if (!this.selected(this.range(i))) continue;
      const number = first + count;
      if (number > 1_000_000 || this.occupied.has(number)) {
        throw new Error('Перенумерация пересекается с занятыми или недопустимыми номерами.');
      }
      selected[count++] = i;
    }
    if (!count) throw new Error('Не выбраны главы.');
    for (let i = 0; i < count; i++) this.record(selected[i])[4] = first + i;
    this.view = null;
  }

  merge(start) {
    const index = this.byStart(start);
    if (index === 0) throw new Error('Первую границу нельзя убрать.');
    this.history.push({ action: 'merge', record: this.remove(index), edit: this.edits.get(start) });
    this.edits.delete(start);
  }

  undo() {
    const item = this.history.at(-1);
    if (!item) throw new Error('Нет действий для отмены.');
    if (item.action === 'split') {
      this.remove(this.byStart(item.start));
      this.edits.delete(item.start);
    } else {
      const start = item.record[0];
      const location = this.locate(start);
      if (location.found) throw new Error('Граница уже существует.');
      this.insert(location.index, item.record);
      if (item.edit) this.edits.set(start, item.edit);
    }
    this.history.pop();
  }

  async assertLineStart(offset) {
    if (!Number.isSafeInteger(offset) || offset <= 0 || offset >= this.file.size) {
      throw new Error('Выберите начало строки.');
    }
    const bytes = new Uint8Array(await this.file.slice(offset - 1, offset + 1).arrayBuffer());
    if (bytes[0] !== 10 && (bytes[0] !== 13 || bytes[1] === 10)) {
      throw new Error('Выберите начало строки.');
    }
  }

  async countChars(from, to) {
    let count = 0;
    let previousCR = false;
    for (let start = Math.max(from, this.bomBytes); start < to; start += CHUNK_BYTES) {
      const bytes = new Uint8Array(await this.file.slice(start, Math.min(to, start + CHUNK_BYTES)).arrayBuffer());
      for (const byte of bytes) {
        if (!(previousCR && byte === 10)
          && (this.encoding !== 'utf-8' || (byte & 0xc0) !== 0x80)) count++;
        previousCR = byte === 13;
      }
    }
    return count;
  }

  async split(parentStart, start, number, title, useLineAsHeading = false) {
    const index = this.byStart(parentStart);
    const parent = this.range(index);
    if (!Number.isSafeInteger(start) || start <= parent.bodyStart || start >= parent.end) {
      throw new Error('Граница вне выбранной главы.');
    }
    await this.assertLineStart(start);
    let bodyStart = start;
    if (useLineAsHeading) {
      const raw = new Uint8Array(await this.file.slice(start, Math.min(parent.end, start + HEADING_BYTES + 2)).arrayBuffer());
      const newline = raw.findIndex(byte => byte === 10 || byte === 13);
      if (newline < 0 || newline > HEADING_BYTES) throw new Error('Слишком длинная строка заголовка.');
      bodyStart = start + newline + (raw[newline] === 13 && raw[newline + 1] === 10 ? 2 : 1);
    }
    const startChars = this.record(index)[3] + await this.countChars(parent.bodyStart, start);
    const bodyChars = startChars + await this.countChars(start, bodyStart);
    this.insert(index + 1, [start, bodyStart, startChars, bodyChars, 0]);
    try {
      this.edit(start, { number, title, selected: true });
    } catch (error) {
      this.remove(index + 1);
      this.edits.delete(start);
      throw error;
    }
    this.history.push({ action: 'split', start });
  }

  // Bounded line previews carry physical byte offsets. Very long lines keep a
  // short excerpt while the cursor still advances to the actual next line.
  async lines(start, cursor, limit = 40) {
    const row = this.range(this.byStart(start));
    let lineStart = cursor ?? row.bodyStart;
    if (!Number.isSafeInteger(lineStart) || lineStart < row.bodyStart || lineStart > row.end
      || !Number.isSafeInteger(limit) || limit < 1 || limit > 100) {
      throw new Error('Некорректная позиция текста.');
    }
    if (lineStart === row.end) return { rows: [], next: null };
    if (lineStart !== row.bodyStart) await this.assertLineStart(lineStart);
    const rows = [];
    const prefix = new Uint8Array(HEADING_BYTES);
    let length = 0;
    let truncated = false;
    let pendingCR = false;
    const finish = end => {
      let text = decoder(this.encoding).decode(prefix.subarray(0, length), { stream: truncated });
      if (lineStart === 0) text = text.replace(/^\uFEFF/, '');
      rows.push({ start: lineStart, end, text, truncated });
      lineStart = end;
      length = 0;
      truncated = false;
      return rows.length === limit;
    };
    const result = () => ({ rows, next: lineStart < row.end ? lineStart : null });
    for (let base = lineStart; base < row.end; base += CHUNK_BYTES) {
      const bytes = new Uint8Array(await this.file.slice(base, Math.min(row.end, base + CHUNK_BYTES)).arrayBuffer());
      for (let i = 0; i < bytes.length; i++) {
        const byte = bytes[i];
        const position = base + i;
        if (pendingCR) {
          pendingCR = false;
          if (byte === 10) {
            if (finish(position + 1)) return result();
            continue;
          }
          if (finish(position)) return result();
        }
        if (byte === 13) pendingCR = true;
        else if (byte === 10) {
          if (finish(position + 1)) return result();
        } else if (length < prefix.length) prefix[length++] = byte;
        else truncated = true;
      }
    }
    if (lineStart < row.end) finish(row.end);
    return result();
  }

  async body(index, previewOnly = true) {
    const row = this.range(index);
    if (!previewOnly && row.characters > MAX_CHAPTER_CHARS) {
      throw new Error('Глава превышает 50 000 символов. Разделите её перед импортом.');
    }
    // A preview reads at most 24 KB. A full valid chapter is also bounded by
    // its normalized Unicode length, not by the size of the original file.
    const end = previewOnly ? Math.min(row.end, row.bodyStart + 24_000) : row.end;
    const raw = await this.file.slice(row.bodyStart, end).arrayBuffer();
    let text = decoder(this.encoding).decode(raw, { stream: end < row.end });
    if (row.bodyStart === 0) text = text.replace(/^\uFEFF/, '');
    text = text.replace(/\r\n?/g, '\n');
    if (previewOnly) {
      const chars = Array.from(text);
      const truncated = end < row.end || chars.length > 6000;
      return { text: chars.slice(0, 6000).join(''), truncated };
    }
    if (!text.trim()) throw new Error('Пустая глава.');
    return { text, truncated: false };
  }
}

async function scanSource(file, encoding, pattern = 'auto', progress = () => {}) {
  requireEncoding(encoding);
  if (!['auto', 'russian', 'english', 'numbered'].includes(pattern)) {
    throw new Error('Неизвестный шаблон.');
  }
  if (!file || !Number.isSafeInteger(file.size) || file.size <= 0) {
    throw new Error('Файл пуст.');
  }
  if (file.size > MAX_SOURCE_BYTES) throw new Error('TXT больше 30 МБ.');
  const index = new BoundaryIndex(file, encoding);
  const validation = decoder(encoding);
  const headerDecoder = decoder(encoding);
  const prefix = new Uint8Array(HEADING_BYTES);
  let prefixSize = 0;
  let longLine = false;
  let lineStart = 0;
  let lineStartChars = 0;
  let chars = 0;
  let pendingCR = false;
  let nonblank = false;

  // UTF-8 BOM is not a chapter character; its bytes remain in the raw range.
  let start = 0;
  if (encoding === 'utf-8') {
    const first = new Uint8Array(await file.slice(0, 3).arrayBuffer());
    if (first[0] === 0xef && first[1] === 0xbb && first[2] === 0xbf) start = 3;
  }

  index.bomBytes = start;

  function finishLine(end, newline) {
    if (newline) chars++;
    if (!longLine && prefixSize > 0) {
      const number = detectHeading(headerDecoder.decode(prefix.subarray(0, prefixSize)), pattern);
      if (number !== null) {
        if (index.count === 0 && lineStart > 0) index.add(0, 0, 0, 0, 0);
        index.add(lineStart, end, lineStartChars, chars, number);
      }
    }
    lineStart = end;
    lineStartChars = chars;
    prefixSize = 0;
    longLine = false;
  }

  for (let base = start; base < file.size; base += CHUNK_BYTES) {
    const end = Math.min(base + CHUNK_BYTES, file.size);
    const bytes = new Uint8Array(await file.slice(base, end).arrayBuffer());
    const decoded = validation.decode(bytes, { stream: true });
    if (/[\u0000\uFFFD]/u.test(decoded)) throw new Error('Повреждённый текст.');
    if (/\S/u.test(decoded)) nonblank = true;
    for (let i = 0; i < bytes.length; i++) {
      const byte = bytes[i];
      const position = base + i;
      if (pendingCR) {
        pendingCR = false;
        if (byte === 10) {
          finishLine(position + 1, true);
          continue;
        }
        finishLine(position, true);
      }
      if (byte === 13) {
        pendingCR = true;
      } else if (byte === 10) {
        finishLine(position + 1, true);
      } else {
        if (prefixSize < prefix.length) prefix[prefixSize++] = byte;
        else longLine = true;
        // UTF-8 continuation bytes do not start a scalar. The streaming
        // TextDecoder above independently rejects malformed sequences.
        if (encoding !== 'utf-8' || (byte & 0xc0) !== 0x80) chars++;
      }
    }
    progress(end, file.size);
  }
  validation.decode(); // Detect a truncated final UTF-8 sequence.
  if (!nonblank) throw new Error('Файл не содержит текста.');
  if (pendingCR) finishLine(file.size, true);
  else if (lineStart < file.size) finishLine(file.size, false);
  if (index.count === 0) index.add(0, 0, 0, 0, 0);
  index.totalChars = chars;
  return index;
}

// The protocol returns pages and bounded individual previews, never the full
// decoded file. Network submission remains the separate confirmation path.
if (typeof module !== 'undefined' && module.exports) {
  module.exports = { scanSource, MAX_SOURCE_BYTES, CHUNK_BYTES };
} else {
  let index = null;
  let queue = Promise.resolve();
  self.onmessage = ({ data }) => {
    queue = queue.then(async () => {
      const { id, action } = data;
      if (action === 'scan') {
        index = null;
        index = await scanSource(data.file, data.encoding, data.pattern, (bytes, total) => {
          self.postMessage({ id, progress: { bytes, total } });
        });
        return index.stats();
      }
      if (!index) throw new Error('Сначала выберите файл.');
      if (action === 'occupied') {
        index.setOccupied(data.numbers);
        return index.stats();
      }
      if (action === 'page') return index.page(data.start, data.size, data.filter, data.sort, data.descending);
      if (action === 'lines') return index.lines(data.start, data.cursor, data.limit);
      if (action === 'edit') index.edit(data.start, data.patch);
      else if (action === 'renumber') index.renumber(data.first);
      else if (action === 'merge') index.merge(data.start);
      else if (action === 'undo') index.undo();
      else if (action === 'split') {
        await index.split(data.parentStart, data.start, data.number, data.title, data.useLineAsHeading);
      } else if (action === 'preview') return index.body(index.byStart(data.start));
      else if (action === 'chapter') {
        const position = index.byStart(data.start);
        const row = await index.row(position);
        if (!row.selected || row.number === null) throw new Error('Глава не выбрана или номер неверен.');
        return { number: row.number, title: row.title, ...(await index.body(position, false)) };
      } else throw new Error('Неизвестная операция.');
      return index.stats();
    }).then(result => self.postMessage({ id: data.id, result }))
      .catch(error => self.postMessage({ id: data.id, error: String(error.message || error) }));
  };
}
