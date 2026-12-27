import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { watchPaidPosition, savePaidProgressWithReconcile } from "../crates/web/assets/newboo-paid-reader.mjs";

const source = readFileSync(new URL("../crates/web/assets/newboo-free-progress.js", import.meta.url), "utf8");
const ready = () => new Promise(resolve => setImmediate(resolve));

function geometry() {
  const window = new EventTarget();
  const document = new EventTarget();
  const location = {hash: ""};
  const blocks = ["Привет😀", "Следующая строка"];
  const spans = blocks.map((data, i) => ({
    firstChild: { data, length: data.length, nodeType: 3, y: 120 + 1000 * i },
    closest: () => ({ id: "p-" + (i + 1) }),
    dataset: {mdStart: "0"},
    getBoundingClientRect() { return {top: this.firstChild.y - window.scrollY}; },
    querySelector() { return this; },
  }));
  const article = {
    dataset: {
      freeProgressChapter: "101", freeProgressVersion: "301",
      freeProgressCsrf: "c".repeat(43), freePieceOffsets: "1",
      freeProgressBlocks: "0:8,10:16",
    },
    querySelectorAll: () => spans,
    isConnected: true,
  };
  document.createRange = () => ({
    setStart(node, pos) { this.y = node.y + pos * 10; },
    collapse() {},
    getBoundingClientRect() { return { top: this.y - window.scrollY }; },
  });
  const requestAnimationFrame = fn => fn();
  Object.assign(window, {
    innerHeight: 1000, scrollY: 0, location, requestAnimationFrame, setTimeout, clearTimeout,
    scrollTo({top}) { this.scrollY = top; this.dispatchEvent(new Event("scroll")); },
  });
  return { window, document, article, location, blocks, requestAnimationFrame, Node: {TEXT_NODE: 3} };
}

async function free({conflict = false, hash = "", s3 = false} = {}) {
  const env = geometry();
  const {article, document, window, location} = env;
  location.hash = hash;
  if (s3) {
    delete article.dataset.freePieceOffsets;
    article.dataset.freePrivateRevision = "3";
    article.querySelectorAll()[1].dataset.mdStart = "10";
  }
  const revision = {};
  const finish = new EventTarget();
  finish.querySelector = () => revision;
  const notice = {hidden:true};
  document.querySelector = selector => selector.includes("notice") ? notice :
    selector.includes("complete") ? finish : article;
  const puts = [];
  const cursor = {chapter_id: "101", version_id: "301", block_id: 2, char_offset: 4, revision: 3};
  const fetch = async (url, init) => {
    if (init.method === "PUT") {
      puts.push(JSON.parse(init.body));
      if (conflict) return {status:409, ok:false};
      Object.assign(cursor, puts.at(-1), {revision:4});
    }
    return {ok:true, json:async () => ({...cursor})};
  };
  runInNewContext(source, {...env, fetch, performance});
  await ready();
  function move() {
    window.dispatchEvent(new Event("wheel"));
    window.scrollTo({top:880});
    window.dispatchEvent(new Event("pagehide"));
  }
  return {article, window, puts, move, revision, notice, finish};
}

test("account: local offsets restore a UTF-16 position, preserve completion CAS and never save on load", async () => {
  const {article, window, puts, move, revision} = await free();
  assert.equal(article.dataset.freeProgressRestored, "1");
  assert.equal(window.scrollY, 840);
  window.dispatchEvent(new Event("pagehide"));
  assert.equal(puts.length, 0);
  move();
  await ready();
  assert.deepEqual(puts, [{
    chapter_id:"101", version_id:"301", block_id:2, char_offset:8, expected_revision:3,
  }]);
  assert.equal(revision.value, "4");
});

test("account: preserve explicit hash and stop on conflicting, unconfirmed revision", async () => {
  const {window, move, puts, revision, notice} = await free({conflict:true, hash:"#p-1"});
  assert.equal(window.scrollY, 0);
  move();
  await ready();
  move();
  assert.equal(puts.length, 1);
  assert.equal(revision.value, "3");
  assert.equal(notice.hidden, false);
});

test("purchase: restore without PUT, ignore layout scroll, flush below completion and clean up", () => {
  const env = geometry();
  const {article, window, document, blocks} = env;
  for (const key of ["window", "document", "Node", "location", "requestAnimationFrame"]) {
    globalThis[key] = env[key];
  }
  try {
    const saves = [];
    const stop = watchPaidPosition(article, blocks, {block_id:2, char_offset:4}, (...pos) => saves.push(pos));
    assert.equal(window.scrollY, 840);
    window.scrollTo({top: 850});
    document.hidden = true;
    document.dispatchEvent(new Event("visibilitychange"));
    assert.deepEqual(saves, []);
    window.dispatchEvent(new Event("wheel"));
    window.scrollTo({top: 2400});
    stop();
    document.dispatchEvent(new Event("visibilitychange"));
    assert.deepEqual(saves, [[2, blocks[1].length - 1, true]]);
  } finally {
    for (const key of ["window", "document", "Node", "location", "requestAnimationFrame"]) delete globalThis[key];
  }
});

test("purchase: ambiguous PUT cannot adopt a newer receipt for a different version", async () => {
  const calls = [];
  const place = {chapter_id:"12", purchase_id:"9", version_id:"7", block_id:1, char_offset:4, expected_revision:5};
  const result = await savePaidProgressWithReconcile(async (url, init) => {
    calls.push(init.method);
    if (init.method === "PUT") throw Error("offline");
    return {...place, version_id:"8", revision:6};
  }, "/progress", "purchase_id=9", place, "csrf");
  assert.equal(result, null);
  assert.deepEqual(calls, ["PUT", "GET"]);
});

test("S3: form uses the actual acknowledged revision and stays blocked on conflict", async () => {
  for (const conflict of [false, true]) {
    const {article, window, puts, move, revision, finish} = await free({s3:true, conflict});
    assert.equal(article.dataset.freeProgressRestored, "1");
    assert.equal(window.scrollY, 840);
    assert.deepEqual(puts, []);
    window.scrollTo({top:860});
    window.dispatchEvent(new Event("pagehide"));
    assert.deepEqual(puts, []);
    move();
    await ready();
    assert.equal(puts.length, 1);
    assert.equal(puts[0].expected_revision, 3);
    assert.equal(revision.value, conflict ? "3" : "4");
    assert.equal(finish.dispatchEvent(new Event("submit", {cancelable:true})), !conflict);
  }
});

test("reserving the final UTF-16 offset does not split a surrogate pair", async () => {
  for (const s3 of [true, false]) {
    const {window, puts} = await free({s3, hash:"#p-1"});
    window.dispatchEvent(new Event("wheel"));
    window.scrollTo({top:0});
    window.dispatchEvent(new Event("pagehide"));
    await ready();
    assert.equal(puts[0].block_id, 1);
    assert.equal(puts[0].char_offset, 6);
  }
});
