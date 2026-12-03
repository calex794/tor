'use strict';
// ENOT-00 diagnostic capture only: reuse the already authenticated disposable
// reader-browser fixture. No forms, credentials, role changes or production URLs.
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const readerTargets = [
  [
    "/collections",
    "/collections"
  ],
  [
    "/personal-books",
    "/personal-books"
  ],
  [
    "/personal-books/new",
    "/personal-books/new"
  ],
  [
    "/me/finance",
    "/me/finance"
  ],
  [
    "/me/comment-appeals",
    "/me/comment-appeals"
  ],
  [
    "/me/free-comment-appeals",
    "/me/free-comment-appeals"
  ],
  [
    "/me/paid-comment-appeals",
    "/me/paid-comment-appeals"
  ],
  [
    "/me/stats/continuations",
    "/me/stats/continuations"
  ],
  [
    "/mail",
    "/mail"
  ],
  [
    "/mail/groups",
    "/mail/groups"
  ],
  [
    "/mail/group-invitations",
    "/mail/group-invitations"
  ],
  [
    "/mail/group-transfers",
    "/mail/group-transfers"
  ],
  [
    "/me/notification-settings",
    "/me/notification-settings"
  ],
  [
    "/me/settings/password",
    "/me/settings/password"
  ],
  [
    "/me/layers",
    "/me/layers"
  ],
  [
    "/me/layers/new",
    "/me/layers/new"
  ],
  [
    "/me/library/layers",
    "/me/library/layers"
  ],
  [
    "/me/purchases",
    "/me/purchases"
  ],
  [
    "/me/refunds/swap",
    "/me/refunds/swap"
  ],
  [
    "/library/shared",
    "/library/shared"
  ],
  [
    "/me/library/add/{id}",
    "/me/library/add/1"
  ],
  [
    "/me/library/{id}/saved",
    "/me/library/1/saved"
  ]
];

module.exports = async function captureAudit(context, base, out, name, width, height,
    targets = readerTargets, fixture = 'existing-reader') {
  if (process.env.GITHUB_ACTIONS !== 'true') return;
  assert.ok(['http://127.0.0.1:3098','http://127.0.0.1:3108','http://127.0.0.1:3097'].includes(base));
  if (base === 'http://127.0.0.1:3097') assert.equal(fixture, 'existing-admin');
  assert.ok(['existing-reader','existing-author','existing-moderator','existing-admin',
    'existing-guest','private-reader-fixture'].includes(fixture));
  assert.match(name, /^(desktop|mobile)$/);
  assert.ok([390,1440].includes(width));
  const inventory = (await fs.readFile(path.join(__dirname,
    '../docs/ui/inventory/screens.tsv'), 'utf8')).split('\n').slice(1);
  const known = new Set(inventory.map(line => line.split('\t')[0]));
  assert.equal(new Set(targets.map(([id]) => id)).size, targets.length);
  assert.ok(targets.length <= 25);
  for (const [id, route] of targets) {
    assert.ok(known.has('GET ' + id), 'unknown UI screen: ' + id);
    assert.ok(route.startsWith('/') && !route.startsWith('//') && !/[?#]/.test(route));
    const template = id.split('/'), actual = route.split('/');
    assert.equal(template.length, actual.length);
    assert.ok(template.every((segment,i) => {
      if (segment === '{display_name}' && id === '/users/{display_name}')
        return actual[i] === encodeURIComponent('Updated A reader');
      return /^\{[^}]+\}$/.test(segment) ? /^[1-9][0-9]*$/.test(actual[i]) : segment === actual[i];
    }), 'fixture path does not match screen: ' + id);
  }

  await fs.mkdir(out,{recursive:true});
  const page = await context.newPage();
  const deadline = Date.now() + 75000;
  try {
    await page.setViewportSize({width,height});
    await page.emulateMedia({colorScheme:'light'});
    for (const [id, route] of targets) {
      const record = {screen_id:'GET ' + id, width, height,
        fixture, preferred_theme:'light'};
      if (Date.now() > deadline) {
        console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,result:'budget_exhausted'}));
        continue;
      }
      try {
        const response = await page.goto(base + route, {waitUntil:'load',timeout:4000});
        const http = response?.status() ?? 0;
        const exact = page.url() === base + route && !response?.request().redirectedFrom();
        if (http !== 200 || !exact || !response.headers()['content-type']?.includes('text/html')) {
          console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,http,result:exact?'not_html_200':'redirected'}));
          continue;
        }
        await page.evaluate(() => window.scrollTo(0,0));
        const layout = await page.evaluate(() => ({
          scroll_width:document.documentElement.scrollWidth,
          viewport:document.documentElement.clientWidth,
          page_height:document.documentElement.scrollHeight,
          headings:document.querySelectorAll('h1').length,
          account_shell:!!document.querySelector('.account-sidebar'),
          theme:document.documentElement.getAttribute('data-tor-theme')
        }));
        const slug = id.replace(/[^a-z0-9]+/g,'-').replace(/^-|-$/g,'');
        const filename = 'enot-' + fixture.replace(/^existing-/, '') + '-audit-' + name + '-' + slug + '.png';
        await page.screenshot({path:path.join(out,filename),fullPage:false,
          animations:'disabled',timeout:5000});
        console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,http,result:'captured',filename,...layout}));
      } catch (error) {
        console.log('ENOT_UI_CAPTURE ' + JSON.stringify({...record,result:'browser_error',error_type:error.name}));
      }
    }
  } finally { await page.close(); }
};
