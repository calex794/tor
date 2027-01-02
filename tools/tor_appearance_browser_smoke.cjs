const { manualVisualReviewEnabled } = require('./manual_visual_review.cjs');
// UI-01: exercise real server-rendered pages and appearance controls in Chromium.
// Read-only presentation tests: never write a user account or open paid content.
const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const base = "http://127.0.0.1:3099";
const out = process.env.TOR_SCREENSHOT_DIR;
if (out) fs.mkdirSync(out, { recursive: true });

async function noOverflow(page, label) {
  const box = await page.evaluate(() => ({
    root: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
    viewport: document.documentElement.clientWidth
  }));
  assert(box.root <= box.viewport + 1 && box.body <= box.viewport + 1,
    label + ": horizontal overflow " + JSON.stringify(box));
}

async function open(page, pathname) {
  const response = await page.goto(base + pathname, { waitUntil: "networkidle" });
  assert(response && response.status() === 200, pathname + ": HTTP 200 required");
}

async function select(page, setting, value) {
  const picker = page.locator("[data-tor-appearance]");
  if ((await picker.getAttribute("open")) === null) {
    await picker.locator("summary").click();
  }
  const button = picker.locator('button[data-tor-setting="' + setting +
    '"][data-tor-value="' + value + '"]');
  await button.click();
  assert.equal(await button.getAttribute("aria-pressed"), "true");
  assert.equal(await page.locator("html").getAttribute("data-tor-" + setting), value);
}

// Screenshots must show the book, not the appearance overlay. Use the same
// Escape behavior that keyboard users rely on before capturing visual QA.
async function closeAppearancePicker(page, label) {
  const picker = page.locator("[data-tor-appearance]");
  if ((await picker.getAttribute("open")) !== null) {
    await page.keyboard.press("Escape");
  }
  assert.equal(await picker.getAttribute("open"), null,
    label + ": appearance overlay still obscures page content");
}

// The shared skip link was underneath the header, with light ink on a
// white background in dark mode. Check actual hit testing and paint colors.
async function reviewSkipLink(page, label, keyboard = false) {
  const result = await page.evaluate(keyboard => {
    const link = document.querySelector("body > a.skip-link[href='#main']");
    if (!link || !document.querySelector("main#main")) return { missing: true };
    const previous = document.activeElement;
    if (!keyboard) link.focus({ preventScroll: true });
    try {
      const rect = link.getBoundingClientRect();
      const css = getComputedStyle(link);
      const luminance = value => {
        if (!/^rgb\(\d+, \d+, \d+\)$/.test(value)) return NaN;
        const [r, g, b] = value.match(/\d+/g).map(v => {
          const s = Number(v) / 255;
          return s <= .04045 ? s / 12.92 : ((s + .055) / 1.055) ** 2.4;
        });
        return .2126 * r + .7152 * g + .0722 * b;
      };
      const ink = luminance(css.color), paper = luminance(css.backgroundColor);
      return {
        focused: document.activeElement === link && !!link.textContent.trim(),
        visible: rect.left >= 0 && rect.top >= 0 && rect.right <= innerWidth &&
          rect.bottom <= innerHeight && rect.height > 0 && rect.width > 0 &&
          document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2) === link,
        contrast: (Math.max(ink, paper) + .05) / (Math.min(ink, paper) + .05),
        ring: css.outlineStyle !== "none" && parseFloat(css.outlineWidth) >= 2
      };
    } finally {
      if (!keyboard) {
        link.blur();
        previous?.focus({ preventScroll: true });
      }
    }
  }, keyboard);
  assert(result.focused && result.visible && result.contrast >= 4.5 && (!keyboard || result.ring),
    label + ": skip link " + JSON.stringify(result));
}

async function keyboardEntry(page, width) {
  await page.keyboard.press("Tab");
  await reviewSkipLink(page, "home-" + width, true);
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => location.hash === "#main", null, { timeout: 3000 });
  await page.keyboard.press("Tab");
  assert(await page.evaluate(() => !!document.activeElement?.closest("main#main")),
    width + ": keyboard focus did not skip navigation");
  console.log("TOR_UI_KEYBOARD home-" + width + " PASS");
}

