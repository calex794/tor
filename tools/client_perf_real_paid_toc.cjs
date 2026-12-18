'use strict';
// H-05/C-03, S034: real purchased page and actual PostgreSQL cursor windows.
// The independent PG fixture map is the oracle; no interception or mocked ACL.
const assert=require('node:assert/strict');
const COUNT=1000,MAX=340;
const SITE='http://127.0.0.1:3098';
async function verifyToc(page,fixture,viewport){
  assert.equal(fixture.scale_toc.length,COUNT);
  const expected=new Map(fixture.scale_toc.map(row=>[row.number,row]));
  assert.equal(expected.size,COUNT);
  assert.equal(expected.get(1).id,fixture.chapter);
  const root=page.locator('[data-paid-toc]');
  const trigger=root.locator('summary'),close=root.locator('[data-paid-toc-close]');
  const scroll=root.locator('[data-paid-toc-scroll]');
  const endpoint='/api/v1/reader/chapters/'+fixture.chapter+'/toc/window';
  let apiPages=0,bad=0;
  const observe=reply=>{
    const url=new URL(reply.url());
    if(url.origin!==SITE||url.pathname!==endpoint)return;
    apiPages++;
    if(reply.status()!==200||reply.headers()['cache-control']!=='no-store'||
       url.searchParams.get('purchase_id')!==fixture.purchase)bad++;
  };
  page.on('response',observe);
  const visited=new Set();
  let peakRows=0,pages=0;
  async function rows(){
    const list=await root.locator('.reader-paid__toc-row').evaluateAll(nodes=>nodes.map(node=>({
      number:Number(node.dataset.tocNo),id:node.dataset.tocId,state:node.dataset.tocState,
      links:[...node.querySelectorAll('a[href]')].map(a=>a.getAttribute('href')),
      current:!!node.querySelector('[aria-current="page"]'),
      locked:!!node.querySelector('[aria-disabled="true"]'),
      invalid:/CLIENT-PERF-HIDDEN|CLIENT-PERF-TOC-BODY|CLIENT-PERF-REAL-PAID/.test(node.textContent),
    })));
    assert(list.length>0&&list.length<=MAX,'live paid TOC row budget');
    peakRows=Math.max(peakRows,list.length);
    list.forEach((row,index)=>{
      const e=expected.get(row.number);
      assert(e&&row.id===e.id&&row.state===e.state&&!row.invalid,'paid row oracle mismatch');
      if(index)assert.equal(row.number,list[index-1].number+1,'paid gap or duplicate');
      assert.equal(row.current,e.state==='current');
      assert.equal(row.locked,e.state==='locked');
      assert.deepEqual(row.links,e.state==='free'?['/reader/'+e.id]:[]);
      visited.add(row.number);
    });
    return list;
  }
  async function open(){
    await trigger.click();
    await page.waitForFunction(()=>{
      const root=document.querySelector('[data-paid-toc]');
      return root.open&&document.activeElement===root.querySelector('[data-paid-toc-close]')&&
        document.body.style.overflow==='hidden';
    });
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
  }
  const initial=await root.locator('.reader-paid__toc-row').count();
  assert(initial>0&&initial<=100);
  async function dismiss(){
    await close.click();
    await page.waitForFunction(initial=>{
      const root=document.querySelector('[data-paid-toc]');
      return !root.open&&document.activeElement===root.querySelector('summary')&&
        root.querySelector('.reader-paid__toc-list').children.length===initial&&
        document.body.style.overflow!=='hidden';
    },initial);
  }
  const edge=(list,side)=>(side==='before'?list[0]:list.at(-1)).number;
  async function advance(list,side){
    const previous=edge(list,side);
    // Initial centering or a previous anchor adjustment may already have
    // caused a request. Retry real scroll gestures on a bounded deadline.
    for(let attempt=0;attempt<4;attempt++){
      await scroll.evaluate(async(el,side)=>{
        const end=el.scrollHeight-el.clientHeight;
        if(side==='before'?el.scrollTop<=1:el.scrollTop>=end-1){
          el.scrollTop=end/2;
          await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
        }
        el.scrollTop=side==='before'?0:el.scrollHeight;
      },side);
      try{
        await page.waitForFunction(({side,previous})=>{
          const list=document.querySelector('[data-paid-toc] .reader-paid__toc-list');
          const row=side==='before'?list.firstElementChild:list.lastElementChild;
          const n=Number(row?.dataset.tocNo);
          return side==='before'?n<previous:n>previous;
        },{side,previous},{timeout:4000});
      }catch(error){
        if(attempt===3)throw error;
        continue;
      }
      const next=await rows();
      if(side==='before')assert(next.at(-1).number>=previous-1,'backward paid gap');
      else assert(next[0].number<=previous+1,'forward paid gap');
      pages++;
      return next;
    }
    throw Error('unreachable');
  }
  async function sweep(list,side,target){
    for(let i=0;i<Math.ceil(COUNT/60)+3;i++){
      if(edge(list,side)===target)return list;
      list=await advance(list,side);
    }
    throw Error('real paid TOC did not reach edge');
  }
  try{
    await open();
    let list=await rows();
    list=await sweep(list,'after',COUNT);
    list=await sweep(list,'before',1);
    assert.equal(visited.size,COUNT);
    await advance(list,'after');
    await dismiss();
    await open();
    assert.equal((await rows()).length,initial);
    assert.equal(await root.locator('[aria-current="page"]').count(),1);
    await dismiss();
    assert.equal(bad,0);
    assert(apiPages>=pages,'missing real cursor response witnesses');
    console.log('TOR_CLIENT_PERF_REAL_PAID_TOC '+JSON.stringify({
      device:viewport.width<500?'mobile':'desktop',chapters:COUNT,visited:visited.size,
      peakRows,initialRows:initial,pages,apiPages,
      locked:[...expected.values()].filter(row=>row.state==='locked').length,
    }));
  }finally{page.off('response',observe);}
}
module.exports={verifyToc};
