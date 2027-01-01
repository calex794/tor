'use strict';
// H-02/H-11: joint authenticated HOME + real cover storage resource evidence.
// All writes target the disposable CI database, worker and loopback MinIO.
const { registerFixture } = require('./browser_auth_fixture.cjs');
const assert=require('node:assert/strict');
const {randomBytes,createHash}=require('node:crypto');
const {execFileSync}=require('node:child_process');
const {chromium}=require('playwright');
const {setFixtureDisplayName}=require('./browser_profile_fixture.cjs');
const {attachPageProbe}=require('./client_perf_metrics.cjs');
const {captureHome,reportHome}=require('./client_perf_home.cjs');
const base='http://127.0.0.1:3098';
const db=process.env.APP_URL;
const output=process.env.TOR_COVER_BROWSER_SHOTS;
const url=new URL(db||'invalid:');
assert(process.env.GITHUB_ACTIONS==='true'&&
  ['postgres:','postgresql:'].includes(url.protocol)&&url.hostname==='127.0.0.1'&&
  url.port==='5432'&&url.pathname==='/tor_ci'&&url.username==='tor_app'&&
  !url.search&&!url.hash&&output&&
  process.env.TOR_COVER_S3_BUCKET==='tor-private-cover-ci'&&
  process.env.AWS_ENDPOINT_URL_S3==='http://127.0.0.1:9000','disposable rich HOME fixture only');