// UI-03/04: use the existing server and browser session, not a second fixture.
// Capture the actual first viewport; full-page evidence is already collected
// by the original smoke test. Keep presentation changes out of book links.
async function reviewMatrix(page, width, surface, setting, modes, restore) {
  const links = () => page.locator("main a[href^='/books/']").evaluateAll(
    nodes => nodes.map(node => node.getAttribute("href")).sort());
  const baseline = await links();
  assert(baseline.length > 0, surface + ": missing book links");
  for (const mode of modes) {
    await select(page, setting, mode);
    for (const theme of ["light", "dark"]) {
      await select(page, "theme", theme);
      const label = surface + "-" + mode + "-" + theme + "-" + width;
      await closeAppearancePicker(page, label);
      await noOverflow(page, label);
      await reviewSkipLink(page, label);
      assert.deepEqual(await links(), baseline, label + ": presentation changed destinations");
      assert.equal(await page.locator("main#main").count(), 1, label + ": main landmark");
      assert.equal(await page.locator("main h1").count(), 1, label + ": page title");
      const duplicates = await page.evaluate(() => {
        const seen = new Set(), duplicate = new Set();
        for (const node of document.querySelectorAll("[id]")) {
          if (!node.id) continue;
          if (seen.has(node.id)) duplicate.add(node.id);
          seen.add(node.id);
        }
        return [...duplicate].sort();
      });
      assert.deepEqual(duplicates, [], label + ": duplicate rendered IDs");
      if (out) {
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, "tor-ui-matrix-" + label + ".png");
        if (manualVisualReviewEnabled()) await page.screenshot({
          path: path.join(out, "tor-ui-matrix-" + label + ".png"),
          fullPage: false, animations: "disabled"
        });
      }
      console.log("TOR_UI_MATRIX " + label + " PASS");
    }
  }
  await select(page, setting, restore.mode);
  await select(page, "theme", restore.theme);
  await closeAppearancePicker(page, surface + " restore");
}

