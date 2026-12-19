'use strict';
// H-05/C-03, H-11. Real PostgreSQL cursor windows and long SSR chapter text.
const assert = require('node:assert/strict');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { chromium } = require('playwright');
const { attachPageProbe, processSnapshot, writeReport } = require('./client_perf_metrics.cjs');
const base = 'http://127.0.0.1:3098';
const out = process.env.TOR_CLIENT_PERF_DIR || 'client-perf-report';
const MAX_ROWS = 339;
const fixtures = [
  { book:7100001, first:710020000, count:100, chars:1000 },
  { book:7100002, first:710040000, count:1000, chars:10000 },
  { book:7100003, first:710060000, count:5000, chars:25000 },
  { book:7100004, first:710080000, count:10000, chars:50000 },
];

function seed() {
  const db = new URL(process.env.APP_URL || 'invalid:');
  assert(process.env.GITHUB_ACTIONS === 'true' &&
    ['postgres:', 'postgresql:'].includes(db.protocol) &&
    db.hostname === '127.0.0.1' && db.pathname === '/tor_ci' &&
    db.username === 'tor_app' && db.port === '5432',
    'client perf requires disposable GitHub Actions tor_ci');
  let result;
  try {
    result = execFileSync('psql', [process.env.APP_URL, '-X', '-qAt', '-v', 'ON_ERROR_STOP=1',
      '-f', path.join(__dirname, 'client_perf_scale_fixture.sql')], {
        encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], timeout: 120000,
      });
  } catch {
    throw new Error('isolated scale fixture seed failed');
  }
  assert.deepEqual(result.trim().split('\n'), fixtures.map(f =>
    [f.book,f.count,f.chars].join('|')), 'seed chapter length verification');
  console.log('TOR_CLIENT_PERF_SCALE_SEED ' + fixtures.map(f => f.count + ':' + f.chars).join(','));
}

async function rows(page) {
  return page.locator('[data-free-toc-list] li').evaluateAll(elements => elements.map(el => ({
    id: Number(el.dataset.chapterId), number: Number(el.dataset.chapterNo),
    href: el.querySelector('a')?.getAttribute('href') || null,
    current: Boolean(el.querySelector('[aria-current="page"]')),
    paid: el.textContent.includes('Платная · нужен доступ'),
    hidden: /HIDDEN-PERF|PRIVATE-PERF/.test(el.textContent),
  })));
}

function validate(list, fixture, visited, totals) {
  assert(list.length > 0 && list.length <= MAX_ROWS, 'live TOC row budget');
  totals.peakRows = Math.max(totals.peakRows, list.length);
  for (let i=0; i<list.length; i++) {
    const row=list[i];
    assert(row.number >= 1 && row.number <= fixture.count && !row.hidden, 'hidden/invalid row');
    assert.equal(row.id, fixture.first + row.number);
    if(i) assert.equal(row.number, list[i-1].number+1, 'non-contiguous or duplicate rows');
    const current = row.number === fixture.count/2;
    assert.equal(row.current, current);
    assert.equal(row.href, current ? null : '/reader/' + row.id);
    assert.equal(row.paid, !current && row.number % 97 === 0);
    visited.add(row.number);
  }
}

async function advance(page, direction, current, fixture, visited, totals) {
  const edge = direction === 'after' ? current.at(-1).number : current[0].number;
  const target = direction === 'after' ? fixture.count : 1;
  if (edge === target) return current;
  const scroller = page.locator('[data-free-toc-scroll]');
  // Trigger genuine scroll events even if the previous adjustment put us on
  // an edge already. A short overlapping window must never skip a row.
  await scroller.evaluate(async (el, side) => {
    const end = el.scrollHeight - el.clientHeight;
    // A previous anchoring adjustment may have left us at the same edge.
    // Move within the loaded window before scrolling to that edge again.
    if (side === 'after' ? el.scrollTop >= end - 1 : el.scrollTop <= 1) {
      el.scrollTop = end / 2;
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    }
    el.scrollTop = side === 'after' ? el.scrollHeight : 0;
  }, direction);
  await page.waitForFunction(({ side, edge }) => {
    const list = document.querySelector('[data-free-toc-list]');
    const row = side === 'after' ? list.lastElementChild : list.firstElementChild;
    const number = Number(row?.dataset.chapterNo);
    return side === 'after' ? number > edge : number < edge;
  }, { side:direction, edge }, { timeout:15000 });
  const result = await rows(page);
  validate(result, fixture, visited, totals);
  if (direction === 'after') assert(result[0].number <= edge+1, 'forward page gap');
  else assert(result.at(-1).number >= edge-1, 'backward page gap');
  totals.pages++;
  return result;
}

