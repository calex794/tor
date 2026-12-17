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
