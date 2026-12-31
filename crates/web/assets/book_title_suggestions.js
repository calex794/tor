(() => {
  'use strict';
  const form = document.querySelector('form[action="/me/books"]');
  const output = document.getElementById('book-title-suggestions');
  if (!form || !output) return;
  const fields = ['title', 'original_title', 'alt_title_1', 'alt_title_2', 'alt_title_3'];
  let timer, controller, generation = 0;
  let lastQuery;
  const update = () => {
    const values = fields.map(name => form.elements.namedItem(name)?.value.trim() || '');
    const language = form.elements.namedItem('target_language').value;
    // Blur can fire change between pointerdown and click on the submit button.
    // Keep the suggestions in place when input already handled this value.
    const query = JSON.stringify([language, ...values]);
    if (query === lastQuery) return;
    lastQuery = query;
    clearTimeout(timer);
    if (controller) controller.abort();
    const current = ++generation;
    output.replaceChildren();
    if (!values.some(value => Array.from(value).length >= 3)) return;
    timer = setTimeout(async () => {
      controller = new AbortController();
      const params = new URLSearchParams({ language });
      ['title', 'original', 'alt1', 'alt2', 'alt3'].forEach((key, index) => params.set(key, values[index]));
      try {
        const response = await fetch('/me/books/title-suggestions?' + params, {
          credentials: 'same-origin', signal: controller.signal, cache: 'no-store',
        });
        if (!response.ok || current !== generation) return;
        const data = await response.json();
        if (current !== generation || !Array.isArray(data.items)) return;
        const paragraph = document.createElement('p');
        paragraph.textContent = data.items.length
          ? 'В каталоге есть похожие книги. Проверьте их перед регистрацией:'
          : 'В открытом каталоге похожих названий не найдено.';
        output.append(paragraph);
        const list = document.createElement('ul');
        for (const item of data.items.slice(0, 6)) {
          if (!/^[1-9][0-9]*$/.test(String(item.id))) continue;
          const link = document.createElement('a');
          link.href = '/books/' + item.id;
          link.textContent = item.title;
          const row = document.createElement('li');
          row.append(link);
          list.append(row);
        }
        output.append(list);
      } catch (error) {
        if (error.name !== 'AbortError' && current === generation) {
          output.textContent = 'Проверка названий сейчас недоступна. Книгу всё равно можно отправить.';
        }
      }
    }, 400);
  };
  for (const name of [...fields, 'target_language']) {
    form.elements.namedItem(name)?.addEventListener('input', update);
    form.elements.namedItem(name)?.addEventListener('change', update);
  }

  form.addEventListener('reset', () => {
    lastQuery = undefined;
    clearTimeout(timer);
    if (controller) controller.abort();
    generation++;
    output.replaceChildren();
  });

  // The same bounded public-only suggestion endpoint powers explicit
  // related-book selection. Searching never writes a link or submits.
  const relatedQuery = document.getElementById('related-title-search');
  const relatedLanguage = document.getElementById('related-language-search');
  const relatedButton = document.getElementById('related-search-button');
  const relatedOutput = document.getElementById('related-search-results');
  const relatedIds = form.elements.namedItem('related_book_ids');
  if (!relatedQuery || !relatedLanguage || !relatedButton || !relatedOutput || !relatedIds) return;
  let relatedGeneration = 0, relatedController;
  const searchRelated = async () => {
    const current = ++relatedGeneration;
    if (relatedController) relatedController.abort();
    relatedOutput.replaceChildren();
    const term = relatedQuery.value.trim();
    if (Array.from(term).length < 3) {
      relatedOutput.textContent = 'Введите хотя бы три символа названия.';
      return;
    }
    const language = relatedLanguage.value.trim() || form.elements.namedItem('target_language').value;
    relatedController = new AbortController();
    const params = new URLSearchParams({ language, title: term });
    relatedOutput.textContent = 'Поиск…';
    try {
      const response = await fetch('/me/books/title-suggestions?' + params, {
        credentials: 'same-origin', signal: relatedController.signal, cache: 'no-store',
      });
      if (current !== relatedGeneration) return;
      if (!response.ok) throw new Error('search failed');
      const data = await response.json();
      if (current !== relatedGeneration || !Array.isArray(data.items)) return;
      relatedOutput.replaceChildren();
      if (!data.items.length) {
        relatedOutput.textContent = 'Публичные книги с похожим названием не найдены.';
        return;
      }
      const list = document.createElement('ul');
      for (const item of data.items.slice(0, 6)) {
        if (!Number.isSafeInteger(item.id) || item.id <= 0) continue;
        const id = String(item.id);
        const row = document.createElement('li');
        const link = document.createElement('a');
        link.href = '/books/' + id;
        link.textContent = item.title + ' (' + item.language + ', №' + id + ')';
        link.target = '_blank';
        link.rel = 'noopener noreferrer';
        const choose = document.createElement('button');
        choose.type = 'button';
        choose.className = 'ui-button ui-button--ghost ui-button--small';
        choose.textContent = 'Добавить';
        choose.addEventListener('click', () => {
          const values = relatedIds.value.split(',').map(value => value.trim()).filter(Boolean);
          if (values.includes(id)) {
            relatedIds.value = values.filter(value => value !== id).join(', ');
            choose.textContent = 'Добавить';
            return;
          }
          if (values.length >= 20) {
            choose.textContent = 'Достигнут лимит';
            return;
          }
          relatedIds.value = [...values, id].join(', ');
          choose.textContent = 'Убрать';
        });
        if (relatedIds.value.split(',').map(value => value.trim()).includes(id)) {
          choose.textContent = 'Убрать';
        }
        row.append(link, document.createTextNode(' '), choose);
        list.append(row);
      }
      relatedOutput.append(list);
    } catch (error) {
      if (error.name !== 'AbortError' && current === relatedGeneration) {
        relatedOutput.textContent = 'Поиск недоступен. Можно указать номера книг вручную.';
      }
    }
  };
  relatedButton.addEventListener('click', searchRelated);
  relatedQuery.addEventListener('keydown', event => {
    if (event.key === 'Enter') {
      event.preventDefault();
      searchRelated();
    }
  });
  for (const input of [relatedQuery, relatedLanguage, form.elements.namedItem('target_language')]) {
    input.addEventListener('input', () => {
      ++relatedGeneration;
      if (relatedController) relatedController.abort();
      relatedOutput.replaceChildren();
    });
  }
})();


