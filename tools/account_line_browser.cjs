const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// Active A acceptance on the real Rust server and disposable PostgreSQL.
const {chromium}=require('playwright');
const assert=require('node:assert/strict');
const fs=require('node:fs/promises');
const path=require('node:path');
const {createHash,randomBytes}=require('node:crypto');
const base='http://127.0.0.1:3098';
const honeypotBrowser=require('./a09_honeypot_browser.cjs');
const emailConfirmationBrowser=require('./email_confirmation_browser.cjs');
const {openAccountNavigation,closeAccountNavigation}=require('./workspace_navigation.cjs');
const {assertShellGeometry}=require('./shared_shell_geometry.cjs');
const {assertAccountOverview,verifyAccountOverviewDetector}=require('./account_overview_contract.cjs');
const password=randomBytes(24).toString('hex');
const replacement=randomBytes(24).toString('hex');
const nonce=Date.now().toString();
const email=`a-browser-${nonce}@example.invalid`;
const shots=process.env.TOR_COVER_BROWSER_SHOTS;

async function resetCode(email) {
  const mailbox=path.join(process.env.TOR_RESET_TEST_MAIL_DIR,createHash('sha256').update(email).digest('hex'));
  let message='';
  for(let attempt=0;attempt<100;attempt++) {
    try {message=await fs.readFile(mailbox,'utf8');if(message.includes('/reset-password#'))break;}catch(error){if(error.code!=='ENOENT')throw error;}
    await new Promise(resolve=>setTimeout(resolve,100));
  }
  const match=message.match(/\/reset-password#([A-Za-z0-9_-]{43})/);assert(match,'test MTA must receive reset proof');
  return match[1];
}

async function captureAccountState(page, name) {
  const original = page.viewportSize();
  for (const width of [390, 1440]) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    const fits = await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1);
    assert(fits, name + ' overflows at ' + width + 'px');
    await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, name + '-' + width + '.png');
    if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(shots, name + '-' + width + '.png'),fullPage:true});
  }
  await page.setViewportSize(original);
}

async function register(browser,mail,secret) {
  const context=await browser.newContext({viewport:{width:1440,height:1000}});
  const page=await context.newPage();
  await page.goto(`${base}/register`);
  assert.equal(await page.locator('form[action="/register"] [name=display_name]').count(),0);
  await page.locator('[name=email]').fill(mail);
  await page.locator('[name=password]').fill(secret);
  await page.locator('[name=confirm_password]').fill(secret);
  await Promise.all([page.waitForURL(`${base}/me`),page.locator('form[action="/register"] button').click()]);
  return {context,page};
}

async function login(browser,mail,secret) {
  const context=await browser.newContext();const page=await context.newPage();
  await page.goto(`${base}/login`);
  await page.locator('[name=email]').fill(mail);
  await page.locator('[name=password]').fill(secret);
  await Promise.all([page.waitForURL(`${base}/me`),page.locator('form[action="/login"] button').click()]);
  return {context,page};
}

