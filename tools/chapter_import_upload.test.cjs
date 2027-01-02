'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const {ImportUploadClient}=require('../crates/web/assets/chapter-import-upload.js');
const manifest={parts:[{bytes:24,chapters:1},{bytes:25,chapters:1},{bytes:26,chapters:1}]};
function setup() {
  let mask=0, job=null, position=0, fail=true;
  const calls=[];
  const fetcher=async (url,options)=>{
    const action=new URL(url,'https://test.invalid').searchParams.get('upload');
    const index=Number(new URL(url,'https://test.invalid').searchParams.get('index'));
    calls.push({action,index,options});
    assert.equal(options.headers['X-Import-Command'],'a'.repeat(43));
    assert.equal(options.headers['X-CSRF-Token'],'csrf');
    assert.equal(options.credentials,'same-origin');
    let data;
    if(action==='begin') data=job || {status:'uploading',parts:3,verified_mask:mask};
    else if(action==='part') {
      assert.equal(options.headers['Content-Type'],'application/octet-stream');
      assert.equal(options.body.byteLength,manifest.parts[index].bytes);
      mask|=1<<index;
      if(index===1&&fail){fail=false;throw Error('response lost');}
      data={received:true,index};
    } else if(action==='finish') {
      assert.equal(mask,7);
      job={job_id:42,status:'queued'};
      data=job;
    } else throw Error('unexpected request');
    return {ok:true,status:200,json:async()=>data};
  };
  const call=async (action,{skip}={})=>{
    if(action==='confirmation-restart'){position=0;return;}
    assert.equal(action,'confirmation-next');
    if(position===3)return null;
    const index=position++;
    return {index,count:1,...(skip?{}:{bytes:new Uint8Array(manifest.parts[index].bytes)})};
  };
  return {client:new ImportUploadClient('8','a'.repeat(43),'csrf',fetcher),calls,call};
}
test('retry same manifest sends only missing parts and finish replays the same job',async()=>{
  const {client,calls,call}=setup();
  await assert.rejects(()=>client.transfer(manifest,call,()=>false,()=>{}),/response lost/);
  const progress=[];
  assert.deepEqual(await client.transfer(manifest,call,()=>false,(n)=>progress.push(n)),{job:'42'});
  assert.deepEqual(calls.filter(c=>c.action==='part').map(c=>c.index),[0,1,2]);
  assert.deepEqual(progress,[1,2,3]);
  assert.deepEqual(await client.transfer(manifest,call,()=>false,()=>{}),{job:'42'});
  assert.equal(calls.filter(c=>c.action==='finish').length,1);
});
test('stop before first request or between acknowledged parts never finishes',async()=>{
  const {client,calls,call}=setup();
  assert.equal(await client.transfer(manifest,call,()=>true,()=>{}),null);
  assert.equal(calls.length,0);
  let stop=false;
  assert.equal(await client.transfer(manifest,call,()=>stop,()=>{stop=true}),null);
  assert.deepEqual(calls.map(c=>c.action),['begin','part']);
});
test('invalid receipt bitmap prevents sending any binary part',async()=>{
  const client=new ImportUploadClient('8','a'.repeat(43),'csrf',async()=>({
    ok:true,status:200,json:async()=>({status:'uploading',parts:3,verified_mask:8}),
  }));
  await assert.rejects(()=>client.transfer(manifest,()=>{throw Error('worker called');},()=>false,()=>{}),/квитанции/);
});

test('unmounted queue is distinct from mounted queue with no active job',async()=>{
  for(const [json,expected] of [[null,false],[{error:'Активное задание не найдено.'},true]]){
    const client=new ImportUploadClient('8','a'.repeat(43),'csrf',async()=>({
      ok:false,status:404,json:async()=>json,
    }));
    assert.equal(await client.latest(),null);
    assert.equal(client.queueAvailable,expected);
  }
});
