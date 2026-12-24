'use strict';
const assert = require('node:assert/strict');

// Exercise the actual desktop account menu, then the separate admin workspace.
// Uses native popover/details controls, including when JavaScript is disabled.
async function openAdminSectionFromAccount(page, base, {groupTitle, linkTitle, route}) {
  assert.equal(new URL(page.url()).pathname, '/me');
  assert.equal(await page.locator('.account-sidebar a[href^="/odmen"]').count(), 0);
  const entry = page.locator('#tor-account-menu a[href="/odmen"]');
  assert.equal(await entry.count(), 1, 'administrator must discover the admin workspace');
  await page.getByRole('button', {name:'Меню аккаунта', exact:true}).click();
  assert.ok(await entry.isVisible(), 'administrator entry must be visible in the open menu');
  await entry.click();
  await page.waitForURL(base+'/odmen');
  const nav = page.locator('#admin-workspace-nav');
  assert.equal(await nav.count(), 1);
  const group = nav.locator('details').filter({has:page.locator('summary').getByText(groupTitle,{exact:true})});
  assert.equal(await group.count(), 1);
  if (!(await group.evaluate(node => node.open))) await group.locator('summary').click();
  const destination = group.getByRole('link', {name:linkTitle, exact:true});
  assert.ok(await destination.isVisible(), 'requested section must be discoverable in the admin workspace');
  assert.equal(await destination.getAttribute('href'), route);
  const [response] = await Promise.all([
    page.waitForResponse(response => response.url() === base+route &&
      response.request().isNavigationRequest() && response.request().method() === 'GET'),
    destination.click(),
  ]);
  assert.equal(response.status(), 200);
  await page.waitForURL(base+route);
  return response;
}

async function openAudienceFromAccount(page, base) {
  return openAdminSectionFromAccount(page, base, {
    groupTitle:'Аналитика', linkTitle:'Аудитория', route:'/odmen/audience',
  });
}

module.exports = {openAudienceFromAccount, openAdminSectionFromAccount};