async function inspectAccountNavigation(page,width) {
  await assertAccountOverview(page);
  const metrics=page.locator('.me-home-metrics[aria-label="Показатели читателя"]');
  assert.equal(await metrics.count(),1);
  assert.deepEqual(await metrics.locator('[data-overview-metric]').evaluateAll(nodes=>nodes.map(n=>n.dataset.overviewMetric)),['wallet','library','unread']);
  assert(await page.locator('.me-home-resume [data-ret-resume-book],.me-home-resume [data-ret-purchased-book]').count()<=3);
  assert.equal(await page.locator('.me-income-graph').count(),0,'fresh reader has no author income graph');
  const menu=page.locator('.account-sidebar .dashboard-nav');
  assert.equal(await menu.locator('a.dashboard-nav__item svg.account-nav-icon[aria-hidden="true"][focusable="false"]').count(),
    await menu.locator('a.dashboard-nav__item').count(),'one monochrome icon per account link');
  for(const badge of await menu.locator('.account-nav-unread').all()) {
    assert.match((await badge.textContent()).trim(),/^(?:[1-9]\d?|99\+)$/);
  }
  const reading=await page.locator('#me-resume-title').boundingBox();
  const achievements=await page.locator('#me-achievements-title').boundingBox();
  assert(reading&&achievements&&reading.y<achievements.y,'resume must precede the collapsed achievement summary');
  assert.equal(await page.locator('.account-main .dashboard-tile,.account-sidebar__header,#me-reading-title,#me-work-title').count(),0,'no duplicate navigation tiles or headers');
  const updates=page.locator('.me-home-updates');
  if (await updates.locator('.me-now-item').count()===0) {
    assert(await updates.isHidden(),'empty updates must not consume space');
  }
  assert(await page.locator('.me-home-resume .me-now-item--reading').first().isVisible(),'real resume or library fallback must remain accessible');
  if(width>800) {
    const sidebar=page.locator('.account-sidebar');
    assert.equal(await sidebar.locator('details,summary').count(),0,'desktop menu is flat');
    assert.equal(await sidebar.locator('.dashboard-nav__group-label').count(),2);
    assert(await sidebar.getByRole('link',{name:'Мои книги',exact:true}).isVisible());
    assert.equal(await sidebar.getByRole('link',{name:'Финансы автора',exact:true}).count(),0);
    await require('./shared_shell_geometry.cjs').assertStableNavigationItems(page,'.account-sidebar .dashboard-nav','a.dashboard-nav__item','account/'+width);
    return;
  }
  const sidebar=page.locator('.account-sidebar');
  assert((await sidebar.boundingBox()).height<=230,'mobile navigation obscures the account');
  const resume=await page.locator('.me-home-resume .me-now-item--reading').first().boundingBox();
  assert(resume.y+resume.height<=844,'continue reading is below the first mobile viewport');
  assert(await sidebar.locator('.dashboard-nav').isHidden(),'mobile menu must initially be compact');
  assert.equal((await sidebar.locator('.workspace-nav-toggle__current').innerText()).trim(),'Обзор');
  await openAccountNavigation(page);
  await require('./shared_shell_geometry.cjs').assertStableNavigationItems(page,'.account-sidebar .dashboard-nav','a.dashboard-nav__item','account/'+width);
  const primary=page.locator('.account-nav-primary');
  const last=primary.locator('a').last();
  await last.focus();
  const row=await primary.boundingBox(), link=await last.boundingBox();
  assert(row&&link&&link.x>=row.x-1&&link.x+link.width<=row.x+row.width+1,
    'keyboard focus must reveal every primary navigation link');
  const author=sidebar.locator('.account-nav-group').first();
  assert.equal(await sidebar.locator('details,summary').count(),0,'one mobile disclosure, no nested menu');
  const booksLink=author.getByRole('link',{name:'Мои книги',exact:true});
  await booksLink.focus();
  assert(await booksLink.isVisible(),
    'first book registration must remain accessible through the native menu');
  assert.equal(await author.getByRole('link',{name:'Финансы автора',exact:true}).count(),0,
    'an account without author earnings must not expose the finance section');
  await closeAccountNavigation(page);
  await page.evaluate(()=>window.scrollTo(0,0));
}

async function inspectTeamWorkspace(page, outsider, width, teamName) {
  await page.setViewportSize({width,height:width===390?844:1000});
  await page.goto(base+'/me/teams');
  const current=page.locator('.account-sidebar a[aria-current="page"]');
  assert.equal(await current.getAttribute('href'),'/me/teams');
  if(width<=800) {
    assert.equal((await page.locator('.account-sidebar .workspace-nav-toggle__current').innerText()).trim(),'Мои команды');
    await openAccountNavigation(page);
  }
  assert(await current.isVisible(),'active team navigation must be expanded within the menu');
  await closeAccountNavigation(page);
  const form=page.locator('form[action="/me/teams"]');
  const name=form.locator('#team-name'), description=form.locator('#team-description');
  assert(await name.evaluate(el=>el.getBoundingClientRect().height>=44));
  assert(await description.evaluate(el=>el.getBoundingClientRect().top>
    document.querySelector('#team-name').getBoundingClientRect().bottom),
    'description must be below the name field');
  assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),
    'team index overflows at '+width);
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'teams-index-'+width+'.png');
  if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(shots,'teams-index-'+width+'.png'),fullPage:true});
  if(width===1440) {
    await name.fill(teamName);
    await description.fill('Browser acceptance: shared projects');
    await Promise.all([
      page.waitForURL(/\/me\/teams\/\d+$/),
      form.getByRole('button',{name:'Создать команду',exact:true}).click()
    ]);
    const teamPath=new URL(page.url()).pathname;
    assert.equal((await outsider.request.get(base+teamPath)).status(),404);
    await page.goto(base+'/me/teams');
  }
  const teamLink=page.getByRole('link',{name:teamName,exact:true});
  const destination=await teamLink.getAttribute('href');
  assert.match(destination,/^\/me\/teams\/\d+$/);
  const target=base+destination;
  const [detail]=await Promise.all([
    page.waitForResponse(response=>response.url()===target&&response.request().isNavigationRequest()),
    page.waitForURL(target,{waitUntil:'domcontentloaded'}),
    teamLink.click(),
  ]);
  assert.equal(detail.status(),200,'team detail must be served successfully');
  const heading=page.getByRole('heading',{name:teamName,exact:true});
  await heading.waitFor({state:'visible'});
  assert(await heading.isVisible());
  assert.equal(await page.locator('.account-sidebar a[aria-current="location"]').getAttribute('href'),'/me/teams');
  assert(await page.getByLabel('Электронная почта',{exact:true}).isVisible());
  assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),
    'team detail overflows at '+width);
  await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, 'teams-detail-'+width+'.png');
  if (manualVisualReviewEnabled()) await page.screenshot({path:path.join(shots,'teams-detail-'+width+'.png'),fullPage:true});
}

