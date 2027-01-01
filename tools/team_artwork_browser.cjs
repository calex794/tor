// TEAM-04C3: actual owner file chooser, MinIO, independent moderator, guest.
const assert = require('node:assert/strict');

module.exports = async function teamArtwork(owner, reviewer, browser, base, png) {
  const name = 'Team artwork CI ' + Date.now();
  await owner.goto(base + '/me/teams');
  const create = owner.locator('form[action="/me/teams"]');
  await create.locator('#team-name').fill(name);
  await Promise.all([
    owner.waitForURL(/\/me\/teams\/\d+$/),
    create.getByRole('button', {name:'Создать команду',exact:true}).click(),
  ]);
  const legacy = new URL(owner.url()).pathname;
  const id = legacy.split('/').pop();
  const slug = await owner.getByRole('link',{name:'Открыть витрину команды',exact:true}).getAttribute('href');
  assert.match(slug,/^\/teams\/[a-z0-9-]+$/);
  await owner.goto(base + slug);
  await require('./ui_file_controls.cjs').assertFileControls(owner,'team artwork');
  assert.equal(await owner.locator('.team-storefront__art-form input[type="file"]').count(),2);
  // Both image slots must open the real chooser; only the cover is submitted
  // in the existing moderation journey.
  const banner = owner.locator('form[action="'+legacy+'/media/banner"]');
  const [bannerChooser] = await Promise.all([
    owner.waitForEvent('filechooser'),
    banner.locator('label.ui-file-art-trigger').click(),
  ]);
  await bannerChooser.setFiles({name:'team-banner-ci.png',mimeType:'image/png',buffer:png});
  assert.equal(await banner.locator('.team-storefront__art-change').evaluate(node=>
    getComputedStyle(node,'::before').content.includes('✓')),true);
  assert.equal((await banner.innerText()).includes('team-banner-ci.png'),false);
  await banner.locator('input[type="file"]').setInputFiles([]);
  const form = owner.locator('form[action="'+legacy+'/media/cover"]');
  const [chooser] = await Promise.all([
    owner.waitForEvent('filechooser'),
    form.locator('label.team-storefront__art-trigger').click(),
  ]);
  await chooser.setFiles({name:'team-ci.png',mimeType:'image/png',buffer:png});
  assert.equal(await form.locator('input[type="file"]').evaluate(node=>node.validity.valid),true);
  assert.equal(await form.locator('.team-storefront__art-change').evaluate(node=>
    getComputedStyle(node,'::before').content.includes('✓')),true);
  await require('./ui_file_controls.cjs').assertFileControls(owner,'team artwork selected');
  const [uploaded] = await Promise.all([
    owner.waitForResponse(r=>r.request().method()==='POST' && r.url()===base+legacy+'/media/cover'),
    owner.waitForNavigation({url:base+slug,waitUntil:'load'}),
    form.getByRole('button',{name:'Отправить на проверку'}).click(),
  ]);
  assert.equal(uploaded.status(),303);
  const pending = owner.locator('.team-storefront__art-editor').filter({hasText:'На проверке'});
  assert.equal(await pending.count(),1);
  const preview = await pending.getByRole('link',{name:'Предпросмотр'}).getAttribute('href');
  const candidate = preview.split('/').pop();
  const queue='/moderation/teams/media';
  const publicImage='/covers/teams/'+id+'/cover.webp';
  const guest=await browser.newContext();
  try {
    assert.equal((await guest.request.get(base+publicImage)).status(),404);
    assert.equal((await guest.request.get(base+preview)).status(),401);
    assert.equal((await owner.context().request.get(base+queue)).status(),403);
    await reviewer.goto(base+queue);
    const card=reviewer.locator('[data-team-media-candidate="'+candidate+'"]');
    assert.equal(await card.count(),1);
    const reviewImage=await reviewer.context().request.get(base+queue+'/'+candidate+'/preview');
    assert.equal(reviewImage.status(),200);
    const bytes=await reviewImage.body();
    assert.equal(bytes.subarray(8,12).toString(),'WEBP');
    const [approved]=await Promise.all([
      reviewer.waitForResponse(r=>r.request().method()==='POST' && r.url()===base+queue+'/'+candidate+'/decision'),
      reviewer.waitForNavigation(),
      card.getByRole('button',{name:'Одобрить',exact:true}).click(),
    ]);
    assert.equal(approved.status(),303);
    assert.equal((await guest.request.get(base+publicImage)).status(),404);
    await owner.goto(base+legacy+'/books');
    const publish=owner.locator('form[action="'+legacy+'/publication"]').filter({has:owner.locator('[name=action][value=team_public]')});
    await Promise.all([owner.waitForNavigation(),publish.locator('button').click()]);
    const result=await guest.request.get(base+publicImage);
    assert.equal(result.status(),200);
    assert.equal(result.headers()['cache-control'],'no-store');
    assert.deepEqual(await result.body(),bytes);
    const publicPage=await guest.newPage();
    await publicPage.goto(base+slug);
    assert.equal(await publicPage.locator('img[src="'+publicImage+'"]').count(),1);
    assert.equal(await publicPage.locator('.team-storefront__art-form').count(),0);
    await publicPage.waitForFunction(src=>{
      const image=document.querySelector('img[src="'+src+'"]');
      return image?.complete && image.naturalWidth===380 && image.naturalHeight===570;
    },publicImage);
    await publicPage.close();
    console.log('TEAM_ARTWORK_BROWSER_OK real multipart, MinIO, moderator, guest');
  } finally {await guest.close();}
};
