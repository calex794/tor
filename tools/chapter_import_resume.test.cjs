'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const {createHash}=require('node:crypto');
const {scanSource}=require('../crates/web/assets/chapter-import-local.js');
const {normalizeImportResume,normalizeImportEdit,replayImportEdits,applyImportEdit,sameImportContext}=require('../crates/web/assets/chapter-import-journal.js');
const {PreparedImport}=require('../crates/web/assets/chapter-import-prepare.js');

const source='Глава 1: Уже есть\r\nOld\r\nГлава 2: Новая\r\nНачало 😀\r\nСтрока для разделения\r\nГлава 99: ложная граница\r\nПродолжение\r\nГлава 3: Далее\r\nКонец\r\n';
const context={bytes:Buffer.byteLength(source),sha256:createHash('sha256').update(source).digest('hex'),
  encoding:'utf-8',pattern:'auto',reviewedDigest:'a'.repeat(64),revision:'0',highest:1,publicBook:true,readerVisibleBook:true};
const empty=()=>({version:1,context,edits:[],publishNow:false,approval:null});

async function fresh(){
  const index=await scanSource(new Blob([source]),'utf-8');
  index.setOccupied([1]);
  return index;
}
async function snapshot(index){
  const rows=[];
  for(let i=0;i<index.count;i++){
    const row=await index.row(i);
    rows.push({row,body:(await index.body(i,false)).text});
  }
  return rows;
}
test('hash covers original bytes including BOM and CRLF, without whole source read',async()=>{
  const text='\uFEFF'+source+'x'.repeat(140000);
  const file=new Blob([text]);
  const hash=createHash('sha256');
  let largest=0,bytes=0;
  await scanSource(file,'utf-8','auto',()=>{},chunk=>{
    largest=Math.max(largest,chunk.byteLength);bytes+=chunk.byteLength;hash.update(chunk);
  });
  assert.equal(bytes,file.size);
  assert(largest<=65536);
  assert.equal(hash.digest('hex'),createHash('sha256').update(text).digest('hex'));
});
test('journal restores merge, split, edit, renumber, selection and undo exactly',async()=>{
  const original=await fresh();
  const journal=empty();
  const start=original.range(1).start;
  const falseStart=original.range(2).start;
  const last=original.range(3).start;
  const line=(await original.lines(start)).rows.find(row=>row.text==='Строка для разделения').start;
  const operations=[
    {action:'merge',start:falseStart},
    {action:'split',parentStart:start,start:line,number:8,title:'Ручная глава',useLineAsHeading:false},
    {action:'edit',start,title:'ignored',patch:{title:'Новое название'}},
    {action:'undo'},
    {action:'edit',start:last,patch:{selected:false}},
    {action:'renumber',first:5},
  ];
  for(const op of operations)journal.edits.push(await applyImportEdit(original,op));
  const recovered=await fresh();
  assert.equal(await replayImportEdits(recovered,JSON.parse(JSON.stringify(journal)),context),operations.length);
  assert.deepEqual(await snapshot(recovered),await snapshot(original));
  // Structural undo history survives reloading; independent title edit stays.
  original.undo(); recovered.undo();
  assert.deepEqual(await snapshot(recovered),await snapshot(original));
  assert.equal((await recovered.row(1)).title,'Новое название');
});
test('changed bytes, encoding, pattern, reviewed state and publication header reject replay',async()=>{
  const original=await fresh();
  const record=empty();
  record.edits.push(normalizeImportEdit('merge',{start:original.range(2).start}));
  for(const changed of [{sha256:'b'.repeat(64)},{encoding:'windows-1251'},{pattern:'english'},
    {reviewedDigest:'b'.repeat(64)},{revision:'1'},{highest:2},{readerVisibleBook:false}]){
    const current={...context,...changed};
    assert.equal(sameImportContext(context,current),false);
    const index=await fresh();
    await assert.rejects(()=>replayImportEdits(index,record,current),/изменились/);
    assert.equal(index.count,4);
  }
});
test('saved metadata strips foreign fields and rejects unsupported edits, versions and approval changes',()=>{
  const record={...empty(),filename:'secret.txt',csrf:'secret',body:'secret',edits:[
    {action:'edit',start:0,patch:{title:'Ручное название',body:'secret'},text:'secret'}
  ]};
  const clean=normalizeImportResume(record);
  assert(!JSON.stringify(clean).includes('secret'));
  assert.equal(clean.edits[0].patch.title,'Ручное название');
  assert.throws(()=>normalizeImportResume({...record,version:2}));
  assert.throws(()=>normalizeImportResume({...record,edits:[{action:'read-all'}]}));
  assert.throws(()=>normalizeImportResume({...record,edits:[{action:'edit',start:0,patch:{selected:'yes'}}]}));
});
test('regenerated selected manifest is identical to the approved metadata after replay',async()=>{
  const original=await fresh();
  const record=empty();
  record.edits.push(await applyImportEdit(original,{action:'merge',start:original.range(2).start}));
  const header={digest:context.reviewedDigest,revision:0n,highest:1,publicBook:true,readerVisibleBook:true};
  const prepare=index=>new PreparedImport(index,{canProject:true,...index.stats()},header,'42',false,256);
  const initial=await prepare(original).prepare();
  record.approval={command:'a'.repeat(43),manifest:initial};
  const clean=normalizeImportResume(record);
  const replay=await fresh();
  await replayImportEdits(replay,clean,context);
  assert.deepEqual(await prepare(replay).prepare(),clean.approval.manifest);
  assert.throws(()=>normalizeImportResume({...record,publishNow:true}));
});
