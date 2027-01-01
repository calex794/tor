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

  range(index) {
    if (!Number.isSafeInteger(index) || index < 0 || index >= this.count) {
      throw new Error('Глава вне оглавления.');
    }
    const offset = (index % BLOCK_ROWS) * STRIDE;
    const block = this.blocks[Math.floor(index / BLOCK_ROWS)];
    const [start, bodyStart, , bodyChars, number] = block.subarray(offset, offset + STRIDE);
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
  }

  async row(index) {
    const row = this.range(index);
    const preamble = row.start === row.bodyStart;
    let title = 'Начало / Предисловие';
    if (!preamble) {
      const raw = await this.file.slice(row.start, row.bodyStart).arrayBuffer();
      title = cleanHeading(decoder(this.encoding).decode(raw));
    }
    const conflict = this.occupied.has(row.number);
    return {
      index, ...row, title, preamble, conflict,
      selected: !preamble && !conflict && row.number !== null,
      oversized: row.characters > MAX_CHAPTER_CHARS,
    };
  }

  async page(start, size) {
    if (!Number.isSafeInteger(start) || start < 0 || start > this.count
      || !Number.isSafeInteger(size) || size < 1 || size > 100) {
      throw new Error('Некорректная страница оглавления.');
    }
    const rows = [];
    for (let i = start; i < Math.min(start + size, this.count); i++) {
      rows.push(await this.row(i));
    }
    return { total: this.count, rows };
  }

  stats() {
    let minChars = Infinity;
    let maxChars = 0;
    let selected = 0;
    let conflicts = 0;
    let totalBodyChars = 0;
    for (let i = 0; i < this.count; i++) {
      const row = this.range(i);
      minChars = Math.min(minChars, row.characters);
      maxChars = Math.max(maxChars, row.characters);
      totalBodyChars += row.characters;
      if (this.occupied.has(row.number)) conflicts++;
      else if (row.number !== null) selected++;
    }
    return {
      count: this.count, selected, conflicts, minChars: minChars === Infinity ? 0 : minChars,
      maxChars, totalBodyChars,
    };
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
      if (action === 'page') return index.page(data.start, data.size);
      if (action === 'preview') return index.body(data.index);
      if (action === 'chapter') return index.body(data.index, false);
      throw new Error('Неизвестная операция.');
    }).then(result => self.postMessage({ id: data.id, result }))
      .catch(error => self.postMessage({ id: data.id, error: String(error.message || error) }));
  };
}
