'use strict';

// Keep the selection frozen after the first network attempt until the same
// command is acknowledged or cancelled. No second command on an ambiguous
// reply, no legacy fallback, and no success before the job's terminal status.
class LocalImportSubmission {
  constructor({ root, call, message, lock, progress, confirm, cancel, restart, delayed }) {
    Object.assign(this,{call,message,lock,progress,confirm,cancel,restart,delayed});
    this.book = root.dataset.bookId;
    this.abort = new AbortController();
    this.client = new ImportUploadClient(this.book,
      document.getElementById('chapter-import-command').value,
      document.getElementById('chapter-import-csrf').value,
      (...args) => fetch(...args), this.abort.signal);
    this.ready = false;
    this.editing = false;
    this.locked = false;
    this.running = false;
    this.stopping = false;
    this.terminal = false;
    this.manifest = null;
    this.networkStarted = false;
    this.job = null;
    this.restart.href = window.location.pathname + '?view=local';
    this.confirm.addEventListener('click', () => this.submit());
    this.cancel.addEventListener('click', () => this.cancelRequest());
  }

  sync() {
    this.confirm.disabled = this.editing || this.running || this.stopping || this.terminal || Boolean(this.job)
      || (!this.ready && !this.manifest);
    this.cancel.hidden = this.terminal || !this.locked;
    this.cancel.disabled = this.stopping;
    this.restart.hidden = !this.terminal;
  }

  setReady(value) {
    this.ready = Boolean(value);
    this.sync();
  }

  setEditing(value) {
    this.editing = value;
    this.sync();
  }

  freeze() {
    this.locked = true;
    this.lock(true);
    this.sync();
  }

  async submit() {
    if (this.running || this.editing || this.stopping || this.terminal || this.job || (!this.ready && !this.manifest)) return;
    this.running = true;
    this.stopping = false;
    this.freeze();
    this.progress.hidden = false;
    this.progress.value = 0;
    try {
      if (!this.manifest) {
        this.message('Подготавливаем выбранные главы…');
        this.manifest = await this.call('prepare-confirmation', {
          book:this.book, publishNow:Boolean(this.delayed && !this.delayed.checked),
        }, update => { this.progress.value = update.written / update.total; });
      }
      if (!this.stopping) {
        this.message('Передаём только выбранные главы…');
        this.progress.value = 0;
        this.networkStarted = true;
        const outcome = await this.client.transfer(this.manifest, this.call,
          () => this.stopping || this.abort.signal.aborted,
          (saved,total) => {
            this.progress.value = saved / total;
            this.message('Принято глав для импорта: ' + saved + ' из ' + total + '.');
          });
        if (outcome) {
          this.job = outcome.job;
          this.rememberJob();
        }
      }
      if (this.stopping && !this.job) await this.discard();
      else if (this.stopping && this.job) await this.cancelQueued();
    } catch (error) {
      if (this.abort.signal.aborted) return;
      if (!this.networkStarted) {
        // Preparation never reached the network. Editing remains possible.
        this.manifest = null;
        await this.call('export-cancel').catch(() => {});
        this.locked = false;
        this.lock(false);
        this.message('Не удалось подготовить импорт: ' + error.message);
      } else {
        this.message(error.message + ' Повторите подтверждение с тем же ключом или отмените загрузку.');
      }
    } finally {
      this.running = false;
      this.stopping = false;
      this.progress.hidden = true;
      this.sync();
    }
    if (this.job && !this.terminal && !this.abort.signal.aborted) this.watch();
  }

  rememberJob() {
    this.freeze();
    const query = new URLSearchParams({view:'local',job:this.job});
    window.history.replaceState(null,'',window.location.pathname + '?' + query);
  }

  finish(text) {
    this.terminal = true;
    this.job = null;
    this.ready = false;
    this.manifest = null;
    this.freeze();
    this.message(text);
  }

