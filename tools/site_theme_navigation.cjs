// ENOT global site theme: actual authenticated PostgreSQL browser navigation.
// Only the reader shell has separate preferences; private CSP stays unchanged.
const assert = require("node:assert/strict");

async function assertSiteTheme(page, theme, label) {
  const state = await page.locator("html").evaluate(node => ({
    theme: node.dataset.torTheme,
    background: getComputedStyle(node).getPropertyValue("--bg-main").trim(),
    scheme: getComputedStyle(node).colorScheme
  }));
  assert.equal(state.theme, theme, label + ": explicit theme lost");
  assert.equal(state.background, theme === "dark" ? "#0b1120" : "#f7f7f8",
    label + ": actual CSS background token changed");
  assert.equal(state.scheme, theme, label + ": OS setting overrode explicit choice");
}

async function chooseSiteTheme(page, base, theme) {
  const response = await page.goto(base + "/", { waitUntil: "load" });
  assert.equal(response.status(), 200);
  const picker = page.locator("[data-tor-appearance]");
  await picker.locator("summary").click();
  await picker.locator('button[data-tor-setting="theme"][data-tor-value="' + theme + '"]').click();
  assert.equal(await page.locator("html").getAttribute("data-tor-theme"), theme);
  const cookies = (await page.context().cookies(base)).filter(c => c.name === "tor-ui-theme-v1");
  assert.deepEqual(cookies.map(c => c.value), theme === "system" ? [] : [theme]);
  await page.keyboard.press("Escape");
}

async function verifySiteThemeNavigation(page, base, label) {
  for (const theme of ["dark", "light"]) {
    await page.emulateMedia({ colorScheme: theme === "dark" ? "light" : "dark" });
    await chooseSiteTheme(page, base, theme);
    for (const route of ["/catalog", "/books/1", "/me/settings", "/me/books",
      "/me/library", "/me/settings/password", "/me", "/notifications"]) {
      const response = await page.goto(base + route, { waitUntil: "load" });
      assert.equal(response.status(), 200, label + ": " + route);
      const csp = response.headers()["content-security-policy"] || "";
      if (route !== "/books/1" && route !== "/notifications") {
        assert(csp.includes("script-src 'none'"), label + ": private CSP weakened at " + route);
      }
      await assertSiteTheme(page, theme, label + " " + route);
    }
    await page.reload({ waitUntil: "load" });
    await assertSiteTheme(page, theme, label + " reload");
  }
  await chooseSiteTheme(page, base, "system");
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto(base + "/me", { waitUntil: "load" });
}

module.exports = { assertSiteTheme, chooseSiteTheme, verifySiteThemeNavigation };
