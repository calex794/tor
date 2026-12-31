/* BUILD-AGE: the dashboard's single hash-authorized presentation script. */
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const source = fs.readFileSync(
  path.join(__dirname, "../crates/web/assets/admin-build-age.js"), "utf8"
);

function boot(raw) {
  const handlers = {};
  let elapsed = 0;
  let interval;
  const age = raw === undefined ? null : {
    dataset: { buildAgeSeconds: raw }, textContent: "SSR fallback"
  };
  const document = {
    addEventListener(kind, handler) { handlers[kind] = handler; },
    querySelector(selector) {
      assert.equal(selector, "[data-testid='admin-build-age'][data-build-age-seconds]");
      return age;
    }
  };
  const window = {
    addEventListener(kind, handler) { handlers["window:" + kind] = handler; },
    setInterval(handler, delay) {
      assert.equal(delay, 60000);
      assert.equal(interval, undefined, "only one build-age timer");
      interval = handler;
    }
  };
  vm.runInNewContext(source, { window, document, performance: { now: () => elapsed } });
  handlers.DOMContentLoaded();
  return { handlers, age, hasTimer: () => interval !== undefined,
    advance(ms, runTimer = true) { elapsed += ms; if (interval && runTimer) interval(); }
  };
}

test("BUILD-AGE: absent or invalid metadata never schedules an interval", () => {
  for (const raw of [undefined, "", " ", "12x", "Infinity", "9007199254740992"]) {
    const run = boot(raw);
    assert.equal(run.hasTimer(), false);
    if (run.age) assert.equal(run.age.textContent, "SSR fallback");
  }
});

test("BUILD-AGE: Russian plurals, boundaries and future timestamp recovery", () => {
  for (const [seconds, expected] of [
    [-60, "Дата сборки в будущем"], [0, "С момента сборки: только что"],
    [60, "С момента сборки: 1 минута"], [120, "С момента сборки: 2 минуты"],
    [660, "С момента сборки: 11 минут"], [1260, "С момента сборки: 21 минута"],
    [3599, "С момента сборки: 59 минут"], [3600, "С момента сборки: 1 час"],
    [19200, "С момента сборки: 5 часов 20 минут"], [86400, "С момента сборки: 1 день"],
    [97200, "С момента сборки: 1 день 3 часа"], [604800, "С момента сборки: 1 неделя"],
    [691200, "С момента сборки: 1 неделя 1 день"], [1382400, "С момента сборки: 2 недели 2 дня"]
  ]) {
    const run = boot(String(seconds));
    assert.equal(run.age.textContent, expected);
    assert.equal(run.hasTimer(), true);
  }
  const future = boot("-60");
  future.advance(60000);
  assert.equal(future.age.textContent, "С момента сборки: только что");
});

test("BUILD-AGE: interval, visibility and pageshow restore the displayed age", () => {
  const run = boot("3540");
  assert.equal(run.age.textContent, "С момента сборки: 59 минут");
  run.advance(60000);
  assert.equal(run.age.textContent, "С момента сборки: 1 час");
  run.advance(60000, false);
  run.handlers.visibilitychange();
  assert.equal(run.age.textContent, "С момента сборки: 1 час 1 минута");
  run.advance(60000, false);
  run.handlers["window:pageshow"]();
  assert.equal(run.age.textContent, "С момента сборки: 1 час 2 минуты");
});
