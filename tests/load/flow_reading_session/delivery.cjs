'use strict';
// F-12 / S046, #1959. Exercise the shipping text renderers in Chromium.
// HTTP responses are synthetic. This test neither authorizes a real edition
// nor proves the PostgreSQL ACL or the integrated FLOW collector.
const assert = require('node:assert/strict');
const {randomBytes} = require('node:crypto');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {encrypted, sha} = require('./encrypted_fixture.cjs');
const {chromium} = require('playwright');

const origin = 'http://127.0.0.1:48921';
const csrf = randomBytes(32).toString('base64url');
const text = 'Первая строка главы\n\nПоследний абзац 🔎';
const body = Buffer.from(text);
const digest = sha(body);
const src = file => readFileSync(join(__dirname, '../../../crates/web/assets', file), 'utf8');
const scripts = new Map([
  ['free-s3-reader.js', src('newboo-free-s3-reader.js')],
  ['paid-reader.mjs', src('newboo-paid-reader.mjs') + '\n' + src('newboo-paid-source.mjs')],
  ['paid-comments.mjs', src('paid-comments.mjs')],
  ['layer-reader.mjs', src('newboo-layer-reader.mjs')],
  ['layer-free-reader.mjs', src('newboo-layer-free-reader.mjs')],
  // Progress scripts are independent of text rendering.
  ['free-progress-s3.js', ''],
  ['archive-progress.js', ''],
  ['flow-observations.js', '(() => {\n' + src('flow_reading_core.js') + '\n' +
    src('flow_reading.js') + '\n})();']
]);

function shell(kind) {
  const root = 'data-chapter-id="7" data-csrf-token="' + csrf + '" data-s3-origin="' + origin + '"';
  const selected = kind.endsWith('-source') ? ' data-paid-verified-source="1" data-expected-version="23"' : '';
  if (kind.startsWith('paid-')) {
    return '<main data-paid-chapter-reader data-purchase-id="61" ' + root + selected + '>' +
      '<div data-paid-status></div><article data-paid-content></article>' +
      '<div data-paid-resume></div><div data-paid-completion></div></main>' +
      '<script type="module" src="/assets/paid-reader.mjs"></script>';
  }
  if (kind.startsWith('layer-')) {
    const archive = kind === 'layer-archive' || kind === 'layer-pack';
    const name = archive ? 'layer-free' : 'layer';
    return '<main data-' + (archive ? 'layer-free' : 'layer-chapter') + '-reader ' + root + selected + '>' +
      '<div data-' + name + '-status></div><article data-' + name + '-content></article></main>' +
      '<script type="module" src="/assets/' + name + '-reader.mjs"></script>';
  }
  return '<main data-free-reader><article id="chapter-text" data-free-s3-chapter="7" data-free-s3-version="23"' +
    (kind === 'guest' ? '' : ' data-free-s3-csrf="' + csrf + '"') +
    (kind === 'saved' ? ' data-free-s3-saved="1" data-free-s3-archive="1"' : '') +
    (kind === 'pack' ? ' data-free-pack-reader="1"' : '') +
    (kind === 'restricted' ? ' data-free-same-origin="1"' : '') +
    (kind === 'selected' ? ' data-free-asset-source="1"' : '') +
    (['cipher', 'guest', 'saved'].includes(kind) ? ' data-free-cipher-origin="' + origin + '"' : '') +
    '></article></main><script defer src="/assets/free-s3-reader.js"></script>';
}

