'use strict';
const assert = require('node:assert/strict');
const test = require('node:test');
const {encode, decode, encodeTransport, decodeTransport, createTracker, createSchedule} = require('./model.js');
const DAY = 86400000;
const a = {deep: assert.deepEqual, throws: assert.throws};
test("Rust wire golden and strict validation", () => (function(a) {
    const f={start:30,foreground:5,engaged:1,segments:0x8001};
    const golden=[1,30,0,0,0,0,0,0,0,5,0,0,0,1,0,0,0,1,128];
    a.deep([...encode(f)],golden);
    a.deep(decode(Uint8Array.from(golden)),f);
    a.throws(()=>decode(Uint8Array.from(golden.slice(0,18))));
    a.throws(()=>encode({...f,start:31}));
    a.throws(()=>encode({...f,engaged:2}));
    a.throws(()=>encode({...f,foreground:1<<30}));
    a.throws(()=>encode({start:0,foreground:0,engaged:0,segments:0}));
  })(a));

test("full foreground and engagement slots, no false partial slot", () => (function(a) {
    const t=createTracker(0);
    for(let n=0;n<=90000;n+=1000)t.sample(n,true,1);
    a.deep(t.snapshot(),[{start:0,foreground:7,engaged:7,segments:1}]);
    for(let n=91000;n<=120000;n+=1000)t.sample(n,true,1);
    a.deep(t.snapshot(),[{start:0,foreground:15,engaged:7,segments:1}]);
    t.activity(120000);
    for(let n=121000;n<=150000;n+=1000)t.sample(n,true,1);
    // Activity after the idle transition starts a new continuous claim.
    a.deep(t.snapshot(),[{start:0,foreground:31,engaged:7,segments:1}]);
  })(a));

test("hidden tabs, suspension and clock regression do not fill holes", () => (function(a) {
    const t=createTracker(500);
    for(let n=500;n<=20000;n+=500)t.sample(n,true,1);
    t.sample(21000,false,0);
    for(let n=30000;n<=45000;n+=1000)t.sample(n,true,2);
    t.sample(60000,true,2);
    for(let n=61000;n<=90000;n+=1000)t.sample(n,true,2);
    t.sample(89000,true,2);
    for(let n=91000;n<=120000;n+=1000)t.sample(n,true,2);
    a.deep(t.snapshot(),[{start:0,foreground:4,engaged:4,segments:3}]);
  })(a));

test("segment dwell and cumulative ACK race", () => (function(a) {
    const t=createTracker(0);
    t.sample(0,true,1);t.sample(500,true,2);t.sample(1000,true,2);
    a.deep(t.progress(),0);
    t.sample(1500,true,2);
    const old=t.pending()[0];
    a.deep(decode(old).segments,2);
    t.sample(2000,true,4);t.sample(3000,true,4);
    a.deep(t.acknowledge(old),false);
    const current=t.pending()[0];
    a.deep(decode(current).segments,6);
    a.deep(t.acknowledge(current),true);
    a.deep(t.pending().length,0);
    a.deep(t.acknowledge(current),false);
  })(a));

test("late duplicate windows and separate tab union", () => (function(a) {
    const x=createTracker(0),y=createTracker(30000);
    for(let n=0;n<=90000;n+=1000)x.sample(n,true,1);
    for(let n=30000;n<=120000;n+=1000)y.sample(n,true,2);
    const frames=[...x.snapshot(),...y.snapshot(),...x.snapshot()].reverse();
    const union=frames.reduce((m,f)=>({foreground:m.foreground|f.foreground,
      engaged:m.engaged|f.engaged,segments:m.segments|f.segments}),{foreground:0,engaged:0,segments:0});
    a.deep(union,{foreground:15,engaged:15,segments:3});
  })(a));

test("bounded lifetime and aligned window boundary", () => (function(a) {
    const t=createTracker(899000);
    t.sample(899000,true,1);t.sample(900000,true,1);
    for(let n=901000;n<=930000;n+=1000)t.sample(n,true,1);
    a.deep(t.snapshot(),[{start:30,foreground:1,engaged:1,segments:1}]);
    t.sample(899000+DAY,true,2);
    a.deep(t.progress(),1);
  })(a));

test("adaptive schedule never delays active send or exceeds five minutes", () => (function(a) {
    const s=createSchedule(0);
    a.deep(s.next(),30000);
    s.activity(20000);a.deep(s.next(),30000);
    let at=30000;
    for(const delta of [60000,120000,240000,300000,300000]){
      a.deep(s.due(at),true);s.advance(at,false);
      a.deep(s.next(),at+delta);at+=delta;
    }
    s.activity(at-100000);a.deep(s.next(),at-70000);
    s.advance(at-70000,true);a.deep(s.next(),at-40000);
  })(a));

test("52-byte compact envelope matches Rust and refuses other protocol versions", () => {
    const frame = {start:30,foreground:5,engaged:1,segments:0x8001};
    const tag = new Uint8Array(32).fill(165);
    const bytes = encodeTransport(tag, encode(frame));
    assert.deepEqual([...bytes], [3, ...Array(32).fill(165),
      1,30,0,0,0,0,0,0,0,5,0,0,0,1,0,0,0,1,128]);
    assert.deepEqual(decodeTransport(bytes), {tag,frame});
    for (const version of [0,1,2,4,255]) {
      const bad=bytes.slice();bad[0]=version;
      assert.throws(()=>decodeTransport(bad));
    }
    assert.throws(()=>decodeTransport(bytes.slice(0,51)));
    assert.throws(()=>decodeTransport(Uint8Array.from([...bytes,0])));
    assert.throws(()=>encodeTransport(tag.slice(0,31),encode(frame)));
    const bad=bytes.slice();bad[33]=2;
    assert.throws(()=>decodeTransport(bad));
});

