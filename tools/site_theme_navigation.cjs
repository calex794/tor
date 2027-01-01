// ENOT global site theme: actual authenticated PostgreSQL browser navigation.
// GLOBAL-UI-01: only the exact global assets may enter a strict private shell.
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const { createHash } = require("node:crypto");

const asset = name => readFileSync(join(__dirname, "../crates/web/assets", name));
const sha256 = bytes => "sha256-" + createHash("sha256").update(bytes).digest("base64");
const aggregate = asset("tor-appearance.js").toString("utf8");
const boundary = aggregate.indexOf("\n// SEARCH-V2.1.");
assert(boundary > 0 && boundary === aggregate.lastIndexOf("\n// SEARCH-V2.1."));
const privatePins = [sha256(aggregate.slice(0, boundary)),
  sha256(asset("newboo-support-widget.js"))];

function assertGlobalShellCsp(headers, label, priorPins = []) {
  const policy = headers["content-security-policy"] || "";
  const directives = policy.split(";").map(value => value.trim()).filter(Boolean);
  const scripts = directives.filter(value => value.startsWith("script-src "));
  assert.deepEqual(scripts, ["script-src " + [...priorPins, ...privatePins].map(pin => "'" + pin + "'").join(" ")],
    label + ": unrelated script access or missing global pins");
  for (const directive of ["default-src 'none'", "connect-src 'self'", "form-action 'self'",
    "base-uri 'none'", "frame-ancestors 'none'"]) {
    assert(directives.includes(directive), label + ": missing " + directive);
  }
  assert(!directives.some(value => /^script-src-(elem|attr)\s/.test(value)),
    label + ": unexpected script directive override");
}

function assertPrivateShellCsp(headers, label) {
  assertGlobalShellCsp(headers, label);
  assert((headers["cache-control"] || "").includes("no-store"), label + ": missing no-store");
}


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

