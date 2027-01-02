'use strict';

// Two bounded passes over selected records. Prepare an immutable manifest
// without keeping the parts, then regenerate exactly those parts on demand.
// Worker has no network access; the main page owns all authorized requests.
const importPrepareDeps = typeof module !== 'undefined' && module.exports
  ? { ...require('./chapter-import-fingerprint.js'), ...require('./chapter-import-selection.js') }
  : { ImportSha256, ImportContentFingerprint, importHex, SelectedChapterStream };

class PreparedImport {
  constructor(source, summary, header, book, publishNow, partBytes) {
    this.source = source;
    this.summary = summary;
    this.header = header;
    this.book = book;
    this.publishNow = Boolean(publishNow && header.publicBook);
    this.partBytes = partBytes;
    this.manifest = null;
    this.stream = null;
    this.nextIndex = 0;
  }

  newStream() {
    return new importPrepareDeps.SelectedChapterStream(this.source, this.summary, this.partBytes);
  }

  async prepare(progress = () => {}) {
    const stream = this.newStream();
    const fingerprint = new importPrepareDeps.ImportContentFingerprint(this.book, this.summary.selected,
      this.header.publicBook, this.publishNow);
    const parts = [];
    let part;
    while ((part = await stream.next()) !== null) {
      fingerprint.updatePart(part.bytes, part.count);
      parts.push({
        bytes: part.bytes.byteLength,
        chapters: part.count,
        sha256: importPrepareDeps.importHex(new importPrepareDeps.ImportSha256().update(part.bytes).digest()),
      });
      progress(part.written, part.total);
    }
    this.manifest = {
      fingerprint: fingerprint.digest(),
      reviewed_digest: this.header.digest,
      reviewed_revision: String(this.header.revision),
      reviewed_highest: this.header.highest,
      public_book: this.header.publicBook,
      reader_visible_book: this.header.readerVisibleBook,
      publish_now: this.publishNow,
      parts,
    };
    this.restart();
    return this.manifest;
  }

  restart() {
    if (!this.manifest) throw new Error('Подготовьте подтверждение импорта.');
    this.stream = this.newStream();
    this.nextIndex = 0;
  }

  async next(skip = false) {
    if (!this.stream) throw new Error('Подготовьте подтверждение импорта.');
    const part = await this.stream.next();
    if (!part) {
      if (this.nextIndex !== this.manifest.parts.length) throw new Error('Состав импорта изменился.');
      return null;
    }
    const expected = this.manifest.parts[this.nextIndex++];
    if (!expected || expected.bytes !== part.bytes.byteLength || expected.chapters !== part.count
      || expected.sha256 !== importPrepareDeps.importHex(new importPrepareDeps.ImportSha256().update(part.bytes).digest())) {
      throw new Error('Выбранный текст изменился. Подтвердите импорт заново.');
    }
    if (skip) {
      const { bytes, ...metadata } = part;
      return metadata;
    }
    return part;
  }
}

if (typeof module !== 'undefined' && module.exports) module.exports = { PreparedImport };
