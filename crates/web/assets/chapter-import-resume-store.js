'use strict';

// IndexedDB is shared by tabs but each write/clear is a compare-and-swap
// transaction. Scope by the authenticated owner and book, not book alone.
// No persistent authorization tokens; a fresh page supplies the current CSRF.
class ImportResumeStore {
  constructor(owner,book,indexedDBProvider) {
    if (!/^[1-9]\d{0,18}$/.test(owner) || !/^[1-9]\d{0,18}$/.test(book)) throw resumeError();
    this.key = owner + ':' + book;
    this.provider = indexedDBProvider;
    this.database = null;
  }

  open() {
    if (this.database) return this.database;
    this.database = new Promise((resolve,reject)=>{
      if (!this.provider) { reject(new Error('Локальное хранилище недоступно.')); return; }
      const request = this.provider.open('tor-chapter-import-resume',1);
      request.onupgradeneeded = () => {
        if (!request.result.objectStoreNames.contains('records')) request.result.createObjectStore('records');
      };
      request.onsuccess = () => {
        const db = request.result;
        db.onversionchange = () => { db.close(); this.database = null; };
        resolve(db);
      };
      request.onerror = () => reject(new Error('Не удалось открыть хранилище разметки.'));
      request.onblocked = () => reject(new Error('Хранилище разметки занято другой вкладкой.'));
    });
    this.database.catch(()=>{this.database=null;});
    return this.database;
  }

  async transact(mode, operation) {
    const db = await this.open();
    return new Promise((resolve,reject)=>{
      const tx = db.transaction('records',mode);
      const store = tx.objectStore('records');
      let result;
      let error;
      tx.oncomplete = () => resolve(result);
      tx.onabort = tx.onerror = () => reject(error || new Error('Не удалось сохранить локальную разметку.'));
      const request = store.get(this.key);
      request.onsuccess = () => {
        try {
          const prior = request.result;
          result = operation(store,prior);
        } catch (e) {
          error = e;
          tx.abort();
        }
      };
    });
  }

  read() {
    return this.transact('readonly',(_,prior)=>{
      if (prior === undefined) return null;
      if (!prior || typeof prior.revision !== 'string' || !/^[a-f0-9]{32}$/.test(prior.revision)) throw resumeError();
      try {
        return {revision:prior.revision,record:normalizeImportResume(prior.record)};
      } catch (_) {
        return {revision:prior.revision,record:null,corrupt:true};
      }
    });
  }

  save(expectedRevision,record) {
    const clean = normalizeImportResume(record);
    return this.transact('readwrite',(store,prior)=>{
      const current = prior?.revision ?? null;
      if (current !== expectedRevision) throw new Error('Разметка изменилась в другой вкладке. Обновите страницу.');
      // Never reuse a generation after deletion/recreation (ABA).
      const revision = Array.from(crypto.getRandomValues(new Uint8Array(16)),
        byte => byte.toString(16).padStart(2,'0')).join('');
      store.put({revision,record:clean},this.key);
      return {revision,record:clean};
    });
  }

  clear(expectedRevision) {
    return this.transact('readwrite',(store,prior)=>{
      if ((prior?.revision ?? null) !== expectedRevision) {
        throw new Error('Разметка изменилась в другой вкладке. Обновите страницу.');
      }
      store.delete(this.key);
      return null;
    });
  }
}
