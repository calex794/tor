'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const { csrf, noIndexResponse, privateResponse } = require('./browser_private_response.cjs');

const response = (robots, cache = 'no-store') => ({
  status: () => 403,
  allHeaders: async () => ({ 'cache-control': cache, 'x-robots-tag': robots }),
});

test('each report keeps its required robot directives, including on denial', async () => {
  await noIndexResponse(response('noindex'), 403);
  await assert.rejects(privateResponse(response('noindex'), 403));
  const ok = response('noindex, nofollow');
  await privateResponse(ok, 403);
  for (const check of [privateResponse, noIndexResponse]) {
    await assert.rejects(check(ok));
    await assert.rejects(check(response('noindex,nofollow', 'public'), 403));
    await assert.rejects(check(response('notnoindex,nofollow'), 403));
  }
});

test('an absent or empty CSRF cookie stops the fixture', async () => {
  const page = cookies => ({ context: () => ({ cookies: async () => cookies }) });
  await assert.rejects(csrf(page([])));
  await assert.rejects(csrf(page([{ name: 'tor-dev-csrf', value: '' }])));
});