const run=Date.now().toString();
const prefix='ci:client-perf-rich-home:'+run+':';
function pg(statement){
  return execFileSync('psql',['-XAtq','-v','ON_ERROR_STOP=1','--dbname',db,
    '--command',statement],{encoding:'utf8',timeout:30000,stdio:['ignore','pipe','inherit']}).trim();
}
function id(value){
  const n=Number(value);
  assert(Number.isSafeInteger(n)&&n>0,'invalid fixture identity');
  return n;
}
async function account(browser,name,viewport){
  const context=await browser.newContext({viewport,deviceScaleFactor:1});
  const page=await context.newPage();
  const email='client-perf-rich-'+name+'-'+run+'@example.invalid';
  await registerFixture(page, base, email, randomBytes(24).toString('hex'));
  await setFixtureDisplayName(page,'Rich HOME '+name+' '+run);
  return {context,page,user:id(pg("SELECT id FROM users WHERE email_normalized='"+email+"'"))};
}
function seed(owner){
  pg("BEGIN; INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id,genres) "+
    "SELECT '"+prefix+"'||n,'ru','Rich HOME '||n,'public','basic',"+owner+",ARRAY['Фэнтези'] "+
    "FROM generate_series(1,1000) n; "+
    "INSERT INTO book_members(book_id,user_id,role) SELECT id,"+owner+",'owner' FROM books "+
    "WHERE source_identity LIKE '"+prefix+"%' ON CONFLICT(book_id,user_id) DO NOTHING; "+
    "INSERT INTO book_recommendation_audiences(book_id,audience) SELECT id,'general' FROM books "+
    "WHERE source_identity LIKE '"+prefix+"%'; "+
    "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) "+
    "SELECT id,1,'Настоящее чтение','public','free',0 FROM books WHERE source_identity LIKE '"+prefix+"%'; "+
    "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) SELECT c.id,1,'Readable text' "+
    "FROM chapters c JOIN books b ON b.id=c.book_id WHERE b.source_identity LIKE '"+prefix+"%'; "+
    "INSERT INTO chapter_publications(chapter_id,version_id) SELECT c.id,v.id FROM chapters c "+
    "JOIN chapter_versions v ON v.chapter_id=c.id JOIN books b ON b.id=c.book_id "+
    "WHERE b.source_identity LIKE '"+prefix+"%'; COMMIT;");
  const ids=pg("SELECT id FROM books WHERE source_identity LIKE '"+prefix+"%' AND visibility='public' ORDER BY id").split('\n').map(id);
  assert.equal(ids.length,1000);
  assert.equal(Number(pg("SELECT count(*) FROM rec_public_books WHERE id IN("+ids.join(',')+")")),1000);
  return new Set(ids);
}
async function read(actor,book){
  const [chapter,version]=pg("SELECT c.id,v.id FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id "+
    "JOIN chapter_versions v ON v.id=p.version_id WHERE c.book_id="+book).split('|').map(id);
  const page=actor.page;
  assert.equal((await page.goto(base+'/reader/'+chapter)).status(),200);
  await page.waitForFunction(()=>document.querySelector('[data-free-progress-chapter]')?.dataset.freeProgressReady==='1');
  await page.evaluate(async ({chapter,version})=>{
    const csrf=document.querySelector('[data-free-progress-chapter]').dataset.freeProgressCsrf;
    async function save(offset,revision){
      const response=await fetch('/api/v1/me/progress/free',{method:'PUT',credentials:'same-origin',
        headers:{'Content-Type':'application/json','X-CSRF-Token':csrf},
        body:JSON.stringify({chapter_id:String(chapter),version_id:String(version),block_id:1,
          char_offset:offset,expected_revision:revision})});
      if(!response.ok)throw Error('real reader progress rejected: '+response.status);
      return response.json();
    }
    const first=await save(3,0);
    await save(13,first.revision);
  },{chapter,version});
  assert.equal(Number(pg('SELECT count(*) FROM reader_chapter_completions WHERE user_id='+actor.user)),1);
}
async function home(actor){
  assert.equal((await actor.page.goto(base+'/')).status(),200);
  const result=await actor.page.evaluate(()=>{
    const ids=selector=>[...document.querySelectorAll(selector)]
      .map(a=>Number(a.getAttribute('href')?.match(/^\/books\/(\d+)$/)?.[1]))
      .filter(n=>Number.isSafeInteger(n)&&n>0);
    const ordinary=[...document.querySelectorAll('.book-mini-card a[data-flow-link][href^="/books/"]')]
      .filter(a=>!a.closest('[data-rec-panel]')&&a.getClientRects().length&&
        getComputedStyle(a).visibility!=='hidden')
      .map(a=>Number(a.getAttribute('href')?.match(/^\/books\/(\d+)$/)?.[1]))
      .filter(n=>Number.isSafeInteger(n)&&n>0);
    return {all:ids('a[data-flow-link][href^="/books/"]'),
      ordinary:[...new Set(ordinary)],rec:ids('[data-rec-panel] a[data-rec-link][href^="/books/"]')};
  });
  assert.equal(new Set(result.all).size,result.all.length,'duplicate canonical HOME card');
  assert.equal(new Set(result.rec).size,result.rec.length,'duplicate recommendation');
  assert(result.rec.length>=5,'personalized HOME has fewer than five recommendation links');
  return result;
}
async function png(page,book){
  // Synthetic but distinct 480x720 textured source rasters, not shared 1px assets.
  const data=await page.evaluate(book=>{
    const canvas=document.createElement('canvas');
    canvas.width=480;canvas.height=720;
    const c=canvas.getContext('2d');
    let state=book>>>0;
    const rand=()=>{state=(Math.imul(state,1664525)+1013904223)>>>0;return state/4294967296;};
    const gradient=c.createLinearGradient(0,0,480,720);
    gradient.addColorStop(0,'hsl('+Math.floor(rand()*360)+' 65% 35%)');
    gradient.addColorStop(1,'hsl('+Math.floor(rand()*360)+' 70% 65%)');
    c.fillStyle=gradient;c.fillRect(0,0,480,720);
    for(let i=0;i<600;i++){
      c.fillStyle='rgba('+Math.floor(rand()*255)+','+Math.floor(rand()*255)+','+
        Math.floor(rand()*255)+',0.35)';
      c.fillRect(Math.floor(rand()*480),Math.floor(rand()*720),10+Math.floor(rand()*90),6+Math.floor(rand()*55));
    }
    c.fillStyle='white';c.font='bold 40px sans-serif';c.fillText(String(book),25,670);
    return canvas.toDataURL('image/png').split(',')[1];
  },book);
  return Buffer.from(data,'base64');
}
async function cover(owner,reviewer,book,hashes){
  const page=owner.page,review=reviewer.page;
  const settings=base+'/me/books/'+book+'/settings#bp-cover';
  const publicCard=base+'/covers/'+book+'/card.webp';
  assert.equal((await page.goto(settings)).status(),200,'fixture owner lost cover access');
  const uploadPath='/me/books/'+book+'/cover';
  const uploadForm=page.locator('form[data-cover-slots-form][action="'+uploadPath+'"]');
  assert.equal(await uploadForm.count(),1,'expected the current book cover form');
  await uploadForm.locator('[data-cover-picker-input]').setInputFiles({
    name:'rich-home-'+book+'.png',mimeType:'image/png',buffer:await png(page,book)});
  const [submitted,returned]=await Promise.all([
    page.waitForResponse(r=>r.request().method()==='POST'&&r.url()===base+uploadPath),
    page.waitForNavigation({url:settings,waitUntil:'load'}),
    uploadForm.getByRole('button',{name:'Сохранить',exact:true}).click()]);
  assert.equal(submitted.status(),303,'cover submission did not redirect');
  assert.equal(returned.status(),200,'cover settings did not reload after submission');
  assert.equal((await owner.context.request.get(publicCard)).status(),404,'unapproved cover leaked');
  const selector='form[action^="/moderation/covers/"][action$="/decision"]';
  const candidate=review.locator('article').filter({has:review.locator(selector),hasText:'Книга #'+book+' ·'});
  for(let attempt=0;attempt<50;attempt++){
    assert.equal((await review.goto(base+'/moderation/covers')).status(),200);
    if(await candidate.count()===1)break;
    await review.waitForTimeout(1000);
  }
  assert.equal(await candidate.count(),1,'cover worker did not expose exact candidate');
  const preview=await reviewer.context.request.get(base+await candidate.locator('img[src^="/moderation/covers/"]').getAttribute('src'));
  assert.equal(preview.status(),200);
  const previewBytes=await preview.body();
  assert.equal(previewBytes.subarray(8,12).toString(),'WEBP');
  await preview.dispose();
  const decision=r=>r.request().method()==='POST'&&/\/moderation\/covers\/\d+\/decision$/.test(r.url());
  const form=candidate.locator(selector);
  assert.equal(await form.locator('input[name=confirmed][type=hidden]').inputValue(),'yes');
  const approval=form.getByRole('button',{name:'Одобрить обложку',exact:true});
  assert.equal((await owner.context.request.get(publicCard)).status(),404,'viewing the candidate published cover prematurely');
  const [approved,redirected]=await Promise.all([
    review.waitForResponse(decision),
    review.waitForNavigation({url:base+'/moderation/covers',waitUntil:'load'}),
    approval.focus().then(()=>review.keyboard.press('Enter'))]);
  assert.equal(approved.status(),303);
  assert.equal(redirected.status(),200,'cover queue redirect did not complete');
  const response=await owner.context.request.get(publicCard);
  assert.equal(response.status(),200,'approved public WebP unavailable');
  const bytes=await response.body();
  assert.equal(bytes.subarray(0,4).toString(),'RIFF');
  assert.equal(bytes.subarray(8,12).toString(),'WEBP');
  const digest=createHash('sha256').update(bytes).digest('hex');
  assert(!hashes.has(digest),'cover fixture reused identical raster bytes');
  hashes.set(digest,book);
  await response.dispose();
}

