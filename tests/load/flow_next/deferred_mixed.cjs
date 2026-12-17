// Disposable loopback proof: mixed pages retain existing campaign authority.
const assert=require('node:assert/strict');
const {execFileSync}=require('node:child_process');
const {chromium}=require(process.env.TOR_SCALE_PLAYWRIGHT);
const origin='http://127.0.0.1:3089', url=process.env.TEST_DATABASE_URL;
assert.equal(process.env.GITHUB_ACTIONS,'true');
assert.match(url,/^postgresql:\/\/tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432\/tor_ci$/);
const sql=query=>execFileSync('psql',['-X','-qAt','-v','ON_ERROR_STOP=1',url,'-c',query],{encoding:'utf8'}).trim();
const actorMail='flow-mixed-fixture@example.invalid';
const fixtureDigest='18'.repeat(32);
const row=sql(`BEGIN;
INSERT INTO users(email_normalized,display_name,password_hash)
  VALUES('${actorMail}','FLOW mixed fixture','$argon2id$fixture');
INSERT INTO account_roles(user_id,role) SELECT id,'administrator' FROM users WHERE email_normalized='${actorMail}';
INSERT INTO sessions(token_hash,user_id,expires_at)
  SELECT decode('${fixtureDigest}','hex'),id,now()+interval '1 hour' FROM users WHERE email_normalized='${actorMail}';
SET LOCAL tor.editorial_session='${fixtureDigest}';
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
  SELECT 2,'book_detail_related','active',now()-interval '1 minute',now()+interval '1 hour',100,1,id
  FROM users WHERE email_normalized='${actorMail}' RETURNING id;
COMMIT;`);
assert.match(row,/^[1-9][0-9]*$/);
const rendered=()=>Number(sql(`SELECT COALESCE(sum(rendered),0) FROM flow_engine_hourly
 WHERE campaign_id=${row} AND book_id=2 AND slot='book_detail_related'`));
const clear=()=>sql('SELECT NOT EXISTS(SELECT 1 FROM flow_engine_receipts WHERE NOT applied)')==='t';
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function projected() {
  for(let i=0;i<60;i++) { if(clear())return; await sleep(100); }
  throw Error('projector did not settle');
}
function defer(){
  let resolve,reject;
  const promise=new Promise((a,b)=>{resolve=a;reject=b;});promise.catch(()=>{});
  return {resolve,reject,promise};
}
async function phase(browser,pauseCampaign){
  const page=await browser.newPage(), captured=defer(), release=defer(), submitted=defer();
  let first=false;
  await page.route(origin+'/api/v1/flow/observations',async route=>{
    if(first){await route.abort();return;}
    first=true;
    try{
      const payload=route.request().postDataBuffer();
      assert.equal(payload[0],1,'campaign page must use the existing compact frame, not the organic deferred version');
      captured.resolve();
      await release.promise;
      const response=await route.fetch();
      assert.equal(response.status(),204);
      await route.fulfill({response});
      submitted.resolve();
    }catch(error){captured.reject(error);submitted.reject(error);try{await route.abort();}catch(_){}}
  });
  let timer;
  try {
    await Promise.race([
      (async()=>{
        assert.equal((await page.goto(origin+'/books/1',{waitUntil:'domcontentloaded'})).status(),200);
        assert.equal(await page.locator('meta[name="tor-flow-page"][data-mode="compact"]').count(),1);
        assert.equal(await page.locator('meta[data-deferred-marker]').count(),0);
        const campaign=page.locator('[data-editorial-campaign="'+row+'"]');
        assert.equal(await campaign.count(),1);
        assert.ok(await campaign.getAttribute('data-flow-index') !== null);
        assert.equal(await page.locator('[data-flow-proof]').count(),0);
        await captured.promise;
        if(pauseCampaign) {
          sql(`BEGIN; SET LOCAL tor.editorial_session='${fixtureDigest}';
            UPDATE editorial_campaigns SET status='paused',revision=revision+1,updated_at=now() WHERE id=${row}; COMMIT;`);
        }
        release.resolve();
        await submitted.promise;
      })(),
      new Promise((_,no)=>{timer=setTimeout(()=>no(Error('campaign fixture timeout')),14000);})
    ]);
  } finally { clearTimeout(timer);release.resolve();await page.close(); }
}
(async()=>{
  const b=await chromium.launch({headless:true,args:['--no-sandbox']});
  try {
    assert.equal(rendered(),0);
    await phase(b,false);
    await projected();
    assert.equal(rendered(),1);
    await phase(b,true);
    await projected();
    assert.equal(rendered(),1);
    assert.equal(sql('SELECT count(*) FROM flow_observation_proofs'),'0');
    console.log('FLOW_DEFERRED_MIXED_FALLBACK_OK active=1 paused=0');
  } finally {await b.close();}
})().catch(err=>{console.error(err.name+': '+err.message);process.exitCode=1;});
