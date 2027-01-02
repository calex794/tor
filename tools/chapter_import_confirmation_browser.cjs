'use strict';

// Real page and actual worker, controlled transport replies. The PG suite
// independently proves the HTTP server's storage, fencing and atomic writer.
const assert=require('node:assert/strict');
const {createHash}=require('node:crypto');

function rows(bytes) {
  assert.equal(bytes.subarray(0,8).toString('ascii'),'TORIMP2\0');
  let offset=12;
  const output=[];
  for(let i=0;i<bytes.readUInt32BE(8);i++){
    const number=bytes.readInt32BE(offset);
    const titleSize=bytes.readUInt16BE(offset+4);
    const bodySize=bytes.readUInt32BE(offset+6);
    offset+=10;
    const title=bytes.subarray(offset,offset+titleSize).toString('utf8');
    offset+=titleSize;
    const body=bytes.subarray(offset,offset+bodySize).toString('utf8');
    offset+=bodySize;
    output.push({number,title,body});
  }
  assert.equal(offset,bytes.length);
  return output;
}

async function inspectConfirmation(page,base,id,fixture){
  const prefix=base+'/me/books/'+id+'/chapters/';
  const queue=prefix+'import-queue?**';
  const status=prefix+'import-jobs/910003';
  let manifest=null,key=null,mask=0,partCalls=0,beginCalls=0,finishCalls=0,probes=0;
  let received=[];
  const onQueue=async route=>{
    const request=route.request();
    const url=new URL(request.url());
    const action=url.searchParams.get('upload');
    const headers=request.headers();
    assert.match(headers['x-import-command'],/^[A-Za-z0-9_-]{43}$/);
    assert.match(headers['x-csrf-token'],/^[A-Za-z0-9_-]{43}$/);
    key??=headers['x-import-command'];
    assert.equal(headers['x-import-command'],key);
    if(action==='probe'){
      probes++;
      assert.equal(request.postDataBuffer()?.length || 0,0);
      assert(manifest);
      return route.fulfill({json:{status:'uploading',parts:manifest.parts.length,verified_mask:mask}});
    }
    if(action==='begin'){
      beginCalls++;
      const data=request.postDataJSON();
      if(manifest)assert.deepEqual(data,manifest);
      else manifest=data;
      assert.equal(data.parts.reduce((n,p)=>n+p.chapters,0),2);
      return route.fulfill({json:{status:'uploading',parts:data.parts.length,verified_mask:mask}});
    }
    if(action==='part'){
      partCalls++;
      const index=Number(url.searchParams.get('index'));
      const bytes=request.postDataBuffer();
      assert.equal(headers['content-type'],'application/octet-stream');
      assert.equal(bytes.length,manifest.parts[index].bytes);
      assert.equal(createHash('sha256').update(bytes).digest('hex'),manifest.parts[index].sha256);
      received.push(...rows(bytes));
      mask|=1<<index;
      // The server accepted this immutable part but its response was lost.
      return route.abort('failed');
    }
    if(action==='finish'){
      finishCalls++;
      assert.equal(mask,2**manifest.parts.length-1);
      return route.fulfill({json:{job_id:910003,status:'queued'}});
    }
    throw new Error('unexpected structured upload action '+action);
  };
  const onStatus=route=>route.fulfill({json:{job_id:910003,status:'failed',saved_count:0,error_code:'import_conflict'}});
  await page.route(queue,onQueue);
  await page.route(status,onStatus);
  try{
    const confirm=page.locator('#chapter-import-confirm');
    await confirm.click();
    await page.waitForFunction(()=>document.getElementById('chapter-import-status').textContent.includes('Повторите подтверждение'));
    assert.equal(await confirm.isEnabled(),true);
    assert.equal(await page.locator('#chapter-import-file').isDisabled(),true);
    assert.equal(await page.locator('#import-local-editor').isDisabled(),true);
    // Close the in-memory worker and page state. Only the durable journal
    // and exact accepted part receipt survive.
    await page.reload();
    await page.waitForFunction(()=>!document.getElementById('chapter-import-file').disabled);
    assert.equal(probes,1);
    assert.equal(await confirm.isDisabled(),true);
    assert.equal(await page.locator('#chapter-import-cancel').isVisible(),true);
    await page.locator('#chapter-import-file').setInputFiles(fixture);
    await page.locator('#chapter-import-preview').click();
    await page.locator('#import-local-editor').waitFor({state:'visible'});
    assert.equal(await page.locator('#import-local-editor').isDisabled(),true);
    await confirm.click();
    await page.locator('#chapter-import-restart').waitFor({state:'visible'});
    assert.equal(beginCalls,2);
    assert.equal(partCalls,1);
    assert.equal(finishCalls,1);
    assert.equal(probes,1);
    const saved=await page.evaluate(async()=>{
      const root=document.getElementById('chapter-import');
      return new ImportResumeStore(root.dataset.importOwner,root.dataset.bookId,indexedDB).read();
    });
    assert.equal(saved,null,'terminal job left local approval metadata');
    assert.deepEqual(received.map(r=>r.number),[3,4]);
    assert(received[0].body.includes('Глава 99: Ложная граница'));
    assert(!received.some(r=>r.body.includes('Сохранённая глава')));
    assert.equal(await confirm.isDisabled(),true);
    assert.match(await page.locator('#chapter-import-status').textContent(),/Главы не сохранены/);
    const restart=page.locator('#chapter-import-restart');
    assert.match(await restart.getAttribute('href'),/\/chapters\/import$/);
    console.log('TOR_IMPORT_LOCAL_CONFIRMATION_OK',id,'same command after lost reply; only selected exact records');
  }finally{
    await page.unroute(queue,onQueue);
    await page.unroute(status,onStatus);
  }
}
module.exports={inspectConfirmation};