  async discard() {
    if (!this.networkStarted) {
      // The stop button can be pressed while local hashing is in progress.
      // No begin call was attempted; do not create a session to cancel it.
      await this.call('export-cancel').catch(() => {});
      this.manifest = null;
      this.locked = false;
      this.lock(false);
      this.message('Отправка отменена. Разметка осталась на вашем устройстве.');
      return;
    }
    try {
      const response = await this.client.cancelUpload();
      if (response.cancelled !== true) throw new Error('Отмена загрузки не подтверждена.');
      this.finish('Загрузка отменена. Главы не сохранены.');
    } catch (error) {
      // Finish may have committed even if its response was lost. Recover
      // the same command, not the latest unrelated job or a new import.
      const prior = await this.client.begin(this.manifest);
      if (prior.status === 'uploading') {
        // If begin had never reached the server, replay may have admitted
        // the same empty session. Close it immediately; never send a part.
        if (error.status !== 404) throw error;
        const retry = await this.client.cancelUpload();
        if (retry.cancelled !== true) throw error;
        this.finish('Загрузка отменена. Главы не сохранены.');
        return;
      }
      this.job = importJobId(prior);
      this.rememberJob();
      await this.cancelQueued();
    }
  }

  async cancelQueued() {
    const id = this.job;
    if (!id) return;
    const response = await this.client.cancelJob(id);
    if (this.job === id && response.cancelled === true) this.finish('Импорт отменён. Главы не сохранены.');
    else if (this.job === id) this.message('Проверяем итоговое состояние задания…');
  }

  async cancelRequest() {
    if (this.terminal || this.stopping || !this.locked) return;
    this.stopping = true;
    this.sync();
    if (this.running) {
      this.message('Останавливаем отправку после текущей операции…');
      return;
    }
    try {
      if (this.job) await this.cancelQueued();
      else await this.discard();
    } catch (error) {
      this.message('Отмена не подтверждена: ' + error.message + ' Повторите запрос.');
    } finally {
      this.stopping = false;
      this.sync();
    }
    if (this.job && !this.watching) this.watch();
  }

  async restore() {
    // A completed queue handoff can be recovered after reload without the
    // TXT. Unfinished local edits/part uploads need their own resume feature.
    this.setEditing(true);
    this.lock(true);
    try {
      const query = new URLSearchParams(window.location.search);
      const requested = query.get('job');
      const data = requested && /^[1-9]\d{0,15}$/.test(requested)
        ? await this.client.status(requested) : await this.client.latest();
      if (data) {
        this.job = importJobId(data);
        this.rememberJob();
        this.watch();
      }
    } catch (error) {
      if (!this.abort.signal.aborted) this.message('Не удалось восстановить состояние очереди: ' + error.message);
    } finally {
      if (!this.locked) this.lock(false);
      this.setEditing(false);
    }
  }

  async watch() {
    if (this.watching || !this.job) return;
    this.watching = true;
    const watched = this.job;
    try {
      while (this.job === watched && !this.abort.signal.aborted) {
        try {
          const data = await this.client.status(watched);
          if (this.job !== watched) return;
          if (importJobId(data) !== watched) throw new Error('Ответ другого задания.');
          if (data.status === 'succeeded') {
            if (!Number.isSafeInteger(data.saved_count) || data.saved_count < 1) throw new Error('Нет подтверждения записи.');
            this.finish('Импорт завершён. Создано глав: ' + data.saved_count + '.');
            window.location.assign('/books/' + this.book);
            return;
          }
          if (data.status === 'failed' || data.status === 'cancelled') {
            this.finish(data.status === 'cancelled' ? 'Импорт отменён. Главы не сохранены.'
              : 'Импорт не выполнен. Главы не сохранены. Проверьте оглавление и начните новый импорт.');
            return;
          }
          this.message(data.status === 'running' ? 'Импорт выполняется.' : 'Импорт стоит в очереди.');
        } catch (error) {
          if (this.abort.signal.aborted || this.job !== watched) return;
          if (error.status === 401 || error.status === 404) {
            this.message('Задание недоступно. Обновите страницу для проверки.');
            return;
          }
          this.message('Связь с заданием потеряна. Повторяем проверку состояния…');
        }
        await new Promise(resolve => setTimeout(resolve,1500));
      }
    } finally {
      this.watching = false;
    }
  }

  stop() { this.abort.abort(); }
}
