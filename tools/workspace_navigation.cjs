// Exercise the real responsive account menu, never bypass it with a direct URL.
const assert = require('node:assert/strict');

async function openAccountNavigation(page) {
  const sidebar = page.locator('.account-sidebar');
  const nav = sidebar.locator('.dashboard-nav');
  assert.equal(await sidebar.count(), 1);
  const label = sidebar.locator('label[for="account-workspace-nav-toggle"]');
  if (page.viewportSize().width <= 800) {
    assert.ok(await label.isVisible(), 'mobile account menu control missing');
    if (!(await nav.isVisible())) await label.click();
    assert.ok(await sidebar.locator('#account-workspace-nav-toggle').isChecked());
  }
  assert.ok(await nav.isVisible(), 'account links must be accessible');
  return nav;
}

async function closeAccountNavigation(page) {
  if (page.viewportSize().width > 800) return;
  const sidebar = page.locator('.account-sidebar');
  const toggle = sidebar.locator('#account-workspace-nav-toggle');
  if (await toggle.isChecked()) {
    await sidebar.locator('label[for="account-workspace-nav-toggle"]').click();
  }
  assert.ok(await sidebar.locator('.dashboard-nav').isHidden());
}

module.exports = { openAccountNavigation, closeAccountNavigation };
