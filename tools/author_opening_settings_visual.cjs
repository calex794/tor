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

async function book(page, settings, id) {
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
