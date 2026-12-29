"use strict";
const { captureManualReview } = require('./manual_visual_review.cjs');
// Native administration, four live editorial slots, and shared observation integration.
const {chromium}=require('playwright');
const {execFileSync}=require('node:child_process');
const assert=require('node:assert/strict');
const db=process.env.APP_URL||'';
const base=process.env.TOR_EDITORIAL_BASE||'http://127.0.0.1:3108';
const expectObservations=process.env.TOR_EDITORIAL_EXPECT_OBSERVATIONS==='1';
const expectCompact=process.env.TOR_EDITORIAL_EXPECT_COMPACT==='1';
const {createHash}=require('node:crypto');
const compactSlots=new Set();
const parsed=new URL(db);
assert.equal(parsed.protocol,'postgresql:');assert.equal(parsed.hostname,'127.0.0.1');
assert.equal(parsed.port,'5432');assert.equal(parsed.pathname,'/tor_ci');
assert.match(base,/^http:\/\/127\.0\.0\.1:\d+$/);
function sql(query){return execFileSync('psql',['-XAtq','-v','ON_ERROR_STOP=1','--dbname',db,'-c',query],{encoding:'utf8',env:{...process.env,PGOPTIONS:'-c statement_timeout=5000 -c lock_timeout=2000'}}).trim();}
function id(query){const result=Number(sql(query));assert.ok(Number.isSafeInteger(result)&&result>0);return result;}
function sums(campaign){return sql(`SELECT coalesce(sum(opportunities),0)||'|'||coalesce(sum(rendered),0)||'|'||coalesce(sum(views),0)||'|'||coalesce(sum(clicks),0) FROM flow_observation_hourly WHERE campaign_id=${campaign}`).split('|').map(Number);}
async function poll(assertion){let last;for(let n=0;n<40;n++){try{return assertion();}catch(error){last=error;await new Promise(r=>setTimeout(r,150));}}throw last;}
const PAGE='/odmen/promotion/editorial';
async function privateResponse(response,status=200){assert.equal(response.status(),status);assert.equal((await response.allHeaders())['cache-control'],'no-store');assert.match((await response.allHeaders())['x-robots-tag'],/noindex/);}
async function submit(page,form){const [response]=await Promise.all([page.waitForResponse(r=>r.url()===base+PAGE&&r.request().method()==='POST'),form.getByRole('button').click()]);await privateResponse(response,303);await page.waitForURL(url=>url.pathname===PAGE&&url.searchParams.has('changed'));}
async function action(page,campaign,value){await page.goto(base+PAGE);const form=page.locator(`[data-editorial-state="${campaign}"]`);await form.locator('select[name="action"]').selectOption(value);await submit(page,form);}