async function chooseSiteTheme(page, base, theme, route = "/") {
  const response = await page.goto(base + route, { waitUntil: "load" });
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
  const routes = ["/catalog", "/books/1", "/me/settings", "/me/books",
    "/me/library", "/me/settings/password", "/me", "/notifications", "/me/teams", "/mail", "/support"];
  // Catalog and book detail have multiple preexisting CSP modes depending on
  // the active runtime, public visibility and session. Capture each actual
  // policy before changing the preference, then require exact preservation.
  const baseline = new Map();
  for (const route of routes) {
    const response = await page.goto(base + route, { waitUntil: "load" });
    assert.equal(response.status(), 200, label + ": baseline " + route);
    assert.equal(new URL(page.url()).pathname, route, label + ": baseline redirect");
    const headers = response.headers();
    baseline.set(route, headers["content-security-policy"] || "");
    if (route.startsWith("/me") || route === "/notifications") {
      assertPrivateShellCsp(headers, label + " " + route);
      const source = await response.text();
      const pins = [...source.matchAll(/<script[^>]+(?:appearance\.js\?preferences=1|support-widget\.js\?v=)[^>]+integrity="(sha256-[A-Za-z0-9+/=]+)"/g)]
        .map(match => match[1]);
      assert.deepEqual(pins, privatePins, label + ": global script integrity at " + route);
    }
  }
  for (const theme of ["dark", "light"]) {
    await page.emulateMedia({ colorScheme: theme === "dark" ? "light" : "dark" });
    // Change the preference on the formerly script-free account surfaces.
    await chooseSiteTheme(page, base, theme, theme === "dark" ? "/me" : "/me/library");
    for (const route of routes) {
      const response = await page.goto(base + route, { waitUntil: "load" });
      assert.equal(response.status(), 200, label + ": " + route);
      assert.equal(new URL(page.url()).pathname, route, label + ": unexpected redirect");
      const headers = response.headers();
      assert.equal(headers["content-security-policy"] || "", baseline.get(route),
        label + ": CSP changed with theme at " + route);
      assert((headers.vary || "").toLowerCase().split(",").some(v => v.trim() === "cookie"),
        label + ": missing cache separation at " + route);
      if (route.startsWith("/me") || route === "/notifications") {
        assert((headers["cache-control"] || "").includes("no-store"),
          label + ": private cache weakened at " + route);
      }
      // Check the original HTTP response as well as the computed DOM. A
      // successful appearance script must not conceal a missing SSR theme.
      const source = await response.text();
      const root = source.match(/<html\b[^>]*>/i)?.[0] || "";
      assert(root.includes('data-tor-theme="' + theme + '"'),
        label + ": server-rendered theme missing at " + route);
      await assertSiteTheme(page, theme, label + " " + route);
      await page.locator("[data-tor-appearance] summary").waitFor({state:"visible"});
      await page.locator("[data-support-open]").waitFor({state:"visible"});
      assert.equal(await page.locator("[data-support-open]").count(), 1);
      assert.equal(await page.locator("[data-support-panel]").isVisible(), false);
    }
    await page.reload({ waitUntil: "load" });
    await assertSiteTheme(page, theme, label + " reload");
  }
  // Prove the browser actually enforces the pinned CSP, not just its text.
  await page.goto(base + "/me/library", {waitUntil:"load"});
  const blocked = await page.evaluate(async () => {
    const violations = [];
    const record = event => {
      if (event.effectiveDirective.startsWith("script-src")) violations.push(event.blockedURI);
    };
    document.addEventListener("securitypolicyviolation", record);
    const inline = document.createElement("script");
    inline.textContent = "window.__torGlobalUiInlineProbe = true;";
    document.head.append(inline);
    const external = document.createElement("script");
    external.src = "/assets/appearance.js";
    const result = await new Promise(resolve => {
      const timeout = setTimeout(() => resolve("timeout"), 5000);
      external.onload = () => { clearTimeout(timeout); resolve("loaded"); };
      external.onerror = () => { clearTimeout(timeout); resolve("blocked"); };
      document.head.append(external);
    });
    await new Promise(resolve => setTimeout(resolve, 50));
    document.removeEventListener("securitypolicyviolation", record);
    inline.remove();
    external.remove();
    return {result, inlineRan:window.__torGlobalUiInlineProbe === true, violations};
  });
  assert.equal(blocked.result, "blocked", label + ": unpinned same-origin script ran");
  assert.equal(blocked.inlineRan, false, label + ": inline script ran");
  assert(blocked.violations.includes("inline"), label + ": missing CSP inline violation");
  assert(blocked.violations.some(uri => uri.endsWith("/assets/appearance.js")),
    label + ": missing CSP external violation");
  // Real support transport must be lazy and available in both account shells.
  for (const route of ["/me", "/me/library"]) {
    const seen = [];
    const record = request => {
      if (["/support/widget", "/support/messages"].includes(new URL(request.url()).pathname)) {
        seen.push(request.method() + " " + new URL(request.url()).pathname);
      }
    };
    page.on("request", record);
    try {
      const response = await page.goto(base + route, {waitUntil:"load"});
      assert.equal(response.status(), 200);
      const html = await response.text();
      assert(!html.includes('<script src="/assets/appearance.js"></script>'),
        label + ": unrelated aggregate loaded on " + route);
      const trigger = page.locator("[data-support-open]");
      await trigger.waitFor({state:"visible"});
      assert.deepEqual(seen, [], label + ": support preloaded history on " + route);
      const [widget] = await Promise.all([
        page.waitForResponse(r => new URL(r.url()).pathname === "/support/widget"
          && r.request().method() === "GET"),
        trigger.click()
      ]);
      assert.equal(widget.status(), 200);
      await page.waitForFunction(() => !document.querySelector("[data-support-input]").disabled);
      assert.equal(await page.locator("[data-support-panel]").isVisible(), true);
      assert.equal(await trigger.getAttribute("aria-expanded"), "true");
      assert.equal(new URL(page.url()).pathname, route);
      await page.locator("[data-support-close]").click();
      assert.equal(await page.locator("[data-support-panel]").isVisible(), false);
      assert.equal(await trigger.getAttribute("aria-expanded"), "false");
      assert.equal(seen.filter(r => r === "GET /support/widget").length, 1);
    } finally { page.off("request", record); }
  }
  await chooseSiteTheme(page, base, "system");
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto(base + "/me", { waitUntil: "load" });
  const fallback = await page.locator("html").evaluate(node => ({
    theme: node.dataset.torTheme,
    background: getComputedStyle(node).getPropertyValue("--bg-main").trim()
  }));
  assert(!fallback.theme || fallback.theme === "system", label + ": manual theme did not reset");
  assert.equal(fallback.background, "#f7f7f8", label + ": system fallback not restored");
}

module.exports = { assertSiteTheme, chooseSiteTheme, verifySiteThemeNavigation, assertPrivateShellCsp, assertGlobalShellCsp };
