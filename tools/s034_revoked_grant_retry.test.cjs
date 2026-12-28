"use strict";
const assert = require("node:assert/strict");
const test = require("node:test");
const verify = require("./s034_revoked_grant_retry.cjs");

function response(status, cache = "no-store", body = "") {
  return { status: () => status, headers: () => ({"cache-control": cache}),
    body: async () => Buffer.from(body) };
}
function clock() {
  let elapsed = 0;
  return { now: () => elapsed, wait: async ms => { elapsed += ms; } };
}
test("403 is accepted immediately without a sleep", async () => {
  const time = clock();
  const denied = response(403);
  assert.equal(await verify(async () => denied, "denial", time), denied);
  assert.equal(time.now(), 0);
});
test("retry only until the actual rate window clears", async () => {
  const time = clock();
  let requests = 0;
  await verify(async () => {
    requests++;
    return response(time.now() < 7000 ? 429 : 403);
  }, "denial", time);
  assert.equal(time.now(), 8000);
  assert.equal(requests, 5);
});
test("a full fixed window can elapse and still require 403", async () => {
  const time = clock();
  await verify(async () => response(time.now() < 60000 ? 429 : 403),
    "denial", time);
  assert.equal(time.now(), 60000);
});
test("persistent 429 never passes and stops after 61 seconds", async () => {
  const time = clock();
  let requests = 0;
  await assert.rejects(verify(async () => {
    requests++;
    return response(429);
  }, "denial", time), /rate limit did not clear/);
  assert.equal(time.now(), 61000);
  assert.equal(requests, 32);
});
test("any non-403, even after 429, fails closed", async () => {
  const time = clock();
  await assert.rejects(verify(async () => response(time.now() ? 200 : 429),
    "denial", time));
  assert.equal(time.now(), 2000);
});
test("both 429 and 403 require no-store and empty body", async () => {
  for (const status of [429, 403]) {
    for (const invalid of [response(status, "public"), response(status, "no-store", "x")]) {
      const time = clock();
      await assert.rejects(verify(async () => invalid, "denial", time));
      assert.equal(time.now(), 0);
    }
  }
});
test("transport failure is not a successful denial", async () => {
  await assert.rejects(verify(async () => { throw Error("offline"); }, "denial", clock()),
    /offline/);
});