(async () => {
  const browser = await chromium.launch({ headless: true });
  try {
    for (const width of [320, 390, 768, 1440]) {
      const page = await browser.newPage({
        viewport: { width, height: 900 }, deviceScaleFactor: 1, colorScheme: "dark"
      });
      await open(page, "/");
      await keyboardEntry(page, width);
      await open(page, "/");
      const picker = page.locator("[data-tor-appearance]");
      assert(await picker.isVisible(), width + ": switcher missing");
      assert.equal(await page.locator("html").getAttribute("data-tor-theme"), "system");
      assert.equal((await page.context().cookies(base))
        .filter(c => c.name === "tor-ui-theme-v1").length, 0,
      width + ": anonymous system theme must not create a cookie");
      assert((await page.locator("a[href^='/books/']").count()) > 0,
        width + ": no real demo book links");
      const before = await page.locator("a[href^='/books/']")
        .evaluateAll(nodes => nodes.map(a => a.getAttribute("href")));
      await select(page, "theme", "light");
      assert.deepEqual((await page.context().cookies(base))
        .filter(c => c.name === "tor-ui-theme-v1").map(c => c.value),
      ["light"], width + ": explicit light theme must persist in validated cookie");
      await select(page, "style", "minimal");
      assert.deepEqual((await page.context().cookies(base))
        .filter(c => c.name === "tor-ui-style-v1").map(c => c.value),
      ["minimal"], width + ": public picker must persist style for SSR book");
      await select(page, "density", "compact");
      assert.equal(await page.locator("html").evaluate(el =>
        getComputedStyle(el).getPropertyValue("--bg-main").trim()), "#f7f7f8",
      width + ": explicit light must override OS dark");
      const after = await page.locator("a[href^='/books/']")
        .evaluateAll(nodes => nodes.map(a => a.getAttribute("href")));
      assert.deepEqual(after, before, width + ": changing presentation changed book links");
      await noOverflow(page, width + ": home minimal");
      if (out && (width === 390 || width === 1440)) {
        await closeAppearancePicker(page, width + ": home screenshot");
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, "tor-ui-minimal-" + width + ".png");
        if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(out, "tor-ui-minimal-" + width + ".png"),
          fullPage: true });
      }
      await reviewMatrix(page, width, "home", "style", ["showcase", "library", "minimal"],
        { mode: "minimal", theme: "light" });
      await page.reload({ waitUntil: "networkidle" });
      assert.equal(await page.locator("html").getAttribute("data-tor-style"), "minimal",
        width + ": appearance not restored after reload");
      await open(page, "/catalog");
      assert.equal(await page.locator("#catalog-title").count(), 1,
        width + ": compact catalog must keep one semantic H1");
      // The demo catalogue fixture intentionally has no PostgreSQL search form.
      // Full GET-search is asserted by the Rust/HTTP contract and Node template test.
      const search = page.locator(".catalog-filters__search input[name='q']");
      const catalogCard = await page.locator(".catalog-grid .book-mini-card__link").first()
        .boundingBox();
      assert(catalogCard && catalogCard.y < 810,
        width + ": decorative catalog chrome delays books below the useful viewport");
      if (await search.count()) {
        const catalogSearch = await search.boundingBox();
        assert(catalogSearch && catalogSearch.y < catalogCard.y,
          width + ": catalog results must follow actual search");
      }
      const catalogBefore = await page.locator(".catalog-grid a[href^='/books/']")
        .evaluateAll(nodes => nodes.map(a => a.getAttribute("href")));
      assert(catalogBefore.length > 0, width + ": catalog missing books");
      await select(page, "catalog", "list");
      assert.equal(await page.locator(".catalog-grid .book-mini-card__link").first()
        .evaluate(el => getComputedStyle(el).display), "grid",
      width + ": list layout not applied");
      assert.deepEqual(await page.locator(".catalog-grid a[href^='/books/']")
        .evaluateAll(nodes => nodes.map(a => a.getAttribute("href"))),
      catalogBefore, width + ": catalog layout changed book destinations");
      await noOverflow(page, width + ": catalog list");
      await select(page, "theme", "dark");
      assert.deepEqual((await page.context().cookies(base))
        .filter(c => c.name === "tor-ui-theme-v1").map(c => c.value),
      ["dark"], width + ": explicit dark theme must replace the cookie");
      assert.equal(await page.locator("html").evaluate(el =>
        getComputedStyle(el).getPropertyValue("--bg-main").trim()), "#0b1120",
      width + ": explicit dark did not apply");
      await page.keyboard.press("Escape");
      assert((await page.locator("[data-tor-appearance]").getAttribute("open")) === null,
        width + ": Escape must close picker");
      if (out && (width === 390 || width === 1440)) {
        await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, "tor-ui-catalog-" + width + ".png");
        if (manualVisualReviewEnabled()) await page.screenshot({ path: path.join(out, "tor-ui-catalog-" + width + ".png"),
          fullPage: true });
      }
      await select(page, "theme", "system");
      assert.equal((await page.context().cookies(base))
        .filter(c => c.name === "tor-ui-theme-v1").length, 0,
      width + ": restoring system theme must clear appearance cookie");

      await reviewMatrix(page, width, "catalog", "catalog", ["grid", "covers", "list"],
        { mode: "list", theme: "system" });

      // BOOK-V14: one canonical book layout, independent of global style.
      // Preserve every server-owned action/link when switching the composition.
      const detailHref = catalogBefore.find(href => /^\/books\/\d+(?:[/?#]|$)/.test(href));
      assert(detailHref, width + ": demo catalog must offer a real book detail");
      await open(page, detailHref);
      assert.equal(await page.locator(".book-detail-page .book-hero-card__title").count(), 1,
        width + ": book title absent");
      assert.equal(await page.locator(".book-hero-card__cover-col").count(), 1,
        width + ": book cover slot absent");
      assert((await page.locator(".book-hero-actions a, .book-hero-actions button").count()) > 0,
        width + ": book primary action absent");
      const detailLinks = await page.locator(".book-detail-page a[href]")
        .evaluateAll(nodes => nodes.map(node => node.getAttribute("href")));
      const compositions = [];
      for (const style of ["showcase", "library", "minimal"]) {
        // Global style is configured on the catalog, not on the canonical book.
        await open(page, "/catalog");
        await select(page, "style", style);
        await open(page, detailHref);
        // A real first-screen capture must not have the appearance menu covering
        // the book. The earlier CI screenshots accidentally kept it open.
        await page.keyboard.press("Escape");
        assert.equal(await page.locator("[data-tor-appearance]").getAttribute("open"), null,
          width + "/" + style + ": appearance picker obscures the book");
        const heading = await page.locator(".book-hero-card__title").boundingBox();
        const primary = await page.locator(".book-hero-actions a, .book-hero-actions button")
          .first().boundingBox();
        assert(heading && heading.y >= 0 && heading.y < 900,
          width + "/" + style + ": the book title is below the first screen");
        assert(primary && primary.y >= 0 && primary.y < 900,
          width + "/" + style + ": primary action is below the first screen");
        assert.deepEqual(await page.locator(".book-detail-page a[href]")
          .evaluateAll(nodes => nodes.map(node => node.getAttribute("href"))),
        detailLinks, width + "/" + style + ": appearance changed book or action links");
        const composition = await page.locator(".book-hero-card").evaluate(node => {
          const css = getComputedStyle(node);
          return [css.gridTemplateAreas, css.gridTemplateColumns,
            css.borderTopWidth, css.borderTopLeftRadius].join("|");
        });
        compositions.push(composition);
        await noOverflow(page, width + ": book " + style);
        if (out && (width === 390 || width === 1440)) {
          await closeAppearancePicker(page, width + "/" + style + ": book screenshot");
          await require('./ui_shell_audit.cjs').measureRegisteredCapture(page, "tor-ui-book-" + style + "-" + width + ".png");
          if (manualVisualReviewEnabled()) await page.screenshot({
            path: path.join(out, "tor-ui-book-" + style + "-" + width + ".png"),
            fullPage: true
          });
        }
      }
      assert.equal(new Set(compositions).size, 1,
        width + ": v14 book layout must remain the same for every site style");
      const searchBox = await page.locator(".book-v14-header-search").boundingBox();
      assert(searchBox && searchBox.width > 0, width + ": canonical header search missing");
      assert.equal(await page.locator(".book-v14-header-search").getAttribute("action"), "/catalog");
      assert.equal(await page.locator(".book-v14-footer__grid > *").count(), 3);
      const globalShell = await page.locator("body").getAttribute("data-tor-global-ui") !== null;
      const themeMenu = page.locator(".book-v14-theme");
      if (globalShell) {
        assert(await page.locator("[data-tor-appearance] summary").isVisible(),
          width + ": common picker missing on book");
        assert(!(await themeMenu.isVisible()), width + ": duplicate theme control");
        await page.locator("[data-support-open]").waitFor({state:"visible"});
        for (const value of ["light", "dark", "system"]) {
          await select(page, "theme", value);
          await closeAppearancePicker(page, width + ": global book picker");
          assert.equal(await page.locator("html").getAttribute("data-tor-theme"), value);
          const box = await page.locator(".book-v14-header-search").boundingBox();
          assert(box && Math.abs(box.x - searchBox.x) < 1 && Math.abs(box.width - searchBox.width) < 1,
            width + ": search moved when changing theme");
          await noOverflow(page, width + ": global book theme " + value);
        }
      } else {
        // Demo and non-enhanced shells retain the native theme fallback.
        assert(!(await page.locator("[data-tor-appearance]").isVisible()),
          width + ": global layout picker must not cover the canonical book");
        const themeMenu = page.locator(".book-v14-theme");
        assert(await themeMenu.locator("summary").isVisible(), width + ": native theme control missing");
        for (const [label, value] of [["Светлая", "light"], ["Тёмная", "dark"], ["Системная", "system"]]) {
          await themeMenu.locator("summary").click();
          await themeMenu.getByRole("link", { name: label, exact: true }).click();
          await page.waitForURL(base + detailHref);
          assert.equal(await page.locator("html").getAttribute("data-tor-theme"), value,
            width + ": native theme did not persist across reload");
          const box = await page.locator(".book-v14-header-search").boundingBox();
          assert(box && Math.abs(box.x - searchBox.x) < 1 && Math.abs(box.width - searchBox.width) < 1,
            width + ": search moved when changing theme");
          await noOverflow(page, width + ": native book theme " + value);
        }
      }
      await page.close();
    }

    const context = await browser.newContext({ viewport: { width: 768, height: 900 } });
    const first = await context.newPage();
    const second = await context.newPage();
    await open(first, "/");
    await open(second, "/catalog");
    await select(first, "theme", "dark");
    await second.waitForFunction(() => document.documentElement.dataset.torTheme === "dark");
    await context.close();

    const noJs = await browser.newContext({ javaScriptEnabled: false,
      viewport: { width: 390, height: 844 } });
    const page = await noJs.newPage();
    await open(page, "/catalog");
    assert(!(await page.locator("[data-tor-appearance]").isVisible()),
      "No-JavaScript fallback must hide nonfunctional picker");
    assert((await page.locator(".catalog-grid a[href^='/books/']").count()) > 0,
      "No-JavaScript fallback must keep the real catalog");
    await noOverflow(page, "No-JavaScript catalog");
    await noJs.close();
    console.log("UI-01 Chromium PASS: 320/390/768/1440, preferences, OS override, links, no JS");
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error.stack || error); process.exitCode = 1; });
