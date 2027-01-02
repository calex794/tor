'use strict';

// H-09/S023: preview remains editable; confirmation is durable and owner-scoped.
// No S3 key or signed URL is exposed to the browser.
(() => {
  const root = document.getElementById('chapter-import');
  if (!root || root.dataset.localPreview === 'true') return;
  const bookId = root.dataset.bookId;
  const fileInput = document.getElementById('chapter-import-file');
  const encodingInput = document.getElementById('chapter-import-encoding');
  const textInput = document.getElementById('chapter-import-text');
  const delayedInput = document.getElementById('chapter-import-delayed');
  const previewButton = document.getElementById('chapter-import-preview');
  const confirmButton = document.getElementById('chapter-import-confirm');
  const cancelButton = document.getElementById('chapter-import-cancel');
  const restartLink = document.getElementById('chapter-import-restart');
  const results = document.getElementById('chapter-import-results');
  const status = document.getElementById('chapter-import-status');
  const csrfToken = document.getElementById('chapter-import-csrf').value;
  const commandKey = document.getElementById('chapter-import-command').value;
  let filename = '';
  let archiveBase64 = '';
  let accepted = null;
  let requestSerial = 0;
  let activeJob = null;
  let sending = false;
  let entryBlocked = true;
  const formatSwitch = document.getElementById('chapter-import-format-switch');
  function setFormatLocked(locked) {
    if (formatSwitch) formatSwitch.setAttribute('aria-disabled', String(locked));
  }
  if (formatSwitch) formatSwitch.addEventListener('click', event => {
    if (sending || activeJob) {
      event.preventDefault();
      message('Завершите или отмените текущее задание перед сменой формата.');
    }
  });

  function invalidate() {
    requestSerial++;
    accepted = null;
    confirmButton.disabled = true;
    results.replaceChildren();
  }

  function message(text) {
    status.textContent = text;
  }

  function sleep(milliseconds) {
    return new Promise((resolve) => window.setTimeout(resolve, milliseconds));
  }

  async function send(path, payload) {
    const response = await fetch('/me/books/' + bookId + '/chapters/' + path, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok) {
      const error = new Error(data.error || ('Ошибка сервера: ' + response.status));
      error.status = response.status;
      throw error;
    }
    return data;
  }

  async function enqueue(payload) {
    const response = await fetch('/me/books/' + bookId + '/chapters/import-queue', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    const data = await response.json().catch(() => null);
    // Only a missing route means that the optional worker is disabled.
    // A JSON 404 from the queue handler (for example, a missing book) is real.
    if (response.status === 404 && (!data || typeof data.error !== 'string')) return null;
    if (!response.ok) {
      const error = new Error((data && data.error) || ('Ошибка сервера: ' + response.status));
      error.status = response.status;
      throw error;
    }
    if (!data || !/^[1-9]\d*$/.test(String(data.job_id))) {
      throw new Error('Ответ очереди не подтвердил результат.');
    }
    return data;
  }

  async function latestJob() {
    const response = await fetch(
      '/me/books/' + bookId + '/chapters/import-jobs/latest',
      { credentials: 'same-origin' }
    );
    if (response.status === 404) return null;
    if (!response.ok) return null;
    return response.json().catch(() => null);
  }

  // A fresh GET issues a new command key. Never reuse the terminal job's
  // command or automatically submit another import.
  function finishJob(text) {
    activeJob = null;
    setFormatLocked(false);
    cancelButton.hidden = true;
    if (restartLink) restartLink.hidden = false;
    message(text);
  }

  function failureHint(code) {
    switch (code) {
      case 'import_conflict':
        return 'Проверьте номера уже сохранённых глав и состояние книги.';
      case 'book_not_importable':
        return 'Проверьте состояние книги и права на её изменение.';
      case 'source_encoding_invalid':
      case 'source_structure_invalid':
      case 'invalid_source_hash':
      case 'source_object_invalid':
        return 'Выберите исходный файл заново и проверьте главы.';
      case 'source_store_unavailable':
      case 'source_parse_unavailable':
      case 'database_unavailable':
        return 'Обработка временно недоступна. Попробуйте позже; если ошибка повторяется, обратитесь в поддержку.';
      default:
        return 'Проверьте файл и состояние книги. Если ошибка повторяется, обратитесь в поддержку.';
    }
  }

  async function watchJob(jobId) {
    activeJob = String(jobId);
    const watched = activeJob;
    const query = '?view=legacy&job=' + encodeURIComponent(watched);
    setFormatLocked(true);
    window.history.replaceState(null, '', window.location.pathname + query);
    cancelButton.hidden = false;
    if (restartLink) restartLink.hidden = true;
    confirmButton.disabled = true;
    previewButton.disabled = true;
    fileInput.disabled = true;
    encodingInput.disabled = true;
    textInput.disabled = true;
    if (delayedInput) delayedInput.disabled = true;

    while (activeJob === watched) {
      let response;
      let data;
      try {
        response = await fetch(
          '/me/books/' + bookId + '/chapters/import-jobs/' + encodeURIComponent(watched),
          { credentials: 'same-origin' }
        );
        data = await response.json().catch(() => ({}));
      } catch {
        if (activeJob !== watched) return;
        message('Потеряна связь с заданием. Проверка продолжится автоматически.');
        await sleep(2000);
        continue;
      }
      if (activeJob !== watched) return;
      if (!response.ok) {
        if (response.status === 401 || response.status === 404) {
          activeJob = null;
          cancelButton.hidden = true;
          message('Задание недоступно. Обновите страницу и проверьте владельца книги.');
          return;
        }
        message('Не удалось получить состояние задания. Повторная проверка…');
        await sleep(2000);
        continue;
      }
      if (data.status === 'succeeded') {
        activeJob = null;
        cancelButton.hidden = true;
        message('Импорт завершён. Создано глав: ' + data.saved_count + '.');
        window.location.assign('/books/' + bookId);
        return;
      }
      if (data.status === 'failed') {
        finishJob('Импорт не выполнен. Главы из этого задания не сохранены. '
          + failureHint(data.error_code));
        return;
      }
      if (data.status === 'cancelled') {
        finishJob('Импорт отменён. Главы из этого задания не сохранены.');
        return;
      }
      message(data.status === 'running'
        ? 'Импорт выполняется. Можно отменить задание.'
        : 'Импорт стоит в очереди. Можно отменить задание.');
      await sleep(1500);
    }
  }

  async function readSelectedFile() {
    if (entryBlocked || sending || activeJob) return;
    invalidate();
    previewButton.disabled = true;
    textInput.value = '';
    filename = '';
    archiveBase64 = '';
    const selected = fileInput.files && fileInput.files[0];
    // Keep the visual selection state while the durable job disables the field.
    fileInput.toggleAttribute('data-file-selected', Boolean(selected));
    if (!selected) {
      previewButton.disabled = true;
      message('Выберите файл.');
      return;
    }
    const lowName = selected.name.toLowerCase();
    if (lowName.endsWith('.txt')) {
      message('Для TXT используйте импорт до 30 МБ по ссылке выше.');
      return;
    }
    if (selected.name.includes('/') || selected.name.includes('\\')
      || !(lowName.endsWith('.md')
        || lowName.endsWith('.docx') || lowName.endsWith('.zip'))) {
      previewButton.disabled = true;
      message('Разрешены только MD, DOCX и ZIP.');
      return;
    }
    const isDocx = lowName.endsWith('.docx');
    const isZip = lowName.endsWith('.zip');
    const isArchive = isDocx || isZip;
    if (selected.size > (isArchive ? 1250000 : 700000)) {
      previewButton.disabled = true;
      message(isArchive ? 'Архив больше 1,25 МБ.' : 'Файл больше 700 КБ.');
      return;
    }
    const serial = requestSerial;
    try {
      const bytes = await selected.arrayBuffer();
      if (isArchive) {
        if (serial !== requestSerial) return;
        const data = new Uint8Array(bytes);
        const blocks = [];
        for (let offset = 0; offset < data.length; offset += 8192) {
          blocks.push(String.fromCharCode(...data.subarray(offset, offset + 8192)));
        }
        archiveBase64 = btoa(blocks.join(''));
        filename = selected.name;
        previewButton.disabled = false;
        message((isZip ? 'ZIP' : 'DOCX')
          + ' прочитан. Проверьте главы, затем сможете исправить извлечённый текст.');
        return;
      }
      // Legacy code pages are converted explicitly to canonical UTF-8.
      const decoded = new TextDecoder(encodingInput.value, { fatal: true }).decode(bytes);
      if (serial !== requestSerial) return;
      if (new TextEncoder().encode(decoded).byteLength > 700000) {
        previewButton.disabled = true;
        message('После преобразования в UTF-8 текст больше 700 КБ.');
        return;
      }
      filename = selected.name;
      textInput.value = decoded;
      previewButton.disabled = false;
      message('Файл прочитан. Проверьте главы.');
    } catch {
      if (serial !== requestSerial) return;
      previewButton.disabled = true;
      message('Файл повреждён или имеет другую кодировку. Выберите кодировку вручную.');
    }
  }

  fileInput.addEventListener('change', readSelectedFile);
  encodingInput.addEventListener('change', readSelectedFile);
  textInput.addEventListener('input', invalidate);
  if (delayedInput) {
    delayedInput.addEventListener('change', () => {
      invalidate();
      message('Режим публикации изменён. Проверьте главы заново.');
    });
  }

  previewButton.addEventListener('click', async () => {
    if (entryBlocked || sending || activeJob) return;
    if (!filename) {
      message('Сначала выберите файл.');
      return;
    }
    invalidate();
    const serial = requestSerial;
    const publishNow = delayedInput ? !delayedInput.checked : false;
    previewButton.disabled = true;
    message('Проверка границ глав…');
    try {
      const data = await send('import-preview', {
        filename, text: textInput.value, csrf_token: csrfToken, publish_now: publishNow,
        ...(archiveBase64 ? {
          file_base64: archiveBase64,
          archive_encoding: encodingInput.value,
        } : {}),
      });
      if (serial !== requestSerial) return;
      const list = document.createDocumentFragment();
      for (const chapter of data.chapters) {
        const item = document.createElement('li');
        const title = document.createElement('strong');
        title.textContent = chapter.title;
        const excerpt = document.createElement('p');
        excerpt.textContent = 'Символов: ' + chapter.characters
          + '. Начало: ' + chapter.excerpt;
        item.append(title, excerpt);
        list.append(item);
      }
      results.replaceChildren(list);
      if (archiveBase64) {
        if (typeof data.extracted_text !== 'string') throw new Error('Нет текста архива');
        textInput.value = data.extracted_text;
        filename = filename.replace(/\.(docx|zip)$/i, '.txt');
        archiveBase64 = '';
      }
      accepted = {
        filename, text: textInput.value, fingerprint: data.fingerprint, publish_now: publishNow,
      };
      confirmButton.disabled = false;
      message('Найдено глав: ' + data.count + '. После подтверждения весь пакет сохранится одной операцией.');
    } catch (error) {
      if (serial === requestSerial) {
        message('Не удалось проверить файл: ' + error.message);
      }
    } finally {
      if (serial === requestSerial && !sending && !activeJob && !entryBlocked) {
        previewButton.disabled = !filename;
      }
    }
  });

  cancelButton.addEventListener('click', async () => {
    if (!activeJob) return;
    const watched = activeJob;
    cancelButton.disabled = true;
    try {
      const response = await fetch(
        '/me/books/' + bookId + '/chapters/import-jobs/' +
          encodeURIComponent(watched) + '/cancel',
        {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ csrf_token: csrfToken }),
        }
      );
      const data = await response.json().catch(() => ({}));
      if (!response.ok) throw new Error(data.error || 'Не удалось отменить задание.');
      if (activeJob !== watched) return;
      if (data.cancelled) {
        finishJob('Импорт отменён. Главы из этого задания не сохранены.');
      } else {
        // The existing poller owns the outcome. Do not start a second one,
        // especially if a completion response arrived during cancellation.
        message('Не удалось отменить задание. Проверяем его итоговое состояние…');
      }
    } catch (error) {
      if (activeJob === watched) message(error.message);
    } finally {
      cancelButton.disabled = false;
    }
  });

  confirmButton.addEventListener('click', async () => {
    if (!accepted || entryBlocked || sending || activeJob) return;
    sending = true;
    setFormatLocked(true);
    fileInput.disabled = true;
    encodingInput.disabled = true;
    textInput.disabled = true;
    confirmButton.disabled = true;
    previewButton.disabled = true;
    if (delayedInput) delayedInput.disabled = true;
    message('Отправка задания в очередь…');
    const payload = {
      ...accepted, csrf_token: csrfToken, command_key: commandKey,
    };
    try {
      let queued;
      try {
        queued = await enqueue(payload);
      } catch (error) {
        if (error.status === 409) {
          const latest = await latestJob();
          if (latest && latest.job_id) {
            await watchJob(latest.job_id);
            return;
          }
        }
        throw error;
      }
      if (queued) {
        message('Задание №' + queued.job_id + ' поставлено в очередь.');
        await watchJob(queued.job_id);
        return;
      }
      // Worker is not configured: retain the previously accepted synchronous
      // path rather than silently pretending that a queue is running.
      const data = await send('import-confirm', payload);
      if (!Number.isSafeInteger(data.saved) || data.saved < 1
        || data.book_url !== '/books/' + bookId) {
        throw new Error('Ответ сервера не подтвердил результат.');
      }
      message('Создано глав: ' + data.saved + '. Возвращаемся к книге.');
      window.location.assign(data.book_url);
    } catch (error) {
      if (!error.status || error.status >= 500 || error.status === 429) {
        message('Не удалось подтвердить результат импорта. Не обновляйте страницу: '
          + 'нажмите «Подтвердить и создать главы» ещё раз, не меняя файл.');
      } else {
        message('Не удалось подтвердить импорт: ' + error.message);
      }
      confirmButton.disabled = !accepted;
      previewButton.disabled = false;
      if (!activeJob) {
        fileInput.disabled = false;
        encodingInput.disabled = false;
        textInput.disabled = false;
        if (delayedInput) delayedInput.disabled = false;
      }
    } finally {
      sending = false;
      if (!activeJob) setFormatLocked(false);
    }
  });

  const jobFromUrl = new URLSearchParams(window.location.search).get('job');
  // Check the shared local journal even on direct entry to this view.
  // Never discard manual edits or an approved TXT command.
  fileInput.disabled = true;
  encodingInput.disabled = true;
  textInput.disabled = true;
  if (delayedInput) delayedInput.disabled = true;
  async function startLegacy() {
    if (root.dataset.importOwner && typeof ImportResumeStore !== 'undefined') {
      try {
        const storage = new ImportResumeStore(root.dataset.importOwner,bookId,window.indexedDB);
        const saved = await storage.read();
        if (saved && (saved.corrupt || saved.record.approval || saved.record.edits.length)) {
          message('Есть сохранённая разметка TXT или незавершённая загрузка. Вернитесь в импорт TXT, завершите, отмените или сбросьте её.');
          return;
        }
        // Only an untouched preview can be released without discarding edits.
        if (saved) await storage.clear(saved.revision);
      } catch (error) {
        message('Не удалось проверить сохранённую разметку TXT: ' + error.message + ' Обновите страницу.');
        return;
      }
    }
    if (jobFromUrl && /^\d+$/.test(jobFromUrl)) {
      await watchJob(jobFromUrl);
      return;
    }
    const latest = await latestJob();
    if (latest && latest.job_id) {
      await watchJob(latest.job_id);
      return;
    }
    entryBlocked = false;
    fileInput.disabled = false;
    encodingInput.disabled = false;
    textInput.disabled = false;
    if (delayedInput) delayedInput.disabled = false;
    await readSelectedFile();
  }
  startLegacy().catch(error => message('Не удалось открыть импорт: ' + error.message));
})();
