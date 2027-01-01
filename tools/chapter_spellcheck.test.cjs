"use strict";
const assert = require("node:assert/strict");
const test = require("node:test");
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const vm = require("node:vm");
const assets = path.join(__dirname, "../crates/web/assets");
const vendor = path.join(assets, "vendor/spellcheck");
const manifest = JSON.parse(fs.readFileSync(path.join(vendor, "sources.json"), "utf8"));
const read = file => fs.readFileSync(path.join(vendor, file), "utf8");
const plain = value => JSON.parse(JSON.stringify(value));
function blobHash(bytes) {
  return crypto.createHash("sha1").update("blob " + bytes.length + "\0")
    .update(bytes).digest("hex");
}
test("complete upstream dictionary and exact vendored module bodies", () => {
  for (const [file, expected] of Object.entries(manifest.dictionary.files)) {
    assert.equal(blobHash(fs.readFileSync(path.join(vendor, "ru", file))), expected, file);
  }
  const lines = read("ru/index.dic").trimEnd().split("\n");
  assert.equal(Number(lines[0]), 146269);
  assert.equal(lines.length, 146270);
  const witnessed = new Set();
  for (const chunk of manifest.chunks.slice(1)) {
    const source = read(chunk);
    const matches = [...source.matchAll(/^\/\/ Upstream (.+), git blob ([a-f0-9]{40})\n/gm)];
    for (let i = 0; i < matches.length; i++) {
      const match = matches[i];
      const id = match[1];
      assert(!witnessed.has(id), id);
      witnessed.add(id);
      const wrapped = source.slice(match.index + match[0].length,
        i + 1 < matches.length ? matches[i + 1].index : source.length);
      const start = wrapped.indexOf("\n") + 1;
      assert(start > 0 && wrapped.endsWith("};\n"), id);
      assert.equal(blobHash(Buffer.from(wrapped.slice(start, -3))), manifest.modules[id], id);
      assert.equal(match[2], manifest.modules[id], id);
    }
  }
  assert.equal(witnessed.size, Object.keys(manifest.modules).length);
});
const context = vm.createContext({
  aff: read("ru/index.aff"),
  dic: read("ru/index.dic"),
  fetch() { throw new Error("network forbidden"); },
});
for (const chunk of manifest.chunks) {
  vm.runInContext(read(chunk), context, { filename: chunk });
}
vm.runInContext(fs.readFileSync(path.join(assets, "chapter-spellcheck-core.js"), "utf8"),
  context, { filename: "chapter-spellcheck-core.js" });
const engine = vm.runInContext("createRussianSpellcheck(aff, dic)", context);

test("real Russian morphology and correction suggestions", () => {
  const text = "Он внимательно прочитал книгу. Она професионально ответила.";
  const result = plain(engine.check(text));
  assert.deepEqual(result.errors.map(x => x.word), ["професионально"]);
  assert(result.errors.every(x => text.slice(x.start, x.end) === x.word));
  assert(plain(engine.suggest("професионально")).includes("профессионально"));
  assert.deepEqual(plain(engine.suggest("профессионально")), []);
});
test("personal words, Unicode offsets, and Markdown exclusions", () => {
  const text = "🙂 професионально Цзянхэн \x60професионально\x60 " +
    "[книга](https://example.test/професионально) English";
  const result = plain(engine.check(text, ["Цзянхэн"]));
  assert.equal(result.total, 1);
  assert.equal(result.errors[0].start, 3);
  assert.equal(text.slice(result.errors[0].start, result.errors[0].end), "професионально");
});
test("bounded chapter and marker count", () => {
  assert.throws(() => engine.check("я".repeat(50001)), /Invalid chapter length/);
  const text = "професионально ".repeat(2000);
  const result = plain(engine.check(text));
  assert.equal(result.total, 2000);
  assert.equal(result.errors.length, 1500);
  assert.equal(result.truncated, true);
  assert.deepEqual(plain(engine.suggest("я".repeat(33))), []);
});
test("worker messages echo the exact revision and request, no content in failures", () => {
  const sent = [];
  let listener;
  context.engine = engine;
  context.scope = {
    postMessage(data) { sent.push(plain(data)); },
    addEventListener(name, callback) { assert.equal(name, "message"); listener = callback; },
  };
  vm.runInContext("attachRussianSpellcheckWorker(scope, engine)", context);
  assert.deepEqual(sent.shift(), { kind: "ready" });
  listener({ data: { kind: "check", revision: 7, text: "професионально", personal: [] } });
  assert.equal(sent[0].kind, "checked");
  assert.equal(sent[0].revision, 7);
  assert.equal(sent[0].total, 1);
  listener({ data: { kind: "suggest", revision: 7, request: 4, word: "професионально" } });
  assert.equal(sent[1].request, 4);
  assert(sent[1].suggestions.includes("профессионально"));
  listener({ data: { kind: "check", revision: 8, text: "я".repeat(50001) } });
  assert.deepEqual(sent[2], { kind: "rejected", revision: 8 });
});
