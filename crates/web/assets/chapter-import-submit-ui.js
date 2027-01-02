'use strict';

// Freeze the reviewed selection and persist the exact command before any
// upload. A reload probes that command, never substitutes another job.
class LocalImportSubmission {
  constructor({ root, call, message, lock, progress, confirm, cancel, restart, delayed, resume, queueNotice }) {
    Object.assign(this,{call,message,lock,progress,confirm,cancel,restart,delayed,resume,queueNotice});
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
    this.settling = false;
    this.manifest = null;
    this.resumeApproval = null;
    this.networkStarted = false;
    this.expired = false;
    this.queueAvailable = true;
    this.job = null;
    this.restart.href = window.location.pathname;
    this.confirm.addEventListener('click', () => this.submit());
    this.cancel.addEventListener('click', () => this.cancelRequest());
  }

  sync() {
    this.confirm.disabled = this.editing || this.running || this.stopping || this.terminal || Boolean(this.job)
      || (!this.ready && !this.manifest) || this.expired || this.resume.corrupt || !this.queueAvailable;
    this.cancel.hidden = this.terminal || (!this.locked && !this.resumeApproval);
    this.cancel.disabled = this.stopping || this.editing;
    this.restart.hidden = !this.terminal || this.settling;
  }

  setReady(value) { this.ready = Boolean(value); this.sync(); }
  setEditing(value) { this.editing = Boolean(value); this.sync(); }

  freeze() {
    this.locked = true;
    this.lock(true);
    this.sync();
  }

  async submit() {
    if (this.confirm.disabled) return;
    this.running = true;
    this.stopping = false;
    this.freeze();
    this.progress.hidden = false;
    this.progress.value = 0;
    let preparedForNetwork = false;
    try {
      if (!this.manifest) {
        this.message('Подготавливаем выбранные главы…');
        this.manifest = await this.call('prepare-confirmation', {
          book:this.book,
          publishNow:this.resumeApproval?.manifest.publish_now ?? Boolean(this.delayed && !this.delayed.checked),
        }, update => { this.progress.value = update.written / update.total; });
      }
      if (!this.stopping) {
        // Commit the recovery identity before any POST. Recheck it even
        // on retry so a stale tab cannot replace another tab's journal.
        await this.resume.approve(this.client.command,this.manifest);
        this.resumeApproval = this.resume.record.approval;
        preparedForNetwork = true;
        this.networkStarted = true;
        this.message('Передаём только выбранные главы…');
        this.progress.value = 0;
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
      if (!preparedForNetwork) {
        // Invalid preparation or failed journal save is not permission
        // to transmit. Keep any earlier durable approval intact.
        this.manifest = null;
        await this.call('export-cancel').catch(() => {});
        this.locked = false;
        this.lock(false);
        this.message('Не удалось подготовить или продолжить импорт: ' + error.message);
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
    const query = new URLSearchParams({job:this.job});
    window.history.replaceState(null,'',window.location.pathname + '?' + query);
  }

  async finish(text) {
    this.settling = true;
    this.terminal = true;
    this.job = null;
    this.ready = false;
    this.manifest = null;
    this.freeze();
    // Latest unrelated active jobs do not own an unsubmitted local record.
    if (this.resumeApproval && this.resume.record?.approval?.command === this.client.command) {
      try {
        await this.resume.clear();
        this.resumeApproval = null;
      } catch (error) {
        text += ' Локальный журнал не очищен: ' + error.message;
      }
    }
    this.message(text);
    this.settling = false;
    this.sync();
  }

  async discard() {
    if (!this.networkStarted) {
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
      await this.finish('Загрузка отменена. Главы не сохранены.');
    } catch (error) {
      const prior = await this.client.probe();
      if (prior.status === 'discarded') {
        await this.finish('Загрузка отменена. Главы не сохранены.');
        return;
      }
      if (['uploading','expired','discarding'].includes(prior.status)) throw error;
      if (prior.status === 'missing') {
        // A missing begin might still be in flight. Tombstone its exact
        // key under the same book lock without reopening an upload, even
        // if the reviewed TOC has become stale in the meantime.
        const abandoned = await this.client.abandon(this.resumeApproval?.manifest || this.manifest);
        if (abandoned.cancelled !== true) throw error;
        await this.finish('Загрузка отменена. Главы не сохранены.');
        return;
      } else {
        this.job = importJobId(prior);
      }
      this.rememberJob();
      await this.cancelQueued();
    }
  }

  async cancelQueued() {
    const id = this.job;
    if (!id) return;
    const response = await this.client.cancelJob(id);
    if (this.job === id && response.cancelled === true) await this.finish('Импорт отменён. Главы не сохранены.');
    else if (this.job === id) this.message('Проверяем итоговое состояние задания…');
  }

  async cancelRequest() {
    if (this.terminal || this.stopping || this.editing || (!this.locked && !this.resumeApproval)) return;
    this.stopping = true;
    this.sync();
    if (this.running) {
      this.message('Останавливаем отправку после текущей операции…');
      return;
    }
    const wasLocked = this.locked;
    this.freeze();
    try {
      if (this.job) await this.cancelQueued();
      else await this.discard();
    } catch (error) {
      this.message('Отмена не подтверждена: ' + error.message + ' Повторите запрос.');
    } finally {
      if (!wasLocked && !this.job && !this.terminal) {
        this.locked = false;
        this.lock(false);
      }
      this.stopping = false;
      this.sync();
    }
    if (this.job && !this.watching) this.watch();
  }

  async restore() {
    this.setEditing(true);
    this.lock(true);
    try {
      const query = new URLSearchParams(window.location.search);
      const requested = query.get('job');
      let data;
      if (this.resume.record?.approval) {
        this.resumeApproval = this.resume.record.approval;
        this.client.command = this.resumeApproval.command;
        this.networkStarted = true;
        const prior = await this.client.probe();
        if (prior.status === 'discarded') {
          await this.finish('Прежняя загрузка отменена. Начните новый импорт.');
          return;
        }
        if (['uploading','missing','expired','discarding'].includes(prior.status)) {
          this.expired = ['expired','discarding'].includes(prior.status);
          this.message(this.expired ? 'Срок загрузки истёк. Отмените её перед новым импортом.'
            : 'Выберите прежний TXT, проверьте главы и подтвердите продолжение загрузки.');
          return;
        }
        data = prior;
      } else {
        data = requested && /^[1-9]\d{0,15}$/.test(requested)
          ? await this.client.status(requested) : await this.client.latest();
      }
      this.queueAvailable = this.client.queueAvailable !== false;
      if (!this.queueAvailable && this.queueNotice) {
        this.queueNotice.hidden = false;
        this.queueNotice.textContent = 'Сохранение TXT недоступно: очередь импорта не подключена. Предпросмотр остаётся локальным. Обратитесь к администратору.';
      }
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
            await this.finish('Импорт завершён. Создано глав: ' + data.saved_count + '.');
            window.location.assign('/books/' + this.book);
            return;
          }
          if (data.status === 'failed' || data.status === 'cancelled') {
            await this.finish(data.status === 'cancelled' ? 'Импорт отменён. Главы не сохранены.'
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
