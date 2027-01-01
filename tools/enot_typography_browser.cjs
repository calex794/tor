const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// ENOT-UI-TYPE-01: real anonymous HTML, not injected mock forms.
const assert = require('node:assert/strict');
const path = require('node:path');
const routes = ['/confirm-email', '/forgot-password', '/reset-password', '/login', '/register'];

async function measure(page) {
  return page.evaluate(() => {
    const card = document.querySelector('.auth-card');
    const heading = card.querySelector('h1');
    const input = card.querySelector('input:not([type=hidden]):not([name=website])');
    const label = card.querySelector('.auth-form label');
    const button = card.querySelector('.auth-form button[type=submit]');
    const range = document.createRange();
    range.selectNodeContents(heading);
    const lines = [...new Set([...range.getClientRects()].filter(r => r.width > 0)
      .map(r => Math.round(r.top)))].length;
    const px = node => parseFloat(getComputedStyle(node).fontSize);
    const bounds = heading.getBoundingClientRect();
    const cardBounds = card.getBoundingClientRect();
    return {
      heading: px(heading), lines, headingHeight: bounds.height,
      input: input ? px(input) : null, label: label ? px(label) : null,
      button: button ? px(button) : null,
      cardWidth: cardBounds.width, headingWidth: bounds.width,
      headingScroll: heading.scrollWidth, headingClient: heading.clientWidth,
      documentWidth: document.documentElement.scrollWidth,
      viewport: document.documentElement.clientWidth
    };
  });
}
module.exports = async function typography(browser, base, out) {
  for (const [width, height, scheme] of [[320,844,'light'],[390,844,'light'],
    [1440,900,'light'],[390,844,'dark']]) {
    const context = await browser.newContext({
      viewport: {width,height}, colorScheme: scheme, deviceScaleFactor: 1
    });
    try {
      const page = await context.newPage();
      // The narrowest and dark variants target the exact reported regression.
      const checks = width === 320 || scheme === 'dark' ? ['/confirm-email', '/login', '/register'] : routes;
      for (const route of checks) {
        const response = await page.goto(base + route, {waitUntil:'load'});
        assert.equal(response.status(), 200, route);
        assert.equal(page.url(), base + route);
        assert.ok(await page.locator('.auth-card h1').isVisible(), route);
        const metrics = await measure(page);
        const expected = width >= 1000 ? 26 : 22;
        assert.ok(Math.abs(metrics.heading - expected) < .1, route+' title '+JSON.stringify(metrics));
        assert.ok(metrics.headingWidth <= metrics.cardWidth, route+' heading outside card');
        assert.ok(metrics.headingScroll <= metrics.headingClient + 1, route+' clipped title');
        assert.ok(metrics.documentWidth <= metrics.viewport + 1, route+' horizontal overflow');
        if (route === '/login' || route === '/register') {
          const header = page.locator('.auth-card--minimal .auth-card__header');
          assert.equal(await header.locator('h1').textContent(), 'Пандаолейт');
          assert.equal(await header.locator(':scope > *').count(), 1);
          assert.equal(await page.locator('.auth-card--minimal .auth-panda').isVisible(), true);
          const alignment = await header.locator('h1').evaluate(node => {
            const range = document.createRange();
            range.selectNodeContents(node);
            const text = range.getBoundingClientRect();
            const card = node.closest('.auth-card').getBoundingClientRect();
            return { align: getComputedStyle(node).textAlign,
              offset: Math.abs(text.x + text.width / 2 - card.x - card.width / 2) };
          });
          assert.equal(alignment.align, 'center');
          assert.ok(alignment.offset <= 2, 'auth brand is not centered: ' + JSON.stringify(alignment));
          assert.equal(metrics.lines, 1, 'auth brand wraps');
        }
        if (route === '/login' || route === '/register') {
          const fields = page.locator('.auth-form--floating > .auth-float-field');
          assert.equal(await fields.count(), route === '/login' ? 2 : 4);
          const names = route === '/login'
            ? ['Логин или электронная почта', 'Пароль']
            : ['Электронная почта', 'Пароль (8–128 символов)', 'Повторите пароль', 'Код приглашения (необязательно)'];
          for (const [i, name] of names.entries()) {
            const field = fields.nth(i);
            const input = field.getByLabel(name, {exact:true});
            const label = field.locator('label');
            const geometry = () => field.evaluate(node => {
              const input = node.querySelector('input');
              const label = node.querySelector('label');
              const box = input.getBoundingClientRect();
              const text = label.getBoundingClientRect();
              return {
                inside: text.top >= box.top && text.bottom <= box.bottom &&
                  text.left >= box.left && text.right <= box.right,
                centerOffset: Math.abs((text.top + text.bottom - box.top - box.bottom) / 2),
                labelBottom: text.bottom - box.top,
                paddingTop: parseFloat(getComputedStyle(input).paddingTop)
              };
            });
            assert.equal(await label.isVisible(), true);
            await input.fill('');
            await input.blur();
            let state = await geometry();
            assert.ok(state.inside && state.centerOffset <= 2, name + ' empty: ' + JSON.stringify(state));
            await input.focus();
            state = await geometry();
            assert.ok(state.inside && state.labelBottom <= state.paddingTop + 1, name + ' focused: ' + JSON.stringify(state));
            await input.fill(i === 0 ? 'test@example.invalid' : 'Test-only-123');
            await input.blur();
            state = await geometry();
            assert.ok(state.inside && state.labelBottom <= state.paddingTop + 1, name + ' filled: ' + JSON.stringify(state));
            await input.fill('');
            await input.blur();
            state = await geometry();
            assert.ok(state.inside && state.centerOffset <= 2, name + ' cleared: ' + JSON.stringify(state));
          }
        }
        if (route === '/confirm-email') {
          assert.ok(metrics.lines <= (width === 320 ? 3 : 2), route+' excessively tall heading');
          assert.equal(metrics.input,16,route+' field size');
          assert.equal(metrics.label,14,route+' label size');
          assert.equal(metrics.button,14,route+' action size');
        }
        if (manualVisualReviewEnabled() && (out)) await page.screenshot({
          path:path.join(out,'typography-'+width+'-'+scheme+'-'+route.slice(1)+'.png'),
          fullPage:true, animations:'disabled'
        });
        console.log('TOR_TYPOGRAPHY '+JSON.stringify({route,width,scheme,...metrics}));
      }
      if (width === 390 && scheme === 'light') {
        await page.goto(base+'/confirm-email');
        // Simulate a larger browser default text size; never disable user zoom.
        await page.evaluate(() => {document.documentElement.style.fontSize='20px';});
        const enlarged = await measure(page);
        assert.ok(enlarged.heading >= 27.4 && enlarged.heading > 22);
        assert.ok(enlarged.headingScroll <= enlarged.headingClient+1);
        assert.ok(enlarged.documentWidth <= enlarged.viewport+1);
      }
    } finally { await context.close(); }
  }
  console.log('TOR typography PASS: actual auth pages, 320/390/1440, light/dark and larger text');
};
