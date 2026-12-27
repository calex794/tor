import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

// Keep the real Layer cursor logic. Stub only geometry and DOM controls.
const module = readFileSync(new URL("../crates/web/assets/newboo-layer-reader.mjs", import.meta.url), "utf8")
  .replace('import * as paidReader from "/assets/paid-reader.mjs";', "")
  .replaceAll("export ", "");
function fixture(data = new Map(), scope = "a".repeat(64), version = "501", denied = false) {
  const article = {after(button) {this.button = button;}};
  const status = {};
  const button = new EventTarget();
  Object.assign(button, {dataset:{}, setAttribute(){}, remove(){delete article.button;}});
  const sessionStorage = {
    getItem(key) { if (denied) throw Error(); return data.get(key) ?? null; },
    setItem(key, value) {data.set(key, value);},
  };
  const paidReader = {
    watchPaidPosition(node, blocks, stored, save) {
      Object.assign(article, {stored, save});
      return () => {article.stopped = true;};
    },
  };
  const document = {querySelector: () => null, createElement: () => button};
  const watch = runInNewContext(module + "\nwatchLayerPosition", {paidReader, document, sessionStorage});
  const stop = watch(article, ["😀 первый", "второй"], scope, version, status);
  return {article, status, stop, data};
}

test("Layer: no writes on open, isolated by exact grant version and login", () => {
  const {article, data, stop} = fixture();
  assert.equal(data.size, 0);
  article.save(2, 4, true);
  assert.deepEqual([...data.values()], ["2:4"]);
  assert.match([...data.keys()][0], /^tor\.layer\.v1\.[a-f0-9]{64}\.501$/);
  assert.deepEqual({...fixture(data).article.stored}, {block_id:2, char_offset:4});
  assert.deepEqual({...fixture(data, undefined, "502").article.stored}, {});
  assert.deepEqual({...fixture(data, "b".repeat(64)).article.stored}, {});
  stop();
  assert.equal(article.stopped, true);
  assert.equal(article.button, undefined);
});

test("Layer: competing writes stop an older tab snapshot, explicit save stays local", () => {
  const {article, data, status} = fixture();
  const newer = fixture(data).article;
  newer.button.dataset.blockIndex = "2";
  newer.button.dispatchEvent(new Event("click"));
  article.save(1, 0, true);
  assert.deepEqual([...data.values()], ["2:0"]);
  assert.match(status.textContent, /изменилось/);
});

test("Layer: storage unavailable, corrupt and out-of-range markers cannot control access", () => {
  assert.equal(fixture(undefined, undefined, undefined, true).stop, undefined);
  assert.equal(fixture(undefined, "invalid").stop, undefined);
  for (const value of ["1:1", "3:0", "1:300000", "1:-1", "corrupt", ""]) {
    const data = new Map([["tor.layer.v1." + "a".repeat(64) + ".501", value]]);
    const {article} = fixture(data);
    assert.deepEqual({...article.stored}, {});
    article.save(2, 999, true);
    assert.equal([...data.values()][0], value);
  }
});