async function check(browser, kind, fault = '') {
  const label = kind + '/' + (fault || 'ok');
  const js = fault !== 'no-js';
  const page = await browser.newPage({javaScriptEnabled: js});
  const free = !kind.startsWith('paid-') && !kind.startsWith('layer-');
  const paid = kind.startsWith('paid-');
  const packageData = encrypted({origin, body, free, fault});
  const errors = [], unexpected = [];
  const prefix = free || kind === 'layer-archive' || kind === 'layer-pack' ? 'x-tor-free-' : 'x-tor-paid-';
  let release, blocked, observed, delivered = 0, opened = 0, downloads = 0, started = 0;
  let finalChecks = 0;
  const offer = randomBytes(56).toString('base64url');
  const guestToken = randomBytes(32).toString('base64url');
  const current = free && !['guest','saved'].includes(kind);
  const deliveryHeaders = current ? {} : {'x-tor-reading-offer':offer,
    ...(kind==='guest' ? {'x-tor-reading-guest':guestToken} : {})};
  const expectStart = !fault;
  const startRequest = new Promise(resolve => { observed = resolve; });
  const gate = new Promise(resolve => { release = resolve; });
  const requested = new Promise(resolve => { blocked = resolve; });
  const result = () => ({
    contentType: 'text/plain', body,
    headers: {
      [prefix + 'version-id']:
        fault === 'version' ? '24' : '23',
      [prefix + 'sha256']:
        fault === 'hash' ? '0'.repeat(64) : digest,
      [prefix + 'size']: String(body.length),
      ...(prefix === 'x-tor-paid-' ? {'x-tor-paid-chapter-id': '7'} : {}),
      ...deliveryHeaders
    }
  });
  page.on('pageerror', () => errors.push('script'));
  await page.route('**/*', async route => {
    const req = route.request(), url = new URL(req.url()), path = url.pathname;
    const respond = reply => route.fulfill(reply);
    const json = value => respond({json: value});
    try {
      assert.equal(url.origin, origin);
      if (path === '/') return respond({contentType:'text/html', body:'<!doctype html><meta charset="utf-8">' + shell(kind)});
      if (path.startsWith('/assets/') && scripts.has(path.slice(8))) {
        return respond({contentType:'application/javascript', body:scripts.get(path.slice(8))});
      }
      if (path === packageData.path || path === '/private/free-chapters/7/23.md') {
        downloads++;
        assert.equal(req.headers().referer, undefined);
        assert.equal(req.headers()['x-csrf-token'], undefined);
        return respond({contentType:'application/octet-stream', body:path === packageData.path ? packageData.bytes : body});
      }
      if (path === '/api/v1/flow/observations') {
        assert.equal(expectStart, true, label + ' unexpected FLOW start');
        assert.equal(opened, Number(current), label + ' incorrect confirmation boundary');
        assert.equal(delivered, 1, label + ' FLOW started before delivery');
        assert.equal(req.method(), 'POST');
        assert.equal(req.headers().referer, undefined);
        assert.equal(req.headers()['x-tor-observation'], '1');
        assert.equal(req.headers()['x-csrf-token'], kind==='guest' ? undefined : csrf);
        assert.equal(req.headers()['x-tor-reading-guest'], kind==='guest' ? guestToken : undefined);
        assert.deepEqual(req.postDataJSON(), {action:'start', offer});
        assert.ok(await page.locator('article').getByText('Последний абзац').isVisible());
        started++;
        observed();
        // This is a delivery-order oracle, not a fake successful grant.
        return respond({status:403});
      }
      if (path === '/api/v1/chapters/7/free-open') {
        opened++;
        assert.equal(req.method(), 'POST');
        assert.equal(req.headers()['x-csrf-token'], csrf);
        assert.deepEqual(req.postDataJSON(), {version_id:'23', sha256:digest});
        assert.ok(await page.locator('article').getByText('Последний абзац').isVisible());
        return respond({status:fault === 'lost-open' ? 403 : 204,
          headers:{'x-tor-reading-offer':offer}});
      }
      if (path === '/api/v1/me/progress/purchased' || path === '/api/v1/me/progress/purchased/complete') {
        assert.equal(req.method(), 'GET');
        assert.equal(url.searchParams.get('version_id'), '23');
        assert.equal(url.searchParams.get('purchase_id'), '61');
        if (path.endsWith('/complete')) {
          finalChecks++;
          assert.equal(await page.locator('article').innerText(), '', label + ' text before final access check');
          assert.equal(await page.locator('[data-reader-bookmark]').count(), 0, label);
          assert.equal(started, 0, label);
          if (fault === 'late-denial') return respond({status:403});
          if (fault === 'late-network') return route.abort('failed');
          if (fault === 'late-unavailable') return respond({status:503});
          if (fault === 'late-malformed') return json({});
        }
        assert.equal(url.searchParams.get('chapter_id'), '7');
        return json(path.endsWith('/complete')
          ? {available:false, completed:false}
          : {chapter_id:'7', version_id:'23', revision:0, block_id:null, char_offset:null});
      }
      if (path === '/api/v1/reader/chapters/7/paid-comments' && req.method() === 'GET') {
        assert.ok(!fault.startsWith('late-'), label + ' comments installed after failed access check');
        return json({items:[], next_cursor:null});
      }
      if (path === '/api/v1/chapters/7/free-source-plan' && kind === 'pack') {
        return json({schema:'tor.free-source-plan.v1', chapter_id:'7', version_id:'23',
          transport:'gateway', size_bytes:body.length, sha256:digest});
      }
      if (kind === 'layer-pack' && path === '/api/v1/reader/layer/free/7/grant') return respond({status:404});
      if (free) {
        const method = kind === 'pack' ? 'free-pack-source' :
          ['single', 'restricted', 'selected'].includes(kind) ? 'free-grant' : 'free-cipher-grant';
        assert.equal(path, '/api/v1/chapters/7/' + method);
        assert.equal(req.method(), 'GET');
        assert.equal(url.searchParams.get('mode'), kind === 'saved' ? 'saved' : null);
        if (method === 'free-cipher-grant') assert.equal(url.searchParams.get('version_id'), '23');
        if (['restricted', 'selected'].includes(kind)) assert.equal(url.searchParams.get('format'), 'source');
      } else {
        assert.equal(req.method(), 'POST');
        assert.equal(req.headers()['x-csrf-token'], csrf);
        if (kind === 'layer-archive' || kind === 'layer-pack') {
          assert.equal(path, '/api/v1/reader/layer/free/7/' + (kind === 'layer-pack' ? 'pack' : 'grant'));
        } else {
          assert.equal(path, '/api/v1/reader/chapters/7/delivery-grants');
          assert.deepEqual(req.postDataJSON(), paid ? {purchase_id:'61'} : {source:'layer'});
        }
      }
      delivered++;
      blocked();
      await gate;
      if (fault === 'denied') return respond({status:403});
      if (kind === 'single') return json({
        schema:'tor.free-s3-grant.v1', chapter_id:'7', version_id:'23', size_bytes:body.length,
        sha256:fault === 'hash' ? '0'.repeat(64) : digest,
        url:origin + '/private/free-chapters/7/23.md?X-Amz-Expires=90&X-Amz-Signature=' + randomBytes(32).toString('hex')
      });
      if (['guest', 'saved', 'cipher', 'paid-cipher', 'layer-cipher'].includes(kind)) {
        if (fault === 'version') packageData.grant.version_id = '24';
        return respond({json:packageData.grant,headers:deliveryHeaders});
      }
      return respond(result());
    } catch (e) {
      unexpected.push(e.name + '/' + req.resourceType());
      blocked();
      return route.abort();
    }
  });
  try {
    page.setDefaultTimeout(5000);
    await page.goto(origin, {waitUntil:'domcontentloaded'});
    if (js) {
      let timer;
      try {
        await Promise.race([requested, new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error(label + ': missing delivery request')), 5000);
        })]);
      } finally { clearTimeout(timer); }
    }
    const article = page.locator('article');
    assert.equal(await article.innerText(), '', label + ' shell already contained text');
    assert.equal(opened, 0, label);
    assert.equal(started, 0, label);
    assert.equal(await page.locator('meta[name="tor-reading-offer"]').count(), 0, label);
    release();
    if (js) {
      if (free) {
        if (fault && fault !== 'lost-open') await article.locator('[role=alert]').waitFor();
        else if (['guest', 'saved'].includes(kind)) await article.getByText('Последний абзац').waitFor();
        else await page.locator('[data-free-open-confirmed="' + (fault ? '0' : '1') + '"]').waitFor();
      } else {
        const marker = page.locator('[data-paid-status],[data-layer-status],[data-layer-free-status]');
        if (fault) await marker.filter({hasText:/недоступ|не удалось/i}).waitFor();
        else if (kind === 'layer-archive' || kind === 'layer-pack')
          await marker.filter({hasText:/защищённое чтение/i}).waitFor();
        else {
          // Verified rendering, not the removed success banner, is the oracle.
          await article.getByText('Последний абзац').waitFor();
          await page.waitForFunction(() => {
            const status = document.querySelector('[data-paid-status],[data-layer-status]');
            return status && status.textContent === '';
          });
        }
      }
    }
    if (expectStart) {
      await article.getByText('Последний абзац').scrollIntoViewIfNeeded();
      let timer;
      try {
        await Promise.race([startRequest, new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error(label + ': missing FLOW start')), 5000);
        })]);
      } finally { clearTimeout(timer); }
    }
    assert.equal(started, Number(expectStart), label);
    assert.equal(await page.locator('meta[name="tor-reading-offer"]').count(),
      Number(expectStart), label + ' unexpected render offer');
    const rendered = !fault || fault === 'lost-open';
    if (fault.startsWith('late-')) {
      assert.equal(finalChecks, 1, label + ' final check did not run exactly once');
      assert.equal(await page.locator('[data-reader-bookmark]').count(), 0, label);
      assert.equal(await page.locator('[data-paid-completion]').innerText(), '', label);
      assert.ok(await page.locator('[data-paid-completion]').isHidden(), label);
      assert.equal(await page.locator('[data-paid-resume]').innerText(), '', label);
    }
    const content = await article.innerText();
    assert.equal(content.includes('Первая строка главы'), rendered, label);
    assert.equal(content.includes('Последний абзац 🔎'), rendered, label);
    assert.equal(delivered, js ? 1 : 0, label);
    assert.equal(opened, Number(rendered && free && !['guest', 'saved'].includes(kind)), label);
    if (fault === 'auth') assert.equal(downloads, 1, label + ' did not reach ciphertext');
    if (fault === 'version' || fault === 'denied') assert.equal(downloads, 0, label);
    assert.deepEqual(errors, [], label);
    assert.deepEqual(unexpected, [], label);
    assert.deepEqual(await page.evaluate(() => [localStorage.length, sessionStorage.length, document.cookie]), [0,0,''], label);
    if (paid && rendered) {
      await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide', {persisted:true})));
      assert.equal(await article.innerText(), '', label + ' paid text survived pagehide');
    }
  } catch (e) {
    throw new Error(label + ' failed, page errors=' + errors.length + ', unexpected requests=' + unexpected.join(','), {cause:e});
  } finally { release(); await page.close(); }
}

