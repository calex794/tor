'use strict';
const {chromium} = require('playwright');

module.exports = async function browserAcceptance({assert,base,endpoint,wait,stored,times,seedReaders,editions}) {
  const browser = await chromium.launch({headless:true});
  const [reader] = seedReaders(1);
  const cookies = [
    {url:base,name:'tor-dev-session',value:reader.token,httpOnly:true},
    {url:base,name:'tor-dev-csrf',value:reader.csrf,httpOnly:true}
  ];
  try {
    const url = i => base+(i ? '/read/' : '/reader/')+editions[i][0];
    // Two anonymous renders deliberately do not share a durable identity.
    const anonymous = await browser.newContext({viewport:{width:950,height:780}});
    const guests = await Promise.all([anonymous.newPage(),anonymous.newPage()]);
    const guestTags = [], guestTokens = [], guestProgress = [0,0], guestErrors = [];
    await Promise.all(guests.map(async (guest,i)=>{
      await guest.route(endpoint, async route=>{
        try {
          const req = route.request(), body = req.postDataBuffer();
          if (req.headers()['content-type']==='application/vnd.tor.reading+json') {
            assert.match(req.headers()['x-tor-reading-guest'], /^[A-Za-z0-9_-]{43}$/);
            assert.equal(req.headers()['x-csrf-token'],undefined);
            assert.equal(req.headers().referer,undefined);
            guestTokens[i] = req.headers()['x-tor-reading-guest'];
            const res = await route.fetch();
            assert.equal(res.status(),200);
            guestTags[i] = Buffer.from((await res.json()).grant,'base64url');
            return route.fulfill({response:res});
          }
          if (body?.[0]!==3) return route.continue();
          assert.equal(req.headers()['x-tor-reading-guest'],guestTokens[i]);
          const res = await route.fetch();
          assert.equal(res.status(),204);
          for (let j=0;j<body.length;j+=52) guestProgress[i] |= body.readUInt16LE(j+50);
          return route.fulfill({response:res});
        } catch (error) {
          guestErrors.push(error.name);
          await route.abort().catch(()=>{});
        }
      });
      assert.equal((await guest.goto(url(0))).status(),200);
      assert.equal(await guest.locator('meta[name=tor-reading-offer][data-flow-guest]').count(),1);
      await guest.locator('#chapter-text span[data-md-start]').first()
        .evaluate(el=>el.scrollIntoView({block:'center'}));
    }));
    const guestEnd=Date.now()+95000;
    while (!guestErrors.length && !(guestTags[0]&&guestTags[1]&&guestProgress.every(Boolean)) && Date.now()<guestEnd) {
      await wait(250);
    }
    assert.deepEqual(guestErrors,[]);
    assert.ok(guestTags[0]&&guestTags[1]&&guestProgress.every(Boolean));
    assert.notEqual(guestTokens[0],guestTokens[1]);
    const guestRows=stored(guestTags);
    assert.equal(guestRows.length,2);
    assert.notEqual(guestRows[0][0],guestRows[1][0],'anonymous pages must not share a session');
    assert.match((await guests[0].request.get(url(1),{maxRedirects:0})).headers().location, /\/login\?next=/);
    await anonymous.close();
    const disabled = await browser.newContext({javaScriptEnabled:false});
    await disabled.addCookies(cookies);
    const plain = await disabled.newPage();
    let unexpected = 0;
    plain.on('request',req=>{ if (req.url()===endpoint) unexpected++; });
    assert.equal((await plain.goto(url(0))).status(),200);
    assert.equal(await plain.locator('meta[name=tor-reading-offer]').count(),1);
    assert.equal((await plain.goto(url(1))).status(),200);
    assert.equal(await plain.locator('meta[name=tor-reading-offer]').count(),1);
    assert.equal(await plain.locator('article[data-flow-private-csrf] .reader-piece__text span[data-md-start]').count()>0,true);
    assert.equal(unexpected,0);
    assert.equal((await disabled.request.head(url(1))).status(),200);
    await disabled.close();

    const context = await browser.newContext({viewport:{width:950,height:780}});
    await context.addCookies(cookies);
    const pages = await Promise.all([context.newPage(),context.newPage()]);
    const tags = [], windows = new Map(), progress = [0,0], errors = [];
    const slots = [new Set(),new Set()];
    let lost, repeated = false, delivered = 0;
    function observe(i,body) {
      assert.ok(body.length>=52 && body.length<=572 && body.length%52===0);
      for (let j=0;j<body.length;j+=52) {
        assert.equal(body[j],3);
        assert.equal(body[j+33],1);
        assert.ok(body.subarray(j+1,j+33).equals(tags[i]));
        const window = Number(body.readBigUInt64LE(j+34));
        const fg = body.readUInt32LE(j+42), active = body.readUInt32LE(j+46);
        assert.equal(active & ~fg,0);
        const row = windows.get(window) || [window,0,0];
        row[1] |= fg; row[2] |= active;
        if (fg) windows.set(window,row);
        for (let b=0;b<30;b++) if ((fg>>>b)&1) slots[i].add(window+b);
        progress[i] |= body.readUInt16LE(j+50);
      }
    }
    await Promise.all(pages.map(async (page,i)=>{
      page.on('pageerror',()=>errors.push('pageerror'));
      await page.route(endpoint, async route=>{
        try {
          const req = route.request(), body = req.postDataBuffer();
          if (i && (req.headers()['content-type']==='application/vnd.tor.reading+json' || body?.[0]===3))
            assert.equal(req.headers().referer, undefined);
          if (req.headers()['content-type']==='application/vnd.tor.reading+json') {
            assert.deepEqual(Object.keys(req.postDataJSON()).sort(),['action','offer']);
            assert.equal(req.postDataJSON().action,'start');
            const res = await route.fetch();
            assert.equal(res.status(),200,'verified render did not start automatically');
            tags[i] = Buffer.from((await res.json()).grant,'base64url');
            return route.fulfill({response:res});
          }
          if (body?.[0]!==3) return route.continue();
          const response = await route.fetch();
          assert.equal(response.status(),204);
          observe(i,body);
          if (!i && !lost) {
            lost = Buffer.from(body);
            return route.abort('failed');
          }
          if (!i && lost && lost.equals(body)) repeated=true;
          delivered++;
          return route.fulfill({response});
        } catch (error) {
          errors.push(error.message.slice(0,180));
          await route.abort().catch(()=>{});
        }
      });
      assert.equal((await page.goto(url(i))).status(),200);
      const selector = i ? 'article[data-flow-private-csrf] .reader-piece__text span[data-md-start]' :
        '[data-free-progress-chapter] span[data-md-start]';
      // Center the first virtual 1/16 of the private text, rather than
      // its first short paragraph (half the viewport would precede text).
      // Real CSS/forms stay intact; no visibility or timing overrides.
      const target = i ? page.locator('article[data-flow-private-csrf] .reader-piece__text').nth(3) :
        page.locator(selector).first();
      await target.evaluate(el=>el.scrollIntoView({block:'center'}));
    }));
    const end = Date.now()+110000;
    const overlap = ()=>[...slots[0]].filter(slot=>slots[1].has(slot)).length;
    while (!errors.length && !(overlap() && repeated && progress.every(Boolean)) && Date.now()<end) {
      await wait(250);
    }
    // Failure evidence must identify missing grants, missing coverage or
    // non-overlapping intervals independently, without dumping page text.
    const geometry = await Promise.all(pages.map(async (page,i)=>page.evaluate(privateReader=>{
      const article=document.querySelector(privateReader?'article[data-flow-private-csrf]':'[data-free-progress-chapter]');
      const text=[...article.querySelectorAll(privateReader?'.reader-piece__text':'span[data-md-start]')];
      const rects=text.map(node=>node.getBoundingClientRect());
      return {visible:document.visibilityState, pieces:rects.length, height:innerHeight,
        textHeight:Math.round(rects.reduce((sum,r)=>sum+r.height,0)),
        visibleTextHeight:Math.round(rects.reduce((sum,r)=>sum+Math.max(0,Math.min(innerHeight,r.bottom)-Math.max(0,r.top)),0))};
    },!!i)));
    console.log('FLOW_V3_LIVE_BROWSER_EVIDENCE',JSON.stringify({started:[0,1].map(i=>!!tags[i]),
      slots:slots.map(x=>x.size),progress,repeated,overlap:overlap(),geometry,errors:errors.length}));
    assert.deepEqual(errors,[]);
    assert.ok(tags[0]&&tags[1],'both actual reader routes must obtain a grant');
    assert.ok(repeated,'missing exact retry after lost HTTP ACK');
    assert.ok(overlap()>0,'two tabs must complete the same UTC slot');
    assert.ok(progress.every(Boolean),'both visible editions must report progress');
    const rows = stored(tags);
    assert.equal(rows.length,2);
    assert.equal(rows[0][0],rows[1][0],'tabs created different sessions');
    for (let i=0;i<2;i++) {
      const row = rows.find(row=>Number(row[1])===editions[i][1]);
      assert.equal(Number(row[2]),progress[i]);
    }
    assert.deepEqual(times(rows[0][0]),[...windows.values()].sort((a,b)=>a[0]-b[0]));
    console.log('FLOW_V3_LIVE_BROWSER_OK',JSON.stringify({tabs:2,editions:2,sessions:1,
      privatePlaintext:true,overlap:overlap(),uniqueSlots:new Set([...slots[0],...slots[1]]).size,
      retry:repeated,delivered,auto:true,guest:true,guestSeparate:true,noJS:false}));
  } finally { await browser.close(); }
};
