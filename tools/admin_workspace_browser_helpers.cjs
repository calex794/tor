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
  const sectionName = ({'Книги и финансы':'Финансы', 'Инфраструктура и безопасность':'Система'})[groupTitle] || groupTitle;
  const section = nav.getByRole('link', {name:sectionName, exact:true});
  assert.equal(await section.count(), 1);
  assert.ok(await section.isVisible(), 'requested section must be discoverable in the admin workspace');
  async function follow(link, expectedRoute) {
    const [response] = await Promise.all([
      page.waitForResponse(response => response.url() === base+expectedRoute &&
        response.request().isNavigationRequest() && response.request().method() === 'GET'),
      link.click(),
    ]);
    assert.equal(response.status(), 200);
    await page.waitForURL(base+expectedRoute);
    return response;
  }
  const sectionRoute = await section.getAttribute('href');
  const response = await follow(section, sectionRoute);
  if (sectionRoute === route) return response;
  const destination = page.locator('.admin-shell__tabs a[href="'+route+'"]');
  assert.equal(await destination.count(), 1, 'missing tab for '+linkTitle);
  assert.ok(await destination.isVisible(), 'requested tab must be discoverable');
  return follow(destination, route);
}

async function openAudienceFromAccount(page, base) {
  return openAdminSectionFromAccount(page, base, {
    groupTitle:'Аналитика', linkTitle:'Аудитория', route:'/odmen/audience',
  });
}

module.exports = {openAudienceFromAccount, openAdminSectionFromAccount};
