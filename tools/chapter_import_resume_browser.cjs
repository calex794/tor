'use strict';
const assert=require('node:assert/strict');

async function inspectResume(page,fixture) {
  const confirm=page.locator('#chapter-import-confirm');
  const file=page.locator('#chapter-import-file');
  const check=page.locator('#chapter-import-preview');
  const editor=page.locator('#import-local-editor');
  await page.waitForFunction(()=>!document.getElementById('import-local-editor').disabled);
  const stored=await page.evaluate(async()=>{
    const root=document.getElementById('chapter-import');
    const storage=new ImportResumeStore(root.dataset.importOwner,root.dataset.bookId,indexedDB);
    const current=await storage.read();
    const otherOwner=new ImportResumeStore(root.dataset.importOwner==='1'?'2':'1',root.dataset.bookId,indexedDB);
    // Isolate CAS checks from the actual fixture's journal.
    const scratch=new ImportResumeStore('9223372036854775806','9223372036854775805',indexedDB);
    const old=await scratch.read();
    if(old)await scratch.clear(old.revision);
    const first=await scratch.save(null,current.record);
    const second=await scratch.save(first.revision,current.record);
    let stale=false;
    try{await scratch.save(first.revision,current.record);}catch(_){stale=true;}
    await scratch.clear(second.revision);
    const third=await scratch.save(null,current.record);
    let aba=false;
    try{await scratch.clear(first.revision);}catch(_){aba=true;}
    await scratch.clear(third.revision);
    return {current,other:await otherOwner.read(),stale,aba};
  });
  assert.equal(stored.other,null);
  assert(stored.stale && stored.aba);
  assert.deepEqual(stored.current.record.edits.map(edit=>edit.action),['merge','split','undo']);
  assert.equal(stored.current.record.approval,null);
  assert(!JSON.stringify(stored.current).includes('Сохранённая глава'));
  assert(!JSON.stringify(stored.current).includes('Первая строка'));
  assert(!JSON.stringify(stored.current).includes('local-preview.txt'));

  const canonical=page.url().split('?')[0];
  await page.locator('#chapter-import-format-switch').click();
  assert.equal(page.url(),canonical,'format switch discarded manual edits');
  assert.match(await page.locator('#chapter-import-status').textContent(),/сбросьте локальные правки/);
  await page.goto(canonical+'?view=legacy');
  await page.getByText(/Есть сохранённая разметка TXT/).waitFor();
  assert.equal(await file.isDisabled(),true,'direct archive view bypassed local journal');
  await page.locator('#chapter-import-format-switch').click();
  await page.waitForURL(canonical);
  await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
  assert.equal(await confirm.isDisabled(),true);
  assert.match(await page.locator('#import-local-resume-notice').textContent(),/Найдена сохранённая разметка/);
  const different=Buffer.from(fixture.buffer);
  const offset=different.indexOf(Buffer.from('xxxxxxxx'));
  assert(offset>=0);
  different[offset]=121;
  assert.equal(different.length,fixture.buffer.length);
  await file.setInputFiles({...fixture,buffer:different});
  await check.click();
  const error=page.locator('#import-local-file-error');
  await error.waitFor({state:'visible'});
  assert.match(await error.textContent(),/не соответствует/);
  assert.equal(await confirm.isDisabled(),true);
  assert.equal(await editor.isHidden(),true);

  await file.setInputFiles(fixture);
  await check.click();
  await editor.waitFor({state:'visible'});
  assert.match(await page.locator('#import-local-resume-notice').textContent(),/Операций: 3/);
  assert.deepEqual(await page.locator('#import-local-rows tr').evaluateAll(rows=>rows.map(row=>row.dataset.number)),['1','2','3','4']);
  assert.equal(await confirm.isEnabled(),true);
  console.log('TOR_IMPORT_LOCAL_RESUME_OK same-size mismatch, exact replay, metadata-only IDB, owner scope and CAS');
}

module.exports={inspectResume};