// Separate from the viewport measurements. Dispatch one wave without
// retries, redirects or a browser cache. Verify identity as well as status.
async function cardBurst(hashes){
  const books=[...hashes.values()].slice(0,24);
  assert.equal(books.length,24);
  const replies=await Promise.all(books.map(async book=>{
    const response=await fetch(base+'/covers/'+book+'/card.webp',{redirect:'error'});
    const bytes=Buffer.from(await response.arrayBuffer());
    const digest=createHash('sha256').update(bytes).digest('hex');
    return {status:response.status,verified:hashes.get(digest)===book};
  }));
  const valid=replies.filter(r=>r.status===200&&r.verified).length;
  console.log('TOR_COVER_CARD_BURST '+JSON.stringify({requests:books.length,valid,
    unavailable:replies.filter(r=>r.status===503).length}));
  assert.equal(valid,books.length,'concurrent card delivery lost a verified WebP');
}
// Observe the initial navigation as well as native scroll and controlled
// decode. A complete image with naturalWidth=0 can be a failed initial
// request; listening only after goto loses the decisive HTTP response.
function observeCoverRequests(page){
  const coverPath=/^\/covers\/([1-9]\d*)\/card\.webp$/;
  const bookOf=url=>{
    const value=new URL(url);
    return value.origin===base?Number(value.pathname.match(coverPath)?.[1]):NaN;
  };
  const tracked=new Map(),responses=[],failed=[];
  const request=r=>{const book=bookOf(r.url());if(Number.isSafeInteger(book))tracked.set(r,book);};
  const response=r=>{const book=tracked.get(r.request());if(book)responses.push({book,status:r.status()});};
  const failure=r=>{const book=tracked.get(r);if(book)failed.push({book,error:r.failure()?.errorText});};
  page.on('request',request);page.on('response',response);page.on('requestfailed',failure);
  return {
    reset(){tracked.clear();responses.length=0;failed.length=0;},
    forBooks(ids){return {responses:responses.filter(r=>ids.includes(r.book)),
      failed:failed.filter(r=>ids.includes(r.book))};},
    close(){page.off('request',request);page.off('response',response);page.off('requestfailed',failure);}
  };
}

