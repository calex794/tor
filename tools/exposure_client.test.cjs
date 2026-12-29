'use strict';
// Execute the production observer with a deterministic clock/visibility source.
// Actual Chromium geometry and native navigation are covered separately.
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const path=require('node:path');
const source=fs.readFileSync(path.join(__dirname,'../crates/web/assets/flow_observations.js'),'utf8');
function fixture(respond=()=>Promise.resolve({status:204}), marker=null, ordinals=['0']) {
  let now=0,next=0,intersection;
  const timers=new Map(),callbacks=new Map(),sent=[],compact=[];
  class Element {
    constructor(ordinal='0',proof='A'.repeat(43)){this.isConnected=true;this.handlers=new Map();this.ordinal=ordinal;this.proof=proof;}
    getAttribute(name){return name==='data-flow-index'?this.ordinal:this.proof;}
    addEventListener(name,fn){this.handlers.set(name,fn);}
    contains(link){return link===this.link;}
    closest(){return this;}
  }
  const elements=ordinals.map((ordinal,index)=>new Element(ordinal,String.fromCharCode(65+index).repeat(43)));
  const element=elements[0];for(const item of elements)item.link=new Element();
  const document={visibilityState:'visible',querySelector:selector=>{
    assert.equal(selector,'meta[name="tor-flow-page"]');
    return marker;
  },querySelectorAll:()=>elements,addEventListener:(name,fn)=>callbacks.set(name,fn)};
  function IntersectionObserver(callback){intersection=callback;this.observe=()=>{};}
  const context={document,Element,IntersectionObserver,performance:{now:()=>now},
    window:{IntersectionObserver,addEventListener:(name,fn)=>callbacks.set(name,fn)},
    setTimeout:(fn,delay)=>{const id=++next;timers.set(id,{at:now+delay,fn});return id;},clearTimeout:id=>timers.delete(id),
    atob,
    fetch:(url,options)=>{
      if(options.headers['Content-Type']==='application/octet-stream')compact.push(Buffer.from(options.body));
      else sent.push({url,options,body:JSON.parse(options.body)});
      return respond(url,options);
    }};
  vm.runInNewContext(source,context);
  async function flush(){for(let i=0;i<8;i++)await Promise.resolve();}
  async function advance(duration){await flush();const until=now+duration;for(;;){const due=[...timers].filter(([,t])=>t.at<=until).sort((a,b)=>a[1].at-b[1].at)[0];if(!due)break;timers.delete(due[0]);now=due[1].at;due[1].fn();await flush();}now=until;await flush();}
  return {sent,compact,element,advance,ratio:value=>intersection([{target:element,intersectionRatio:value}]),
    visible:state=>{document.visibilityState=state;callbacks.get('visibilitychange')();},
    pagehide:()=>callbacks.get('pagehide')(),click:()=>element.handlers.get('click')({target:element.link})};
}
test('continuous 60% in foreground resets on hidden and below-threshold transitions',async()=>{
  const f=fixture();f.ratio(.59);await f.advance(3000);assert.equal(f.sent.filter(e=>e.body.kind==='view').length,0);
  f.ratio(.6);await f.advance(600);f.ratio(.59);await f.advance(600);assert.equal(f.sent.filter(e=>e.body.kind==='view').length,0);
  f.ratio(.6);await f.advance(600);f.visible('hidden');await f.advance(5000);assert.equal(f.sent.filter(e=>e.body.kind==='view').length,0);
  f.visible('visible');await f.advance(1009);assert.equal(f.sent.filter(e=>e.body.kind==='view').length,0);await f.advance(1);
  const views=f.sent.filter(e=>e.body.kind==='view');assert.equal(views.length,1);assert.equal(views[0].body.visible_percent,60);assert.equal(views[0].body.continuous_visible_ms,1010);assert.equal(views[0].body.foreground,true);
  f.ratio(0);f.ratio(1);await f.advance(5000);assert.equal(f.sent.filter(e=>e.body.kind==='view').length,1);
});
test('clicks neither await delivery nor manufacture views; each event is one-shot',async()=>{
  const f=fixture(()=>new Promise(()=>{}));
  assert.equal(f.click(),undefined);f.click();assert.deepEqual(f.sent.map(e=>e.body.kind),['rendered','click']);
  for(const event of f.sent){assert.equal(event.url,'/api/v1/flow/observations');assert.deepEqual(Object.keys(event.body).sort(),['kind','proof']);assert.equal(event.options.credentials,'same-origin');assert.equal(event.options.keepalive,true);}
  f.ratio(1);await f.advance(500);f.pagehide();await f.advance(3000);assert.equal(f.sent.filter(e=>e.body.kind==='view').length,0);
});
test('registration/outage retries are bounded and loss never creates a successful event',async()=>{
  const f=fixture(()=>Promise.resolve({status:425}));await f.advance(0);await f.advance(3000);
  assert.equal(f.sent.length,4);assert.ok(f.sent.every(e=>e.body.kind==='rendered'));await f.advance(100000);assert.equal(f.sent.length,4);
  const disconnected=fixture(()=>Promise.reject(new Error('offline')));await disconnected.advance(5000);assert.equal(disconnected.sent.length,1);
  disconnected.ratio(1);disconnected.element.isConnected=false;await disconnected.advance(1200);assert.equal(disconnected.sent.filter(e=>e.body.kind==='view').length,0);
});
test('compact mode flushes before hidden suspension and retries the same bytes after a lost response',async()=>{
  let attempts=0;
  const f=fixture((_,options)=>{
    if(options.headers['Content-Type']==='application/json')return Promise.resolve({status:204});
    return attempts++===0 ? Promise.reject(new Error('response lost')) : Promise.resolve({status:409});
  },{content:'A'.repeat(43),dataset:{cards:'1'}});
  assert.equal(f.compact.length,0);
  f.visible('hidden'); // Do not advance timers or emit pagehide first.
  assert.equal(f.compact.length,1);
  const bytes=Buffer.alloc(39);bytes.set([1,1,1,0]);bytes[36]=1;
  assert.deepEqual(f.compact[0],bytes);
  assert.deepEqual(f.sent.map(e=>e.body.kind),['rendered']);
  await f.advance(3000);
  assert.deepEqual(f.compact,[bytes,bytes]); // Rejection stops later retries.
});
test('a count mismatch keeps only legacy delivery',async()=>{
  const f=fixture(undefined,{content:'A'.repeat(43),dataset:{cards:'2'}});
  f.visible('hidden');f.pagehide();await f.advance(10000);
  assert.deepEqual(f.sent.map(e=>e.body.kind),['rendered']);
  assert.deepEqual(f.compact,[]);
});

