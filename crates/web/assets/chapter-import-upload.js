'use strict';

// S023: no network requests from the source worker. Explicit confirmation
// prepares a manifest, uploads only missing selected parts and queues once.
function importJobId(data) {
  const id = data?.job_id;
  if (!Number.isSafeInteger(id) || id < 1
    || !['queued','running','succeeded','failed','cancelled'].includes(data.status)) {
    throw new Error('Ответ очереди не подтвердил задание.');
  }
  return String(id);
}

class ImportUploadClient {
  constructor(book, command, csrf, fetcher, signal) {
    if (!/^[1-9]\d{0,18}$/.test(book) || !/^[A-Za-z0-9_-]{43}$/.test(command)) {
      throw new Error('Некорректный ключ импорта.');
    }
    this.base = '/me/books/' + book + '/chapters/';
    this.command = command;
    this.csrf = csrf;
    this.fetcher = fetcher;
    this.signal = signal;
  }

  async request(path, options = {}, missing = false) {
    const response = await this.fetcher(this.base + path, {
      credentials: 'same-origin', cache: 'no-store', signal: this.signal, ...options,
    });
    const data = await response.json().catch(() => null);
    if (missing && response.status === 404) {
      // The mounted queue returns a JSON error when it has no active job.
      // A router-level 404 is not a usable upload capability.
      this.queueAvailable = Boolean(data && typeof data.error === 'string');
      return null;
    }
    if (!response.ok || !data || typeof data !== 'object') {
      const error = new Error(data?.error || 'Сервер не подтвердил запрос (' + response.status + ').');
      error.status = response.status;
      throw error;
    }
    return data;
  }

  post(action, bytes, binary = false) {
    return this.request('import-queue?upload=' + action, {
      method:'POST',
      headers:{
        'Content-Type':binary ? 'application/octet-stream' : 'application/json',
        'X-CSRF-Token':this.csrf, 'X-Import-Command':this.command,
      },
      body:bytes,
    });
  }

  begin(manifest) { return this.post('begin', JSON.stringify(manifest)); }
  probe() { return this.post('probe', ''); }
  abandon(manifest) { return this.post('abandon', JSON.stringify(manifest)); }
  finish() { return this.post('finish', ''); }
  cancelUpload() { return this.post('cancel', ''); }
  latest() { return this.request('import-jobs/latest', {}, true); }
  status(id) { return this.request('import-jobs/' + id); }
  cancelJob(id) {
    return this.request('import-jobs/' + id + '/cancel', {
      method:'POST', headers:{'Content-Type':'application/json'},
      body:JSON.stringify({csrf_token:this.csrf}),
    });
  }

  async transfer(manifest, call, stop, progress) {
    if (stop()) return null;
    const begin = await this.begin(manifest);
    if (begin.status !== 'uploading') return { job:importJobId(begin) };
    const mask = begin.verified_mask;
    if (!Number.isSafeInteger(begin.parts) || begin.parts < 1 || begin.parts > 32
      || begin.parts !== manifest.parts.length || !Number.isSafeInteger(mask)
      || mask < 0 || mask > 2 ** begin.parts - 1) {
      throw new Error('Сервер вернул некорректные квитанции.');
    }
    await call('confirmation-restart');
    let acknowledged = 0;
    const total = manifest.parts.reduce((sum, part) => sum + part.chapters, 0);
    for (let index = 0; index < manifest.parts.length; index++) {
      if (stop()) return null;
      const skip = ((mask >>> index) & 1) !== 0;
      const part = await call('confirmation-next', {skip});
      const descriptor = manifest.parts[index];
      if (!part || part.index !== index || part.count !== descriptor.chapters
        || (!skip && (!(part.bytes instanceof Uint8Array) || part.bytes.byteLength !== descriptor.bytes))) {
        throw new Error('Подготовленные части изменились.');
      }
      if (stop()) return null;
      if (!skip) {
        const receipt = await this.post('part&index=' + index, part.bytes, true);
        if (receipt.received !== true || receipt.index !== index) throw new Error('Часть не подтверждена сервером.');
      }
      acknowledged += part.count;
      progress(acknowledged, total);
    }
    if (stop()) return null;
    if (await call('confirmation-next') !== null) throw new Error('Лишняя часть импорта.');
    if (stop()) return null;
    return { job:importJobId(await this.finish()) };
  }
}

if (typeof module !== 'undefined' && module.exports) module.exports = { ImportUploadClient, importJobId };
