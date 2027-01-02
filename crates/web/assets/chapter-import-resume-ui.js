'use strict';

// Own the metadata journal independently of the worker and transport.
// A save must commit before the first network attempt. Failed saves retain
// edits in memory and block confirmation until successfully retried.
class LocalImportResume {
  constructor({root,notice,reset,settings,resetPreview,message,store}) {
    Object.assign(this,{notice,reset,settings,resetPreview,message});
    this.store = store || new ImportResumeStore(root.dataset.importOwner,root.dataset.bookId,window.indexedDB);
    this.record = null;
    this.revision = null;
    this.corrupt = false;
    this.waiting = false;
    this.available = false;
    this.attached = false;
    this.dirty = false;
    this.onChange = () => {};
  }

  updateNotice(text) {
    this.notice.hidden = !text;
    this.notice.textContent = text || '';
    this.reset.hidden = !this.available || (!this.record && !this.corrupt) || Boolean(this.record?.approval);
    this.onChange();
  }

  async load() {
    try {
      const prior = await this.store.read();
      this.available = true;
      if (!prior) return;
      this.revision = prior.revision;
      this.record = prior.record;
      this.corrupt = Boolean(prior.corrupt);
      this.waiting = true;
      if (this.corrupt) {
        this.updateNotice('Сохранённая разметка повреждена. Сбросьте её перед новым импортом.');
        return;
      }
      this.settings(this.record.context,this.record.publishNow);
      this.updateNotice(this.record.approval
        ? 'Найдена незавершённая загрузка. Выберите тот же исходный TXT для продолжения.'
        : 'Найдена сохранённая разметка. Выберите тот же TXT и проверьте главы.');
    } catch (error) {
      this.available = false;
      this.updateNotice('Восстановление недоступно: ' + error.message + ' Подтверждение требует сохранённого журнала.');
    }
  }

  protectedSettings() {
    return this.waiting || this.corrupt || Boolean(this.record?.approval) || Boolean(this.record?.edits.length);
  }

  async persist(record = this.record) {
    this.record = record;
    this.dirty = true;
    try {
      if (!this.available) throw new Error('Локальное хранилище недоступно. Обновите страницу.');
      const saved = await this.store.save(this.revision,record);
      this.record = saved.record;
      this.revision = saved.revision;
      this.dirty = false;
    } catch (error) {
      this.updateNotice('Правки пока только в этой вкладке: ' + error.message + ' Не закрывайте страницу.');
      throw error;
    }
  }

  async attach(context,call,publishNow,isCurrent = () => true) {
    if (this.corrupt) throw new Error('Сбросьте повреждённую разметку.');
    if (this.record && sameImportContext(this.record.context,context)) {
      const count = await call('restore-edits',{record:this.record});
      if (!isCurrent()) return false;
      this.waiting = false;
      this.attached = true;
      this.settings(context,this.record.publishNow);
      this.updateNotice(this.record.approval
        ? 'Исходный файл и оглавление совпали. Восстановлены правки и прежний ключ загрузки.'
        : 'Разметка восстановлена. Операций: ' + count + '.');
      return true;
    }
    if (!isCurrent()) return false;
    if (this.record && (this.waiting || this.record.edits.length || this.record.approval || this.dirty)) {
      this.updateNotice('Файл, настройки или оглавление отличаются от сохранённых. Выберите прежний файл или отмените старую разметку/загрузку.');
      throw new Error('Сохранённая разметка не соответствует текущему файлу и оглавлению.');
    }
    const record = {version:IMPORT_JOURNAL_VERSION,context,edits:[],publishNow:Boolean(publishNow && context.publicBook),approval:null};
    this.attached = true;
    this.waiting = false;
    try {
      await this.persist(record);
      this.updateNotice('Разметка сохраняется на этом устройстве. После закрытия страницы потребуется выбрать тот же TXT.');
    } catch (_) { /* preview stays available; approve must persist successfully */ }
    return true;
  }

  async append(operation,publishNow) {
    if (!this.attached || !this.record || this.record.approval) throw resumeError();
    const next = {...this.record,edits:[...this.record.edits,operation],
      publishNow:Boolean(publishNow && this.record.context.publicBook)};
    try {
      await this.persist(next);
      this.updateNotice('Правки сохранены на этом устройстве.');
    } catch (_) { /* retain unsaved candidate and visible warning */ }
  }

  async changePublication(publishNow) {
    if (!this.attached || !this.record || this.record.approval) return;
    try {
      await this.persist({...this.record,publishNow:Boolean(publishNow && this.record.context.publicBook)});
    } catch (_) { /* retain unsaved candidate */ }
  }

  async approve(command,manifest) {
    if (!this.attached || !this.record || this.corrupt) throw new Error('Сначала восстановите исходный файл.');
    const clean = normalizeImportManifest(manifest,this.record.context);
    const previous = this.record;
    const prior = previous.approval;
    if (prior && (prior.command !== command || JSON.stringify(prior.manifest) !== JSON.stringify(clean))) {
      throw new Error('Подготовленные главы отличаются от подтверждённой загрузки. Отмените старую загрузку.');
    }
    try {
      await this.persist({...previous,publishNow:clean.publish_now,approval:{command,manifest:clean}});
    } catch (error) {
      this.record = previous;
      this.updateNotice('Подтверждение не сохранено. Передача не началась: ' + error.message);
      throw error;
    }
    this.updateNotice('Подтверждение сохранено. При повторном выборе этого TXT загрузку можно продолжить.');
  }

  async clear() {
    if (!this.available) throw new Error('Локальное хранилище недоступно.');
    await this.store.clear(this.revision);
    this.record = null;
    this.revision = null;
    this.corrupt = false;
    this.waiting = false;
    this.attached = false;
    this.dirty = false;
    this.updateNotice('');
  }

  async resetLocal() {
    if (this.record?.approval) throw new Error('Сначала отмените подтверждённую загрузку.');
    await this.clear();
    this.resetPreview();
    this.message('Сохранённая разметка сброшена. Проверьте файл заново.');
  }
}