// Preparation is a separate phase from the performance/decode measurement.
// HOME shelves may change after the earlier two-actor inventory selection.
// Replenish the actual current set of ordinary links, never retry a failed
// measured image or replace a missing/broken cover with another one.
async function prepareMeasuredHome(actor,owner,reviewer,inventory,approved,hashes,probe,network,device,scheme){
  for(let round=0;round<3;round++){
    network.reset();probe.resetNetwork();
    const entry=await home(actor);
    const eligible=entry.ordinary.filter(n=>inventory.has(n));
    const covered=eligible.filter(n=>approved.has(n));
    console.log('TOR_CLIENT_PERF_RICH_HOME_MEASURE_TARGETS '+JSON.stringify({
      device,scheme,round,ordinary:entry.ordinary.length,eligible:eligible.length,
      approved:approved.size,covered:covered.length,recommendations:entry.rec.length}));
    // Do not select on image success, HTTP status or latency. Once the
    // approved book identities suffice, measure this exact document.
    if(covered.length>=16)return entry;
    assert(eligible.length>=24,'not enough real ordinary HOME card identities');
    assert(round<2,'measured HOME fixture coverage did not stabilize');
    const targets=eligible.filter(n=>!approved.has(n)).slice(0,24-covered.length);
    assert(targets.length>0&&approved.size+targets.length<=64,'bounded rich HOME upload budget exhausted');
    owner.page=await owner.context.newPage();
    reviewer.page=await reviewer.context.newPage();
    try{
      for(const book of targets){
        await cover(owner,reviewer,book,hashes);
        approved.add(book);
        if(approved.size%8===0)console.log('TOR_CLIENT_PERF_RICH_HOME_COVERS '+approved.size);
      }
    }finally{
      await owner.page.close();await reviewer.page.close();
    }
    assert.equal(hashes.size,approved.size);
  }
  throw Error('unreachable measured HOME preparation');
}

