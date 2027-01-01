// Native real-page regression: only explicit save, even without scripting.
// Intercept the final POST to avoid mutating the real PG test fixture.
const assert = require('node:assert/strict');

async function verify(ownerPage, base, bookId) {
  const browser = ownerPage.context().browser();
  const cookies = await ownerPage.context().cookies();
  const viewport = ownerPage.viewportSize();
  const originPath = '/me/books/' + bookId + '/settings/origin';
  for (const javaScriptEnabled of [true, false]) {
    const context = await browser.newContext({ viewport, javaScriptEnabled });
    try {
      await context.addCookies(cookies);
      const page = await context.newPage();
      for (const [path, action, selector] of [
        ['/me/books/new', '/me/books', '#new-book-form'],
        ['/me/books/' + bookId + '/settings?tab=origin', originPath, '#bp-origin form'],
        [originPath, originPath, 'form[action="' + originPath + '"]']
      ]) {
        assert.equal((await page.goto(base + path)).status(), 200);
        const form = page.locator(selector);
        const label = path + ' js=' + javaScriptEnabled;
        if (action === '/me/books') {
          await form.locator('[name="title"]').fill('Taxonomy keyboard regression');
          const tab = page.locator('[data-new-book-tab="origin"]');
          if (await tab.isVisible()) await tab.click();
        } else {
          await form.locator('[name="author_name"]').fill('Taxonomy keyboard regression');
        }
        const activeUrl = page.url();
        const guard = form.locator('[data-explicit-submit-guard]');
        assert.equal(await guard.count(), 1, label);
        assert.equal(await guard.isDisabled(), true, label);
        assert.equal(await guard.isVisible(), false, label);
        assert.equal(await form.evaluate(node => node.querySelector('input[type="submit"], button[type="submit"]').hasAttribute('data-explicit-submit-guard')), true, label);
        const target = base + action;
        const posts = [];
        const intercept = async route => {
          if (route.request().method() !== 'POST') return route.continue();
          posts.push(new URLSearchParams(route.request().postData()));
          await route.fulfill({ status: 200, contentType: 'text/html', body: '<p>Explicit save captured</p>' });
        };
        await page.route(target, intercept);
        try {
          const values = {};
          for (const name of ['genres', 'tags', 'fandoms']) {
            const value = form.locator('[name="' + name + '"]');
            assert.equal(await value.getAttribute('autocomplete'), 'off', label + ' ' + name);
            // V8 enhances the named input into an unnamed visible chip entry.
            const entry = form.locator('#s020-' + name + '.bp-tag-entry');
            const enhanced = await entry.count() === 1;
            const input = enhanced ? entry : value;
            assert.equal(await input.getAttribute('autocomplete'), 'off', label + ' ' + name);
            const initial = await value.inputValue();
            const typed = enhanced ? (initial.split(',')[0].trim() || 'тестовая метка') : 'тестовая метка, другая метка';
            await input.fill(typed);
            await input.press('Enter');
            assert.equal(posts.length, 0, label + ': Enter submitted ' + name);
            assert.equal(page.url(), activeUrl, label + ': unexpected navigation');
            if (enhanced) {
              assert((await value.inputValue()).split(',').map(s => s.trim()).includes(typed), label + ': chip not committed');
            } else {
              assert.equal(await value.inputValue(), typed, label + ': value lost');
            }
            values[name] = await value.inputValue();
          }
          // Keyboard activation of the visible Save button must remain available.
          const save = form.locator('button[type="submit"]');
          assert.equal(await save.count(), 1, label);
          assert.equal(await save.isVisible(), true, label);
          assert.equal(await save.isEnabled(), true, label);
          assert.equal(await form.evaluate(node => node.checkValidity()), true, label + ': invalid test fixture');
          const response = page.waitForResponse(r => r.url() === target && r.request().method() === 'POST');
          await save.press('Enter');
          await response;
          assert.equal(posts.length, 1, label + ': explicit save did not submit exactly once');
          for (const [name, value] of Object.entries(values)) assert.equal(posts[0].get(name), value, label);
          assert(posts[0].get('csrf_token'), label + ': CSRF lost');
        } finally {
          await page.unroute(target, intercept);
        }
      }
    } finally { await context.close(); }
  }
  console.log('TOR_BOOK_TAXONOMY_EXPLICIT_SAVE_OK width=' + viewport.width);
}
module.exports = { verify };