test('reordered DOM keeps server ordinals and rejects duplicate or absent ordinals',async()=>{
  const marker={content:'A'.repeat(43),dataset:{cards:'2'}};
  const f=fixture(undefined,marker,['1','0']);
  f.ratio(1);await f.advance(1200);
  assert.equal(f.compact.length,2);
  assert.equal(f.compact[0][36],3);
  assert.equal(f.compact[1][37],2,'view must belong to server ordinal 1, not DOM ordinal 0');
  for(const order of [['0','0'],['0',null],['0','2']]){
    const rejected=fixture(undefined,marker,order);
    await rejected.advance(1200);
    assert.equal(rejected.compact.length,0);
    assert.equal(rejected.sent.length,2,'legacy observation must remain active');
  }
});

test('heartbeat is opt-in, page-local, foreground-only and stops on pagehide',async()=>{
  const credentials=[];
  const f=fixture((_,options)=>{
    if(options.body?.[0]===2)credentials.push(options.credentials);
    return Promise.resolve({status:204});
  },{content:'A'.repeat(43),dataset:{cards:'1',heartbeat:'1'}});
  const beats=()=>f.compact.filter(frame=>frame[0]===2);
  await f.advance(29999);assert.equal(beats().length,0);
  await f.advance(1);assert.equal(beats().length,1);assert.equal(beats()[0].length,34);assert.equal(beats()[0][1],1);
  f.visible('hidden');await f.advance(10000);f.visible('visible');await f.advance(20000);
  assert.equal(beats().length,1);
  await f.advance(30000);assert.deepEqual(beats().map(frame=>frame[1]),[1,3]);
  assert.deepEqual(credentials,['omit','omit']);
  f.pagehide();await f.advance(900000);assert.equal(beats().length,2);
  const off=fixture(undefined,{content:'A'.repeat(43),dataset:{cards:'1'}});
  await off.advance(900000);assert.equal(off.compact.filter(frame=>frame[0]===2).length,0);
});
test('heartbeat retries the identical slot and caps uninterrupted pages at 29 claims',async()=>{
  let first=true;
  const f=fixture((_,options)=>{
    if(options.body?.[0]===2 && first){first=false;return Promise.reject(new Error('lost response'));}
    return Promise.resolve({status:204});
  },{content:'A'.repeat(43),dataset:{cards:'1',heartbeat:'1'}});
  await f.advance(900000);
  const beats=f.compact.filter(frame=>frame[0]===2);
  assert.equal(beats.length,30);
  assert.deepEqual(beats[0],beats[1]);
  assert.deepEqual(beats.slice(1).map(frame=>frame[1]),Array.from({length:29},(_,i)=>i+1));
});
