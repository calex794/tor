(() => {
  'use strict';
  const form = document.querySelector('form[action="/me/books"]');
  const output = document.getElementById('book-title-suggestions');
  if (!form || !output) return;
  const fields = ['title', 'original_title', 'alt_title_1', 'alt_title_2', 'alt_title_3'];
  let timer, controller, generation = 0;
  const update = () => {
    clearTimeout(timer);
    if (controller) controller.abort();
    const current = ++generation;
    const values = fields.map(name => form.elements.namedItem(name)?.value.trim() || '');
    output.replaceChildren();
    if (!values.some(value => Array.from(value).length >= 3)) return;
    timer = setTimeout(async () => {
      controller = new AbortController();
      const params = new URLSearchParams({ language: form.elements.namedItem('target_language').value });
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
