// ENOT #1467: native draft-setting forms at both existing desktop/mobile widths.
const assert = require('node:assert/strict');

async function account(page, base) {
  const form = page.locator('form[action="/me/settings/paid-opening"]');
  assert.equal(await form.locator('[name="enabled"]').isChecked(), false);
  assert.equal(await form.locator('[name="configured_cap"]').inputValue(), '0');
  await form.locator('[name="enabled"]').check();
  await form.locator('[name="chapters_per_slot"]').fill('3');
  await form.locator('[name="interval_days"]').fill('2');
  await form.locator('[name="moscow_time"]').fill('23:50');
  await form.locator('[name="configured_cap"]').fill('5');
  await form.getByRole('button', { name: 'Сохранить шаблон автооткрытия' }).click();
  await page.waitForURL(base + '/me/settings#author-paid-opening');
  await page.reload();
  assert.equal(await form.locator('[name="moscow_time"]').inputValue(), '23:50');
  assert.equal(await form.locator('[name="chapters_per_slot"]').inputValue(), '3');
}

async function creation(page) {
  const panel = page.locator('#book-opening-panel');
  const mode = panel.locator('[name="opening_mode"]');
  assert.equal(await mode.inputValue(), 'off', 'new book must not silently inherit enabled policy');
  assert((await panel.innerText()).includes('23:50'), 'live account template is not displayed');
  await mode.selectOption('override');
  await panel.locator('[name="opening_enabled"]').check();
  await panel.locator('[name="opening_count"]').fill('2');
  await panel.locator('[name="opening_days"]').fill('4');
  await panel.locator('[name="opening_time"]').fill('05:10');
  await panel.locator('[name="opening_cap"]').fill('-1');
}

async function guestConflict(page, settings) {
  const other = await page.context().newPage();
  const field = '#book-guest-cutoff';
  const save = tab => tab.locator('#bp-access [data-access-save]');
  const price = tab => tab.locator('#bp-access [name="price_pc"]');
  const address = settings + '?tab=access';
  try {
    await page.goto(address);
    await other.goto(address);
    assert.equal(await page.locator('#bp-access form').count(), 1);
    assert.equal(await page.locator('#bp-access button[type=submit]').count(), 1);
    assert(await save(page).isDisabled());
    assert(await save(other).isDisabled());
    const initialPrice = await price(page).inputValue();
    assert.equal(await other.locator('#book-guest-mode').inputValue(), 'open');
    assert(await other.locator('#book-guest-mode option[value="login_preview"]').isDisabled());
    assert.equal(await other.locator(field).isVisible(), false);
    await other.locator('[data-guest-preview] > summary').click();
    await page.locator('[data-guest-preview] > summary').click();
    await other.locator(field).fill('27');
    await other.locator('#book-guest-percent').selectOption('30');
    await price(other).fill('9,99');
    await page.locator(field).fill('15');
    await save(page).click();
    await page.waitForURL(address);
    const [conflict] = await Promise.all([
      other.waitForResponse(r => r.url() === settings + '/chapter-price' && r.request().method() === 'POST'),
      save(other).click(),
    ]);
    assert.equal(conflict.status(), 409);
    assert.equal(conflict.headers()['cache-control'], 'no-store');
    await page.reload();
    assert.equal(await page.locator(field).inputValue(), '15');
    assert.equal(await price(page).inputValue(), initialPrice, 'stale guest revision partially saved price');
    await page.locator('[data-guest-preview] > summary').click();
    await page.locator(field).fill('27');
    await page.locator('#book-guest-percent').selectOption('30');
    await price(page).fill('9,99');
    await save(page).click();
    await page.waitForURL(address);
    assert.equal(await page.locator(field).inputValue(), '27');
    assert.equal(await page.locator('#book-guest-percent').inputValue(), '30');
    assert.equal(await price(page).inputValue(), '9,99');
    assert(await save(page).isDisabled());
    await price(page).fill('8,88');
    assert(await save(page).isEnabled());
    await page.locator('#bp-access button[type=reset]').click();
    assert.equal(await price(page).inputValue(), '9,99');
    await save(page).waitFor();
    await page.waitForFunction(() => document.querySelector('[data-access-save]').disabled);
    await price(page).fill(initialPrice);
    await save(page).click();
    await page.waitForURL(address);
    assert.equal(await price(page).inputValue(), initialPrice);
    console.log('ENOT_GUEST_CONFLICT_OK width=' + page.viewportSize().width);
  } finally {
    await other.close();
  }
}

async function book(page, settings, id) {
  await guestConflict(page, settings);
  await page.goto(settings + '#bp-release');
  const form = page.locator('form[action="/me/books/' + id + '/settings/paid-opening"]');
  const mode = form.locator('[name="mode"]');
  const save = form.getByRole('button', { name: 'Сохранить автооткрытие книги' });
  assert.equal(await mode.inputValue(), 'override', 'creation setting must persist');
  assert.equal(await form.locator('[name="moscow_time"]').inputValue(), '05:10');
  assert.equal(await form.locator('[name="configured_cap"]').inputValue(), '-1');
  await mode.selectOption('inherit');
  await save.click();
  await page.waitForURL(settings + '#book-paid-opening');
  await page.reload();
  assert.equal(await mode.inputValue(), 'inherit');
  assert.equal(await form.locator('[name="moscow_time"]').inputValue(), '23:50');
  assert.equal(await form.locator('[name="configured_cap"]').inputValue(), '5');
  await mode.selectOption('override');
  await form.locator('[name="moscow_time"]').fill('05:10');
  await form.locator('[name="configured_cap"]').fill('-1');
  await save.click();
  await page.waitForURL(settings + '#book-paid-opening');
  await page.reload();
  assert.equal(await mode.inputValue(), 'override');
  assert.equal(await form.locator('[name="moscow_time"]').inputValue(), '05:10');
  assert.equal(await form.locator('[name="configured_cap"]').inputValue(), '-1');
  await mode.selectOption('off');
  await save.click();
  await page.waitForURL(settings + '#book-paid-opening');
  await page.reload();
  assert.equal(await mode.inputValue(), 'off');
}

module.exports = { account, creation, book };
