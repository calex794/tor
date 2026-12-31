'use strict';

const assert = require('node:assert/strict');

async function csrf(page) {
  const cookies = await page.context().cookies();
  const token = cookies.find(cookie => cookie.name === 'tor-dev-csrf')?.value;
  assert.ok(token, 'account forms must issue a CSRF cookie');
  return token;
}

// Some HTTP contracts only require noindex. The stricter report pages
// must also prevent crawlers from following links in the response.
async function noIndexResponse(response, status = 200, label = 'private response') {
  assert.equal(response.status(), status, label);
  const headers = await response.allHeaders();
  assert.equal(headers['cache-control'], 'no-store');
  assert.match(headers['x-robots-tag'], /\bnoindex\b/);
  return headers;
}

async function privateResponse(response, status = 200, label) {
  const headers = await noIndexResponse(response, status, label);
  assert.match(headers['x-robots-tag'], /\bnofollow\b/);
  return headers;
}

module.exports = { csrf, noIndexResponse, privateResponse };
