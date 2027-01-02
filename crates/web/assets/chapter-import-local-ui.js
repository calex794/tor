'use strict';

// S023 local preview; the separate confirmation controller owns all writes.
// No source POST during preview and no legacy writer fallback.
(() => {
  const root = document.getElementById('chapter-import');
  if (!root || root.dataset.localPreview !== 'true') return;
  const byId = id => document.getElementById(id);
  const local = suffix => byId('import-local-' + suffix);
  const fileInput = byId('chapter-import-file');
  const encoding = byId('chapter-import-encoding');
  const preview = byId('chapter-import-preview');
  const confirm = byId('chapter-import-confirm');
  const formatSwitch = byId('chapter-import-format-switch');
  const status = byId('chapter-import-status');
  const fileError = local('file-error');
  const pattern = local('pattern');
  const regexOptions = local('regex-options');
  const expression = local('regex');
  const example = local('regex-example');
  const ignoreCase = local('regex-case');
  const sequence = local('regex-sequence');
  const patternStats = local('pattern-stats');
  const scanCancel = local('scan-cancel');
  const progress = local('progress');
  const editor = local('editor');
  const rows = local('rows');
  const view = local('view');
  const filter = local('filter');
  const sort = local('sort');
  const pageSize = 50;
  let generation = 0;
  let worker = null;
  let abort = null;
  let requestId = 0;
  let pending = new Map();
  let selectedFile = null;
  let offset = 0;
  let total = 0;
  let busy = false;
  let chapter = null;
  let lineNext = null;
  let splitStart = null;
  let submission;
  let resume;

  function message(text) { status.textContent = text; }

  function showFileError(text = '') {
    fileError.textContent = text;
    fileError.hidden = !text;
    if (text) message(text);
  }

  function cancelWorker() {
    generation++;
    if (abort) abort.abort();
    abort = null;
    if (worker) worker.terminate();
    worker = null;
    for (const request of pending.values()) request.reject(new Error('Проверка отменена.'));
    pending = new Map();
    busy = false;
    editor.disabled = false;
    editor.hidden = true;
    progress.hidden = true;
    scanCancel.hidden = true;
    patternStats.hidden = true;
    patternStats.textContent = '';
    rows.replaceChildren();
    closeChapter();
    confirm.disabled = true;
    if (submission) submission.setReady(false);
  }

  function newWorker() {
    const current = new Worker('/assets/chapter-import.js?part=worker-v1');
    current.onmessage = ({ data }) => {
      if (worker !== current) return;
      const request = pending.get(data.id);
      if (!request) return;
      if (data.progress) {
        if (request.progress) request.progress(data.progress);
        return;
      }
      pending.delete(data.id);
      if (data.error) request.reject(new Error(data.error));
      else request.resolve(data.result);
    };
    current.onerror = () => {
      if (worker !== current) return;
      for (const request of pending.values()) request.reject(new Error('Не удалось запустить локальный анализатор.'));
      pending.clear();
      current.terminate();
      worker = null;
    };
    worker = current;
  }

  function call(action, payload = {}, onProgress) {
    if (!worker) return Promise.reject(new Error('Проверка файла не запущена.'));
    const id = ++requestId;
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve, reject, progress: onProgress });
      try {
        worker.postMessage({ id, action, ...payload });
      } catch (error) {
        pending.delete(id);
        reject(error);
      }
    });
  }

  function syncRegex(locked = false) {
    const custom = pattern.value === 'custom';
    regexOptions.hidden = !custom;
    regexOptions.disabled = locked || !custom || Boolean(resume?.protectedSettings());
  }

  function restoreSettings(context,publishNow) {
    encoding.value = context.encoding;
    if (typeof context.pattern === 'string') pattern.value = context.pattern;
    else {
      pattern.value = 'custom';
      expression.value = context.pattern.expression;
      ignoreCase.checked = context.pattern.ignoreCase;
      sequence.checked = context.pattern.sequence;
      example.value = '';
    }
    const delayed = byId('chapter-import-delayed');
    if (delayed) delayed.checked = !publishNow;
    syncRegex();
  }

  function publishNow() {
    const delayed = byId('chapter-import-delayed');
    return Boolean(delayed && !delayed.checked);
  }

  function selectedPattern() {
    return pattern.value === 'custom'
      ? { kind:'custom', expression:expression.value, ignoreCase:ignoreCase.checked, sequence:sequence.checked }
      : pattern.value;
  }

  function showPatternStats(stats) {
    const fmt = n => n.toLocaleString('ru-RU');
    patternStats.hidden = false;
    patternStats.textContent = stats.headings
      ? 'Найдено заголовков: ' + fmt(stats.headings) + ' · Минимум: ' + fmt(stats.headingMin)
        + ' · Максимум: ' + fmt(stats.headingMax) + ' · Средний объём: '
        + fmt(Math.round(stats.headingTotal / stats.headings)) + ' символов'
      : 'Заголовки не распознаны. Измените шаблон или разделите текст вручную.';
  }

  function selectFile() {
    if (submission?.locked) return;
    syncRegex();
    cancelWorker();
    if (resume) resume.attached = false;
    submission?.setEditing(false);
    selectedFile = null;
    showFileError();
    preview.disabled = true;
    const file = fileInput.files?.[0];
    fileInput.toggleAttribute('data-file-selected', Boolean(file));
    if (!file) return message(resume?.record
      ? 'Выберите прежний TXT для восстановления разметки.' : 'Выберите TXT-файл.');
    if (!/\.txt$/i.test(file.name)) return showFileError('В локальном предпросмотре поддерживается TXT.');
    if (file.size === 0) return showFileError('Файл пуст.');
    if (file.size > 30_000_000) return showFileError('TXT больше 30 МБ.');
    selectedFile = file;
    preview.disabled = false;
    message(resume?.record ? 'Файл выбран. Проверьте совпадение исходника и разметки.'
      : 'Файл выбран. Проверьте главы.');
  }

  async function loadExisting(serial) {
    let after = null;
    do {
      if (serial !== generation) return;
      const query = new URLSearchParams({ view: 'toc', limit: '100' });
      if (after !== null) query.set('after', after);
      const response = await fetch(window.location.pathname + '?' + query, {
        credentials: 'same-origin', cache: 'no-store', signal: abort.signal,
      });
      if (response.status === 409) throw new Error('Оглавление изменилось. Проверьте главы заново.');
      if (!response.ok) throw new Error('Не удалось получить оглавление книги: ' + response.status);
      const page = await response.json();
      if (serial !== generation) return;
      const result = await call('toc-page', { after, page });
      if (serial !== generation) return;
      message('Загружено существующих номеров: ' + result.loaded);
      after = result.next;
      if (result.complete) return;
    } while (after !== null);
    throw new Error('Оглавление получено не полностью.');
  }

  function warnings(summary) {
    const messages = [];
    if (summary.conflicts) messages.push('Занятых номеров в файле: ' + summary.conflicts + '. Они исключены из импорта.');
    if (summary.duplicates) messages.push('Повторяющихся номеров среди выбранных глав: ' + summary.duplicates + '.');
    if (summary.invalid) messages.push('Глав без корректного номера или текста: ' + summary.invalid + '.');
    if (summary.oversized) messages.push('Глав больше 50 000 символов: ' + summary.oversized + '. Разделите их.');
    if (summary.beforeEnd || summary.invalidOrder) messages.push('Новые главы публичной книги должны идти после всех занятых номеров по возрастанию.');
    if (summary.orderCollision) messages.push('Конфликт позиции в оглавлении. Измените номер новой главы.');
    if (summary.gaps) messages.push('Пропуски в нумерации выбранных глав: ' + summary.gaps + '.');
    local('warnings').textContent = messages.join(' ');
    local('warnings').hidden = messages.length === 0;
  }

  function cell(tr, value) {
    const td = document.createElement('td');
    if (typeof value === 'string') td.textContent = value;
    else if (value) td.append(value);
    tr.append(td);
    return td;
  }

  function button(label, action) {
    const node = document.createElement('button');
    node.type = 'button';
    node.className = 'ui-button ui-button--ghost ui-button--small';
    node.textContent = label;
    node.addEventListener('click', action);
    return node;
  }

  function field(type, value, label) {
    const node = document.createElement('input');
    node.type = type;
    node.value = value;
    node.setAttribute('aria-label', label);
    if (type !== 'checkbox') node.className = 'import-local-input';
    return node;
  }

  const labels = {
    published: 'Опубликована',
    awaiting_approval: 'Ожидает одобрения книги',
    delayed: 'В отложке',
    unavailable: 'Недоступна',
    new: 'Новая',
  };

  function renderRow(row, editable) {
    const tr = document.createElement('tr');
    tr.dataset.number = row.number ?? '';
    tr.dataset.kind = row.kind || 'source';
    if (row.start !== undefined) tr.dataset.start = row.start;
    const number = row.number === null ? '' : String(row.number);
    if (editable) {
      const checked = field('checkbox', '', 'Выбрать главу ' + (number || row.index + 1));
      checked.checked = row.selected;
      checked.disabled = row.conflict;
      checked.addEventListener('change', () => mutate('edit', { start: row.start, patch: { selected: checked.checked } }));
      cell(tr, checked);
      const num = field('number', number, 'Номер главы ' + (number || row.index + 1));
      num.min = '1';
      num.max = '1000000';
      num.addEventListener('change', () => mutate('edit', {
        start: row.start, patch: { number: num.value === '' ? null : Number(num.value) },
      }));
      cell(tr, num);
      const title = field('text', row.title, 'Название главы ' + (number || row.index + 1));
      title.maxLength = 200;
      title.addEventListener('change', () => mutate('edit', { start: row.start, patch: { title: title.value } }));
      cell(tr, title);
    } else {
      cell(tr, '—');
      cell(tr, number || '—');
      cell(tr, row.title || '—');
    }
    cell(tr, row.characters === undefined ? '—' : row.characters.toLocaleString('ru-RU'));
    const state = editable
      ? (row.conflict ? 'Конфликт' : row.selected ? 'Новая' : 'Исключена')
      : labels[row.state] || 'Недоступна';
    cell(tr, state + (row.oversized ? ' · превышен размер' : ''));
    const actions = document.createElement('div');
    actions.className = 'import-local-row-actions';
    if (row.start !== undefined) {
      actions.append(button('Текст', () => operate(() => openChapter(row))));
      if (editable && row.index > 0) actions.append(button('Объединить', () => mutate('merge', { start: row.start })));
    }
    cell(tr, actions);
    return tr;
  }

  async function render() {
    const final = await call('combined-page', { start: 0, size: 1 });
    const summary = final.summary;
    local('summary').textContent = 'Существующие: ' + summary.existing + ' · Добавятся: ' + summary.selected
      + ' · Итого: ' + (summary.total === null ? '—' : summary.total);
    warnings(summary);
    if (!summary.canProject && view.value === 'combined') {
      view.value = 'source';
      offset = 0;
    }
    const editable = view.value === 'source';
    filter.disabled = !editable;
    sort.disabled = !editable;
    local('renumber-apply').disabled = !summary.selected;
    const action = editable ? 'page' : 'combined-page';
    const options = editable ? { filter: filter.value, sort: sort.value } : {};
    // Mutations can shrink a filtered result. Clamp against a fresh first
    // page before requesting the previous offset.
    const first = await call(action, { start: 0, size: pageSize, ...options });
    total = first.total ?? 0;
    if (offset >= total) offset = Math.max(0, Math.floor((total - 1) / pageSize) * pageSize);
    const page = offset ? await call(action, { start: offset, size: pageSize, ...options }) : first;
    const fragment = document.createDocumentFragment();
    for (const row of page.rows) fragment.append(renderRow(row, editable));
    rows.replaceChildren(fragment);
    local('page-label').textContent = total ? (offset + 1) + '–' + Math.min(offset + pageSize, total) + ' из ' + total : 'Нет глав';
    local('prev').disabled = offset === 0;
    local('next').disabled = offset + pageSize >= total;
    submission.setReady(summary.canProject && summary.selected > 0 && !summary.oversized);
  }

  async function operate(action) {
    if (busy || !worker || submission.locked || resume.record?.approval) return;
    const serial = generation;
    busy = true;
    submission.setEditing(true);
    submission.lock(true);
    try {
      await action();
    } catch (error) {
      if (serial === generation) message(error.message);
    } finally {
      if (serial === generation) {
        busy = false;
        submission.lock(false);
        submission.setEditing(false);
      }
    }
  }

  function mutate(action, payload = {}) {
    return operate(async () => {
      closeChapter();
      try {
        const result = await call(action, payload);
        await resume.append(result.operation,publishNow());
      } finally {
        await render();
      }
    });
  }

  function closeChapter() {
    chapter = null;
    lineNext = null;
    splitStart = null;
    local('chapter').hidden = true;
    local('split').hidden = true;
    local('lines').replaceChildren();
  }

  async function loadLines(cursor) {
    const page = await call('lines', { start: chapter.start, cursor, limit: 40 });
    const fragment = document.createDocumentFragment();
    for (const line of page.rows) {
      const li = document.createElement('li');
      const text = document.createElement('span');
      text.textContent = line.text + (line.truncated ? '…' : '');
      li.append(text);
      if (line.start > chapter.bodyStart) {
        li.append(button('Разделить здесь', () => {
          splitStart = line.start;
          local('split-line').textContent = line.text + (line.truncated ? '…' : '');
          local('split-number').value = chapter.number && chapter.number < 1000000 ? chapter.number + 1 : '';
          local('split-title').value = local('split-number').value ? 'Глава ' + local('split-number').value : '';
          local('heading-line').checked = false;
          local('split').hidden = false;
        }));
      }
      fragment.append(li);
    }
    local('lines').replaceChildren(fragment);
    lineNext = page.next;
    local('next-line').disabled = lineNext === null;
  }

  async function openChapter(row) {
    chapter = row;
    local('chapter-title').textContent = row.title;
    local('split').hidden = true;
    local('chapter').hidden = false;
    await loadLines(undefined);
  }

  async function scan() {
    if (!selectedFile || submission.locked || submission.stopping || submission.editing) return;
    cancelWorker();
    showFileError();
    const serial = generation;
    preview.disabled = true;
    busy = true;
    submission.setEditing(true);
    abort = new AbortController();
    scanCancel.hidden = false;
    try {
      newWorker();
      progress.value = 0;
      progress.hidden = false;
      message('Проверяем главы в браузере…');
      const scanned = await call('scan', {
        file: selectedFile, encoding: encoding.value, pattern: selectedPattern(),
      }, update => {
        if (serial === generation) progress.value = update.bytes / update.total;
      });
      if (serial !== generation) return;
      progress.hidden = true;
      showPatternStats(scanned);
      await loadExisting(serial);
      if (serial !== generation) return;
      const context = await call('resume-context',{book:root.dataset.bookId});
      if (serial !== generation) return;
      // Serialize the short metadata transaction with file/reset controls.
      submission.lock(true);
      try {
        await resume.attach(context,call,publishNow(),()=>serial===generation);
      } finally {
        if (serial===generation) submission.lock(false);
      }
      if (serial !== generation) return;
      offset = 0;
      view.value = scanned.headings ? 'combined' : 'source';
      filter.value = 'all';
      sort.value = 'source';
      await render();
      if (serial !== generation) return;
      editor.hidden = false;
      editor.disabled = Boolean(resume.record?.approval);
      message(scanned.headings
        ? 'Предварительный просмотр готов. Текст остался на вашем устройстве.'
        : 'Заголовки не найдены. Проверьте шаблон или отредактируйте границы вручную.');
    } catch (error) {
      if (serial === generation) {
        cancelWorker();
        submission.setEditing(false);
        showFileError('Не удалось проверить файл: ' + error.message);
        preview.disabled = !selectedFile;
      }
    } finally {
      if (serial === generation) {
        busy = false;
        submission.setEditing(false);
        progress.hidden = true;
        scanCancel.hidden = true;
        preview.disabled = submission.locked || !selectedFile;
      }
    }
  }

  for (const control of [fileInput, encoding, pattern, ignoreCase, sequence]) {
    control.addEventListener('change', selectFile);
  }
  expression.addEventListener('input', () => {
    example.value = '';
    selectFile();
  });
  example.addEventListener('change', () => {
    if (!example.value) return;
    expression.value = example.value;
    sequence.checked = example.selectedOptions[0]?.dataset.sequence === 'true';
    selectFile();
  });
  scanCancel.addEventListener('click', () => {
    if (submission.locked) return;
    selectFile();
    message('Проверка остановлена. Исходный файл не изменён.');
  });
  preview.addEventListener('click', scan);
  for (const control of [view, filter, sort]) control.addEventListener('change', () => operate(async () => {
    offset = 0;
    closeChapter();
    await render();
  }));
  local('prev').addEventListener('click', () => operate(async () => {
    offset = Math.max(0, offset - pageSize);
    closeChapter();
    await render();
  }));
  local('next').addEventListener('click', () => operate(async () => {
    if (offset + pageSize < total) offset += pageSize;
    closeChapter();
    await render();
  }));
  local('renumber-apply').addEventListener('click', () => mutate('renumber', { first: Number(local('renumber').value) }));
  local('undo').addEventListener('click', () => mutate('undo'));
  local('close').addEventListener('click', closeChapter);
  local('first-line').addEventListener('click', () => operate(() => loadLines(undefined)));
  local('next-line').addEventListener('click', () => operate(() => loadLines(lineNext)));
  local('split-apply').addEventListener('click', () => {
    if (!chapter || splitStart === null) return;
    mutate('split', {
      parentStart: chapter.start, start: splitStart, number: Number(local('split-number').value),
      title: local('split-title').value, useLineAsHeading: local('heading-line').checked,
    });
  });
  const delayed = byId('chapter-import-delayed');
  resume = new LocalImportResume({
    root,notice:local('resume-notice'),reset:local('resume-reset'),settings:restoreSettings,
    resetPreview:selectFile,message,
  });
  submission = new LocalImportSubmission({
    root,call,message,progress,confirm,delayed,resume,
    queueNotice:byId('chapter-import-queue-notice'),
    cancel:byId('chapter-import-cancel'),restart:byId('chapter-import-restart'),
    lock(locked) {
      fileInput.disabled = locked;
      if (formatSwitch) formatSwitch.setAttribute('aria-disabled',String(locked));
      encoding.disabled = locked || resume.protectedSettings();
      pattern.disabled = encoding.disabled;
      if (delayed) delayed.disabled = locked || Boolean(resume.record?.approval);
      syncRegex(locked);
      scanCancel.hidden = true;
      preview.disabled = locked || !selectedFile;
      editor.disabled = locked || Boolean(resume.record?.approval);
    },
  });
  if (formatSwitch) formatSwitch.addEventListener('click',event => {
    if (submission.locked || submission.editing || busy || resume.record?.approval || resume.record?.edits.length || resume.corrupt || resume.dirty) {
      event.preventDefault();
      message('Завершите или отмените загрузку либо сбросьте локальные правки перед сменой формата.');
    }
  });
  resume.onChange = () => {
    encoding.disabled = submission.locked || resume.protectedSettings();
    pattern.disabled = encoding.disabled;
    if (delayed) delayed.disabled = submission.locked || Boolean(resume.record?.approval);
    syncRegex(submission.locked);
    submission.sync();
  };
  if (delayed) delayed.addEventListener('change',()=>operate(()=>resume.changePublication(publishNow())));
  local('resume-reset').addEventListener('click',async () => {
    if (submission.locked || submission.editing || busy) return;
    if (resume.record?.edits.length && !window.confirm('Удалить сохранённые локальные правки?')) return;
    submission.setEditing(true);
    submission.lock(true);
    try { await resume.resetLocal(); }
    catch (error) { message(error.message); }
    finally { submission.lock(false); submission.setEditing(false); }
  });
  window.addEventListener('pagehide', () => { submission.stop(); cancelWorker(); });
  // Load durable metadata before allowing file changes or probing the queue.
  submission.setEditing(true);
  fileInput.disabled = true;
  resume.load().then(() => submission.restore()).finally(() => {
    if (!submission.locked) {
      fileInput.disabled = false;
      submission.lock(false);
      selectFile();
    }
    submission.setEditing(false);
  });
})();
