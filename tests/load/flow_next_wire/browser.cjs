'use strict';
// Real Chromium + disposable loopback HTTP sink. Sink ACK is not production durability.
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const {chromium} = require('playwright');
const {decode, bit} = require('./wire.js');

const token = Buffer.from(Array.from({length: 32}, (_, i) => i + 1));
const records = new Map();
let drop = true, retries = 0, requests = 0;
const script = fs.readFileSync(path.join(__dirname, 'wire.js'));
function html(click) {
  const cards = Array.from({length: 65}, (_, i) => {
    const top = i === 0 ? 0 : i === 64 && !click ? 541 : 2000 + i * 120;
    return '<div data-fn-slot="' + i + '" style="position:absolute;left:' + (i === 64 ? 300 : 0) +
      'px;top:' + top + 'px;width:100px;height:100px"><a data-fn-link href="/done">Book</a></div>';
  }).join('');
  return '<!doctype html><meta charset="utf-8"><div data-fn-token="' + token.toString('hex') +
    '">' + cards + '</div><script src="/wire.js"></script>';
}
const server = http.createServer((req, res) => {
  if (req.url === '/wire.js') {
    res.writeHead(200, {'Content-Type': 'application/javascript'}); res.end(script); return;
  }
  if (req.url === '/done') { res.end('done'); return; }
  if (req.method === 'POST' && req.url === '/flow-next-fixture/batch') {
    const chunks = [];
    let size = 0;
    req.on('data', chunk => {
      size += chunk.length;
      if (size > 596) req.destroy();
      else chunks.push(chunk);
    });
    req.on('end', () => {
      try {
        requests++;
        const bytes = Buffer.concat(chunks);
        const decoded = decode(Uint8Array.from(bytes), 65);
        assert.deepEqual(Buffer.from(decoded.token), token);
        const existing = records.get(decoded.sequence);
        if (existing && !existing.bytes.equals(bytes)) { res.writeHead(409); res.end(); return; }
        if (existing) retries++;
        else records.set(decoded.sequence, {bytes, decoded});
        if (drop) { drop = false; req.socket.destroy(); return; }
        res.writeHead(204); res.end();
      } catch (_) { res.writeHead(400); res.end(); }
    });
    return;
  }
  res.writeHead(200, {'Content-Type': 'text/html'}); res.end(html(req.url === '/click'));
});
const observed = (kind, slot) => [...records.values()].some(r => bit(r.decoded.masks[kind], slot));
async function until(predicate, label) {
  const deadline = Date.now() + 8000;
  while (!predicate() && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 25));
  assert.ok(predicate(), label);
}
async function run() {
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const url = 'http://127.0.0.1:' + server.address().port;
  const browser = await chromium.launch({headless: true});
  try {
    const page = await browser.newPage({viewport: {width: 800, height: 600}});
    await page.goto(url);
    await until(() => observed(0, 64) && retries >= 1, 'rendered batch and identical retry');
    const first = records.get(1);
    assert.equal(first.bytes.length, 63);
    for (let i = 0; i < 65; i++) assert.ok(bit(first.decoded.masks[0], i));
    await until(() => observed(1, 0), 'visible slot');
    assert.equal(observed(1, 64), false);
    await page.locator('[data-fn-slot="64"]').evaluate(el => {el.style.top = '540px';});
    await page.waitForTimeout(400);
    await page.locator('[data-fn-slot="64"]').evaluate(el => {el.style.top = '541px';});
    await page.waitForTimeout(1200);
    assert.equal(observed(1, 64), false, 'interrupted 60% must not count');
    await page.locator('[data-fn-slot="64"]').evaluate(el => {el.style.top = '540px';});
    await until(() => observed(1, 64), '60% continuously for 1s');
    assert.ok([...records.values()].some(r => r.decoded.evidence.has(64)));
    assert.equal(observed(1, 63), false);
    await page.close();
    records.clear(); drop = false;
    const clickPage = await browser.newPage({viewport: {width: 800, height: 600}});
    await clickPage.goto(url + '/click');
    await clickPage.locator('[data-fn-slot="0"] a').click();
    await clickPage.waitForURL(url + '/done');
    await until(() => observed(2, 0), 'click survived navigation');
    assert.equal(observed(1, 0), false, 'click does not manufacture view');
    await clickPage.close();
    const before = requests;
    const noJs = await browser.newContext({javaScriptEnabled: false});
    const p = await noJs.newPage();
    await p.goto(url);
    await p.waitForTimeout(300);
    assert.equal(requests, before, 'JS disabled: no fabricated client observation');
    await noJs.close();
    console.log('FLOW_NEXT_WIRE_BROWSER_OK cards=65 lost_ack=true geometry=true navigation=true no_js=true');
  } finally { await browser.close(); }
}
run().catch(error => {console.error(error); process.exitCode = 1;}).finally(() => server.close());