async function run() {
  const browser = await chromium.launch({headless:true});
  try {
    const paths = ['single', 'restricted', 'pack', 'cipher', 'selected', 'guest', 'saved', 'paid-cipher',
      'paid-source', 'layer-cipher', 'layer-source', 'layer-archive', 'layer-pack'];
    const cases = paths.flatMap(kind => [[kind], [kind, 'denied'], [kind, 'no-js'],
      [kind, ['cipher', 'guest', 'saved', 'paid-cipher', 'layer-cipher'].includes(kind) ? 'auth' : 'hash']]);
    cases.push(['cipher', 'version'], ['saved', 'version'], ['restricted', 'version'],
      ['paid-source', 'version'], ['cipher', 'lost-open'],
      ['selected', 'lost-open'], ['selected', 'version'], ['restricted', 'lost-open']);
    for (const kind of ['paid-cipher', 'paid-source']) {
      for (const fault of ['late-denial', 'late-network', 'late-unavailable', 'late-malformed']) {
        cases.push([kind, fault]);
      }
    }
    for (const test of cases) await check(browser, ...test);
    console.log('FLOW_READER_DELIVERY_OK paths=' + paths.length + ' cases=' + cases.length +
      ' chromium=true mock_http=true postgres=false flow_after_verified_render=true');
  } finally { await browser.close(); }
}

run().catch(e => { console.error(e); process.exitCode = 1; });
