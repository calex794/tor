'use strict';
// Shared outer geometry. Reader text and intentionally compact inner forms are not shell containers.
const assert = require('node:assert/strict');

function sameRect(actual, expected, label) {
  assert(actual && expected, label + ': missing shell');
  assert(Math.abs(actual.x - expected.x) <= 1 && Math.abs(actual.width - expected.width) <= 1,
    label + ': ' + JSON.stringify({actual, expected}));
}

async function assertShellGeometry(page, label, contentSelector, previous) {
  const geometry = await page.evaluate(selector => {
    const rect = node => {
      if (!node) return null;
      const box = node.getBoundingClientRect();
      return {x: box.x, width: box.width};
    };
    return {
      header: rect(document.querySelector('.site-header__inner')),
      footer: rect(document.querySelector('.site-footer > .container, .book-v14-footer__inner')),
      content: selector ? rect(document.querySelector(selector)) : null,
      body: rect(document.body),
      gutter: matchMedia('(max-width: 640px)').matches ? 14 : 20,
      scrollbarGutter: getComputedStyle(document.documentElement).scrollbarGutter,
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    };
  }, contentSelector || null);
  const width = Math.min(1344, geometry.body.width - 2 * geometry.gutter);
  const expected = {x: geometry.body.x + (geometry.body.width - width) / 2, width};
  assert.equal(geometry.scrollbarGutter, 'stable', label + ': missing stable root scrollbar gutter');
  sameRect(geometry.header, expected, label + ': header');
  sameRect(geometry.footer, geometry.header, label + ': footer');
  if (contentSelector) sameRect(geometry.content, geometry.header, label + ': content');
  if (previous) sameRect(geometry.header, previous, label + ': navigation shifted the header');
  assert(geometry.scrollWidth <= geometry.clientWidth + 1, label + ': document overflow');
  return geometry.header;
}

// Exercise a real page in Chromium with the classic scrollbar enabled. Force a
// short document and then a long one without changing the viewport or session.
async function assertStableVerticalScroll(page, label) {
  const states = await page.evaluate(() => {
    const main = document.querySelector('#main');
    const header = document.querySelector('.site-header__inner');
    const oldStyle = main.getAttribute('style');
    const spacer = document.createElement('div');
    const snapshot = () => {
      const box = header.getBoundingClientRect();
      return {x: box.x, width: box.width, height: document.documentElement.scrollHeight,
        viewportHeight: innerHeight, viewportWidth: innerWidth, clientWidth: document.documentElement.clientWidth};
    };
    try {
      main.style.display = 'none';
      const short = snapshot();
      main.style.display = 'block';
      spacer.style.height = '200vh';
      main.append(spacer);
      const long = snapshot();
      return {short, long};
    } finally {
      spacer.remove();
      if (oldStyle === null) main.removeAttribute('style');
      else main.setAttribute('style', oldStyle);
    }
  });
  assert(states.short.height <= states.short.viewportHeight + 1, label + ': short document must fit');
  assert(states.long.height > states.long.viewportHeight, label + ': long document must scroll');
  sameRect(states.long, states.short, label + ': scrollbar changed header geometry');
  console.log('SHELL_SCROLLBAR_OK', label, JSON.stringify(states));
}

module.exports = {assertShellGeometry, assertStableVerticalScroll};
