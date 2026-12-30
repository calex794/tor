'use strict';

const assert = require('node:assert/strict');

// Only for successful standalone forms. Dialogs, validation errors and
// custom return destinations exercise their own navigation and assertions.
async function openForm(page, base, path) {
  const response = await page.goto(base + path);
  assert.equal(response.status(), 200, path + ' unavailable');
  const form = page.locator('form[action="' + path + '"]');
  assert.equal(await form.getAttribute('method'), 'post');
  assert.ok(await form.locator('input[type=hidden][name=csrf_token]').inputValue());
  return form;
}

async function submit(page, base, form, name) {
  await Promise.all([
    page.waitForURL(base + '/me'),
    form.getByRole('button', { name, exact: true }).click(),
  ]);
}

async function registerFixture(page, base, email, password) {
  const form = await openForm(page, base, '/register');
  await form.getByLabel('Электронная почта', { exact: true }).fill(email);
  await form.getByLabel('Пароль (8–128 символов)', { exact: true }).fill(password);
  await form.getByLabel('Повторите пароль', { exact: true }).fill(password);
  await submit(page, base, form, 'Создать учётную запись');
}

async function loginFixture(page, base, email, password) {
  const form = await openForm(page, base, '/login');
  await form.getByLabel('Логин или электронная почта', { exact: true }).fill(email);
  await form.getByLabel('Пароль', { exact: true }).fill(password);
  await submit(page, base, form, 'Войти');
}

module.exports = { registerFixture, loginFixture };
