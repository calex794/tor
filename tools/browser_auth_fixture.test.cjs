'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { registerFixture, loginFixture } = require('./browser_auth_fixture.cjs');

const base = 'http://127.0.0.1:3098';
function fixture(method = 'post', csrf = 'fixture') {
  const events = [];
  const form = {
    getAttribute: async name => name === 'method' && method,
    locator: () => ({ inputValue: async () => csrf }),
    getByLabel: label => ({ fill: async value => events.push([label, value]) }),
    getByRole: (role, options) => ({ click: async () => events.push([role, options.name]) }),
  };
  return { events, page: {
    goto: async url => { events.push(url); return { status: () => 200 }; },
    waitForURL: async url => events.push(url),
    locator: selector => { events.push(selector); return form; },
  } };
}

test('standalone forms wait for the intended origin and preserve confirmation', async () => {
  const { page, events } = fixture();
  await registerFixture(page, base, 'reader', 'one');
  await loginFixture(page, base, 'reader', 'two');
  assert.deepEqual(events, [
    base + '/register', 'form[action="/register"]', ['Электронная почта', 'reader'],
    ['Пароль (8–128 символов)', 'one'], ['Повторите пароль', 'one'],
    base + '/me', ['button', 'Создать учётную запись'],
    base + '/login', 'form[action="/login"]', ['Логин или электронная почта', 'reader'],
    ['Пароль', 'two'], base + '/me', ['button', 'Войти'],
  ]);
});

test('wrong method or empty CSRF stops before credentials are filled', async () => {
  for (const { page, events } of [fixture('get'), fixture('post', '')]) {
    await assert.rejects(registerFixture(page, base, 'reader', 'one'));
    assert.equal(events.length, 2);
  }
});
