'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const { ImportSha256, ImportContentFingerprint, importHex } = require('../crates/web/assets/chapter-import-fingerprint.js');
const { PreparedImport } = require('../crates/web/assets/chapter-import-prepare.js');

const nativeHash = bytes => createHash('sha256').update(bytes).digest('hex');
const u64 = value => { const bytes = Buffer.alloc(8); bytes.writeBigUInt64BE(BigInt(value)); return bytes; };
const i32 = value => { const bytes = Buffer.alloc(4); bytes.writeInt32BE(value); return bytes; };

function canonical(book, rows, mode) {
  const hash = createHash('sha256').update('tor-chapter-import-v1').update(u64(book)).update(u64(rows.length));
  for (const row of rows) {
    hash.update(i32(row.number));
    for (const value of [row.title, row.body]) {
      const bytes = Buffer.from(value);
      hash.update(u64(bytes.length)).update(bytes);
    }
  }
  const digest = hash.digest();
  return mode ? createHash('sha256').update(mode).update(digest).digest('hex') : digest.toString('hex');
}

test('incremental SHA-256 matches native crypto across padding and arbitrary chunks', () => {
  for (const size of [0,1,55,56,57,63,64,65,127,128,129,4096,1048577]) {
    const bytes = Uint8Array.from({ length:size }, (_, i) => (i * 131 + 19) & 255);
    for (const chunk of [1,7,64,113,8192]) {
      const hash = new ImportSha256();
      for (let i = 0; i < size; i += chunk) hash.update(bytes.subarray(i,i+chunk));
      assert.equal(importHex(hash.digest()), nativeHash(bytes), size + '/' + chunk);
    }
  }
  assert.equal(importHex(new ImportSha256().digest()), 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
});

function fixture() {
  const rows = Array.from({length: 1501}, (_, i) => ({
    number:i+1, title:'Глава '+(i+1)+' 😀',
    body:'  Строка\nГлава 999: ложная граница\nКонец\n',
  }));
  const calls = [];
  const source = {
    count:rows.length,
    range(i) { return rows[i]; },
    selected(row) { return row.number > 1000; },
    async row(i) { calls.push(['title',i]); return rows[i]; },
    async body(i) { calls.push(['body',i]); return {text:rows[i].body}; },
  };
  return {rows, calls, source, summary:{canProject:true,selected:501,oversized:0}};
}

test('two-pass manifest matches native canonical fingerprints for all three publication modes', async () => {
  for (const [publicBook,publishNow,domain] of [
    [false,false,null], [true,false,'tor-public-chapter-append-v1'],
    [true,true,'tor-public-chapter-immediate-append-v1'],
  ]) {
    const {rows, calls, source, summary} = fixture();
    const book = '9007199254740993';
    const prepared = new PreparedImport(source,summary,{revision:123n,highest:1000,publicBook,readerVisibleBook:publicBook},book,publishNow,4096);
    const manifest = await prepared.prepare();
    assert.equal(manifest.fingerprint,canonical(book,rows.slice(1000),domain));
    assert.equal(manifest.reviewed_revision,'123');
    assert.equal(manifest.parts.reduce((n,p)=>n+p.chapters,0),501);
    assert(manifest.parts.length>1);
    let part;
    let index=0;
    while ((part=await prepared.next(index===0))!==null) {
      const descriptor=manifest.parts[index];
      assert.equal(part.index,index);
      if (index===0) assert.equal(part.bytes,undefined);
      else {
        assert.equal(part.bytes.byteLength,descriptor.bytes);
        assert.equal(nativeHash(part.bytes),descriptor.sha256);
      }
      index++;
    }
    assert.equal(index,manifest.parts.length);
    assert(calls.every(([,i])=>i>=1000));
    assert.equal(calls.length,501*4);
    prepared.restart();
    const replay=await prepared.next();
    assert.equal(nativeHash(replay.bytes),manifest.parts[0].sha256);
  }
});

test('manifest rejects regenerated changed bytes even with the same record length', async () => {
  const {rows,source,summary}=fixture();
  const prepared=new PreparedImport(source,summary,{revision:0n,highest:0,publicBook:false,readerVisibleBook:false},'42',false);
  await prepared.prepare();
  rows[1000].body=rows[1000].body.replace('Конец','Финал');
  await assert.rejects(()=>prepared.next(), /изменился/);
});