// S019 metadata preview: independent of title suggestions and manual submit.
(() => {
  'use strict';
  const panel = document.getElementById('book-metadata-import');
  const form = document.querySelector('form[action="/me/books"]');
  if (!panel || !form) return;
  const url = document.getElementById('book-metadata-url');
  const button = document.getElementById('book-metadata-fetch');
  const status = document.getElementById('book-metadata-status');
  const candidates = document.getElementById('book-metadata-candidates');
  const field = name => form.elements.namedItem(name);
  if (!url || !button || !status || !candidates || !field('csrf_token')) return;
  panel.hidden = false;
  const tools = panel.closest('#new-book-import-tools');
  if (tools) tools.hidden = false;
  const coverPicker = document.getElementById('new-book-cover-picker');
  let generation = 0;
  let pending;
  let appliedSource;
  const setField = (control, value) => {
    control.value = value;
    control.dispatchEvent(new Event('input', { bubbles: true }));
  };
  const paragraph = (parent, value) => {
    const node = document.createElement('p');
    node.textContent = value;
    parent.append(node);
    return node;
  };
  const offer = (name, value, label) => {
    const control = field(name);
    if (!control || typeof value !== 'string' || !value.trim()) return;
    if (!control.value.trim() && (control.maxLength < 0 || value.length <= control.maxLength)) {
      setField(control, value);
      return;
    }
    if (control.value === value) return;
    paragraph(candidates, label + ': поле уже заполнено или превышен лимит. Исходное значение:');
    const original = document.createElement('textarea');
    original.className = 'ui-textarea';
    original.readOnly = true;
    original.rows = 3;
    original.setAttribute('aria-label', label + ' — исходное значение');
    original.value = value;
    candidates.append(original);
  };
  const validLabel = value => typeof value === 'string' && value.trim() !== ''
    && Array.from(value.trim().toLowerCase().replace(/\s+/g, ' ')).length <= 200 && !/[\u0000-\u001f\u007f,]/.test(value);
  const mergedLabels = (original, selected) => {
    const all = [...(original.trim() ? original.split(',').map(s => s.trim()) : []), ...selected];
    if (!all.every(validLabel)) return null;
    const result = [];
    const seen = new Set();
    for (const value of all) {
      const key = value.toLowerCase().replace(/\s+/g, ' ');
      if (!seen.has(key)) {
        seen.add(key);
        result.push(value);
      }
    }
    const joined = result.join(', ');
    return result.length <= 16 && joined.length <= 3232 ? joined : null;
  };
  const taxonomy = (name, values, label) => {
    const control = field(name);
    if (!control || !Array.isArray(values) || !values.length) return;
    if (values.length > 128 || !values.every(value => typeof value === 'string')) return;
    const full = mergedLabels('', values);
    if (!control.value.trim() && full !== null) {
      setField(control, full);
      return;
    }
    const group = document.createElement('fieldset');
    group.className = 'author-editor__panel';
    group.id = 'book-metadata-select-' + name;
    const legend = document.createElement('legend');
    legend.textContent = label + ' — найдено ' + values.length;
    group.append(legend);
    paragraph(group, 'Выберите подходящие значения. Лимит TOR: 16, до 200 символов каждое.');
    const checks = [];
    for (const value of values) {
      const row = document.createElement('label');
      row.className = 'author-editor__check';
      const check = document.createElement('input');
      check.type = 'checkbox';
      check.value = value;
      check.disabled = !validLabel(value);
      row.append(check, document.createTextNode(' ' + value
        + (check.disabled ? ' (нужен короткий вариант вручную)' : '')));
      checks.push(check);
      group.append(row);
    }
    const message = paragraph(group, '');
    message.setAttribute('role', 'status');
    const apply = document.createElement('button');
    apply.type = 'button';
    apply.className = 'ui-button ui-button--secondary';
    apply.textContent = 'Добавить выбранные';
    apply.addEventListener('click', () => {
      const selected = checks.filter(check => check.checked && !check.disabled).map(check => check.value);
      if (!selected.length) {
        message.textContent = 'Выберите хотя бы одно значение.';
        return;
      }
      const merged = mergedLabels(control.value, selected);
      if (merged === null) {
        message.textContent = 'Не помещается в поле. Измените выбор или существующие значения.';
        return;
      }
      setField(control, merged);
      message.textContent = 'Значения добавлены в форму.';
    });
    group.append(apply);
    candidates.append(group);
  };
  // alternateName is not language-tagged. Recognize conservative script
  // candidates; preserve uncertain names in the generic alternative slot.
  const offerAlternate = value => {
    if (typeof value !== 'string' || !value.trim()) return;
    const letters = Array.from(value).filter(ch => /\p{L}/u.test(ch));
    const language = field('original_language')?.value;
    if (letters.length && letters.every(ch => /[A-Za-z]/.test(ch))) {
      offer('alt_title_1', value, 'Английское название');
    } else if (letters.length && (
      (language === 'zh' && letters.every(ch => /\p{Script=Han}/u.test(ch))) ||
      (language === 'ja' && letters.every(ch => /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u.test(ch))) ||
      (language === 'ko' && letters.every(ch => /[\p{Script=Han}\p{Script=Hangul}]/u.test(ch)))
    )) {
      offer('original_title', value, 'Оригинальное название');
    } else {
      offer('alt_title_2', value, 'Дополнительное название');
    }
  };
  const applyPreview = data => {
    if (!data || typeof data.title !== 'string' || !data.title.trim()
      || !/^https:\/\/tl\.rulate\.ru\/book\/[1-9][0-9]*$/.test(data.translation_url)) {
      throw new Error('invalid preview');
    }
    if (appliedSource && appliedSource !== data.translation_url) {
      return false;
    }
    offer('title', data.title, 'Название');
    offerAlternate(data.alternate_title);
    offer('description', data.description, 'Описание');
    taxonomy('genres', data.genres, 'Жанры');
    taxonomy('tags', data.tags, 'Теги');
    taxonomy('fandoms', data.fandoms, 'Фэндомы');
    const links = [field('extra_source_1'), field('extra_source_2')].filter(Boolean);
    if (!links.some(control => control.value === data.translation_url)) {
      const empty = links.find(control => !control.value.trim());
      if (empty) setField(empty, data.translation_url);
      else paragraph(candidates, 'Дополнительные ссылки заняты: ' + data.translation_url);
    }
    if (data.cover_available) {
      if (coverPicker) {
        if (!coverPicker.dataset.coverSelected && data.cover_preview) {
          coverPicker.dispatchEvent(new CustomEvent('new-book:cover-preview', { detail: data.cover_preview }));
        }
        paragraph(candidates, coverPicker.dataset.coverSelected
          ? 'Обложка найдена. Выбранная обложка сохранена.'
          : 'Обложка найдена, но предпросмотр недоступен. Выберите файл вручную или загрузите её после создания книги.');
      } else {
        paragraph(candidates, 'Обложка найдена. После создания книги её можно загрузить с Rulate в настройках обложки.');
      }
    }
    if (!data.description) paragraph(candidates, 'Полное описание не найдено; заполните вручную.');
    if (!data.html_taxonomy_available) {
      paragraph(candidates, 'Блок жанров, тегов и фэндомов недоступен. Проверьте значения вручную.');
    }
    appliedSource = data.translation_url;
    return true;
  };
  url.addEventListener('input', () => {
    generation++;
    if (pending) pending.abort();
    pending = undefined;
    button.disabled = false;
    candidates.replaceChildren();
    status.textContent = appliedSource && url.value.trim()
      ? 'В форме сохранены данные предыдущего импорта. Для другой книги откройте новую форму.' : '';
  });
  const showError = message => {
    status.textContent = message + (appliedSource ? ' В форме сохранены данные предыдущего импорта.' : '');
  };
  const load = async () => {
    const value = url.value.trim();
    if (!value) {
      status.textContent = 'Вставьте ссылку на книгу Rulate.';
      return;
    }
    if (pending) pending.abort();
    const current = ++generation;
    pending = new AbortController();
    button.disabled = true;
    candidates.replaceChildren();
    status.textContent = 'Получаем данные…';
    try {
      const body = new URLSearchParams({ url: value, csrf_token: field('csrf_token').value });
      if (coverPicker && !coverPicker.dataset.coverSelected) body.set('include_cover', 'true');
      const response = await fetch('/me/books/metadata-preview', {
        method: 'POST', body, credentials: 'same-origin', cache: 'no-store',
        redirect: 'error', signal: pending.signal,
      });
      if (current !== generation) return;
      if (!response.ok) {
        showError(response.status === 400 ? 'Нужна ссылка на карточку книги Rulate.'
          : response.status === 429 ? 'Слишком много запросов. Попробуйте позже.'
          : response.status === 401 || response.status === 403 ? 'Обновите страницу и проверьте право создания книг.'
          : response.status === 409 ? 'Эта книга уже зарегистрирована в TOR.'
          : response.status === 404 ? 'Карточка книги или сервис импорта недоступны.'
          : response.status === 502 ? 'Не удалось получить или распознать карточку Rulate.'
          : response.status === 503 ? 'Сервис импорта временно недоступен.'
          : 'Импорт сейчас недоступен. Книгу можно создать вручную.');
        return;
      }
      const data = await response.json();
      if (current !== generation) return;
      if (!applyPreview(data)) {
        showError('Другая книга не импортирована. Откройте новую форму создания книги.');
        return;
      }
      status.textContent = 'Данные получены. Проверьте форму и выбранные значения.';
    } catch (error) {
      if (current === generation) {
        showError('Не удалось получить ответ сервиса импорта. Книгу можно создать вручную.');
      }
    } finally {
      if (current === generation) {
        pending = undefined;
        button.disabled = false;
      }
    }
  };
  button.addEventListener('click', load);
  url.addEventListener('keydown', event => {
    if (event.key === 'Enter') {
      event.preventDefault();
      if (!button.disabled) load();
    }
  });
})();
