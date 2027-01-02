'use strict';

// Loaded together with the local scanner and TOC model by the worker asset.
// Network access is deliberately absent; the main page obtains owner metadata.
let index = null;
let existing = new ExistingImportToc();
let combined = null;
let selectedStream = null;
let preparedImport = null;
let queue = Promise.resolve();

self.onmessage = ({ data }) => {
  queue = queue.then(async () => {
    const { id, action } = data;
    if (action === 'scan') {
      index = null;
      existing = new ExistingImportToc();
      combined = null;
      selectedStream = null;
      preparedImport = null;
      index = await scanSource(data.file, data.encoding, data.pattern, (bytes, total) => {
        self.postMessage({ id, progress: { bytes, total } });
      });
      return index.stats();
    }
    if (!index) throw new Error('Сначала выберите файл.');
    if (action === 'export-cancel') {
      selectedStream = null;
      preparedImport = null;
      return null;
    }
    if (action === 'prepare-confirmation') {
      if (!combined) combined = new FinalImportToc(existing, index);
      if (preparedImport || selectedStream) throw new Error('Выбор уже зафиксирован.');
      const header = { ...existing.header, digest: reviewedImportTocDigest(data.book, existing.entries) };
      preparedImport = new PreparedImport(index, combined.summary, header, data.book, data.publishNow);
      try {
        return await preparedImport.prepare((written, total) => {
          self.postMessage({ id, progress: { written, total } });
        });
      } catch (error) {
        preparedImport = null;
        throw error;
      }
    }
    if (action === 'confirmation-restart') {
      if (!preparedImport) throw new Error('Нет подтверждения импорта.');
      preparedImport.restart();
      return null;
    }
    if (action === 'confirmation-next') {
      if (!preparedImport) throw new Error('Нет подтверждения импорта.');
      return preparedImport.next(data.skip === true);
    }
    if (preparedImport) throw new Error('Выбранные главы зафиксированы для отправки.');
    if (action === 'export-begin') {
      if (!combined) combined = new FinalImportToc(existing, index);
      selectedStream = new SelectedChapterStream(index, combined.summary);
      return { selected: selectedStream.expected };
    }
    if (action === 'export-next') {
      if (!selectedStream) throw new Error('Подтвердите выбранные главы.');
      return selectedStream.next();
    }
    if (selectedStream) throw new Error('Выбранные главы зафиксированы для отправки.');
    if (action === 'toc-reset') {
      existing = new ExistingImportToc();
      combined = null;
      index.setOccupied([]);
      return { loaded: 0, visible: 0, complete: false, next: null };
    }
    if (action === 'toc-page') {
      const progress = existing.accept(data.after, data.page);
      combined = null;
      if (progress.complete) existing.bind(index);
      return { ...progress, source: index.stats() };
    }
    if (action === 'combined-page') {
      if (!combined) combined = new FinalImportToc(existing, index);
      return combined.page(data.start, data.size);
    }
    if (action === 'page') return index.page(data.start, data.size, data.filter, data.sort, data.descending);
    if (action === 'lines') return index.lines(data.start, data.cursor, data.limit);
    if (action === 'preview') return index.body(index.byStart(data.start));
    if (action === 'chapter') {
      if (!existing.complete) throw new Error('Существующее оглавление ещё не загружено.');
      const position = index.byStart(data.start);
      const row = await index.row(position);
      if (!row.selected || row.number === null) throw new Error('Глава не выбрана или номер неверен.');
      return { number: row.number, title: row.title, ...(await index.body(position, false)) };
    }
    combined = null;
    if (action === 'edit') index.edit(data.start, data.patch);
    else if (action === 'renumber') index.renumber(data.first);
    else if (action === 'merge') index.merge(data.start);
    else if (action === 'undo') index.undo();
    else if (action === 'split') {
      await index.split(data.parentStart, data.start, data.number, data.title, data.useLineAsHeading);
    } else throw new Error('Неизвестная операция.');
    return index.stats();
  }).then(result => {
    if ((data.action === 'export-next' || data.action === 'confirmation-next') && result?.bytes) {
      self.postMessage({ id: data.id, result }, [result.bytes.buffer]);
    } else {
      self.postMessage({ id: data.id, result });
    }
  })
    .catch(error => self.postMessage({ id: data.id, error: String(error.message || error) }));
};
