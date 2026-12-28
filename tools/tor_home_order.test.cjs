// UI-05 strict order and existing-node/observation preservation.
const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../crates/web/assets/tor-home-order.js'), 'utf8');
const IDS = ['continue', 'recommendations', 'day', 'latest', 'packages', 'releases', 'editorial', 'rising', 'discovery', 'genres', 'completed', 'collections'];
const OLD = ['latest', 'releases', 'editorial', 'rising', 'genres', 'day', 'discovery'];
function migrate(order) {
  const result = [...order];
  for (const id of OLD) if (!result.includes(id)) result.push(id);
  result.splice(result.indexOf('latest') + 1, 0, 'packages');
  return ['continue', 'recommendations', ...result, 'completed', 'collections'];
}
function fixture(saved, missing = [], cookie = '') {
  const handlers = {};
  const windowHandlers = {};
  const calls = [];
  let stored = saved;
  let reloads = 0;
  function node(attributes = {}) {
    const listeners = {};
    return {
      attributes, hidden: false, children: [],
      getAttribute(name) { return attributes[name] ?? null; },
      hasAttribute(name) { return Object.hasOwn(attributes, name); },
      querySelector(name) {
        if (name === 'section') return this.section || null;
        return this.buttons?.[name] || null;
      },
      addEventListener(name, callback) { listeners[name] = callback; },
      contains(target) { return !!target; }, listeners,
      appendChild(child) {
        this.children = this.children.filter(x => x !== child);
        this.children.push(child);
        calls.push(child);
      }
    };
  }
  const container = node();
  const list = node();
  const picker = node();
  picker.querySelector = name => name === '[data-tor-home-order-list]' ? list : null;
  const blocks = IDS.map(id => {
    const item = node({ 'data-tor-home-block': id });
    item.tagName = id === 'latest' ? 'SECTION' : 'DIV';
    // The canonical latest section has no nested section; test that it is still available.
    item.section = id === 'latest' || missing.includes(id) ? null : node();
    item.proof = 'proof-' + id;
    return item;
  });
  const rows = IDS.map(id => {
    const item = node({ 'data-tor-home-order-item': id });
    item.buttons = {
      '[data-tor-home-direction="up"]': { disabled: false },
      '[data-tor-home-direction="down"]': { disabled: false }
    };
    return item;
  });
  container.children = blocks.slice();
  list.children = rows.slice();
  const document = {
    readyState: 'loading',
    cookie,
    querySelector(selector) {
      if (selector === '[data-tor-home-blocks]') return container;
      if (selector === '[data-tor-home-order]') return picker;
      return null;
    },
    addEventListener(name, callback) { handlers[name] = callback; }
  };
  const window = {
    location: {protocol: 'https:', reload() { reloads++; }},
    localStorage: {
      getItem() { return stored; },
      setItem(_, value) { stored = value; }
    },
    addEventListener(name, callback) { windowHandlers[name] = callback; }
  };
  vm.runInNewContext(source, { window, document });
  handlers.DOMContentLoaded();
  function click(id, direction) {
    const button = {
      getAttribute(name) { return name === 'data-tor-home-id' ? id : direction; },
      hasAttribute() { return false; }
    };
    picker.listeners.click({target: {closest() { return button; }}});
  }
  return {
    container, list, picker, blocks, rows, calls, click,
    getStored: () => stored, windowHandlers,
    getCookie: () => document.cookie,
    getReloads: () => reloads,
    toggle(id, checked) {
      picker.listeners.change({target: {checked, getAttribute: () => id}});
    },
    ids: () => container.children.map(el => el.getAttribute('data-tor-home-block'))
  };
}
test('validated persisted order moves the exact SSR nodes with proofs intact', () => {
  const order = ['genres', 'day', 'latest', 'packages', 'discovery', 'editorial', 'rising', 'releases', 'completed', 'collections', 'recommendations', 'continue'];
  const f = fixture(JSON.stringify(order));
  assert.deepEqual(f.ids(), order);
  assert.deepEqual(f.container.children.slice().sort((a,b) =>
    IDS.indexOf(a.getAttribute('data-tor-home-block')) - IDS.indexOf(b.getAttribute('data-tor-home-block'))), f.blocks);
  for (const block of f.blocks) assert.equal(block.proof, 'proof-' + block.getAttribute('data-tor-home-block'));
});
test('legacy saved order keeps all old relative positions and appends the new shelf', () => {
  const legacy = ['genres', 'latest', 'editorial', 'rising', 'releases'];
  const f = fixture(JSON.stringify(legacy));
  assert.deepEqual(f.ids(), migrate(legacy));
  assert.equal(f.rows[IDS.indexOf('day')].hidden, false);
});
test('six-shelf saved order is extended without losing positions', () => {
  const prior = ['day', 'genres', 'latest', 'editorial', 'rising', 'releases'];
  const f = fixture(JSON.stringify(prior));
  assert.deepEqual(f.ids(), migrate(prior));
});
test('tampered and truncated orders fall back to SSR', () => {
  for (const bad of ['{', 'null', '{}', '["latest"]', JSON.stringify([...IDS.slice(1), 'evil']), JSON.stringify(['latest','latest','editorial','rising','genres'])]) {
    assert.deepEqual(fixture(bad).ids(), IDS);
  }
});
test('up/down moves only available shelves and keeps every node', () => {
  const f = fixture(null, ['continue','recommendations','day','packages','editorial','rising','discovery','completed','collections']);
  assert.equal(f.picker.hidden, false);
  assert.equal(f.rows[IDS.indexOf('latest')].hidden, false);
  assert.equal(f.rows[IDS.indexOf('packages')].hidden, true);
  f.click('genres','up');
  const expected = IDS.slice();
  [expected[IDS.indexOf('releases')], expected[IDS.indexOf('genres')]] =
    [expected[IDS.indexOf('genres')], expected[IDS.indexOf('releases')]];
  assert.deepEqual(f.ids(), expected);
  assert.deepEqual(JSON.parse(f.getStored()), expected);
  f.click('latest','up');
  f.click('rising','up');
  assert.deepEqual(f.ids(), expected);
});
test('day rank and collection move as existing nodes, with stable proofs', () => {
  const f = fixture(null);
  const day = f.blocks[IDS.indexOf('day')];
  f.click('day','up');
  assert.equal(f.container.children[IDS.indexOf('day') - 1], day);
  assert.equal(day.proof,'proof-day');
  const collection = f.blocks[IDS.indexOf('collections')];
  f.click('collections','up');
  assert.equal(f.container.children[IDS.indexOf('collections')-1], collection);
  assert.equal(collection.proof,'proof-collections');
});
test('storage-event synchronizes without creating or deleting any card', () => {
  const f = fixture(null);
  const initial = f.blocks.slice();
  f.click('day','up');
  assert.deepEqual(f.ids().slice(0,3), ['continue','day','recommendations']);
  assert.deepEqual(f.blocks, initial);
  f.windowHandlers.storage({key:'other'});
  assert.deepEqual(f.ids().slice(0,3), ['continue','day','recommendations']);
});
test('hidden SSR shelves are restorable and changes request a fresh response', () => {
  const f = fixture(null, ['packages','recommendations'], 'tor-home-hidden-v1=packages.recommendations');
  assert.equal(f.blocks[IDS.indexOf('packages')].hidden, true);
  assert.equal(f.rows[IDS.indexOf('packages')].hidden, false);
  assert.equal(f.blocks[IDS.indexOf('recommendations')].hidden, true);
  f.toggle('packages', true);
  assert.match(f.getCookie(), /^tor-home-hidden-v1=recommendations;/);
  assert.equal(f.getReloads(), 1);
  f.toggle('editorial', false);
  assert.equal(f.getReloads(), 1);
});
test('HTML and CSS wire the same allowlist without visual-only order', () => {
  const layout = fs.readFileSync(path.join(__dirname,'../crates/web/templates/layout.html'),'utf8');
  const home = fs.readFileSync(path.join(__dirname,'../crates/web/templates/home.html'),'utf8');
  const css = fs.readFileSync(path.join(__dirname,'../crates/web/assets/tor-appearance.css'),'utf8');
  const homeRenderer = fs.readFileSync(path.join(__dirname,
    '../crates/web/src/pages/public_catalog.rs'), 'utf8');
  assert(!layout.includes('/assets/home-order.js'),
    'do not modify the trusted script allowlist of account or library pages');
  assert(homeRenderer.includes('/assets/home-order.js'),
    'only the homepage renderer may opt in');
  assert(home.includes('data-tor-home-blocks'));
  assert(home.indexOf('HOME_PROMO_STRIP') < home.indexOf('data-tor-home-blocks'));
  for (const id of IDS) {
    assert.equal(layout.split('data-tor-home-order-item="' + id + '"').length, 2);
    assert.equal(home.split('data-tor-home-block="' + id + '"').length, 2);
  }
  assert(!css.includes('.home-section { order:'));
});

