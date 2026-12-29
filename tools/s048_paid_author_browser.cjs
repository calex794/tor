// S048: real paid author editor and publication through Axum + PG18 + MinIO.
// Credentials are ephemeral test-only process environment, never logged.
const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const origin = 'http://127.0.0.1:3098';
const book = process.env.S048_BOOK_ID;
const chapter = process.env.S048_CHAPTER_ID;
const owner = process.env.S048_OWNER_SESSION;
const other = process.env.S048_OTHER_SESSION;
const csrf = process.env.S048_CSRF;
assert(/^\d+$/.test(book) && /^\d+$/.test(chapter) &&
  owner && other && csrf, 'isolated S048 fixture missing');
const editor = origin + '/me/books/' + book + '/chapters/' + chapter + '/edit';
const issuesPage = origin + '/me/books/' + book + '/issues';
function cookies(session) {
  return [
    { name: 'tor-dev-session', value: session, url: origin },
    { name: 'tor-dev-csrf', value: csrf, url: origin },
  ];
}
(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    for (const [device, width, previous, next] of [
      ['desktop', 1440, 'Owner correction V3', 'S048 browser correction V4'],
      ['mobile', 390, 'S048 browser correction V4', 'S048 browser correction V5'],
    ]) {
      const context = await browser.newContext({ viewport: { width, height: 900 } });
      const otherContext = await browser.newContext({ viewport: { width, height: 900 } });
      try {
        await context.addCookies(cookies(owner));
        await otherContext.addCookies(cookies(other));
        const stranger = await otherContext.newPage();
        const denied = await stranger.goto(editor);
        assert.equal(denied.status(), 404, device + ': another user reached paid editor');
        assert(!(await stranger.content()).includes(previous),
          device + ': paid plaintext leaked to another user');
        const bookPage = origin + '/books/' + book;
        const editSelector = 'a[href="/me/books/' + book + '/chapters/' + chapter + '/edit"]';
        const strangerBook = await stranger.goto(bookPage);
        assert.equal(strangerBook.status(), 200, device + ': reader book page unavailable');
        assert.equal(await stranger.locator(editSelector).count(), 0,
          device + ': reader received paid author action');
        assert(!(await stranger.content()).includes(previous),
          device + ': public book page contains paid plaintext');
        const page = await context.newPage();
        const newChapter = await page.goto(origin + '/me/books/' + book + '/chapters/new');
        assert.equal(newChapter.status(), 200, device + ': paid new chapter unavailable');
        const paid = page.getByRole('checkbox', { name: 'Платная глава' });
        const price = page.locator('#chapter-price');
        const inactivePrice = page.locator('#chapter-price-inactive');
        assert(await paid.isEnabled() && !await paid.isChecked(), device + ': paid checkbox must default to free');
        assert(!await price.isVisible() && await inactivePrice.isDisabled(),
          device + ': free selection must not expose editable price');
        const displayedPrice = await price.inputValue();
        assert(displayedPrice === '2', device + ': configured default price not prefilled');
        await paid.check();
        assert(await price.isVisible() && await price.isEnabled(), device + ': paid price not editable');
        await price.fill('3,25');
        await paid.uncheck();
        assert(!await price.isVisible(), device + ': unchecked price remained editable');
        await paid.check();
        assert.equal(await price.inputValue(), '3,25', device + ': toggling lost custom price');
        await price.fill('not a price');
        await paid.uncheck();
        assert(await price.evaluate(input => input.checkValidity()),
          device + ': hidden price must not prevent free submission');
        const response = await page.goto(bookPage);
        assert.equal(response.status(), 200, device + ': owner book page unavailable');
        assert.equal(await page.locator(editSelector).count(), 1,
          device + ': owner paid edit link missing or duplicated');
        assert(!(await page.content()).includes(previous),
          device + ': book page should contain only paid metadata');
        const settingsSelector = 'a[href="/me/books/' + book + '/settings"]';
        assert.equal(await page.locator(settingsSelector).count(), 1,
          device + ': owner settings action missing or duplicated');
        assert.equal(await stranger.locator(settingsSelector).count(), 0,
          device + ': reader received owner settings action');
        assert.equal(await page.getByRole('link', { name: 'Вид читателя', exact: true }).count(), 0);
        await page.goto(bookPage + '?view=reader#chapters');
        assert.equal(await page.locator(editSelector).count(), 0,
          device + ': owner reader-mode exposes paid edit');
        assert.equal(await page.locator(settingsSelector).count(), 0,
          device + ': owner reader-mode exposes settings');
        await page.getByRole('link', { name: 'Вернуться к управлению главами', exact: true }).click();
        await page.locator(editSelector).click();
        await page.waitForURL(editor);
        if(process.env.TOR_PAID_READER_SHOTS) await require('./enot_reader_audit.cjs')(context,origin,process.env.TOR_PAID_READER_SHOTS,device,width,width===390?844:900,[['/me/books/{id}/chapters/illustrated','/me/books/'+book+'/chapters/illustrated']],'existing-author');
        assert.equal(await page.getByLabel('Текст главы', { exact: true }).inputValue(),
          previous, device + ': expected exact current protected edition');
        assert(await page.getByLabel('Название главы').getAttribute('readonly') !== null,
          device + ': paid chapter title not frozen');
        assert(await page.getByLabel('Номер главы').getAttribute('readonly') !== null,
          device + ': chapter number not frozen');
        const priceText = await page.locator('main').innerText();
        assert(priceText.includes('Цена неизменна: 1 PC.') && !priceText.includes('100 копеек'),
          device + ': immutable paid PC price missing or legacy denomination visible');
        const sizes = await page.evaluate(() =>
          [document.documentElement.scrollWidth, document.documentElement.clientWidth]);
        assert(sizes[0] <= sizes[1] + 1, device + ': horizontal overflow');
        await page.getByLabel('Текст главы', { exact: true }).fill(next);
        await page.getByRole('button', { name: 'Сохранить изменения', exact: true }).click();
        await page.waitForURL(issuesPage);
        const edited = await page.goto(editor);
        assert.equal(edited.status(), 200, device + ': updated editor unavailable');
        assert.equal(await page.getByLabel('Текст главы', { exact: true }).inputValue(),
          next, device + ': paid revision not published and reloaded');
      } finally {
        await otherContext.close();
        await context.close();
      }
    }
    console.log('S048 Chromium: owner paid V3->V4->V5, denied other actor, desktop/mobile PASS');
  } finally {
    await browser.close();
  }
})().catch(error => {
  // Do not print cookies, keys, chapter plaintext or page HTML.
  console.error('S048 Chromium failed: ' + error.name);
  process.exitCode = 1;
});
