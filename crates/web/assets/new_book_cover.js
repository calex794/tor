// An unsaved book owns only a browser File/Blob, never a server cover slot.
// After the existing idempotent native creation command succeeds, submit the
// selected bytes to the existing owner-only multipart cover route.
(() => {
  'use strict';
  const picker = document.getElementById('new-book-cover-picker');
  const form = document.getElementById('new-book-form');
  const status = document.getElementById('new-book-create-status');
  const message = document.getElementById('new-book-create-message');
  const createdLink = document.getElementById('new-book-created-link');
  if (!picker || !form || !status || !message || !createdLink) return;
  const input = document.getElementById('new-book-cover-file');
  const image = document.getElementById('new-book-cover-image');
  const placeholder = document.getElementById('new-book-cover-placeholder');
  const clear = document.getElementById('new-book-cover-clear');
  const feedback = document.getElementById('new-book-cover-feedback');
  if (!input || !image || !placeholder || !clear || !feedback) return;
  const maxBytes = 8 * 1024 * 1024;
  const types = new Set(['image/jpeg', 'image/png', 'image/webp']);
  let selected = null, preview = null, saving = false, createdPath = null;
  function release() {
    if (preview) URL.revokeObjectURL(preview);
    preview = null;
  }
  function choose(file, source) {
    if (!file || !types.has(file.type) || !file.size || file.size > maxBytes) {
      feedback.textContent = 'JPG, PNG или WebP, до 8 МиБ.';
      return false;
    }
    release();
    selected = file;
    preview = URL.createObjectURL(file);
    image.src = preview;
    image.hidden = false;
    placeholder.hidden = true;
    clear.hidden = false;
    picker.dataset.coverSelected = source;
    feedback.textContent = source === 'import' ? 'Из Rulate' : 'Выбран файл';
    return true;
  }
  function reset() {
    release();
    selected = null;
    input.value = '';
    image.removeAttribute('src');
    image.hidden = true;
    placeholder.hidden = false;
    clear.hidden = true;
    delete picker.dataset.coverSelected;
    feedback.textContent = '';
  }
  input.addEventListener('change', () => {
    if (saving || !input.files?.length) return;
    if (!choose(input.files[0], 'manual')) input.value = '';
  });
  clear.addEventListener('click', () => { if (!saving) reset(); });
  image.addEventListener('error', () => {
    if (!selected || image.src !== preview || saving) return;
    reset();
    feedback.textContent = 'Не удалось открыть изображение. Выберите другой файл.';
  });
  picker.addEventListener('new-book:cover-preview', event => {
    if (selected || saving) return;
    const value = event.detail;
    if (!value || !types.has(value.mime) || typeof value.base64 !== 'string' ||
        value.base64.length > Math.ceil(maxBytes / 3) * 4) return;
    try {
      const binary = atob(value.base64);
      if (!binary.length || binary.length > maxBytes) return;
      const bytes = Uint8Array.from(binary, char => char.charCodeAt(0));
      const extension = value.mime === 'image/jpeg' ? 'jpg' : value.mime.split('/')[1];
      choose(new File([bytes], 'rulate-cover.' + extension, { type: value.mime }), 'import');
    } catch { feedback.textContent = 'Не удалось открыть обложку. Выберите файл.'; }
  });
  window.addEventListener('pagehide', event => { if (!event.persisted) release(); });
  function show(text) {
    status.hidden = false;
    message.textContent = text;
  }
  function failCreation(code) {
    show(code === 409
      ? 'Книга не создана: совпадение названия или источника. Проверьте каталог и введённые данные.'
      : 'Не удалось подтвердить создание книги. Данные сохранены в форме; проверьте соединение и повторите.');
  }
  function coverFailure() {
    createdLink.href = createdPath + '/settings?tab=main#bp-cover';
    createdLink.hidden = false;
    show('Книга создана. Не удалось подтвердить загрузку обложки. Откройте настройки, чтобы проверить её статус.');
  }
  form.addEventListener('submit', async event => {
    if (saving || createdPath) {
      event.preventDefault();
      return;
    }
    if (!selected) return; // Normal HTML submission remains unchanged.
    event.preventDefault();
    saving = true;
    const file = selected;
    const body = new URLSearchParams(new FormData(form));
    const controls = [...form.elements].filter(control => !control.disabled);
    for (const control of controls) control.disabled = true;
    input.disabled = clear.disabled = true;
    const importer = document.getElementById('book-metadata-import');
    if (importer) importer.inert = true;
    form.setAttribute('aria-busy', 'true');
    show('Создаём книгу…');
    try {
      const response = await fetch(form.action, {
        method: 'POST', credentials: 'same-origin', body, cache: 'no-store',
      });
      const result = new URL(response.url);
      const book = result.pathname.match(/^\/(?:me\/)?books\/([1-9][0-9]*)$/);
      if (!response.ok || !response.redirected || result.origin !== location.origin || !book) {
        failCreation(response.status);
        return;
      }
      // The public canonical URL identifies the book; upload and settings
      // retain their separate owner-only routes and CSRF checks.
      createdPath = '/me/books/' + book[1];
      const canonicalPath = '/books/' + book[1];
      show('Книга создана. Загружаем обложку…');
      const upload = new FormData();
      upload.append('csrf_token', body.get('csrf_token'));
      upload.append('cover', file, file.name);
      const uploaded = await fetch(createdPath + '/cover', {
        method: 'POST', credentials: 'same-origin', body: upload, cache: 'no-store',
      });
      const destination = new URL(uploaded.url);
      if (uploaded.ok && uploaded.redirected && destination.origin === location.origin &&
          destination.pathname === createdPath + '/settings' &&
          !destination.searchParams.has('cover_error') && !destination.searchParams.has('rulate_error')) {
        location.assign(canonicalPath);
        return;
      }
      coverFailure();
    } catch {
      if (createdPath) coverFailure();
      else failCreation(0);
    } finally {
      saving = false;
      form.removeAttribute('aria-busy');
      if (!createdPath) {
        for (const control of controls) control.disabled = false;
        input.disabled = clear.disabled = false;
        if (importer) importer.inert = false;
      }
    }
  });
  picker.hidden = false;
  const tools = picker.closest('#new-book-import-tools');
  if (tools) tools.hidden = false;
})();
