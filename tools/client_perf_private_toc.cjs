'use strict';
// H-05/C-03, S034/BR-060: actual private TOC browser assets and synthetic
// authorized cursor responses. Real PG ownership/archival tests run separately.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const {execFileSync}=require('node:child_process');
const path=require('node:path');
const { chromium }=require('playwright');
const { attachPageProbe, writeReport }=require('./client_perf_metrics.cjs');
const SITE='http://127.0.0.1:3098';
const ID_BASE=720000000, PURCHASE='501', REV='17', MAX=340;
const ASSETS=path.join(__dirname,'../crates/web/assets');
const asset=name=>fs.readFileSync(path.join(ASSETS,name),'utf8');
const number=i=>i*2;
const id=i=>String(ID_BASE+i);
const cursor=(mode,i)=>(mode==='paid'?REV+':':'')+number(i)+'.'+id(i);
const modeOf=i=>i%3===0?'locked':i%3===1?'free':'purchased';
const purchase=i=>String(830000000+i);

function entry(mode,i,middle){
  if(mode==='paid'){
    const access=i===middle?'purchased':modeOf(i);
    return {chapter_id:id(i),chapter_no:number(i),title:'Глава испытания '+i,
      access_level:access,purchase_id:access==='purchased'?(i===middle?PURCHASE:purchase(i)):null,
      version_no:access==='purchased'?2:null};
  }
  return {chapter_id:id(i),chapter_no:number(i),title:'Архив '+i,
    saved_free_version_no:i===middle||i%3!==0?1:null,
    purchased:i%3===0||i%5===0?{purchase_id:purchase(i),version_no:2}:null};
}
function row(mode,i,middle,enabled){
  const e=entry(mode,i,middle);
  if(mode==='paid'){
    const state=i===middle?'current':e.access_level==='purchased'?'owned':e.access_level;
    const link=state==='current'?'<span aria-current="page">Читаю</span>':
      state==='owned'?'<a data-paid-toc-link href="/read/paid/'+id(i)+'?purchase_id='+e.purchase_id+'">Куплено</a>':
      state==='free'?'<a data-free-toc-link href="/reader/'+id(i)+'">Бесплатно</a>':
      '<span aria-disabled="true">Не куплено</span>';
    return '<li class="reader-paid__toc-row" data-toc-id="'+id(i)+'" data-toc-no="'+number(i)+
      '" data-toc-state="'+state+'">'+link+'</li>';
  }
  const saved=e.saved_free_version_no?'<a href="/me/library/saved/'+id(i)+'"'+
    (i===middle?' aria-current="page"':'')+'>Закреплённая бесплатная V1</a>':'';
  const bought=e.purchased?(enabled?'<a href="/read/paid/'+id(i)+'?purchase_id='+purchase(i)+'">Купленная V2</a>':
    '<span>Купленная V2 — недоступно</span>'):'';
  return '<li class="archive-toc__row'+(i===middle?' archive-toc__row--current':'')+
    '" data-archive-toc-id="'+id(i)+'" data-archive-toc-no="'+number(i)+'">'+saved+bought+'</li>';
}
function fixture(mode,count,enabled){
  const middle=Math.floor(count/2),start=middle-(mode==='paid'?49:25),end=middle+(mode==='paid'?50:24);
  const rows=Array.from({length:end-start+1},(_,n)=>row(mode,start+n,middle,enabled)).join('');
  const paidRoot=attr=>'<details '+attr+'><summary>Оглавление</summary>'+
    '<button data-paid-toc-backdrop>Фон</button><div data-paid-toc-modal role="dialog">'+
    '<button data-paid-toc-close>Закрыть</button><div data-paid-toc-scroll tabindex="0" class="scroll">'+
    '<ol class="reader-paid__toc-list">'+rows+'</ol></div><p class="reader-paid__toc-more">'+
    'Исходное окно. Другие покупки — в <a href="/me/purchases">покупках</a></p></div></details>';
  const content=mode==='paid'?'<main data-paid-chapter-reader data-chapter-id="'+id(middle)+
    '" data-purchase-id="'+PURCHASE+'" data-toc-revision="'+REV+'">'+
    paidRoot('data-paid-toc')+paidRoot('data-paid-toc-bottom')+'</main>':
    '<details data-archive-toc data-archive-toc-chapter="'+id(middle)+
    '" data-archive-toc-before="'+cursor(mode,start)+'" data-archive-toc-after="'+cursor(mode,end)+
    '" data-archive-paid-available="'+Number(enabled)+'"><summary>Архив</summary>'+
    '<button data-archive-toc-backdrop>Фон</button><div data-archive-toc-modal role="dialog">'+
    '<button data-archive-toc-close>Закрыть</button><div data-archive-toc-scroll tabindex="0" class="scroll">'+
    '<ol class="archive-toc__list">'+rows+'</ol></div><span data-archive-toc-status></span></div></details>';
  return {middle,start,end,html:'<!doctype html><meta charset="utf-8">'+
    '<meta name="viewport" content="width=device-width,initial-scale=1">'+
    '<style>body{margin:0}.scroll{height:320px;overflow:auto;overflow-anchor:auto}'+
    'li{min-height:44px;padding:4px}li:nth-child(3n){min-height:72px}</style>'+content};
}

