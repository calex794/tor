import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {runInNewContext} from "node:vm";

const js = readFileSync(new URL("../crates/web/assets/newboo-free-reader.js", import.meta.url), "utf8");

function reader(paid) {
  let selected, focus, collapsed = true, reads = 0, queries = 0;
  const form = {
    hidden: paid, dataset: {}, contains(target) { return target === this; },
    focus() { focus = this; },
    querySelector(selector) {
      if (selector === "button") return this;
      return paid ? null : {
        name: "block_index", closest: () => ({replaceWith(node) { selected = node; }}),
      };
    },
  };
  let loaded = !paid;
  const root = {querySelector() { queries++; return loaded ? form : null; }};
  const pieces = Array.from({length:200}, (_, i) => ({
    id: "p-" + (i + 1),
    getBoundingClientRect() { reads++; return {top: 10 * i - 1000}; },
    closest(sel) { return sel === ".reader-piece" ? this : null; },
  }));
  const article = {
    setAttribute() {}, closest: () => root, querySelectorAll: () => pieces,
    contains: node => pieces.includes(node), focus() { focus = this; },
  };
  const handlers = {};
  const addEventListener = (name, fn) => { handlers[name] = fn; };
  const document = {
    querySelector: key => key.includes("data-free-piece-offsets") ? article : null,
    createElement: () => ({}), addEventListener,
  };
  const window = {addEventListener, innerHeight: 1000, scrollX: 0, scrollY: 0,
    getSelection: () => ({isCollapsed: collapsed})};
  runInNewContext(js, {window, document});
  loaded = true;
  return {form, handlers, article, pieces,
    moveScroll(x, y) { window.scrollX = x; window.scrollY = y; },
    toggleSelection() { collapsed = !collapsed; },
    metrics: () => ({selected, focus, reads, queries})};
}

for (const paid of [false, true]) {
  const name = paid ? "purchase" : "private free";
  test(name + ": one transient bookmark, selection and scroll never activate saving", () => {
    const {form, handlers, pieces, metrics, toggleSelection, moveScroll} = reader(paid);
    assert.equal(form.hidden, true);
    handlers.click({target:pieces[7]});
    assert.equal(form.hidden, false);
    assert.equal(form.dataset.blockIndex, "8");
    if (!paid) assert.equal(metrics().selected.value, "8");
    handlers.click({target:pieces[199]});
    assert.equal(form.dataset.blockIndex, "200");
    const count = metrics().queries;
    handlers.scroll();
    assert.equal(form.hidden, false, "queued scroll must not close a newly opened bookmark");
    moveScroll(0, 10);
    for (let i = 0; i < 500; i++) handlers.scroll();
    assert.equal(metrics().reads, 0);
    assert.equal(metrics().queries, count);
    assert.equal(form.hidden, true);
    toggleSelection();
    handlers.click({target:pieces[1]});
    assert.equal(form.hidden, true);
    toggleSelection();
    pieces[1].id = "p-201";
    handlers.click({target:pieces[1]});
    assert.equal(form.hidden, true);
  });
  test(name + ": keyboard finds the visible block in at most eight layout reads", () => {
    const {form, article, handlers, metrics, moveScroll} = reader(paid);
    // Focusing the reader from below can move the page before Enter,
    // with the scroll event still queued by the browser.
    moveScroll(0, 1000);
    handlers.keydown({key:"Enter", target:article, preventDefault() {}});
    handlers.scroll();
    assert.equal(form.hidden, false);
    assert.equal(form.dataset.blockIndex, "133");
    assert.equal(metrics().focus, form);
    assert.ok(metrics().reads <= 8);
    handlers.keydown({key:"Escape", target:form});
    assert.equal(metrics().focus, article);
    assert.equal(form.hidden, true);
    handlers.keydown({key:"Enter", target:article, preventDefault() {}});
    moveScroll(0, 1001);
    handlers.scroll();
    assert.equal(form.hidden, true, "actual scrolling still dismisses the bookmark");
  });
}