const HOME_POLICY_PAGE='/odmen/promotion/home';
async function homePolicyVisual(browser,storageState) {
 const revisionBefore=sql('SELECT max(revision) FROM home_policy_revisions');
 assert.match(revisionBefore,/^[1-9]\d*$/);
 for(const width of [390,1440]){
  for(const colorScheme of ['light','dark']){
   const context=await browser.newContext({javaScriptEnabled:false,viewport:{width,height:900},colorScheme,storageState});
   try{
    const page=await context.newPage();
    await privateResponse(await page.goto(base+PAGE));
    const headerGap=await page.locator('.promotion-workspace').evaluate(node=>{
     const h=node.querySelector('h1').getBoundingClientRect();
     const card=node.querySelector('[data-testid="editorial-runtime-state"]').getBoundingClientRect();
     return card.top-h.bottom;
    });
    assert.ok(headerGap>=0&&headerGap<=24,'editorial header gap: '+headerGap);
    const link=page.locator('.admin-shell__nav a[href="'+HOME_POLICY_PAGE+'"]');
    const toggle=page.locator('#admin-workspace-nav-toggle');
    if(width<=800){
     assert.equal(await toggle.isChecked(),false,'mobile admin menu must start closed');
     assert.equal(await link.isVisible(),false,'mobile navigation must start collapsed');
     await page.locator('label[for="admin-workspace-nav-toggle"]').click();
     assert.equal(await toggle.isChecked(),true,'native disclosure did not open');
    }
    assert.ok(await link.isVisible(),'policy navigation link must be visible');
    const [response]=await Promise.all([
     page.waitForResponse(r=>r.url()===base+HOME_POLICY_PAGE&&r.request().isNavigationRequest()),
     link.click()
    ]);
    await privateResponse(response);
    await page.waitForURL(base+HOME_POLICY_PAGE);
    assert.equal(await page.locator('.admin-shell__nav [aria-current]').getAttribute('href'),HOME_POLICY_PAGE);
    assert.equal(await page.getByRole('heading',{name:'Настройки книжной витрины',exact:true}).count(),1);
    assert.equal(await page.locator('[data-home-policy-current]').getAttribute('data-home-policy-current'),revisionBefore);
    const form=page.locator('[data-home-policy-edit]');
    assert.equal(await form.count(),1);
    assert.equal(await form.getAttribute('method'),'post');
    assert.equal(await form.getAttribute('action'),HOME_POLICY_PAGE);
    assert.equal(await form.locator('[name="expected_revision"]').getAttribute('value'),revisionBefore);
    const bounds=[
     ['slots',10,40,1],['editorial_limit',0,10,1],['personalization_percent',0,100,5],
     ['owner_percent',10,100,5],['minimum_organic_slots',0,40,1]
    ];
    for(const [name,min,max,step] of bounds){
     const input=form.locator('input[name="'+name+'"]');
     assert.ok(await input.isVisible(),name+' must be visible');
     const state=await input.evaluate(el=>({type:el.type,min:Number(el.min),max:Number(el.max),
      step:Number(el.step),required:el.required,value:Number(el.value),label:el.labels[0]?.textContent.trim()}));
     assert.equal(state.type,'number');assert.equal(state.min,min);assert.equal(state.max,max);
     assert.equal(state.step,step);assert.equal(state.required,true);assert.ok(state.label);
     assert.ok(state.value>=min&&state.value<=max);
     const rect=await input.boundingBox();
     assert.ok(rect&&rect.x>=-1&&rect.x+rect.width<=width+1,name+' extends beyond viewport');
    }
    assert.ok(await form.getByRole('button',{name:'Сохранить новую ревизию'}).isVisible());
    assert.ok(await page.getByRole('heading',{name:'История ревизий',exact:true}).isVisible());
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth),false);
    if(colorScheme==='light'){
     await captureManualReview(page, process.env.TOR_EDITORIAL_SHOTS || '/tmp/editorial-shots',
      `home-policy-admin-${width}-light.png`, {fullPage:false,animations:'disabled'});
    }else{
     await require('./ui_shell_audit.cjs').measureRegisteredScreen(page, 'GET '+HOME_POLICY_PAGE);
    }
   }finally{await context.close();}
  }
 }
 assert.equal(sql('SELECT max(revision) FROM home_policy_revisions'),revisionBefore,'read-only browser checks changed policy');
 console.log('PASS HOME-08 policy admin: real navigation, no JS, 390/1440, light/dark, native bounds, revision unchanged');
}