async function sweep(page, direction, current, fixture, visited, totals) {
  const target = direction === 'after' ? fixture.count : 1;
  for (let step=0; step<=Math.ceil(fixture.count/60)+3; step++) {
    if ((direction === 'after' ? current.at(-1).number : current[0].number) === target) return current;
    current = await advance(page,direction,current,fixture,visited,totals);
  }
  throw new Error('TOC sweep did not terminate');
}

async function scenario(browser, session, fixture, device) {
  const [name,width,height] = device;
  const context = await browser.newContext({ viewport:{width,height},deviceScaleFactor:1 });
  try {
    const page = await context.newPage();
    const probe = await attachPageProbe(page);
    const chapter = fixture.first + fixture.count/2;
    const response = await page.goto(base+'/reader/'+chapter,{waitUntil:'load',timeout:30000});
    assert.equal(response.status(),200);
    const article=page.locator('#chapter-text');
    await article.waitFor({state:'visible'});
    const content=await article.textContent();
    assert(content.includes('CLIENT-PERF-START') && content.includes('CLIENT-PERF-END'),
      'long chapter missing boundary markers');
    assert(!content.includes('PRIVATE-PERF') && !content.includes('HIDDEN-PERF'));
    const start=await probe.snapshot('long-ssr-chapter');
    assert.equal(await page.locator('[data-free-toc-list] li').count(),0,'eager TOC');
    const forbidden=await page.request.get(base+'/api/v1/books/'+fixture.book+
      '/toc/window?around_chapter_id='+(fixture.first+fixture.count+1));
    assert.equal(forbidden.status(),404,'draft anchor disclosed');
    const trigger=page.locator('[data-free-toc] > summary');
    await trigger.click();
    await page.locator('[data-free-toc-list] [aria-current="page"]').waitFor();
    assert((await page.locator('[data-free-toc-total]').textContent()).includes(String(fixture.count)));
    const visited = new Set();
    const totals = {peakRows:0,pages:0};
    let current=await rows(page);
    validate(current,fixture,visited,totals);
    const initial=await probe.snapshot('toc-initial');
    current=await sweep(page,'after',current,fixture,visited,totals);
    const end=await probe.snapshot('toc-last');
    current=await sweep(page,'before',current,fixture,visited,totals);
    const beginning=await probe.snapshot('toc-first',{gc:true});
    assert.equal(visited.size,fixture.count,'not every public chapter visited');
    assert.equal(current[0].number,1);
    // Reversal after eviction must fetch the next edge again, not deduplicate
    // it away with a book-wide seen set.
    if (current.at(-1).number<fixture.count) {
      current=await advance(page,'after',current,fixture,visited,totals);
    }
    await page.locator('[data-free-toc-close]').click();
    await page.waitForFunction(() => document.activeElement ===
      document.querySelector('[data-free-toc] > summary') &&
      !document.querySelector('[data-free-toc]').open &&
      document.querySelectorAll('[data-free-toc-list] li').length <= 99);
    assert((await rows(page)).length<=99,'closed expanded window retained');
    const closed=await probe.snapshot('toc-closed',{gc:true});
    await trigger.click();
    await page.locator('[data-free-toc-list] [aria-current="page"]').waitFor();
    assert.equal(await page.locator('[data-free-toc-list] [aria-current="page"]').count(),1);
    const reopened=await rows(page);
    assert(reopened.length<=99,'reopen must recenter');
    return {device:name,chapters:fixture.count,sourceChars:fixture.chars,
      visited:visited.size,peakRows:totals.peakRows,pages:totals.pages,
      snapshots:[start,initial,end,beginning,closed],processes:await processSnapshot(session)};
  } finally {await context.close();}
}

async function main(){
  seed();
  const browser=await chromium.launch({headless:true});
  const report={schema:'tor.client-perf-scale.v1', chromium:browser.version(),
    sha:execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),
    maxRows:MAX_ROWS,results:[]};
  try{
    const session=await browser.newBrowserCDPSession();
    for(const fixture of fixtures){
      console.log('TOR_CLIENT_PERF_SCALE_CASE desktop ' + fixture.count);
      const result=await scenario(browser,session,fixture,['desktop',1440,900]);
      report.results.push(result);
    }
    for(const fixture of [fixtures[1],fixtures[3]]){
      console.log('TOR_CLIENT_PERF_SCALE_CASE mobile ' + fixture.count);
      report.results.push(await scenario(browser,session,fixture,['mobile',390,844]));
    }
    report.complete=true;
    console.log('TOR_CLIENT_PERF_SCALE '+JSON.stringify(report.results.map(r=>({
      device:r.device,chapters:r.chapters,sourceChars:r.sourceChars,visited:r.visited,
      peakRows:r.peakRows,pages:r.pages,heap:r.snapshots[0].heap.usedSize,
      dom:r.snapshots[0].dom.nodes,closedDom:r.snapshots[4].dom.nodes
    }))));
  }finally{writeReport(out,'scale.json',report);await browser.close();}
}
main().catch(error=>{console.error(error.message);process.exitCode=1;});
