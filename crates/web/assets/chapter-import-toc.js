'use strict';

// S023: merge authoritative metadata with the local source index. Never
// sort existing chapters by chapter_no; TOR's display order is independent.
const TOC_STEP = 4294967296n;
const TOC_I64_MAX = 9223372036854775807n;
const TOC_STATES = new Set(['published', 'awaiting_approval', 'delayed', 'unavailable', 'reserved']);

function tocInteger(value, allowZero = false) {
  if (typeof value !== 'string' || !/^(?:0|[1-9][0-9]{0,18})$/.test(value)) {
    throw new Error('Некорректный ключ оглавления.');
  }
  const key = BigInt(value);
  if (key > TOC_I64_MAX || (!allowZero && key === 0n)) throw new Error('Некорректный ключ оглавления.');
  return key;
}

class ExistingImportToc {
  constructor() {
    this.header = null;
    this.entries = [];
    this.visible = [];
    this.numbers = new Set();
    this.keys = new Set();
    this.lastKey = 0n;
    this.maxNumber = 0;
    this.next = null;
    this.complete = false;
  }

  accept(after, page) {
    if (this.complete || after !== this.next || !page || !Array.isArray(page.entries)
      || page.entries.length > 100 || !Number.isSafeInteger(page.highest_number)
      || page.highest_number < 0 || typeof page.public_book !== 'boolean'
      || typeof page.reader_visible_book !== 'boolean'
      || (page.reader_visible_book && !page.public_book)
      || !(page.next === null || (typeof page.next === 'string' && page.next.length > 0
        && page.next.length <= 96 && page.next !== after && page.entries.length > 0))) {
      throw new Error('Некорректная страница оглавления.');
    }
    const header = {
      revision: tocInteger(page.display_order_revision, true),
      highest: page.highest_number,
      publicBook: page.public_book,
      readerVisibleBook: page.reader_visible_book,
    };
    if (this.header && Object.keys(header).some(key => this.header[key] !== header[key])) {
      throw new Error('Оглавление изменилось. Обновите предварительный просмотр.');
    }
    // Validate the entire page before changing the accumulated snapshot.
    let lastKey = this.lastKey;
    let maxNumber = this.maxNumber;
    const numbers = new Set();
    const rows = page.entries.map(entry => {
      if (!entry || !Number.isSafeInteger(entry.number) || entry.number < 1
        || entry.number > header.highest || this.numbers.has(entry.number) || numbers.has(entry.number)
        || !TOC_STATES.has(entry.state)
        || (entry.state === 'reserved' ? entry.title !== null : typeof entry.title !== 'string')) {
        throw new Error('Некорректная глава существующего оглавления.');
      }
      const key = tocInteger(entry.order_key);
      if (key <= lastKey) throw new Error('Порядок существующих глав изменился.');
      lastKey = key;
      maxNumber = Math.max(maxNumber, entry.number);
      numbers.add(entry.number);
      return { number: entry.number, title: entry.title, state: entry.state, orderKey: key };
    });
    if (page.next === null && maxNumber !== header.highest) {
      throw new Error('Оглавление неполное. Обновите предварительный просмотр.');
    }
    this.header = header;
    this.lastKey = lastKey;
    this.maxNumber = maxNumber;
    this.next = page.next;
    this.complete = page.next === null;
    for (const row of rows) {
      this.entries.push(row);
      this.numbers.add(row.number);
      this.keys.add(row.orderKey);
      if (row.state !== 'reserved') this.visible.push(row);
    }
    return { loaded: this.entries.length, visible: this.visible.length, complete: this.complete, next: this.next };
  }

  bind(source) {
    if (!this.complete) throw new Error('Загрузите все страницы существующего оглавления.');
    source.setOccupied(Array.from(this.numbers));
  }
}

class FinalImportToc {
  constructor(existing, source) {
    if (!existing.complete) throw new Error('Существующее оглавление ещё не загружено.');
    this.existing = existing;
    this.source = source;
    const stats = source.stats();
    const selected = new Uint32Array(stats.selected);
    let count = 0;
    let beforeEnd = 0;
    let orderCollision = 0;
    for (let i = 0; i < source.count; i++) {
      const row = source.range(i);
      if (!source.selected(row)) continue;
      if (row.number === null) continue;
      if (existing.header.publicBook && row.number <= existing.header.highest) beforeEnd++;
      if (existing.keys.has(BigInt(row.number) * TOC_STEP)) orderCollision++;
      selected[count++] = i;
    }
    const invalidOrder = existing.header.publicBook ? stats.outOfOrder : 0;
    const canProject = !stats.invalid && !stats.duplicates && !beforeEnd && !orderCollision && !invalidOrder;
    // The preview is exact for the current writer's canonical order keys.
    // In a draft an unoccupied earlier number may sort into an existing gap;
    // in a public book only a strictly increasing append is allowed.
    this.summary = {
      existing: existing.visible.length,
      reserved: existing.entries.length - existing.visible.length,
      selected: stats.selected,
      conflicts: stats.conflicts,
      beforeEnd, orderCollision, invalidOrder,
      invalid: stats.invalid,
      duplicates: stats.duplicates,
      oversized: stats.oversized,
      gaps: stats.gaps,
      canProject,
      total: canProject ? existing.visible.length + count : null,
    };
    this.order = null;
    if (!canProject) return;
    const newOrder = selected.subarray(0, count);
    // Sorting the projection, not the physical file or the user's selection.
    newOrder.sort((a, b) => source.range(a).number - source.range(b).number);
    this.order = new Int32Array(existing.visible.length + count);
    let a = 0;
    let b = 0;
    for (let i = 0; i < this.order.length; i++) {
      if (b === count || (a < existing.visible.length
        && existing.visible[a].orderKey < BigInt(source.range(newOrder[b]).number) * TOC_STEP)) {
        this.order[i] = ++a;
      } else {
        this.order[i] = -(newOrder[b++] + 1);
      }
    }
  }

  async page(start, size) {
    if (!this.order) return { summary: this.summary, total: null, rows: [] };
    if (!Number.isSafeInteger(start) || start < 0 || start > this.order.length
      || !Number.isSafeInteger(size) || size < 1 || size > 100) {
      throw new Error('Некорректная страница итогового оглавления.');
    }
    const rows = [];
    for (let i = start; i < Math.min(start + size, this.order.length); i++) {
      const value = this.order[i];
      if (value > 0) {
        const { number, title, state } = this.existing.visible[value - 1];
        rows.push({ position: i + 1, kind: 'existing', number, title, state });
      } else {
        const row = await this.source.row(-value - 1);
        rows.push({ position: i + 1, kind: 'new', ...row, state: 'new' });
      }
    }
    return { summary: this.summary, total: this.order.length, rows };
  }
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = { ExistingImportToc, FinalImportToc };
}