test('automatic reader, two renewals, idle flush and complete UTC slots',async()=>{
  const vm=require('node:vm'), fs=require('node:fs'), path=require('node:path');
  const source=['flow_reading_core','flow_reading'].map(file=>
    fs.readFileSync(path.join(__dirname,'../../../crates/web/assets/'+file+'.js'),'utf8')).join('\n');
  const start=1797670001234, slots=new Set(), grants=[], errors=[], handlers={};
  let elapsed=0, tick;
  const span={getBoundingClientRect:()=>({top:0,bottom:400})};
  const article={isConnected:true,contains:node=>node===span,hasAttribute:()=>false,querySelectorAll:()=>[span],dataset:{freeProgressCsrf:'a'.repeat(43)},
    getBoundingClientRect:()=>({top:0,bottom:400,width:100,left:0,right:100,height:400})};
  const document={visibilityState:'visible',head:{querySelector:()=>({content:'c'.repeat(75)})},
    querySelector:()=>article,addEventListener(){},removeEventListener(){}};
  const context={document,performance:{now:()=>elapsed},innerWidth:100,innerHeight:500,
    getComputedStyle:()=>({visibility:'visible'}),
    window:{addEventListener(name,fn){handlers[name]=fn;},removeEventListener(){}},
    setInterval(fn){tick=fn;return 1;},clearInterval(){},setTimeout(){},
    AbortSignal:{timeout:()=>undefined},atob,fetch:async(url,params)=>{
      try {
        assert.equal(url,'/api/v1/flow/observations');
        assert.equal(params.credentials,'same-origin');
        const ts=start+elapsed;
        if(typeof params.body==='string'){
          const data=JSON.parse(params.body);
          assert.deepEqual(Object.keys(data).sort(),grants.length?['action','grant']:['action','offer']);
          assert.equal(data.action,grants.length?'renew':'start');
          const g={issued_at:Math.floor(ts/1000),expires_at:Math.floor(ts/1000)+900,
            server_time_ms:ts,grant:Buffer.alloc(32,grants.length+1).toString('base64url')};
          grants.push(g);
          return {status:200,json:async()=>g};
        }
        const b=Buffer.from(params.body);
        for(let i=0;i<b.length;i+=52) {
          const w=Number(b.readBigUInt64LE(i+34)), mask=b.readUInt32LE(i+42);
          const g=grants[b[i+1]-1];
          assert.ok(Math.floor(ts/1000)<g.expires_at);
          for(let k=0;k<30;k++) if ((mask>>k)&1){
            assert.ok(w+k>=Math.ceil(g.issued_at/30) && w+k<Math.floor(ts/30000));
            slots.add(w+k);
          }
        }
        return {status:204};
      } catch(error) {errors.push(error.message);return {status:400};}
    }};
  vm.runInNewContext('(() => {\n'+source+'\n})();',context);
  const settle=()=>new Promise(resolve=>setImmediate(resolve));
  for(let i=0;i<1900;i++) {await settle();elapsed+=1000;tick();}
  await settle();
  handlers.pagehide();
  await settle();
  assert.deepEqual(errors,[]);
  assert.equal(grants.length,3);
  assert.equal(slots.size,Math.floor((start+elapsed)/30000)-Math.ceil(start/30000));
});

test("private text geometry excludes forms and hidden pieces", () => {
    const {textGeometry}=require('../../../crates/web/assets/flow_reading_core.js');
    const boxes = scroll => Array.from({length:16}, (_,i) => {
        const top=i*2100-scroll;
        return {box:{left:0,right:800,width:800,top,bottom:top+100,height:100},visible:true};
    });
    assert.equal(textGeometry(boxes(0),800,100),1);
    assert.equal(textGeometry(boxes(200),800,100),0);
    assert.equal(textGeometry(boxes(2100),800,100),2);
    assert.equal(textGeometry(boxes(2150),800,100),0);
    const hidden=boxes(0);hidden[0].visible=false;
    assert.equal(textGeometry(hidden,800,100),0);
    const clipped=boxes(0);clipped[0].box.left=-500;clipped[0].box.right=300;
    assert.equal(textGeometry(clipped,800,100),0);
    assert.equal(textGeometry(Array(2049).fill(boxes(0)[0]),800,100),0);
});

test('fragmented visible text can measure time without inventing segment coverage', () => {
    const {textEvidence}=require('../../../crates/web/assets/flow_reading_core.js');
    const boxes = Array.from({length:160}, (_,i) => {
        const top=i*200;
        return {box:{left:0,right:800,width:800,top,bottom:top+30,height:30},visible:true};
    });
    // One short paragraph is fully visible; the rest of the viewport
    // is form/spacing. One paragraph is not a complete chapter segment.
    const shown=textEvidence(boxes,800,100);
    assert.deepEqual(shown,{segments:0,foreground:true});
    const hidden=boxes.map(x=>({...x,visible:false}));
    assert.deepEqual(textEvidence(hidden,800,100),{segments:0,foreground:false});
    const t=createTracker(0);
    for(let n=0;n<=30000;n+=1000)t.sample(n,true,shown.segments,shown.foreground);
    assert.deepEqual(t.snapshot(),[{start:0,foreground:1,engaged:1,segments:0}]);
    for(let n=31000;n<=60000;n+=1000)t.sample(n,true,0,false);
    assert.deepEqual(t.snapshot(),[{start:0,foreground:1,engaged:1,segments:0}]);
    for(let n=61000;n<=90000;n+=1000)t.sample(n,false,0,true);
    assert.deepEqual(t.snapshot(),[{start:0,foreground:1,engaged:1,segments:0}]);
});
