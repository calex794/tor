'use strict';
// Browser acceptance of the real confirmation route and its production JS.
// Only disposable, digest-only SQL fixtures: no provider, SMTP or send permit.
const assert=require('node:assert/strict');
const {randomBytes,createHash}=require('node:crypto');
const {execFileSync}=require('node:child_process');

function sql(statement,vars) {
  const db=process.env.TEST_DATABASE_URL||process.env.APP_URL||'';
  const parsed=new URL(db);
  assert.equal(parsed.protocol,'postgresql:');
  assert.equal(parsed.username,'tor_app');
  assert.equal(parsed.hostname,'127.0.0.1');
  assert.equal(parsed.pathname,'/tor_ci');
  const args=['-XAtq','-v','ON_ERROR_STOP=1','--dbname',db];
  for(const [key,value] of Object.entries(vars)) args.push('-v',key+'='+value);
  return execFileSync('psql',[...args,'--file','-'],{
    input:statement,encoding:'utf8',timeout:10000,
  }).trim();
}

function seed(email) {
  const proof=randomBytes(32).toString('base64url');
  assert.equal(proof.length,43);
  const digest=createHash('sha256').update(proof).digest('hex');
  const id=sql(`
    INSERT INTO account_email_ownership
      (user_id,address_sha256,mailbox_revision,outbox_id,generation,
       challenge_sha256,issued_at,expires_at)
    SELECT id,sha256(convert_to(email_normalized,'UTF8')),mail_ownership_revision,
           id,1,decode(:'digest','hex'),clock_timestamp(),
           clock_timestamp()+interval '29 minutes'
    FROM users WHERE email_normalized=:'email' AND account_state='active'
    RETURNING user_id;`,{email,digest});
  assert(/^[1-9][0-9]*$/.test(id),'one disposable ownership fixture');
  return proof;
}

function ownership(email) {
  return sql(`
    SELECT CASE WHEN p.verified_at IS NOT NULL AND p.challenge_sha256 IS NULL
      AND p.expires_at IS NULL THEN 'verified'
      WHEN p.verified_at IS NULL AND p.challenge_sha256 IS NOT NULL
      AND p.expires_at>clock_timestamp() THEN 'pending' ELSE 'invalid' END
    FROM account_email_ownership p JOIN users u ON u.id=p.user_id
    WHERE u.email_normalized=:'email';`,{email});
}

function sessions(email) {
  return sql(`
    SELECT count(*) FROM sessions s JOIN users u ON u.id=s.user_id
    WHERE u.email_normalized=:'email';`,{email});
}

async function linkFromMail(page,base,proof,expected) {
  const mailbox='https://mail.example.invalid/fixture';
  const target=base+'/confirm-email';
  const posts=[];
  const observed=[];
  const watch=request=>{
    const url=new URL(request.url());
    if(url.origin===base&&url.pathname==='/confirm-email'&&request.method()==='POST'){
      posts.push(new URLSearchParams(request.postData()||'').get('mode'));
    }
    observed.push({url:url.origin+url.pathname+url.search,referer:request.headers()['referer']||''});
  };
  page.on('request',watch);
  await page.route(mailbox,route=>route.fulfill({
    contentType:'text/html; charset=utf-8',
    body:'<!doctype html><a href="'+target+'#'+proof+'">Подтвердить адрес</a>',
  }));
  try {
    await page.goto(mailbox);
    const response=page.waitForResponse(r=>r.url()===target&&r.request().method()==='POST',
      {timeout:15000});
    await page.getByRole('link',{name:'Подтвердить адрес'}).click();
    const reply=await response;
    assert.equal(reply.status(),expected,'automatic browser confirmation HTTP status');
    assert.equal(reply.headers()['cache-control'],'no-store');
    assert(!reply.headers()['set-cookie'],'confirmation must not create sessions');
    await page.waitForURL(target);
    assert.equal(new URL(page.url()).hash,'');
    await page.waitForFunction(()=>!document.querySelector('#email-confirm-form button').disabled);
    assert.deepEqual(posts,['automatic'],'exactly one automatic POST');
    assert(observed.every(r=>!r.url.includes(proof)&&!r.referer.includes(proof)),
      'proof must not enter any request URL or Referer');
    const form=page.locator('#email-confirm-form');
    if(expected===204) {
      await page.getByText('Адрес электронной почты подтверждён.',{exact:true}).waitFor();
      assert(await form.isHidden(),'successful automatic form is hidden');
      assert.equal(await page.locator('#email-proof').inputValue(),'');
      assert(await page.locator('#email-confirm-next').isVisible());
      assert(await page.locator('#email-confirm-help').isHidden());
    } else {
      assert(await form.isVisible(),'manual fallback remains available');
      assert((await page.locator('#email-proof').inputValue())===proof,'proof available only in the form');
    }
    assert.equal(await page.locator('script').count(),1,'isolated confirmation document');
  } finally {
    await page.unroute(mailbox);
    page.off('request',watch);
  }
}

module.exports=async function emailConfirmationBrowser(browser,base,alice,bob,aliceEmail,bobEmail) {
  assert.equal(base,'http://127.0.0.1:3098','disposable browser server required');
  const aliceSessions=sessions(aliceEmail),bobSessions=sessions(bobEmail);
  const ownerProof=seed(aliceEmail);
  const manualProof=seed(bobEmail);
  const guest=await browser.newContext({viewport:{width:390,height:844}});
  try {
    // A real scanner-like browser executing JS has no owner session.
    const scanner=await guest.newPage();
    await linkFromMail(scanner,base,manualProof,401);
    assert.equal(ownership(bobEmail),'pending');
    assert.equal((await guest.request.get(base+'/api/v1/me')).status(),401);

    // A different live account cannot consume even the correct bearer proof.
    await linkFromMail(bob.page,base,ownerProof,422);
    assert.equal(ownership(aliceEmail),'pending');

    // Cross-site top-level mail navigation, followed by a same-origin POST.
    await linkFromMail(alice.page,base,ownerProof,204);
    assert.equal(ownership(aliceEmail),'verified');
    await linkFromMail(alice.page,base,ownerProof,422);
    assert.equal(ownership(aliceEmail),'verified');

    // A deliberate click in the anonymous browser is the manual fallback.
    const response=scanner.waitForResponse(r=>r.url()===base+'/confirm-email'&&
      r.request().method()==='POST',{timeout:15000});
    await scanner.getByRole('button',{name:'Подтвердить почту'}).click();
    const reply=await response;
    assert.equal(reply.status(),200);
    assert.equal(new URLSearchParams(reply.request().postData()||'').get('mode'),'manual');
    assert(!reply.headers()['set-cookie'],'manual confirmation does not create sessions');
    await scanner.getByText('Адрес электронной почты подтверждён.',{exact:true}).waitFor();
    assert.equal(new URL(scanner.url()).hash,'');
    assert.equal(ownership(bobEmail),'verified');
    assert.equal((await guest.request.get(base+'/api/v1/me')).status(),401);
    assert.equal(sessions(aliceEmail),aliceSessions);
    assert.equal(sessions(bobEmail),bobSessions);
    assert(await scanner.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),
      'mobile confirmation must not overflow');
    console.log('MAIL_EMAIL_CONFIRM_BROWSER_OK');
  } finally {
    await guest.close();
    // Existing account journey resumes with the original authenticated pages.
    await Promise.all([alice.page.goto(base+'/me'),bob.page.goto(base+'/me')]);
  }
};

module.exports.linkFromMail = linkFromMail;

// Reuse the same disposable ownership fixture for the script-free journey.
module.exports.seed = seed;
module.exports.ownership = ownership;
