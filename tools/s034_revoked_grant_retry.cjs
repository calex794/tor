// Test-only retry: the real 60s fixed-window limiter does not count rejected
// requests or move the window. A 429 is never proof of revoked rights.
"use strict";
const assert = require("node:assert/strict");
const { performance } = require("node:perf_hooks");
const { setTimeout: sleep } = require("node:timers/promises");

module.exports = async function verifyRevokedGrant(request, label, {
  now = () => performance.now(), wait = sleep,
} = {}) {
  let response = await request();
  const started = now(), deadline = started + 61000;
  let retries = 0;
  while (response.status() === 429) {
    assert.equal(response.headers()["cache-control"], "no-store");
    assert.equal((await response.body()).length, 0);
    const remaining = deadline - now();
    assert(remaining > 0, label + ": rate limit did not clear within one window");
    await wait(Math.min(2000, remaining));
    retries++;
    response = await request();
  }
  assert.equal(response.status(), 403, label);
  assert.equal(response.headers()["cache-control"], "no-store");
  assert.equal((await response.body()).length, 0);
  console.log("CI_S034_REVOKED_GRANT_WAIT retries=" + retries +
    " milliseconds=" + Math.round(now() - started));
  return response;
};