(async()=>{
  const browser=await chromium.launch({headless:true});
  try {
    await honeypotBrowser(browser,base,email,password);
    const alice=await register(browser,email,password);
    await honeypotBrowser.rejectedLogin(browser,base,email,password);
    const bobPassword=randomBytes(24).toString('hex');
    const bob=await register(browser,`b-browser-${nonce}@example.invalid`,bobPassword);
    await emailConfirmationBrowser(browser,base,alice,bob,email,`b-browser-${nonce}@example.invalid`);
    for (const actor of [alice, bob]) {
      assert.equal((await actor.context.request.get(base+'/me/books/new')).status(),403);
    }
    const {grantBookCreationForIsolatedCi}=require('./book_creation_permission_ci.cjs');
    grantBookCreationForIsolatedCi(email);
    grantBookCreationForIsolatedCi(`b-browser-${nonce}@example.invalid`);
    const accountName='h1.me-home-name';
    const bobName=await bob.page.locator(accountName).innerText();
    assert.match(bobName,/^Читатель №[0-9a-f]{16}$/);
    assert.notEqual(await alice.page.locator(accountName).innerText(),bobName);
    const second=await login(browser,email,password);
    // Reproduce the reported short-library / tall-catalog navigation at equal viewport sizes.
    const originalViewport=alice.page.viewportSize();
    for (const width of [390, 1440, 1920]) {
      await alice.page.setViewportSize({width,height:900});
      let previousShell;
      for (const [route,shell] of [
        ['/catalog','.catalog-v5 > .container'],
        ['/me/library','.library-shell'],
        ['/me','.account-layout'],
        ['/me/creators','.account-layout'],
        ['/collections','.account-layout'],
        ['/mail','.account-layout'],
        ['/mail/groups','.account-layout'],
        ['/mail/group-invitations','.account-layout'],
        ['/mail/group-transfers','.account-layout'],
        ['/me/inbox','.account-layout'],
        ['/me/rankings','.account-layout'],
        ['/me/referrals','.account-layout'],
        ['/notifications','.account-layout'],
        ['/personal-books','.account-layout'],
        ['/me/settings/password','.account-layout'],
        ['/me/security/sessions','.account-layout'],
        ['/me/notification-settings','.account-layout'],
        ['/me/comment-appeals','.account-layout'],
        ['/me/free-comment-appeals','.account-layout'],
        ['/me/paid-comment-appeals','.account-layout'],
        ['/me/recommendations','.account-layout'],
        ['/catalog','.catalog-v5 > .container'],
      ]) {
        const response=await alice.page.goto(base+route);
        assert.equal(response.status(),200,route);
        previousShell=await assertShellGeometry(alice.page,width+': '+route,shell,previousShell);
        if (shell === '.account-layout') {
          const sidebar=alice.page.locator('.account-sidebar');
          assert.equal(await sidebar.count(),1,route);
          assert.equal(await sidebar.locator('form[action="/logout"], .account-sidebar__logout').count(),0,route+': no logout in section navigation');
          assert.equal(await alice.page.locator('.account-main').count(),1,route);
          const target=route.startsWith('/mail/')?'/mail':
            /^\/me\/(free|paid)-comment-appeals$/.test(route)?'/me/comment-appeals':
            ['/me/settings/password','/me/security/sessions','/me/notification-settings','/me/recommendations'].includes(route)?'/me/settings':route;
          assert.equal(await sidebar.locator('a[aria-current]').getAttribute('href'),target,route);
          if (route === '/mail' || route.startsWith('/mail/')) {
            assert.equal(await sidebar.locator('a[href="/mail/groups"]').count(),0,route);
            const tabs=alice.page.locator('.account-main nav[aria-label="Разделы почты"]');
            assert.equal(await tabs.count(),1,route);
            assert.equal(await tabs.locator('a').count(),2,route);
            assert.equal(await tabs.locator('a[aria-current]').getAttribute('href'),route.startsWith('/mail/group')?'/mail/groups':'/mail',route);
          }
          assert.equal(await sidebar.locator('a[href^="/odmen"]').count(),0,route);
          assert.equal(await alice.page.locator('.account-main nav.dashboard-nav').count(),0,route);
        }
        await require('./ui_shell_audit.cjs').measureRegisteredScreen(alice.page,'GET '+route);
      }
    }
    await alice.page.setViewportSize(originalViewport);
    for (const url of ['/me/library','/me/settings','/me/settings/password',
      '/me/security/sessions','/me/books','/me/books/new','/me/creators']) {
      await alice.page.goto(base+url);
      const header=alice.page.locator('.site-header__auth');
      assert.equal(await header.locator('a[href="/login"], a[href="/register"]').count(),0,
        url+': private page must not show guest authentication');
      assert.equal(await header.locator('.site-account-menu__trigger').count(),1);
      const accountMenu=header.locator('#tor-account-menu');
      assert.equal(await accountMenu.locator('a[href="/me"]').count(),1);
      assert.equal(await header.locator(':scope > a[href="/me/books"]').count(),0);
      assert.equal(await accountMenu.locator('a[href="/me/books"]').count(),1);
      if (url === '/me/creators') {
        assert.equal(await alice.page.locator('.account-sidebar [aria-current="page"]').getAttribute('href'),url);
        assert.ok(await alice.page.locator('.creator-follow-empty').isVisible());
      }
      assert(await accountMenu.isHidden(), url+': account menu must start closed');
      assert.equal(await alice.page.locator('.site-mobile-nav a[href="/register"]').count(),0);
    }
    const returning=await browser.newContext({viewport:{width:390,height:844}});
    try {
      const page=await returning.newPage();
      // NEwBOO parity: personal navigation is absent in guest HTML and
      // visible only after a verified session, at both viewport sizes.
      for (const width of [1440,390]) {
        for (const [visitor,signedIn] of [[page,false],[alice.page,true]]) {
          await visitor.setViewportSize({width,height:width===390?844:1000});
          await visitor.goto(base+'/');
          const header=visitor.locator('.site-header');
          const accountMenu=header.locator('#tor-account-menu');
          assert.equal(await accountMenu.count(),signedIn?1:0);
          for (const href of ['/me/books/new','/me/library','/me','/me/books']) {
            assert.equal(await accountMenu.locator(`a[href="${href}"]`).count(),signedIn?1:0,
              `account menu ${href}: session=${signedIn}, viewport=${width}`);
            assert.equal(await header.locator(`.site-mobile-nav a[href="${href}"]`).count(),signedIn?1:0);
            if(!signedIn)assert.equal(await header.locator(`a[href="${href}"]`).count(),0);
          }
          const mobile=width===390;
          if(mobile)await visitor.locator('summary.site-mobile-menu__trigger').click();
          const nav=header.locator(mobile?'.site-mobile-nav':'.site-nav');
          assert(await nav.locator('a[href="/catalog"]').isVisible());
          if(signedIn) {
            assert(await nav.locator('a[href="/me/books/new"]').isVisible());
            assert(await nav.locator('a[href="/me/library"]').isVisible());
          }
          if(mobile)await visitor.locator('summary.site-mobile-menu__trigger').click();
          if(signedIn) {
            await header.locator('.site-account-menu__trigger').click();
            assert(await accountMenu.locator('a[href="/me/books/new"]').isVisible());
            assert(await accountMenu.locator('form[action="/logout"] button').isVisible());
            await visitor.keyboard.press('Escape');
            assert(await accountMenu.isHidden());
          }
        }
      }
      await page.goto(base+'/me/library');
      assert.equal(new URL(page.url()).pathname,'/login');
      assert.equal(await page.locator('[name=next]').inputValue(),'/me/library');
      await page.locator('.auth-card__footer a[href^="/register"]').click();
      await page.waitForURL('**/register?next=/me/library');
      assert.equal(await page.locator('[name=next]').inputValue(),'/me/library');
      await page.locator('.auth-card__footer a[href^="/login"]').click();
      await page.locator('[name=email]').fill(`b-browser-${nonce}@example.invalid`);
      await page.locator('[name=password]').fill(bobPassword);
      await Promise.all([page.waitForURL(base+'/me/library'),
        page.locator('form[action="/login"] button').click()]);
      assert.equal(await page.locator('.site-header__auth a[href="/login"]').count(),0);
      await fs.mkdir(shots,{recursive:true});
      await captureAccountState(page, 'library-login-return');
      await returning.clearCookies();
      await page.goto(base+'/me/books/new');
      assert.equal(new URL(page.url()).pathname,'/login');
      assert.equal(await page.locator('[name=next]').inputValue(),'/me/books/new');
      await page.locator('[name=email]').fill(`b-browser-${nonce}@example.invalid`);
      await page.locator('[name=password]').fill(bobPassword);
      await Promise.all([page.waitForURL(base+'/me/books/new'),
        page.locator('form[action="/login"] button').click()]);
      assert.equal(await page.locator('.site-header__auth a[href="/login"]').count(),0);
      assert.equal(await page.locator('form[action="/me/books"]').count(),1);
      await captureAccountState(page, 'new-book-login-return');
    } finally {await returning.close();}
    // Prove the detector rejects regressions, not just the current class names.
    await verifyAccountOverviewDetector(alice.context);
    for (const width of [320,768,1024,1366,1920]) {
      await alice.page.setViewportSize({width,height:900});
      await alice.page.goto(base+'/me');
      await assertAccountOverview(alice.page);
      assert(await alice.page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),
        'account overflows at '+width);
    }
    // Account and notification layout must remain readable at desktop/mobile widths.
    await fs.mkdir(shots,{recursive:true});
    for (const width of [1440,390]) {
      await alice.page.setViewportSize({width,height:width===390?844:1000});
      await alice.page.goto(base+'/me');
      assert.equal(await alice.page.locator('.account-sidebar').count(),1);
      assert.equal(await alice.page.locator('.account-main').count(),1);
      assert.equal(await alice.page.locator('nav.dashboard-nav a[aria-current="page"]').count(),1);
      const accountSidebar=alice.page.locator('.account-sidebar');
      assert.equal(await accountSidebar.locator('form[action="/logout"], .account-sidebar__logout').count(),0);
      if(width<=800) {
        const sidebarBox=await accountSidebar.boundingBox();
        const labelBox=await accountSidebar.locator('.workspace-nav-toggle__label').boundingBox();
        assert(sidebarBox&&labelBox&&labelBox.width>=sidebarBox.width-24,
          'section toggle must occupy the available width');
      }
      const accountTrigger=alice.page.locator('.site-account-menu__trigger');
      await accountTrigger.click();
      const logoutForm=alice.page.locator('#tor-account-menu form[action="/logout"]');
      assert.equal(await logoutForm.count(),1);
      assert(await logoutForm.locator('button').isVisible());
      assert.equal(await logoutForm.getAttribute('method'),'post');
      assert((await logoutForm.locator('input[name="csrf_token"]').inputValue()).length>0);
      await alice.page.keyboard.press('Escape');
      assert(await alice.page.locator('#tor-account-menu').isHidden());
      const achievementCards=alice.page.locator('.achievement-card');
      const achievementDetails=alice.page.locator('.me-home-achievements');
      assert(await achievementCards.count()>=1,'achievement details remain available');
      assert.equal(await achievementDetails.getAttribute('open'),null,'achievements must be collapsed on entry');
      assert(await achievementCards.first().isHidden(),'unearned cards must not occupy the overview');
      await achievementDetails.locator('summary').click();
      assert(await achievementCards.first().isVisible(),'native disclosure must reveal achievement details');
      assert.equal(await achievementCards.locator('progress').count(),await achievementCards.count());
      await achievementDetails.locator('summary').click();
      assert(await achievementCards.first().isHidden(),'achievement cards can be collapsed again');
      assert(await alice.page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'account overflows at '+width);
      await inspectAccountNavigation(alice.page,width);
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(alice.page, 'account-overview-'+width+'.png');
      if (manualVisualReviewEnabled()) await alice.page.screenshot({path:path.join(shots,'account-overview-'+width+'.png'),fullPage:true});
      await alice.page.goto(base+'/notifications');
      assert.equal(await alice.page.locator('.account-sidebar').count(),1);
      assert.equal(await alice.page.locator('nav.dashboard-nav a[aria-current="page"]').getAttribute('href'),'/notifications');
      assert.equal(await alice.page.locator('form[action="/notifications/preferences"]').count(),0);
      await alice.page.locator('.account-main a[href="/me/settings?tab=notifications"]').click();
      await alice.page.waitForURL(base+'/me/settings?tab=notifications');
      const preferences=alice.page.locator('.notifications-settings-card');
      assert(await preferences.locator('.notifications-switch').count()>=1,'preferences rendered');
      assert.equal(await preferences.locator('.notifications-switch').first().evaluate(el=>getComputedStyle(el).display),'flex');
      assert(await alice.page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'notifications overflow at '+width);
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(alice.page, 'notifications-preferences-'+width+'.png');
      if (manualVisualReviewEnabled()) await alice.page.screenshot({path:path.join(shots,'notifications-preferences-'+width+'.png'),fullPage:true});
    }
    for (const width of [1440,390]) {
      await inspectTeamWorkspace(alice.page,bob.context,width,`Browser team ${nonce}`);
    }
    // TEAM-09: test native owner settings without changing the later fixture name.
    const settingsPanel=alice.page.locator('#team-settings');
    assert(await settingsPanel.isVisible());
    const metadata=settingsPanel.locator('form').filter({has:alice.page.locator('[name=action][value=metadata]')});
    await metadata.locator('[name=description]').fill('Browser acceptance: updated shared projects');
    await Promise.all([alice.page.waitForNavigation(),metadata.getByRole('button',{name:'Сохранить название и описание'}).click()]);
    assert.equal(await metadata.locator('[name=description]').inputValue(),'Browser acceptance: updated shared projects');
    // Keep the address unchanged so subsequent fixture paths remain stable.
    const detailUrl=new URL(alice.page.url());
    await alice.page.goto(base+detailUrl.pathname+'/analytics');
    assert(await alice.page.locator('.team-report__totals').isVisible());
    for(const width of [390,1440]){
      await alice.page.setViewportSize({width,height:900});
      assert(await alice.page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
    }
    await alice.page.goto(base+detailUrl.pathname);
    const memberInvite=await require('./enot_team_invite_audit.cjs')(alice.context,bob.context,base,shots,new URL(alice.page.url()).pathname,`b-browser-${nonce}@example.invalid`);
    const guest=await browser.newContext();
    assert.equal((await guest.request.get(`${base}/api/v1/me`)).status(),401);
    const teamPath=new URL(alice.page.url()).pathname;
    const canonical=await alice.page.getByRole('link',{name:'Открыть витрину команды',exact:true}).getAttribute('href');
    assert.match(canonical,/^\/teams\/[a-z0-9-]+$/);
    assert.equal((await guest.request.get(base+canonical)).status(),404);
    assert.equal((await alice.context.request.get(base+canonical)).status(),200);
    await alice.page.goto(base+teamPath+'/books');
    const publish=alice.page.locator('form[action="'+teamPath+'/publication"]').filter({has:alice.page.locator('[name=action][value=team_public]')});
    await Promise.all([alice.page.waitForNavigation(),publish.locator('button').click()]);
    const storefrontPage=await guest.newPage();
    try {
      assert.equal((await storefrontPage.goto(base+canonical)).status(),200);
      assert(await storefrontPage.getByRole('heading',{name:`Browser team ${nonce}`,exact:true}).isVisible());
      assert.equal(await storefrontPage.getByRole('link',{name:'Управление командой'}).count(),0);
      assert.equal(await storefrontPage.locator('.team-storefront__cover').count(),1);
      assert.equal(await storefrontPage.locator('.team-storefront__banner').count(),1);
      await captureAccountState(storefrontPage,'teams-storefront');
      // TEAM-08: a published team with no eligible projects is not listed.
      const directoryPage=await guest.newPage();
      try {
        assert.equal((await directoryPage.goto(base+'/catalog')).status(),200);
        await Promise.all([
          directoryPage.waitForURL(base+'/teams'),
          directoryPage.locator('.team-directory__catalog-link a').click(),
        ]);
        assert(await directoryPage.getByRole('heading',{name:'Команды переводчиков',exact:true}).isVisible());
        await captureAccountState(directoryPage,'teams-directory');
        const filter=directoryPage.locator('form.team-storefront__filters');
        await filter.locator('[name=search]').fill('Browser team '+nonce);
        await filter.locator('[name=view]').selectOption('table');
        await filter.locator('[name=sort]').selectOption('books');
        await Promise.all([directoryPage.waitForNavigation(),filter.getByRole('button',{name:'Найти',exact:true}).click()]);
        assert.equal(await directoryPage.locator('[data-directory-team="'+teamPath.split('/').pop()+'"]').count(),0);
        assert.equal(new URL(directoryPage.url()).searchParams.get('view'),'table');
        assert.equal(new URL(directoryPage.url()).searchParams.get('sort'),'books');
        assert.equal(await filter.locator('[name=view]').inputValue(),'table');
        assert.equal(await filter.locator('[name=sort]').inputValue(),'books');
        for(const width of [390,1440]){
          await directoryPage.setViewportSize({width,height:900});
          assert(await directoryPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
        }
      } finally {await directoryPage.close();}
      for(const width of [390,1440]) {
        await storefrontPage.setViewportSize({width,height:900});
        await storefrontPage.getByRole('link',{name:'Участники',exact:true}).click();
        assert.equal(await storefrontPage.locator('.team-storefront__tabs [aria-current="page"]').innerText(),'Участники');
        assert(await storefrontPage.getByRole('heading',{name:'Участники команды',exact:true}).isVisible());
        assert(await storefrontPage.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
        await storefrontPage.getByRole('link',{name:'Книги',exact:true}).click();
        assert(await storefrontPage.getByRole('heading',{name:'Книги команды',exact:true}).isVisible());
      }
    } finally {await storefrontPage.close();}
    const unpublish=alice.page.locator('form[action="'+teamPath+'/publication"]').filter({has:alice.page.locator('[name=action][value=team_private]')});
    await Promise.all([alice.page.waitForNavigation(),unpublish.locator('button').click()]);
    assert.equal((await guest.request.get(base+canonical)).status(),404);
    // A pending invitation is not membership. Exercise the actual native
    // acceptance after the independent pending-invitation audit has finished.
    assert.equal((await bob.context.request.get(base+canonical+'?pick=true')).status(),404,'pending invite must not grant picker access');
    assert.equal((await bob.page.goto(base+memberInvite)).status(),200,'recipient can open own invitation');
    await Promise.all([
      bob.page.waitForURL(base+'/me/teams'),
      bob.page.getByRole('button',{name:'Принять',exact:true}).click(),
    ]);
    assert.equal((await bob.context.request.get(base+canonical+'?pick=true')).status(),200,'joined member can open own picker');
    await require('./team_book_picker_browser.cjs')(alice.page,bob.context,guest,base,canonical,teamPath,nonce);
    await require('./team_members_browser.cjs')(alice.page,bob.page,guest,base,canonical,teamPath);
    await require('./team_applications_browser.cjs')(alice.page,bob.page,guest,base,canonical,teamPath);
    await alice.page.goto(`${base}/me/settings`);
    const settingsTabs=alice.page.locator('.account-settings-tabs nav');
    assert.equal(await settingsTabs.locator('a').count(),5);
    assert.equal(await settingsTabs.locator('a[aria-current="page"]').getAttribute('href'),'/me/settings?tab=profile');
    const profileSave=alice.page.getByRole('button',{name:'Сохранить настройки',exact:true});
    assert(await profileSave.isDisabled());
    await alice.page.locator('[name=display_name]').fill('Updated A reader');
    assert(await profileSave.isEnabled());
    await alice.page.locator('[name=adult_enabled]').selectOption('true');
    const settingsPost=()=>alice.page.waitForResponse(r=>r.request().method()==='POST'&&r.url()===`${base}/me/settings`);
    await Promise.all([settingsPost(),alice.page.getByRole('button',{name:'Сохранить настройки',exact:true}).click()]);
    await alice.page.waitForLoadState('networkidle');
    let profile=await (await alice.context.request.get(`${base}/api/v1/me`)).json();
    assert.equal(profile.display_name,'Updated A reader');assert.equal(profile.adult_enabled,true);
    assert.equal(profile.revision,1);assert(!('password_hash' in profile));
    assert(!('email' in profile));assert(!('email_normalized' in profile));
    assert.equal(profile.handle,null);
    const handle=`reader_${nonce}`;
    await alice.page.locator('[name=handle]').fill(handle);
    await Promise.all([settingsPost(),alice.page.getByRole('button',{name:'Закрепить логин',exact:true}).click()]);
    await alice.page.waitForLoadState('networkidle');
    profile=await (await alice.context.request.get(`${base}/api/v1/me`)).json();
    assert.equal(profile.handle,handle);assert.equal(profile.revision,2);
    assert.equal(await alice.page.locator('[name=handle]').count(),0);
    assert(await alice.page.getByText('@'+handle,{exact:true}).isVisible());
    const profilePath=`/users/by-handle/${handle}`;
    const profileLink=alice.page.getByRole('link',{name:'Открыть публичный профиль'});
    assert.equal(await profileLink.getAttribute('href'),profilePath);
    await profileLink.click();
    await alice.page.waitForURL(base+profilePath);
    assert(await alice.page.getByRole('heading',{name:'Updated A reader',exact:true}).isVisible());
    assert.equal(await alice.page.getByRole('button',{name:'Почта',exact:true}).count(),0);
    const guestPage=await guest.newPage();
    try {
      const result=await guestPage.goto(base+profilePath);
      assert.equal(result.status(),200);
      assert.equal(result.headers()['cache-control'],'no-store');
      assert(await guestPage.getByRole('heading',{name:'Updated A reader',exact:true}).isVisible());
      assert.equal(await guestPage.getByRole('button',{name:'Почта',exact:true}).count(),0);
      assert(!(await guestPage.content()).includes(email));
    } finally {await guestPage.close();}
    await bob.page.goto(base+profilePath);
    assert(await bob.page.getByRole('button',{name:'Почта',exact:true}).isVisible());
    await alice.page.goto(base+'/me/settings');
    for(const replacement of ['',`other_${nonce}`]) {
      const locked=await alice.context.request.patch(`${base}/api/v1/me`,{headers:{Origin:base},data:{expected_revision:profile.revision,handle:replacement,csrf_token:profile.csrf_token}});
      assert.equal(locked.status(),409);
      assert.equal((await locked.json()).error.code,'HANDLE_LOCKED');
    }
    const stale={expected_revision:0,display_name:'Stale request',csrf_token:profile.csrf_token};
    assert.equal((await alice.context.request.patch(`${base}/api/v1/me`,{headers:{Origin:base},data:stale})).status(),409);
    assert.equal((await alice.context.request.patch(`${base}/api/v1/me`,{headers:{Origin:'https://evil.invalid'},data:{...stale,expected_revision:profile.revision}})).status(),403);
    assert.equal((await alice.context.request.patch(`${base}/api/v1/me`,{headers:{Origin:base},data:{...stale,user_id:'1'}})).status(),422);
    assert.equal((await (await bob.context.request.get(`${base}/api/v1/me`)).json()).display_name,bobName);
    await fs.mkdir(shots,{recursive:true});
    for(const width of [1440,390]) {
      await alice.page.setViewportSize({width,height:1000});
      assert(await alice.page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
      await require('./ui_shell_audit.cjs').measureRegisteredCapture(alice.page, `account-settings-${width}.png`);
      if (manualVisualReviewEnabled()) await alice.page.screenshot({path:path.join(shots,`account-settings-${width}.png`),fullPage:true});
    }
    await alice.page.goto(`${base}/me/notification-settings`);
    await alice.page.locator('[name=delivery_mode][value=daily_digest]').check();
    await Promise.all([alice.page.waitForResponse(r=>r.request().method()==='POST'&&r.url()===`${base}/me/notification-settings`),alice.page.locator('form[action="/me/notification-settings"] button').click()]);
    await alice.page.waitForLoadState('networkidle');
    assert.equal((await (await alice.context.request.get(`${base}/api/v1/me`)).json()).delivery_settings,'daily_digest');
    await alice.page.goto(`${base}/me/settings?tab=security`);
    assert.equal(await alice.page.locator('form[action="/me/settings/password"]').count(),1);
    assert(await alice.page.locator('form[action="/me/security/sessions"]').count()>=2);
    assert(await alice.page.getByText('это устройство').count()>=1);
    const remote=alice.page.locator('li.me-now-item').filter({hasNotText:'это устройство'}).first();
    await remote.locator('input[name=current_password]').fill(password);
    const [sessionRevoked]=await Promise.all([alice.page.waitForResponse(r=>r.request().method()==='POST'&&r.url()===`${base}/me/security/sessions`),remote.locator('button').click()]);
    assert.equal(sessionRevoked.status(),303);
    await alice.page.waitForLoadState('networkidle');
    assert.equal((await second.context.request.get(`${base}/api/v1/me`)).status(),401);
    assert.equal((await alice.context.request.get(`${base}/api/v1/me`)).status(),200);
    const sessionViewport = alice.page.viewportSize();
    for (const width of [320, 390, 1440]) {
      await alice.page.setViewportSize({ width, height: 900 });
      const cards = await alice.page.locator('.me-now-item').filter({ has: alice.page.locator('input[name="current_password"]') })
        .evaluateAll(rows => rows.map(row => {
          const card = row.getBoundingClientRect();
          const field = row.querySelector('input[name="current_password"]').getBoundingClientRect();
          return field.left > card.left && field.right < card.right && field.height >= 44;
        }));
      assert(cards.length > 0 && cards.every(Boolean), 'session password field leaves the card at ' + width + 'px');
    }
    await alice.page.setViewportSize(sessionViewport);
    await require('./ui_shell_audit.cjs').measureRegisteredCapture(alice.page, 'account-active-sessions.png');
    if (manualVisualReviewEnabled()) await alice.page.screenshot({path:path.join(shots,'account-active-sessions.png'),fullPage:true});
    await captureAccountState(alice.page, 'account-active-sessions');
    await alice.page.goto(`${base}/forgot-password`);
    const csrf=await alice.page.locator('#main [name=csrf_token]').inputValue();
    const known=await alice.context.request.post(`${base}/forgot-password`,{headers:{Origin:base},form:{email,csrf_token:csrf}});
    const unknown=await alice.context.request.post(`${base}/forgot-password`,{headers:{Origin:base},form:{email:`missing-${nonce}@example.invalid`,csrf_token:csrf}});
    assert.equal(known.status(),200);assert.equal(unknown.status(),200);assert.equal(await known.text(),await unknown.text());
    const code=await resetCode(email);let leaked=false;
    alice.page.on('request',request=>{if(request.url().includes(code))leaked=true;});
    await alice.page.goto(`${base}/reset-password#${code}`);
    assert.equal(new URL(alice.page.url()).hash,'');
    assert.equal(await alice.page.locator('[name=token]').inputValue(),code);
    await alice.page.locator('[name=new_password]').fill(replacement);
    await alice.page.locator('[name=confirm_password]').fill(replacement);
    await Promise.all([alice.page.waitForURL(`${base}/login`),alice.page.locator('form[action="/reset-password"] button').click()]);
    assert(!leaked,'reset proof must never enter network URLs');
    assert.equal((await second.context.request.get(`${base}/api/v1/me`)).status(),401);
    assert.equal((await bob.context.request.get(`${base}/api/v1/me`)).status(),200);
    await alice.page.goto(`${base}/reset-password`);
    await alice.page.locator('[name=token]').fill(code);
    await alice.page.locator('[name=new_password]').fill(replacement);
    await alice.page.locator('[name=confirm_password]').fill(replacement);
    const [replay]=await Promise.all([alice.page.waitForResponse(r=>r.request().method()==='POST'&&r.url()===`${base}/reset-password`),alice.page.locator('form[action="/reset-password"] button').click()]);
    assert.equal(replay.status(),422);
    const fresh=await login(browser,email,replacement);
    assert.equal((await (await fresh.context.request.get(`${base}/api/v1/me`)).json()).display_name,'Updated A reader');
    await require('./ui_shell_audit.cjs').measureRegisteredCapture(fresh.page, 'account-reset-complete.png');
    if (manualVisualReviewEnabled()) await fresh.page.screenshot({path:path.join(shots,'account-reset-complete.png'),fullPage:true});
    await captureAccountState(fresh.page, 'account-reset-complete');
    await require('./native_account_forms.cjs').checkRecovery(browser, base,
      `native-reset-${nonce}@example.invalid`, resetCode, emailConfirmationBrowser);
    // Blank auth forms only; no mail proof, password or reset fragment is captured.
    for (const width of [1440,390]) {
      await require('./enot_reader_audit.cjs')(guest, base, shots,
        width === 1440 ? 'desktop' : 'mobile', width, width === 390 ? 844 : 900, [
          ['/forgot-password','/forgot-password'],
          ['/reset-password','/reset-password'],
          ['/confirm-email','/confirm-email'],
          ['/users/{display_name}','/users/'+encodeURIComponent('Updated A reader')],
        ],'existing-guest');
    }
    await guest.close();await alice.context.close();await bob.context.close();await second.context.close();await fresh.context.close();
    console.log('A: profile isolation, revisions, delivery preferences, one-time mail reset and revoked sessions PASS');
  } finally {await browser.close();}
})().catch(error=>{console.error(error.message);process.exit(1);});
