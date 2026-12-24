'use strict';
const assert = require('node:assert/strict');

// Exercise the actual desktop account menu, then the separate admin workspace.
// Uses native popover/details controls, including when JavaScript is disabled.
async function openAudienceFromAccount(page, base) {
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
  const group = nav.locator('details').filter({has:page.locator('summary').getByText('Аналитика',{exact:true})});
  assert.equal(await group.count(), 1);
  await group.locator('summary').click();
  const report = group.getByRole('link', {name:'Аудитория', exact:true});
  assert.ok(await report.isVisible(), 'audience report must be discoverable in the admin workspace');
  await report.click();
  await page.waitForURL(base+'/odmen/audience');
}

module.exports = {openAudienceFromAccount};
