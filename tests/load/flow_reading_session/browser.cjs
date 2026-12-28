'use strict';
// Actual Chromium geometry and loopback transport. No production collector or identity.
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const {chromium} = require('playwright');
const source = fs.readFileSync(path.join(__dirname, '../../../crates/web/assets/flow_reading_core.js'), 'utf8') +
  fs.readFileSync(path.join(__dirname, 'model.js'), 'utf8');
const records = [];
let loseAck = true;
const html = '<!doctype html><meta charset="utf-8"><style>body{margin:0}.segment{height:240px;width:100%;}</style>' +
  '<main id="reader">' + Array.from({length:16}, (_, i) =>
    '<div class="segment" data-reading-segment="' + i + '">Chapter segment ' + i + '</div>').join('') +
  '</main><script src="/model.js"></script><script>window.flowFixture=FlowReadingSessionFixture.mountFixture({root:document.getElementById("reader"),endpoint:"/fixture",tag:new Uint8Array(32).fill(165)})</script>';
const server = http.createServer((req, res) => {
  if (req.url === '/model.js') {
    res.writeHead(200, {'Content-Type':'application/javascript'});res.end(source);return;
  }
  if (req.method === 'POST' && req.url === '/fixture') {
    const chunks = [];let size=0;
    req.on('data', chunk => {size += chunk.length;if(size>52)req.destroy();else chunks.push(chunk);});
    req.on('end', () => {
      const bytes=Buffer.concat(chunks);
      // Independent wire inspection, not the browser decoder.
      if(bytes.length!==52 || bytes[0]!==3 || bytes[33]!==1 ||
          !bytes.subarray(1,33).equals(Buffer.alloc(32,165)) ||
          req.headers['x-tor-observation']!=='1' || bytes.readBigUInt64LE(34)%30n!==0n) {
        res.writeHead(400);res.end();return;
      }
      const foreground=bytes.readUInt32LE(42),engaged=bytes.readUInt32LE(46);
      if(foreground>0x3fffffff || (engaged & ~foreground)!==0) {
        res.writeHead(400);res.end();return;
      }
      records.push({hex:bytes.toString('hex'),segments:bytes.readUInt16LE(50),foreground,engaged});
      if(loseAck){loseAck=false;req.socket.destroy();return;}
      res.writeHead(204);res.end();
    });return;
  }
  if(req.url==='/done'){res.end('done');return;}
  res.writeHead(200,{'Content-Type':'text/html'});res.end(html);
});
async function until(predicate, label) {
  const deadline=Date.now()+10000;
  while(!predicate() && Date.now()<deadline)await new Promise(r=>setTimeout(r,25));
  assert.ok(predicate(),label);
}
async function run(){
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const url='http://127.0.0.1:'+server.address().port;
  const browser=await chromium.launch({headless:true});
  try {
    const page=await browser.newPage({viewport:{width:800,height:600}});
    await page.goto(url);
    await page.waitForFunction(()=>window.flowFixture.progress()===3);
    await page.evaluate(()=>window.flowFixture.flush());
    await until(()=>records.length>=1,'first fixture request');
    await page.evaluate(()=>window.flowFixture.flush());
    await until(()=>records.length>=2,'unacknowledged snapshot retried');
    assert.equal(records[0].hex,records[1].hex,'retry bytes identical');
    assert.equal(records[0].segments,3,'only two fully visible segments');
    assert.equal(records[0].foreground,0,'no completed 30s interval');
    const before=records.length;
    await page.evaluate(()=>window.scrollTo(0,2400));
    await page.waitForFunction(()=>(window.flowFixture.progress()&3072)===3072);
    assert.equal(await page.evaluate(()=>window.flowFixture.progress()),3075);
    await page.goto(url+'/done');
    await until(()=>records.slice(before).some(r=>(r.segments&3072)===3072),'pagehide delivered new progress');
    await page.close();
    const noJs=await browser.newContext({javaScriptEnabled:false});
    const p=await noJs.newPage();
    const count=records.length;
    await p.goto(url);await p.waitForTimeout(2200);await p.goto(url+'/done');
    assert.equal(records.length,count,'no JS means no client claims');
    await noJs.close();
    console.log('FLOW_READING_SESSION_BROWSER_OK geometry=true cumulative_retry=true pagehide=true no_js=true envelope=52');
  } finally {await browser.close();}
}
run().catch(error=>{console.error(error);process.exitCode=1;}).finally(()=>server.close());