async function scenario(browser,mode,count,device,enabled){
  const f=fixture(mode,count,enabled);
  const viewport=device==='mobile'?{width:390,height:844}:{width:1440,height:900};
  const context=await browser.newContext({viewport,deviceScaleFactor:1});
  try{
    const page=await context.newPage(),probe=await attachPageProbe(page);
    const root=page.locator(mode==='paid'?'[data-paid-toc]':'[data-archive-toc]');
    const scroll=root.locator(mode==='paid'?'[data-paid-toc-scroll]':'[data-archive-toc-scroll]');
    const list=root.locator('ol'), trigger=root.locator('summary');
    const close=root.locator(mode==='paid'?'[data-paid-toc-close]':'[data-archive-toc-close]');
    const api=mode==='paid'?'/api/v1/reader/chapters/'+id(f.middle)+'/toc/window':
      '/api/v1/me/library/saved/'+id(f.middle)+'/toc/window';
    let requests=0,invalid=false,hold=null;
    await page.route(SITE+'/__client-perf-private-toc',route=>route.fulfill({
      status:200,contentType:'text/html; charset=utf-8',body:f.html}));
    await page.route(SITE+api+'?*',async route=>{
      requests++;
      const req=route.request(),q=new URL(req.url()).searchParams;
      assert.equal(req.method(),'GET');
      assert.equal(q.get('limit'),'60');
      if(mode==='paid')assert.equal(q.get('purchase_id'),PURCHASE);
      else assert.equal(q.has('purchase_id'),false);
      const side=q.has('before')?'before':'after',raw=q.get(side);
      assert(raw && !q.has(side==='before'?'after':'before'));
      const i=Number(raw.split('.').at(-1))-ID_BASE;
      assert.equal(raw,cursor(mode,i),'incorrect cursor or revision');
      assert(i>=1&&i<=count,'invalid seek position');
      if(hold){
        const pending=hold;
        pending.entered();
        await pending.promise;
      }
      if(invalid)return route.fulfill({status:409,body:''}).catch(()=>{});
      const start=side==='before'?Math.max(1,i-60):i+1;
      const end=side==='before'?i-1:Math.min(count,i+60);
      const items=Array.from({length:Math.max(0,end-start+1)},(_,n)=>entry(mode,start+n,f.middle));
      const next=side==='before'?(start>1?cursor(mode,start):null):(end<count?cursor(mode,end):null);
      return route.fulfill({status:200,contentType:'application/json',
        headers:{'cache-control':'private, no-store'},
        body:JSON.stringify({items,next_cursor:next})}).catch(()=>{});
    });
    await page.goto(SITE+'/__client-perf-private-toc');
    // Match the production bundle's local helper boundary. No runtime source
    // substitution, no business logic copied into the browser.
    await page.addScriptTag({content:'(() => {\n"use strict";\n'+asset('newboo-toc-dialog.js')+
      '\n'+asset('newboo-'+mode+'-toc.js')+'\n})();'});
    const visited=new Set();
    let peakRows=0,pages=0;
    async function readRows(){
      const rows=await list.locator('li').evaluateAll((els,mode)=>els.map(el=>({
        id:mode==='paid'?el.dataset.tocId:el.dataset.archiveTocId,
        number:Number(mode==='paid'?el.dataset.tocNo:el.dataset.archiveTocNo),
        current:!!el.querySelector('[aria-current="page"]'),
        links:[...el.querySelectorAll('a[href]')].map(a=>a.getAttribute('href')),
        locked:!!el.querySelector('[aria-disabled="true"]')
      })),mode);
      assert(rows.length>0&&rows.length<=MAX,'live private TOC budget');
      peakRows=Math.max(peakRows,rows.length);
      rows.forEach((r,index)=>{
        const i=Number(r.id)-ID_BASE,e=entry(mode,i,f.middle);
        assert(i>=1&&i<=count&&r.number===number(i));
        if(index)assert.equal(r.number,rows[index-1].number+2,'gap or duplicate');
        assert.equal(r.current,i===f.middle,'wrong current marker');
        if(mode==='paid'){
          const links=i===f.middle||e.access_level==='locked'?[]:
            e.access_level==='free'?['/reader/'+r.id]:['/read/paid/'+r.id+'?purchase_id='+e.purchase_id];
          assert.deepEqual(r.links,links);
          assert.equal(r.locked,e.access_level==='locked');
        }else{
          const links=[];
          if(e.saved_free_version_no)links.push('/me/library/saved/'+r.id);
          if(enabled&&e.purchased)links.push('/read/paid/'+r.id+'?purchase_id='+e.purchased.purchase_id);
          assert.deepEqual(r.links,links);
        }
        visited.add(i);
      });
      return rows;
    }
    const edge=(rows,side)=>Number((side==='after'?rows.at(-1):rows[0]).id)-ID_BASE;
    const scrollTo=side=>scroll.evaluate((el,side)=>{
      el.scrollTop=side==='after'?el.scrollHeight:0;
      el.dispatchEvent(new Event('scroll'));
    },side);
    async function advance(rows,side){
      const old=edge(rows,side);
      if(old===(side==='after'?count:1))return rows;
      await scrollTo(side);
      await page.waitForFunction(({mode,side,old,base})=>{
        const list=document.querySelector(mode==='paid'?'[data-paid-toc] ol':'[data-archive-toc] ol');
        const row=side==='after'?list.lastElementChild:list.firstElementChild;
        const i=Number(mode==='paid'?row?.dataset.tocId:row?.dataset.archiveTocId)-base;
        return side==='after'?i>old:i<old;
      },{mode,side,old,base:ID_BASE},{timeout:15000});
      pages++;
      return readRows();
    }
    async function sweep(rows,side){
      const target=side==='after'?count:1;
      for(let n=0;n<Math.ceil(count/60)+3;n++){
        if(edge(rows,side)===target)return rows;
        rows=await advance(rows,side);
      }
      throw Error('private TOC sweep did not terminate');
    }
    const initialCount=f.end-f.start+1;
    const modalSelector=mode==='paid'?'[data-paid-toc]':'[data-archive-toc]';
    const closeSelector=mode==='paid'?'[data-paid-toc-close]':'[data-archive-toc-close]';
    const settleToggle=()=>page.evaluate(()=>new Promise(resolve=>
      requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    async function openModal(){
      await trigger.click();
      await page.waitForFunction(({modalSelector,closeSelector})=>{
        const el=document.querySelector(modalSelector);
        return el.open && document.activeElement===el.querySelector(closeSelector) &&
          document.body.style.overflow==='hidden';
      },{modalSelector,closeSelector});
      await settleToggle();
    }
    async function closeModal(){
      await close.click();
      await page.waitForFunction(({modalSelector,initialCount})=>{
        const el=document.querySelector(modalSelector);
        return !el.open && el.querySelector('ol').children.length===initialCount &&
          document.activeElement===el.querySelector('summary') &&
          document.body.style.overflow!=='hidden';
      },{modalSelector,initialCount});
      await settleToggle();
    }
    await openModal();
    let rows=await readRows();
    const initial=await probe.snapshot('initial');
    rows=await sweep(rows,'after');
    const last=await probe.snapshot('last');
    rows=await sweep(rows,'before');
    assert.equal(visited.size,count,'incomplete chapter coverage');
    rows=await advance(rows,'after');
    // Every fetched edition is checked even when the current chapter is evicted.
    const first=await probe.snapshot('first',{gc:true});
    await closeModal();
    await openModal();
    assert.equal((await readRows()).length,f.end-f.start+1);
    // Outstanding request after close may not mutate the restored initial DOM.
    let release,entered;
    const intercepted=new Promise(resolve=>{entered=resolve;});
    hold={promise:new Promise(resolve=>{release=resolve;}),entered};
    const request=page.waitForRequest(r=>r.url().startsWith(SITE+api+'?'));
    await scrollTo('after');await request;await intercepted;
    await closeModal();
    release();hold=null;
    await page.waitForTimeout(100);
    assert.equal((await readRows()).length,f.end-f.start+1);
    if(mode==='paid'){
      await openModal();
      const bottom=page.locator('[data-paid-toc-bottom]');
      await bottom.locator('summary').click();
      await page.waitForFunction(()=>{
        const top=document.querySelector('[data-paid-toc]');
        const bottom=document.querySelector('[data-paid-toc-bottom]');
        return bottom.open && !top.open &&
          document.activeElement===bottom.querySelector('[data-paid-toc-close]');
      });
      await settleToggle();
      assert.equal(await bottom.locator('ol li').count(),initialCount);
      await bottom.locator('[data-paid-toc-close]').click();
      await page.waitForFunction(()=>{
        const bottom=document.querySelector('[data-paid-toc-bottom]');
        return !bottom.open && document.activeElement===bottom.querySelector('summary') &&
          document.body.style.overflow!=='hidden';
      });
      await settleToggle();
      await openModal();
      invalid=true;
      const conflict=page.waitForResponse(r=>r.url().startsWith(SITE+api+'?')&&r.status()===409);
      await scrollTo('after');
      await conflict;
      await root.locator('.reader-paid__toc-more').filter({hasText:'Порядок глав изменился.'}).waitFor();
      const before=requests;
      await closeModal();
      await openModal();
      await scrollTo('after');await page.waitForTimeout(100);
      assert.equal(requests,before,'stale revision restarted on reopening');
    }
    return {mode,count,device,paidEnabled:enabled,visited:visited.size,peakRows,pages,requests,
      samples:[initial,last,first]};
  }finally{await context.close();}
}
async function main(){
  const browser=await chromium.launch({headless:true});
  const report={schema:'tor.client-perf-private-toc.v1',
    sha:execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),
    fixture:'actual browser assets + synthetic authorized cursor JSON',chromium:browser.version(),results:[]};
  try{
    const count=process.env.TOR_CLIENT_PERF_PROFILE==='extended'?10000:1000;
    for(const mode of ['paid','archive'])for(const device of ['desktop','mobile']){
      console.log('TOR_CLIENT_PRIVATE_TOC_CASE '+mode+' '+device+' '+count);
      report.results.push(await scenario(browser,mode,count,device,device==='desktop'));
    }
    report.complete=true;
    console.log('TOR_CLIENT_PRIVATE_TOC '+JSON.stringify(report.results.map(({samples,...r})=>r)));
  }finally{writeReport(process.env.TOR_CLIENT_PERF_DIR||'client-perf-report','private-toc.json',report);
    await browser.close();}
}
main().catch(error=>{console.error(error.message);process.exitCode=1;});
