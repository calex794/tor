// UI-05 strict order and existing-node/observation preservation.
const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../crates/web/assets/tor-home-order.js'), 'utf8');
const IDS = ['latest', 'packages', 'releases', 'editorial', 'rising', 'genres', 'day', 'discovery', 'completed', 'collections'];
const OLD = ['latest', 'releases', 'editorial', 'rising', 'genres', 'day', 'discovery'];
function migrate(order) {
  const result = [...order];
  for (const id of OLD) if (!result.includes(id)) result.push(id);
  result.splice(result.indexOf('latest') + 1, 0, 'packages');
  return [...result, 'completed', 'collections'];
}
function fixture(saved, missing = []) {
  const handlers = {};
  const windowHandlers = {};
  const calls = [];
  let stored = saved;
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
    querySelector(selector) {
      if (selector === '[data-tor-home-blocks]') return container;
      if (selector === '[data-tor-home-order]') return picker;
      return null;
    },
    addEventListener(name, callback) { handlers[name] = callback; }
  };
  const window = {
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
    ids: () => container.children.map(el => el.getAttribute('data-tor-home-block'))
  };
}
test('validated persisted order moves the exact SSR nodes with proofs intact', () => {
  const order = ['genres', 'day', 'latest', 'packages', 'discovery', 'editorial', 'rising', 'releases', 'completed', 'collections'];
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
  assert.equal(f.rows[5].hidden, false);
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
  const f = fixture(null, ['packages', 'editorial', 'rising', 'day', 'discovery', 'completed', 'collections']);
  assert.equal(f.picker.hidden, false);
  assert.equal(f.rows[IDS.indexOf('latest')].hidden, false);
  assert.equal(f.rows[IDS.indexOf('packages')].hidden, true);
  f.click('genres', 'up');
  const expected = ['latest','packages','genres','editorial','rising','releases','day','discovery','completed','collections'];
  assert.deepEqual(f.ids(), expected);
  assert.deepEqual(JSON.parse(f.getStored()), expected);
  f.click('latest', 'up');
  f.click('rising', 'up');
  assert.deepEqual(f.ids(), expected);
});
test('day rank and collection move as existing nodes, with stable proofs', () => {
  const f = fixture(null);
  const day = f.blocks[IDS.indexOf('day')];
  f.click('day', 'up');
  assert.equal(f.container.children[IDS.indexOf('day') - 1], day);
  assert.equal(day.proof, 'proof-day');
  const collection = f.blocks[IDS.indexOf('collections')];
  f.click('collections', 'up');
  assert.equal(f.container.children[IDS.indexOf('collections') - 1], collection);
  assert.equal(collection.proof, 'proof-collections');
});
test('storage-event synchronizes without creating or deleting any card', () => {
  const f = fixture(null);
  const initial = f.blocks.slice();
  f.click('packages','up');
  assert.deepEqual(f.ids().slice(0,2), ['packages','latest']);
  assert.deepEqual(f.blocks, initial);
  f.windowHandlers.storage({key:'other'});
  assert.deepEqual(f.ids().slice(0,2), ['packages','latest']);
});
test('HTML and CSS wire the same allowlist without visual-only order', () => {
  const layout = fs.readFileSync(path.join(__dirname,'../crates/web/templates/layout.html'),'utf8');
  const home = fs.readFileSync(path.join(__dirname,'../crates/web/templates/home.html'),'utf8');
  const css = fs.readFileSync(path.join(__dirname,'../crates/web/assets/tor-appearance.css'),'utf8');
  const homeRenderer = fs.readFileSync(path.join(__dirname,
    '../crates/web/src/pages/public_catalog.rs'), 'utf8');
  assert(!layout.includes('<script defer src="/assets/tor-home-order.js"></script>'),
    'do not modify the trusted script allowlist of account or library pages');
  assert(homeRenderer.includes('tor-home-order.js'),
    'only the homepage renderer may opt in');
  assert(home.includes('data-tor-home-blocks'));
  assert(home.indexOf('HOME_PROMO_STRIP') < home.indexOf('data-tor-home-blocks'));
  for (const id of IDS) {
    assert.equal(layout.split('data-tor-home-order-item="' + id + '"').length, 2);
    assert.equal(home.split('data-tor-home-block="' + id + '"').length, 2);
  }
  assert(!css.includes('.home-section { order:'));
});
