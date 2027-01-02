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

// The actual server-rendered nav is exercised without mutating server state.
async function assertStableNavigationItems(page, rootSelector, linkSelector, label) {
  const issues = await page.locator(rootSelector).evaluate((root, selector) => {
    const groups = [...root.querySelectorAll('details')].map(node => [node,node.open]);
    for (const [node] of groups) node.open = true;
    const links = [...root.querySelectorAll(selector)].filter(a => a.getClientRects().length);
    const saved = links.map(a => [a,a.getAttribute('aria-current'),a.getAttribute('class')]);
    const failures = [];
    const probe = document.createElement('span');
    probe.style.backgroundColor = 'var(--tor-workspace-nav-current)';
    root.append(probe);
    const currentBackground = getComputedStyle(probe).backgroundColor;
    probe.remove();
    const snapshot = () => {
      const outer = root.getBoundingClientRect();
      return links.map(a => {
        const r = a.getBoundingClientRect(), s = getComputedStyle(a);
        return {x:r.x-outer.x+root.scrollLeft,y:r.y-outer.y+root.scrollTop,
          width:r.width,height:r.height,weight:s.fontWeight,wrap:s.whiteSpace,
          overflow:a.scrollWidth-a.clientWidth};
      });
    };
    const close = (a,b) => Math.abs(a-b) <= 1;
    const clear = a => { a.removeAttribute('aria-current'); a.classList.remove('is-active'); };
    const inspect = (states,active) => {
      for (let i=0;i<links.length;i++) {
        const a=links[i], state=states[i], walker=document.createTreeWalker(a,NodeFilter.SHOW_TEXT);
        let text;
        while ((text=walker.nextNode())) {
          if (!text.textContent.trim()) continue;
          const range=document.createRange();
          range.selectNodeContents(text);
          const rects=[...range.getClientRects()].filter(r=>r.width>0&&r.height>0);
          if (rects.length>1) failures.push('wrapped '+a.getAttribute('href'));
        }
        if (state.wrap!=='nowrap'||state.overflow>1) failures.push('overflow/wrap '+a.getAttribute('href'));
      }
      if (active) {
        const s=getComputedStyle(active);
        if(s.backgroundColor!==currentBackground||s.boxShadow!=='none') {
          failures.push('non-neutral active state '+active.getAttribute('href'));
        }
      }
    };
    try {
      if (!links.length) return ['no visible navigation links'];
      links.forEach(clear);
      const baseline=snapshot();
      inspect(baseline,null);
      for (const a of links) {
        a.setAttribute('aria-current','page');
        if (a.classList.contains('dashboard-nav__item')) a.classList.add('is-active');
        const states=snapshot();
        inspect(states,a);
        states.forEach((s,i)=>{
          const b=baseline[i];
          if (!['x','y','width','height'].every(k=>close(s[k],b[k]))||s.weight!==b.weight) {
            failures.push('active '+a.getAttribute('href')+' moved '+links[i].getAttribute('href'));
          }
        });
        clear(a);
      }
    } finally {
      for (const [a,current,classes] of saved) {
        if(current===null) a.removeAttribute('aria-current'); else a.setAttribute('aria-current',current);
        if(classes===null) a.removeAttribute('class'); else a.setAttribute('class',classes);
      }
      for (const [node,open] of groups) node.open=open;
    }
    return failures.slice(0,20);
  },linkSelector);
  assert.deepEqual(issues,[],label+': navigation geometry/appearance '+JSON.stringify(issues));
}

module.exports = {assertShellGeometry, assertStableVerticalScroll, assertStableNavigationItems};