test('only visible feed rows use a single timer, paused in a hidden tab', () => {
  const iso = '2026-12-22T10:00:00.123Z';
  const fallback = '22.12.2026 10:00 UTC';
  const lines = [0, 1].map(() => ({ dateTime: iso, title: fallback, textContent: fallback }));
  let now = Date.parse(iso) + 20 * 60000 + 1000;
  let timer;
  let onIntersection;
  let onVisibility;
  const document = {
    hidden: false,
    readyState: 'complete',
    querySelector(selector) {
      return selector === '[data-release-feed]' ? { querySelectorAll: () => lines } : null;
    },
    addEventListener(name, callback) {
      if (name === 'visibilitychange') onVisibility = callback;
    }
  };
  class Clock extends Date { static now() { return now; } }
  class Observer {
    constructor(callback) { onIntersection = callback; }
    observe() {}
  }
  vm.runInNewContext(source, {
    document, window: {}, Date: Clock, Intl, IntersectionObserver: Observer,
    setInterval(callback, ms) {
      assert.equal(ms, 60000);
      assert.equal(timer, undefined);
      timer = callback;
      return 1;
    },
    clearInterval(id) { assert.equal(id, 1); timer = undefined; }
  });
  onIntersection([{ target: lines[0], isIntersecting: true }]);
  assert.equal(lines[0].textContent, '20 минут назад');
  assert.equal(lines[1].textContent, fallback);
  now += 60000;
  timer();
  assert.equal(lines[0].textContent, '21 минуту назад');
  document.hidden = true;
  onVisibility();
  assert.equal(timer, undefined);
  now += 60000;
  document.hidden = false;
  onVisibility();
  assert.equal(lines[0].textContent, '22 минуты назад');
  now = Date.parse(iso) - 1;
  timer();
  assert.equal(lines[0].textContent, fallback);
  assert.equal(lines[0].dateTime, iso);
});
