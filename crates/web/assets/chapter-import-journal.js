'use strict';

// S023 persistent format: only versioned settings, SHA-256 commitments,
// explicit user edits and immutable upload descriptors. No Blob, source
// name/path, original headings/bodies, cookies, CSRF, or storage URL.
const IMPORT_JOURNAL_VERSION = 1;
const IMPORT_JOURNAL_BYTES = 2 * 1024 * 1024;
const IMPORT_JOURNAL_EDITS = 10_000;
const IMPORT_RESUME_HASH = /^[a-f0-9]{64}$/;
const IMPORT_RESUME_COMMAND = /^[A-Za-z0-9_-]{43}$/;
const IMPORT_RESUME_ID = /^(?:0|[1-9][0-9]{0,18})$/;

function resumeError() { return new Error('Сохранённая разметка повреждена или имеет неизвестный формат.'); }
function resumeInt(value, min, max) {
  if (!Number.isSafeInteger(value) || value < min || value > max) throw resumeError();
  return value;
}
function resumeBool(value) {
  if (typeof value !== 'boolean') throw resumeError();
  return value;
}
function resumeString(value, expression) {
  if (typeof value !== 'string' || !expression.test(value)) throw resumeError();
  return value;
}
function resumeTitle(value) {
  if (typeof value !== 'string' || !value.trim() || Array.from(value).length > 200
    || /[\u0000-\u001f\u007f-\u009f]/u.test(value)) throw resumeError();
  return value;
}

function normalizeImportPattern(value) {
  if (['auto','russian','english','numbered'].includes(value)) return value;
  if (!value || value.kind !== 'custom' || typeof value.expression !== 'string'
    || !value.expression.length || value.expression.length > 256) throw resumeError();
  return {kind:'custom',expression:value.expression,ignoreCase:resumeBool(value.ignoreCase),
    sequence:resumeBool(value.sequence)};
}

function normalizeImportContext(value) {
  if (!value || !['utf-8','windows-1251'].includes(value.encoding)) throw resumeError();
  const publicBook = resumeBool(value.publicBook);
  const readerVisibleBook = resumeBool(value.readerVisibleBook);
  if (readerVisibleBook && !publicBook) throw resumeError();
  return {
    bytes:resumeInt(value.bytes,1,30_000_000),
    sha256:resumeString(value.sha256,IMPORT_RESUME_HASH),
    encoding:value.encoding,
    pattern:normalizeImportPattern(value.pattern),
    reviewedDigest:resumeString(value.reviewedDigest,IMPORT_RESUME_HASH),
    revision:resumeString(value.revision,IMPORT_RESUME_ID),
    highest:resumeInt(value.highest,0,2147483647),
    publicBook,readerVisibleBook,
  };
}

function sameImportContext(a,b) {
  return JSON.stringify(normalizeImportContext(a)) === JSON.stringify(normalizeImportContext(b));
}

function normalizeImportEdit(action, payload = {}) {
  const offset = v => resumeInt(v,0,30_000_000);
  const number = v => v === null ? null : resumeInt(v,1,1_000_000);
  if (action === 'edit') {
    if (!payload.patch || typeof payload.patch !== 'object') throw resumeError();
    const patch = {};
    if (Object.hasOwn(payload.patch,'number')) patch.number = number(payload.patch.number);
    if (Object.hasOwn(payload.patch,'title')) patch.title = resumeTitle(payload.patch.title);
    if (Object.hasOwn(payload.patch,'selected')) patch.selected = resumeBool(payload.patch.selected);
    if (!Object.keys(patch).length) throw resumeError();
    return {action,start:offset(payload.start),patch};
  }
  if (action === 'renumber') return {action,first:resumeInt(payload.first,1,1_000_000)};
  if (action === 'merge') return {action,start:offset(payload.start)};
  if (action === 'undo') return {action};
  if (action === 'split') return {action,parentStart:offset(payload.parentStart),start:offset(payload.start),
    number:resumeInt(payload.number,1,1_000_000),title:resumeTitle(payload.title),
    useLineAsHeading:resumeBool(payload.useLineAsHeading)};
  throw resumeError();
}

async function applyImportEdit(index, operation) {
  const op = normalizeImportEdit(operation.action,operation);
  switch (op.action) {
    case 'edit': index.edit(op.start,op.patch); break;
    case 'renumber': index.renumber(op.first); break;
    case 'merge': index.merge(op.start); break;
    case 'undo': index.undo(); break;
    case 'split': await index.split(op.parentStart,op.start,op.number,op.title,op.useLineAsHeading); break;
    default: throw resumeError();
  }
  return op;
}

function normalizeImportManifest(value,context) {
  if (!value || !Array.isArray(value.parts) || !value.parts.length || value.parts.length > 32) throw resumeError();
  const manifest = {
    fingerprint:resumeString(value.fingerprint,IMPORT_RESUME_HASH),
    reviewed_digest:resumeString(value.reviewed_digest,IMPORT_RESUME_HASH),
    reviewed_revision:resumeString(value.reviewed_revision,IMPORT_RESUME_ID),
    reviewed_highest:resumeInt(value.reviewed_highest,0,2147483647),
    public_book:resumeBool(value.public_book),
    reader_visible_book:resumeBool(value.reader_visible_book),
    publish_now:resumeBool(value.publish_now),
    parts:value.parts.map(part=>({
      bytes:resumeInt(part.bytes,12,8*1024*1024),
      chapters:resumeInt(part.chapters,1,1_000_000),
      sha256:resumeString(part.sha256,IMPORT_RESUME_HASH),
    })),
  };
  if (manifest.reviewed_digest !== context.reviewedDigest
    || manifest.reviewed_revision !== context.revision || manifest.reviewed_highest !== context.highest
    || manifest.public_book !== context.publicBook || manifest.reader_visible_book !== context.readerVisibleBook
    || (manifest.publish_now && !manifest.public_book)) throw resumeError();
  return manifest;
}

function normalizeImportResume(value) {
  if (!value || value.version !== IMPORT_JOURNAL_VERSION || !Array.isArray(value.edits)
    || value.edits.length > IMPORT_JOURNAL_EDITS) throw resumeError();
  const context = normalizeImportContext(value.context);
  const approval = value.approval === null ? null : {
    command:resumeString(value.approval?.command,IMPORT_RESUME_COMMAND),
    manifest:normalizeImportManifest(value.approval?.manifest,context),
  };
  const clean = {version:IMPORT_JOURNAL_VERSION,context,
    edits:value.edits.map(op=>normalizeImportEdit(op?.action,op)),
    publishNow:resumeBool(value.publishNow),approval};
  if (approval && approval.manifest.publish_now !== clean.publishNow) throw resumeError();
  // UTF-16 upper bound without allocating another encoded text buffer.
  if (JSON.stringify(clean).length * 2 > IMPORT_JOURNAL_BYTES) {
    throw new Error('Журнал локальных правок слишком большой для сохранения.');
  }
  return clean;
}

async function replayImportEdits(index, saved, context) {
  const record = normalizeImportResume(saved);
  if (!sameImportContext(record.context,context)) {
    throw new Error('Файл, настройки или оглавление изменились. Старую разметку нельзя применить автоматически.');
  }
  // The caller discards the entire fresh worker if any operation fails.
  // Never publish a partial replay as the restored selection.
  for (const operation of record.edits) await applyImportEdit(index,operation);
  return record.edits.length;
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = {normalizeImportPattern,normalizeImportContext,sameImportContext,
    normalizeImportEdit,applyImportEdit,normalizeImportManifest,normalizeImportResume,replayImportEdits};
}