async function watchSecurity(context){
 await context.addInitScript(()=>{
  window.editorialCspViolations=[];
  document.addEventListener('securitypolicyviolation',event=>window.editorialCspViolations.push({directive:event.effectiveDirective,blocked:event.blockedURI}));
 });
}
function observationResponses(page){
 const events=[];
 page.on('response',response=>{
  if(response.url()!==base+'/api/v1/flow/observations')return;
  if(response.request().headers()['content-type']==='application/octet-stream')return;
  const body=response.request().postDataJSON();
  events.push({proof:body.proof,kind:body.kind,status:response.status()});
 });
 return events;
}
async function compactCard(page,card,campaign,proof){
 const route=new URL(page.url()).pathname;
 if(route.startsWith('/read/')){
  assert.equal(await page.locator('meta[name="tor-flow-page"]').count(),0,'private reader is not a compact surface');
  return;
 }
 const surface=route==='/'?'home':route.startsWith('/books/')?'book_detail':'reader_end';
 const marker=page.locator('meta[name="tor-flow-page"]');
 assert.equal(await marker.count(),1,'missing signed compact marker on '+route);
 const nodes=page.locator('[data-flow-proof]');
 const count=await nodes.count();
 assert.equal(await marker.getAttribute('data-cards'),String(count));
 const raw=await card.getAttribute('data-flow-index');
 assert.match(raw,/^(0|[1-9][0-9]{0,2})$/);
 const ordinal=Number(raw);
 assert.ok(ordinal<count);
 const hash=token=>{
  assert.match(token,/^[A-Za-z0-9_-]{43}$/);
  return createHash('sha256').update(Buffer.from(token,'base64url')).digest('hex');
 };
 const compact=hash(await marker.getAttribute('content')), legacy=hash(proof);
 const byte=ordinal>>>3,bit=1<<(ordinal&7);
 const linkage="FROM flow_engine_shadow_links l JOIN flow_engine_pages p ON p.digest=l.page WHERE l.page=decode('"+compact+"','hex') AND l.legacy_digest=decode('"+legacy+"','hex') AND l.ordinal="+ordinal+" AND l.campaign_id="+campaign+" AND l.surface='"+surface+"'";
 const slot=sql("SELECT l.slot "+linkage);
 assert.ok(['home_featured','home_promo_strip','book_detail_related','chapter_end_free'].includes(slot));
 await poll(()=>assert.equal(sql("SELECT ((get_byte(p.rendered,"+byte+")&"+bit+")<>0 AND (get_byte(p.viewed,"+byte+")&"+bit+")<>0)::int "+linkage+" AND p.opportunities_applied AND p.pending_count=0"),'1','matched compact card was not projected'));
 compactSlots.add(slot);
}
async function observedCard(page,card,campaign,before,response,events){
 // F proofs are minted by the server only while its collector lease
 // and queue are healthy. If issuance fails closed, this HTML will never
 // acquire a proof asynchronously: request a fresh real page instead.
 let currentResponse=response;
 let proof=await card.getAttribute('data-flow-proof');
 for(let attempt=0;proof===null&&attempt<20;attempt++){
  await new Promise(resolve=>setTimeout(resolve,1000));
  currentResponse=await page.reload({waitUntil:'load'});
  assert.equal(currentResponse.status(),200,'proof recovery must use a live page');
  assert.equal(await card.count(),1,'editorial card disappeared during proof recovery');
  assert.equal(await card.getAttribute('data-editorial-campaign'),String(campaign),
   'proof recovery must retain the same eligible campaign');
  await card.scrollIntoViewIfNeeded();
  proof=await card.getAttribute('data-flow-proof');
 }
 assert.equal(typeof proof,'string','collector never recovered a genuine proof');
 assert.match(proof,/^[A-Za-z0-9_-]{43}$/);
 const geometry=await card.evaluate(element=>new Promise(resolve=>{
  const observer=new IntersectionObserver(([entry])=>{
   observer.disconnect();resolve({ratio:entry.intersectionRatio,foreground:document.visibilityState});
  });observer.observe(element);
 }));
 assert.equal(geometry.foreground,'visible');assert.ok(geometry.ratio>=0.6,`Card visibility: ${JSON.stringify(geometry)}`);
 const violations=()=>page.evaluate(()=>window.editorialCspViolations);
 try{
  assert.deepEqual(await violations(),[],`CSP violations on ${page.url()}`);
  await poll(()=>{
   assert.ok(events.some(event=>event.proof===proof&&event.kind==='view'&&event.status===204),'This card has no accepted view callback');
   assert.ok(sums(campaign)[2]>before,'This navigation did not increase its campaign view aggregate');
  });
  assert.deepEqual(await violations(),[],`CSP violations on ${page.url()}`);
  if(expectCompact)await compactCard(page,card,campaign,proof);
 }catch(error){
  const callbacks=events.filter(event=>event.proof===proof).map(({kind,status})=>({kind,status}));
  const csp=(await currentResponse.allHeaders())['content-security-policy'];
  throw new Error(`Observation diagnostics: ${JSON.stringify({url:page.url(),geometry,callbacks,csp,violations:await violations(),counts:sums(campaign)})}`,{cause:error});
 }
}
(async()=>{
 let browser,actor,host,promoted,chapter,stripExtra,organicExtra,organicSeparator;const campaigns=[];
 const stamp=Date.now();
 try {
  browser=await chromium.launch({headless:true});
  const admin=await browser.newContext({javaScriptEnabled:false,viewport:{width:1440,height:900}});const page=await admin.newPage();
  await page.goto(base+'/register');
  const email=`editorial-browser-${stamp}@example.invalid`;
  await page.getByLabel('Электронная почта').fill(email);await page.getByLabel('Пароль (8–128 символов)').fill('EditorialBrowserPassword2026');
    await page.getByLabel('Повторите пароль', { exact: true }).fill(await page.getByLabel('Пароль (8–128 символов)', { exact: true }).inputValue());
  await page.getByRole('button',{name:'Создать учётную запись'}).click();await page.waitForURL('**/me');
  actor=id(`SELECT id FROM users WHERE email_normalized='${email}'`);
  await privateResponse(await page.goto(base+PAGE),403);
  sql(`INSERT INTO account_roles(user_id,role) VALUES(${actor},'administrator')`);
  await page.goto(base+'/me');
  await privateResponse(await require('./admin_workspace_browser_helpers.cjs').openAdminSectionFromAccount(page, base, {
   groupTitle:'Продвижение', linkTitle:'Редакционное продвижение', route:PAGE,
  }));
  await homePolicyVisual(browser,await admin.storageState());
  promoted=id(`INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:editorial-browser:${stamp}:p','ru','Editorial <script>safe</script>','public','basic') RETURNING id`);
  host=id(`INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:editorial-browser:${stamp}:h','ru','Editorial host','public','basic') RETURNING id`);
  chapter=id(`INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) VALUES(${host},1,'Editorial free chapter','public','free',0) RETURNING id`);
  const version=id(`INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) VALUES(${chapter},1,'EDITORIAL FREE CHAPTER TEXT') RETURNING id`);
  sql(`INSERT INTO chapter_publications(chapter_id,version_id) VALUES(${chapter},${version})`);
  const baseline=sql('SELECT (SELECT count(*) FROM reader_wallet_entries)||\'|\'||(SELECT count(*) FROM reader_chapter_completions)||\'|\'||(SELECT count(*) FROM rec_subjects)');
  // Exercise both minute-aligned and nonzero-second values on every run.
  const minute=Math.floor(Date.now()/60000)*60000;
  const start=new Date(minute-60000).toISOString().replace(/\.\d{3}Z$/,'Z');
  const end=new Date(minute+3600000+37000).toISOString().replace(/\.\d{3}Z$/,'Z');
  // datetime-local drops zero seconds; Playwright requires the native value.
  const nativeUtc=timestamp=>timestamp.replace(/:00Z$|Z$/,'');
  const startInput=nativeUtc(start),endInput=nativeUtc(end);
  // The actual native UTC form must reject an empty interval and an
  // unavailable book without creating a campaign.
  await privateResponse(await page.goto(base+PAGE));
  const invalid=page.locator('[data-editorial-create]');
  await invalid.getByLabel('ID книги',{exact:true}).fill(String(promoted));
  await invalid.locator('select[name="slot"]').selectOption('home_featured');
  await invalid.getByLabel('Начало (UTC)',{exact:true}).fill(startInput);
  await invalid.getByLabel('Окончание (UTC)',{exact:true}).fill(startInput);
  const beforeInvalid=sql(`SELECT count(*) FROM editorial_campaigns WHERE book_id=${promoted}`);
  let [rejected]=await Promise.all([page.waitForResponse(r=>r.url()===base+PAGE&&r.request().method()==='POST'),invalid.getByRole('button').click()]);
  await privateResponse(rejected,422);
  assert.equal(sql(`SELECT count(*) FROM editorial_campaigns WHERE book_id=${promoted}`),beforeInvalid);
  await privateResponse(await page.goto(base+PAGE));
  await invalid.getByLabel('ID книги',{exact:true}).fill(String(promoted));
  await invalid.locator('select[name="slot"]').selectOption('home_featured');
  await invalid.getByLabel('Начало (UTC)',{exact:true}).fill(startInput);
  await invalid.getByLabel('Окончание (UTC)',{exact:true}).fill(endInput);
  sql(`UPDATE books SET admin_hold=true WHERE id=${promoted}`);
  try {
   [rejected]=await Promise.all([page.waitForResponse(r=>r.url()===base+PAGE&&r.request().method()==='POST'),invalid.getByRole('button').click()]);
   await privateResponse(rejected,404);
   assert.equal(sql(`SELECT count(*) FROM editorial_campaigns WHERE book_id=${promoted}`),beforeInvalid);
  } finally {sql(`UPDATE books SET admin_hold=false WHERE id=${promoted}`);}
  for(const slot of ['home_featured','book_detail_related','chapter_end_free']){
   await page.goto(base+PAGE);const form=page.locator('[data-editorial-create]');
   await form.getByLabel('ID книги',{exact:true}).fill(String(promoted));await form.locator('select[name="slot"]').selectOption(slot);
   await form.getByLabel('Начало (UTC)',{exact:true}).fill(startInput);await form.getByLabel('Окончание (UTC)',{exact:true}).fill(endInput);
   await form.getByLabel('Приоритет (0–100)',{exact:true}).fill('20');await submit(page,form);
   const campaign=Number(new URL(page.url()).searchParams.get('changed'));assert.ok(campaign>0);campaigns.push(campaign);
   const card=page.locator(`[data-editorial-management="${campaign}"]`);
   assert.equal(await card.getAttribute('data-state'),'draft');
   assert.equal(await card.locator('time').count(),2);
   assert.equal(await card.locator('time').first().getAttribute('datetime'),start);
   assert.equal(await card.locator('time').last().getAttribute('datetime'),end);
   await card.getByText('Предпросмотр карточки',{exact:true}).click();
   assert.equal(await card.locator('[data-flow-proof]').count(),0);
   if(expectObservations)assert.deepEqual(sums(campaign),[0,0,0,0]);
   await action(page,campaign,'activate');
  }
  const guest=await browser.newContext({viewport:{width:1440,height:900}});await watchSecurity(guest);const publicPage=await guest.newPage();const publicEvents=observationResponses(publicPage);
  const slots=[['/',campaigns[0]], [`/books/${host}`,campaigns[1]],[`/reader/${chapter}`,campaigns[2]]];
  for(const width of [390,1440]){
   const visual=await browser.newContext({viewport:{width,height:900},storageState:await admin.storageState()});await watchSecurity(visual);const vp=await visual.newPage();const privateEvents=observationResponses(vp);
   await privateResponse(await vp.goto(base+PAGE));assert.equal(await vp.evaluate(()=>document.documentElement.scrollWidth>innerWidth),false);
   await captureManualReview(vp, process.env.TOR_EDITORIAL_SHOTS || '/tmp/editorial-shots', `editorial-admin-${width}.png`, {fullPage:true,animations:'disabled'});
    assert.equal(await vp.locator('.admin-shell__nav [aria-current]').getAttribute('href'),PAGE);
   const privateBefore=expectObservations?sums(campaigns[2])[2]:0;
   await vp.bringToFront();const privatePageResponse=await vp.goto(base+`/read/${chapter}`);assert.equal(privatePageResponse.status(),200);
   const privateCard=vp.locator(`[data-editorial-campaign="${campaigns[2]}"]`);assert.equal(await privateCard.count(),1);await privateCard.scrollIntoViewIfNeeded();
   assert.equal(await vp.locator('[data-rec-panel]').count(),1,'active /read must show exactly one combined shelf');
   const combinedBooks=await vp.locator('.reader-end-shelf [data-editorial-book], .reader-end-shelf [data-rec-card]').count();
   assert.ok(combinedBooks>=1&&combinedBooks<=5,'chapter-end shelf exceeds five cards');
   assert.match(await vp.locator('.reader-private__content').innerText(),/EDITORIAL FREE CHAPTER TEXT/);
   assert.equal(await vp.evaluate(()=>document.documentElement.scrollWidth>innerWidth),false);
   if(expectObservations)await observedCard(vp,privateCard,campaigns[2],privateBefore,privatePageResponse,privateEvents);
   assert.ok(await privateCard.isVisible(),'component must be visible');
   await visual.close();await publicPage.bringToFront();await publicPage.setViewportSize({width,height:900});
   for(const [route,campaign] of slots){
    const before=expectObservations?sums(campaign)[2]:0;
    const publicResponse=await publicPage.goto(base+route);assert.equal(publicResponse.status(),200);
    const card=publicPage.locator(`[data-editorial-campaign="${campaign}"]`);assert.equal(await card.count(),1);await card.scrollIntoViewIfNeeded();
    assert.equal(await publicPage.evaluate(()=>document.documentElement.scrollWidth>innerWidth),false);
    assert.equal(await card.locator('script').count(),0);assert.match(await card.innerText(),/<script>safe<\/script>/);
    if(route.startsWith('/reader/')){
     assert.equal(await publicPage.locator('[data-rec-panel]').count(),1,'active /reader must show exactly one combined shelf');
     assert.equal(await publicPage.evaluate(()=>Boolean(document.getElementById('chapter-text').compareDocumentPosition(document.querySelector('.editorial-promotion'))&Node.DOCUMENT_POSITION_FOLLOWING)),true);
    }
    if(expectObservations)await observedCard(publicPage,card,campaign,before,publicResponse,publicEvents);
    assert.ok(await card.isVisible(),'component must be visible');
   }
  }
  // UI-05: verify moving the actual observed node retains its proof and URL.
  await publicPage.goto(base+'/');
  const homeBlocks=publicPage.locator('[data-tor-home-blocks]');
  const homeOrder=()=>homeBlocks.locator(':scope > [data-tor-home-block]').evaluateAll(
    nodes=>nodes.map(node=>node.getAttribute('data-tor-home-block')));
  assert((await homeOrder()).indexOf('editorial')>(await homeOrder()).indexOf('latest'));
  const editorialCard=publicPage.locator('[data-editorial-campaign="'+campaigns[0]+'"]');
  const originalProof=await editorialCard.getAttribute('data-flow-proof');
  const originalHref=await editorialCard.locator('a').first().getAttribute('href');
  const orderPicker=publicPage.locator('[data-tor-appearance]');
  await orderPicker.locator('summary').click();
  const up=orderPicker.locator('button[data-tor-home-id="editorial"][data-tor-home-direction="up"]');
  assert(await up.isEnabled());
  // One step may cross the releases shelf first; move until editorial
  // actually precedes the latest shelf in DOM and keyboard focus order.
  for(let step=0;step<4;step++){
   const order=await homeOrder();
   if(order.indexOf('editorial')<order.indexOf('latest'))break;
   await up.focus();
   await publicPage.keyboard.press('Enter');
   assert(await up.evaluate(button=>{
    const active=document.activeElement;
    return active instanceof HTMLButtonElement && !active.disabled &&
      button.closest('[data-tor-home-order-item]')?.contains(active);
   }),'keyboard focus left the moved row');
  }
  assert((await homeOrder()).indexOf('editorial')<(await homeOrder()).indexOf('latest'));
  assert.equal(await editorialCard.getAttribute('data-flow-proof'),originalProof);
  assert.equal(await editorialCard.locator('a').first().getAttribute('href'),originalHref);
  assert.equal(await publicPage.evaluate(()=>document.documentElement.scrollWidth>innerWidth),false);
  await publicPage.reload({waitUntil:'networkidle'});
  assert((await homeOrder()).indexOf('editorial')<(await homeOrder()).indexOf('latest'));
  await orderPicker.locator('summary').click();
  await orderPicker.locator('[data-tor-home-reset]').click();
  assert((await homeOrder()).indexOf('editorial')>(await homeOrder()).indexOf('latest'));
  const beforeClick=expectObservations?sums(campaigns[0]):[0,0,0,0];
  const clickPage=await publicPage.goto(base+'/');
  const clickCard=publicPage.locator(`[data-editorial-campaign="${campaigns[0]}"]`);
  if(expectObservations){
   await publicPage.bringToFront();
   await clickCard.scrollIntoViewIfNeeded();
   await observedCard(publicPage,clickCard,campaigns[0],beforeClick[2],clickPage,publicEvents);
  }
  const clickProof=await clickCard.getAttribute('data-flow-proof');
  await clickCard.locator('a').click();await publicPage.waitForURL(base+`/books/${promoted}`);
  assert.equal(await publicPage.locator('.editorial-promotion').count(),0);
  if(expectObservations){
   try{
    await poll(()=>{const [opportunities,rendered,views,clicks]=sums(campaigns[0]);assert.ok(opportunities>=1&&rendered>=1&&views>beforeClick[2]&&clicks>beforeClick[3]);});
   }catch(error){
    const callbacks=publicEvents.filter(event=>event.proof===clickProof).map(({kind,status})=>({kind,status}));
    throw new Error(`Editorial click diagnostics: ${JSON.stringify({before:beforeClick,after:sums(campaigns[0]),callbacks})}`,{cause:error});
   }
   await privateResponse(await page.goto(base+`/odmen/audience/exposure?source=editorial&campaign=${campaigns[0]}&days=7`));
  }
  await publicPage.goto(base+'/catalog');assert.equal(await publicPage.locator('.editorial-promotion').count(),0);
  await action(page,campaigns[0],'pause');await publicPage.goto(base+'/');assert.equal(await publicPage.locator(`[data-editorial-campaign="${campaigns[0]}"]`).count(),0);
  await page.goto(base+PAGE);const editable=page.locator(`[data-editorial-management="${campaigns[0]}"]`);await editable.getByText('Изменить расписание и приоритет',{exact:true}).click();
  const edit=editable.locator('form').filter({has:page.locator('input[name="action"][value="update"]')});await edit.getByLabel('Приоритет (0–100)').fill('25');await submit(page,edit);await action(page,campaigns[0],'activate');
  sql(`UPDATE books SET admin_hold=true WHERE id=${promoted}`);await publicPage.goto(base+`/reader/${chapter}`);assert.equal(await publicPage.locator('.editorial-promotion').count(),0);assert.match(await publicPage.locator('#chapter-text').innerText(),/EDITORIAL FREE CHAPTER TEXT/);
  sql(`UPDATE books SET admin_hold=false WHERE id=${promoted}`);
  // PROMO-P1a: the same native admin form can control the fourth placement.
  // It replaces the original home shelf while active, without adding an overlay.
  await page.goto(base+PAGE);
  const stripForm=page.locator('[data-editorial-create]');
  await stripForm.getByLabel('ID книги',{exact:true}).fill(String(promoted));
  await stripForm.locator('select[name="slot"]').selectOption('home_promo_strip');
  await stripForm.getByLabel('Начало (UTC)',{exact:true}).fill(startInput);
  await stripForm.getByLabel('Окончание (UTC)',{exact:true}).fill(endInput);
  await stripForm.getByLabel('Приоритет (0–100)',{exact:true}).fill('90');
  await stripForm.getByLabel('Цель наблюдений за 24 часа',{exact:true}).fill('500');
  await submit(page,stripForm);
  const stripCampaign=Number(new URL(page.url()).searchParams.get('changed'));
  assert.ok(stripCampaign>0);
  const stripManagement=page.locator(`[data-editorial-management="${stripCampaign}"]`);
  assert.equal(sql(`SELECT daily_view_target FROM editorial_campaigns WHERE id=${stripCampaign}`),'500');
  assert.match(await stripManagement.locator('[data-home-daily-target]').innerText(),/500/);
  await stripManagement.getByText('Предпросмотр карточки',{exact:true}).click();
  assert.equal(await stripManagement.locator('[data-flow-proof]').count(),0);
  await action(page,stripCampaign,'activate');
  stripExtra=id(`INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:editorial-browser:${stamp}:strip-extra','ru','Third editorial book','public','basic') RETURNING id`);
  organicExtra=id(`INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:editorial-browser:${stamp}:organic-extra','ru','Organic shelf book','public','basic') RETURNING id`);
  // Three promotions require two real organic separators under HOME-05E1.
  organicSeparator=id(`INSERT INTO books(source_identity,target_language,title,visibility,access_level) VALUES('ci:editorial-browser:${stamp}:organic-separator','ru','Second organic separator','public','basic') RETURNING id`);
  const otherStripCampaigns=[];
  for(const book of [host,stripExtra]){
    await page.goto(base+PAGE);
    const form=page.locator('[data-editorial-create]');
    await form.getByLabel('ID книги',{exact:true}).fill(String(book));
    await form.locator('select[name="slot"]').selectOption('home_promo_strip');
    await form.getByLabel('Начало (UTC)',{exact:true}).fill(startInput);
    await form.getByLabel('Окончание (UTC)',{exact:true}).fill(endInput);
    await form.getByLabel('Приоритет (0–100)',{exact:true}).fill('80');
    await submit(page,form);
    const campaign=Number(new URL(page.url()).searchParams.get('changed'));
    await action(page,campaign,'activate');otherStripCampaigns.push(campaign);
  }
  assert.equal((await page.goto(base+'/')).status(),200);
  assert.equal(await page.locator('[data-promo-strip] [data-editorial-campaign]').count(),3);
  assert.equal(await page.locator(`[data-promo-strip] [data-editorial-campaign="${stripCampaign}"] a`).getAttribute('href'),'/books/'+promoted);
  for(const width of [390,1440]){
    await publicPage.bringToFront();
    await publicPage.setViewportSize({width,height:900});
    const beforeView=expectObservations?sums(stripCampaign)[2]:0;
    const response=await publicPage.goto(base+'/');
    assert.equal(response.status(),200);
    const strip=publicPage.locator('[data-promo-strip]');
    assert.equal(await strip.count(),1,'The home promo strip should render only once');
    assert.equal(await publicPage.locator('.editorial-promotion').count(),1,'No duplicate editorial home shelf');
    assert.equal(await publicPage.locator(`[data-editorial-campaign="${campaigns[0]}"]`).count(),0);
    assert.equal(await strip.getAttribute('aria-label'),'Специальное предложение');
    assert.equal(await strip.locator('script').count(),0);
    assert.match(await strip.innerText(),/<script>safe<\/script>/);
    assert.equal(await publicPage.evaluate(()=>document.documentElement.scrollWidth>innerWidth),false);
    const track=strip.locator('.tor-promo-strip__track');
    const stripCards=track.locator('[data-editorial-campaign]');
    assert.equal(await stripCards.count(),3);
    const organic=track.locator('[data-home-organic-book]');
    assert.ok(await organic.count()>=2,'three promotions require two organic separators');
    const sources=await track.locator('article').evaluateAll(nodes=>nodes.map(node=>node.hasAttribute('data-editorial-campaign')));
    assert.ok(sources.every((promo,i)=>!promo||i===0||!sources[i-1]),'adjacent promotional cards');
    assert.ok(await track.locator('article').count()<=40,'combined shelf exceeds limit');
    assert.equal(await track.locator(`[data-home-organic-book="${organicExtra}"]`).count(),1);
    assert.equal(await track.locator(`[data-home-organic-book="${organicSeparator}"]`).count(),1);
    const uniqueIds=await track.locator('article').evaluateAll(nodes=>nodes.map(node=>node.getAttribute('data-editorial-book')||node.getAttribute('data-home-organic-book')));
    assert.equal(new Set(uniqueIds).size,uniqueIds.length);
    const pageCards=await publicPage.locator('a[data-flow-link][href^="/books/"]').evaluateAll(
      nodes=>nodes.map(node=>({
        href:node.getAttribute('href'),
        shelf:node.closest('[data-tor-home-block]')?.getAttribute('data-tor-home-block')||
          (node.closest('[data-promo-strip]')?'mixed-strip':'other'),
        card:node.closest('article')?.className||null
      })));
    const pageIds=pageCards.map(card=>card.href);
    const repeated=pageCards.filter(card=>pageIds.filter(href=>href===card.href).length>1);
    assert.equal(new Set(pageIds).size,pageIds.length,
      'cross-shelf repeated book: '+JSON.stringify(repeated));
    assert.equal(await organic.locator('[data-editorial-campaign]').count(),0);
    const first=strip.locator(`[data-editorial-campaign="${stripCampaign}"]`);
    assert.equal(await first.locator('.book-mini-card__cover').count(),1);
    assert.equal(await first.locator('a').getAttribute('href'),'/books/'+promoted);
    const geometry=await track.evaluate(el=>({display:getComputedStyle(el).display,
      horizontal:getComputedStyle(el).overflowX, width:el.clientWidth,scrollWidth:el.scrollWidth,
      row: Array.from(el.children).map(c=>c.getBoundingClientRect().top)}));
    assert.equal(geometry.display,'flex');
    assert.equal(geometry.horizontal,'auto');
    assert.ok(geometry.row.every(top=>Math.abs(top-geometry.row[0])<1));
    if(width===390)assert.ok(geometry.scrollWidth>geometry.width,'mobile shelf must scroll horizontally');
    if(expectObservations){
      await first.scrollIntoViewIfNeeded();
      await observedCard(publicPage,first,stripCampaign,beforeView,response,publicEvents);
    }
    assert.ok(await strip.isVisible(),'component must be visible');
    for(const colorScheme of ['light','dark']){
      await publicPage.emulateMedia({colorScheme});
      assert.ok(await publicPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'home must fit viewport in each theme');
    }
    await publicPage.emulateMedia({colorScheme:'light'});
  }
  await publicPage.locator(`[data-promo-strip] [data-editorial-campaign="${stripCampaign}"] a[data-flow-link]`).click();
  await publicPage.waitForURL(base+`/books/${promoted}`);
  if(expectObservations)await poll(()=>assert.ok(sums(stripCampaign)[3]>=1));
  await action(page,stripCampaign,'pause');
  for(const campaign of otherStripCampaigns)await action(page,campaign,'pause');
  await publicPage.goto(base+'/');
  // Sparse inventory can exhaust the organic-only strip, not the catalogue.
  const afterPause=await publicPage.locator('a[data-flow-link][href^="/books/"]').evaluateAll(
    nodes=>nodes.map(node=>node.getAttribute('href')));
  assert.equal(new Set(afterPause).size,afterPause.length,'duplicate homepage book after pause');
  for(const book of [promoted,host,stripExtra,organicExtra,organicSeparator]){
    assert.equal(afterPause.filter(href=>href==='/books/'+book).length,1,'fixture book lost after pause');
  }
  assert.equal(await publicPage.locator('[data-promo-strip] [data-editorial-campaign]').count(),0,'Paused assignments must not count as promoted');
  assert.equal(await publicPage.locator(`[data-editorial-campaign="${campaigns[0]}"]`).count(),1,'The original home shelf should return');
  await action(page,campaigns[0],'end');
  await page.goto(base+PAGE);assert.equal(await page.locator(`[data-editorial-state="${campaigns[0]}"]`).count(),0);
  assert.equal(await page.locator(`[data-editorial-management="${campaigns[0]}"]`).getAttribute('data-state'),'ended');
  sql(`UPDATE account_roles SET is_active=false WHERE user_id=${actor} AND role='administrator'`);await privateResponse(await page.goto(base+PAGE),403);
  assert.equal(sql('SELECT (SELECT count(*) FROM reader_wallet_entries)||\'|\'||(SELECT count(*) FROM reader_chapter_completions)||\'|\'||(SELECT count(*) FROM rec_subjects)'),baseline);
  assert.ok((await guest.cookies()).length===0);assert.ok((await admin.cookies()).every(c=>['tor-dev-session','tor-dev-csrf'].includes(c.name)));
  if(expectCompact){
   assert.deepEqual([...compactSlots].sort(),['book_detail_related','chapter_end_free','home_featured','home_promo_strip']);
   console.log('FLOW_ENGINE_PUBLIC_SURFACES_OK: real home, book detail, free reader, all four editorial slots; private reader excluded');
  }
  await guest.close();await admin.close();
  console.log(`PASS editorial native no-JS create/activate/pause/update/end; four real slots;390/1440;live safety;shared observations=${expectObservations}`);
 } finally {
  const fixtureBooks=[promoted,host,stripExtra,organicExtra,organicSeparator].filter(Boolean);
  if(fixtureBooks.length)sql(`UPDATE books SET admin_hold=true WHERE id IN (${fixtureBooks.join(',')})`);
  if(browser)await browser.close();
  if(chapter)sql(`DELETE FROM chapter_publications WHERE chapter_id=${chapter}`);
  // These fixtures allocate explicit ids. Remove their anonymous measurements
  // before another suite can reuse those ids; do not leave historical rows
  // attached to an unrelated fixture book on a repeated disposable-DB run.
  if(fixtureBooks.length&&expectObservations)sql(`BEGIN;SELECT live_proofs FROM flow_observation_state WHERE singleton FOR UPDATE;WITH deleted AS (DELETE FROM flow_observation_proofs WHERE book_id IN (${fixtureBooks.join(',')}) RETURNING 1) UPDATE flow_observation_state SET live_proofs=live_proofs-(SELECT count(*) FROM deleted) WHERE singleton;DELETE FROM flow_observation_hourly WHERE book_id IN (${fixtureBooks.join(',')});DELETE FROM books WHERE id IN (${fixtureBooks.join(',')});COMMIT`);
  else if(fixtureBooks.length)sql(`DELETE FROM books WHERE id IN (${fixtureBooks.join(',')})`);
  if(actor)sql(`DELETE FROM account_roles WHERE user_id=${actor}`);
 }
})().catch(error=>{console.error(error);process.exitCode=1;});