// Separate the natural browser workload from an explicit decoded-raster stress
// stage. Never replace a URL, intercept a response, or simulate a decoded image.
async function loadVisible(actor,approved,ordinary,network,device,scheme){
  const page=actor.page;
  const selector='img[src^="/covers/"][src$="/card.webp"]';
  const inspect=()=>page.locator(selector).evaluateAll(images=>images.map(img=>{
    const rect=img.getBoundingClientRect();
    return {book:Number(img.getAttribute('src').split('/')[2]),complete:img.complete,
      width:img.naturalWidth,height:img.naturalHeight,loading:img.loading,
      rendered:rect.width>0&&rect.height>0,requested:Boolean(img.currentSrc)};
  }));
  const initial=await inspect();
  const ids=[...new Set(initial.filter(x=>x.rendered&&approved.has(x.book)&&ordinary.includes(x.book)).map(x=>x.book))];
  const expected=ordinary.filter(n=>approved.has(n));
  if(ids.length<16){
    const missing=expected.filter(n=>!ids.includes(n));
    const placement=await page.evaluate(books=>[...document.querySelectorAll('.book-mini-card a[data-flow-link]')]
      .map(a=>({book:Number(a.getAttribute('href')?.match(/^\/books\/(\d+)$/)?.[1]),
        shelf:a.closest('[data-promo-strip]')?'promo-strip':
          a.closest('[data-tor-home-block]')?.dataset.torHomeBlock||'unknown',
        image:a.querySelector('img')?.getAttribute('src')||null}))
      .filter(row=>books.includes(row.book)),expected);
    const verified=pg("SELECT count(DISTINCT b.id) FROM books b "+
      "JOIN book_cover_slots s ON s.book_id=b.id AND NOT s.is_withdrawn "+
      "JOIN cover_variant_jobs j ON j.id=s.job_id AND j.book_id=b.id "+
      "JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card' "+
      "WHERE b.id IN("+expected.map(id).join(',')+") "+
      "AND b.visibility='public' AND b.visibility_status='active' "+
      "AND b.lifecycle_status<>'pending_deletion' AND b.access_level='basic' "+
      "AND NOT b.admin_hold AND NOT b.is_deleted AND b.owner_user_id=j.actor_user_id AND j.status='done'");
    console.log('TOR_CLIENT_PERF_RICH_HOME_TAG_FAILURE '+JSON.stringify({
      device,scheme,approvedOrdinary:expected.length,renderedApproved:ids.length,
      verifiedInDatabase:Number(verified),placement,missing,
      states:initial.filter(x=>expected.includes(x.book)),...network.forBooks(expected)}));
  }
  assert(ids.length>=16,'fewer than sixteen approved real cover tags on measured HOME');
  // Natural horizontal and vertical scrolling, including clipped shelf cards.
  for(const book of ids){
    const image=page.locator('img[src="/covers/'+book+'/card.webp"]').first();
    await image.evaluate(img=>img.scrollIntoView({block:'center',inline:'center',behavior:'instant'}));
    // Allow native lazy-loading intersection processing, without turning a
    // missing natural load into a false assertion that the asset is broken.
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    await page.waitForFunction(book=>{
      const img=document.querySelector('img[src="/covers/'+book+'/card.webp"]');
      return img&&img.complete&&img.naturalWidth>0&&img.naturalHeight>0;
    },book,{timeout:1500}).catch(error=>{if(error.name!=='TimeoutError')throw error;});
  }
  const natural=await inspect();
  const naturallyDecoded=ids.filter(id=>natural.some(x=>x.book===id&&x.complete&&x.width>0&&x.height>0));
  const remaining=ids.filter(id=>!naturallyDecoded.includes(id));
  // Distinct controlled stress stage: materialize every actual approved
  // image on the current document. Only change loading hints in this test
  // page AFTER ordinary navigation/scroll evidence. No product mutation.
  if(remaining.length)await page.locator(selector).evaluateAll((images,books)=>{
    for(const img of images)if(books.includes(Number(img.getAttribute('src').split('/')[2])))img.loading='eager';
  },remaining);
  try{
    await page.waitForFunction(books=>books.every(book=>
      [...document.querySelectorAll('img[src="/covers/'+book+'/card.webp"]')]
        .some(img=>img.complete&&img.naturalWidth>0&&img.naturalHeight>0)),
      ids,{timeout:20000});
    // Decode the actual document images, not off-screen synthetic copies.
    await page.locator(selector).evaluateAll(async(images,books)=>{
      for(const book of books){
        const img=images.find(i=>Number(i.getAttribute('src').split('/')[2])===book&&i.complete&&i.naturalWidth>0);
        if(!img)throw Error('missing real decoded image '+book);
        await img.decode();
      }
    },ids);
  }catch(error){
    const states=await inspect();
    console.log('TOR_CLIENT_PERF_RICH_HOME_IMAGE_FAILURE '+JSON.stringify({
      targets:ids.length,naturallyDecoded:naturallyDecoded.length,remaining:remaining.length,
      device,scheme,states:states.filter(x=>ids.includes(x.book)),...network.forBooks(ids)}));
    throw error;
  }
  const final=await inspect();
  const loaded=ids.filter(id=>final.some(x=>x.book===id&&x.complete&&x.width>0&&x.height>0));
  assert.equal(loaded.length,ids.length,'approved document cover decode incomplete');
  const {responses,failed}=network.forBooks(ids);
  const bad=responses.filter(r=>r.status>=400);
  assert.deepEqual(bad,[],'real cover HTTP errors during measurement');
  assert.deepEqual(failed,[],'real cover transport failures during measurement');
  return {loaded,naturallyDecoded:naturallyDecoded.length,eagerRequested:remaining.length};
}
(async()=>{
  const browser=await chromium.launch({headless:true});
  try{
    const desktop={width:1440,height:900},mobile={width:390,height:844};
    const owner=await account(browser,'owner',desktop);
    const reviewer=await account(browser,'reviewer',desktop);
    pg('INSERT INTO account_roles(user_id,role,is_active) VALUES('+reviewer.user+",'moderator',TRUE)");
    const inventory=seed(owner.user);
    const actors=[await account(browser,'desktop',desktop),await account(browser,'mobile',mobile)];
    const all=[...inventory];
    await read(actors[0],all[0]);await read(actors[1],all[1]);
    // Native HOME recommendation panels currently render text-only cards.
    // Stress actual ordinary cover-bearing shelves alongside native recommendations,
    // not hypothetical cover images inside the recommendation panel.
    const approved=new Set(),hashes=new Map();
    for(let round=0;round<3;round++){
      const entries=await Promise.all(actors.map(home));
      const targets=new Set();
      for(const entry of entries){
        const eligible=entry.ordinary.filter(n=>inventory.has(n));
        assert(eligible.length>=24,'not enough real ordinary HOME card identities');
        const ready=eligible.filter(n=>approved.has(n)).length;
        for(const n of eligible.filter(n=>!approved.has(n)).slice(0,Math.max(0,24-ready)))targets.add(n);
      }
      console.log('TOR_CLIENT_PERF_RICH_HOME_TARGETS '+JSON.stringify({
        round,approved:approved.size,additional:targets.size,
        actors:entries.map(e=>({ordinary:e.ordinary.length,recommendations:e.rec.length,
          covered:e.ordinary.filter(n=>approved.has(n)).length}))}));
      if(!targets.size)break;
      assert(approved.size+targets.size<=64,'bounded rich HOME upload budget exhausted');
      for(const book of targets){
        await cover(owner,reviewer,book,hashes);
        approved.add(book);
        if(approved.size%8===0)console.log('TOR_CLIENT_PERF_RICH_HOME_COVERS '+approved.size);
      }
    }
    assert.equal(hashes.size,approved.size);
    // Keep authenticated fixture contexts, but no owner/reviewer page
    // resident during measured browser snapshots. Reopen only for a
    // bounded preparation top-up, never during an image measurement.
    await owner.page.close();await reviewer.page.close();
    const results=[];
    for(const [index,actor] of actors.entries()){
      await actor.page.close();
      const device=index===0?'desktop':'mobile';
      for(const scheme of ['light','dark']){
        // Each case gets a new document and an observer installed before
        // navigation. The same authenticated context preserves its cache.
        actor.page=await actor.context.newPage();
        const probe=await attachPageProbe(actor.page);
        const network=observeCoverRequests(actor.page);
        await actor.page.emulateMedia({colorScheme:scheme});
        const entry=await prepareMeasuredHome(actor,owner,reviewer,inventory,approved,hashes,
          probe,network,device,scheme);
        const initialSample=await captureHome(actor.page,probe,'rich-home-initial');
        results.push({device,scheme,phase:'initial',sample:initialSample});
        const {loaded,naturallyDecoded,eagerRequested}=await loadVisible(actor,approved,entry.ordinary,
          network,device,scheme);
        const loadedOrdinary=loaded.filter(n=>entry.ordinary.includes(n));
        const visibleApproved=entry.ordinary.filter(n=>approved.has(n));
        console.log('TOR_CLIENT_PERF_RICH_HOME_DECODE '+JSON.stringify({
          device,scheme,approved:approved.size,ordinary:entry.ordinary.length,
          visibleApproved:visibleApproved.length,loaded:loaded.length,
          loadedOrdinary:loadedOrdinary.length,nativeRecommendations:entry.rec.length,
          naturallyDecoded,eagerRequested}));
        assert(loadedOrdinary.length>=16,'too few decoded real covers in ordinary cards on the same personalized HOME');
        assert(entry.rec.length>=5,'too few native recommendation links on the same HOME');
        const sample=await captureHome(actor.page,probe,'rich-home-controlled-decode');
        assert(sample.home.loadedCovers>=loaded.length&&sample.home.loadedCoverPixels>0);
        const witness={verifiedDistinctCovers:loaded.length,verifiedOrdinaryCovers:loadedOrdinary.length,
          nativeRecommendationLinks:entry.rec.length,fixtureBooks:inventory.size,
          approvedDistinctRasters:approved.size,naturallyDecoded,eagerRequested};
        results.push({device,scheme,phase:'controlled-decode',witness,sample});
        console.log('TOR_CLIENT_PERF_RICH_HOME '+JSON.stringify({device,scheme,...witness}));
        network.close();
        await actor.page.close();
      }
      await actor.context.close();
    }
    await owner.context.close();await reviewer.context.close();
    assert.equal(results.length,8);
    await cardBurst(hashes);
    reportHome(browser,output,'client-perf-home-rich.json','real-pg-minio-rich-personalized-home',results);
  }finally{await browser.close();}
})().catch(error=>{console.error(error.stack||error);process.exitCode=1;});
