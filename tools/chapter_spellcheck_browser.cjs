"use strict";
// Real authenticated chapter page; no bypassCSP, no worker mocks or fake dictionary.
const assert = require("node:assert/strict");

async function checked(page, count) {
  await page.waitForFunction(expected => {
    const status = document.querySelector("[data-spell-status]");
    return status?.textContent === (expected ? "Возможных ошибок: " + expected : "Ошибок не обнаружено");
  }, count, {timeout: 30000});
}

async function inspectChapterSpellcheck(page, viewport) {
  const field = page.locator('.author-chapter-editor textarea[name="body"]');
  const original = await field.inputValue();
  const status = page.locator("[data-spell-status]");
  const panel = page.locator(".chapter-spell-panel");
  const mark = page.locator(".chapter-spell-mirror mark");
  const toggle = page.getByLabel("Проверка орфографии", {exact: true});
  await status.waitFor({state:"visible"});
  const script = page.locator("script[data-spell-worker][data-spell-account]");
  const workerUrl = new URL(await script.getAttribute("data-spell-worker"), page.url());
  const worker = await page.request.get(workerUrl.href);
  assert.equal(worker.status(), 200);
  assert.equal(worker.headers()["content-security-policy"],
    "default-src 'none'; script-src 'none'; connect-src 'none'; worker-src 'none'");
  assert(worker.headers()["cache-control"].includes("immutable"));
  await worker.dispose();

  const requests = [];
  const onRequest = request => {
    if (request.url() !== workerUrl.href) requests.push(request.method());
  };
  page.on("request", onRequest);
  try {
    await field.fill("Она професионально ответила.");
    await checked(page, 1);
    assert.equal(await mark.count(), 1);
    assert.equal(await mark.innerText(), "професионально");
    const style = await mark.evaluate(node => {
      const css = getComputedStyle(node);
      return [css.textDecorationStyle, css.textDecorationLine];
    });
    assert.deepEqual(style, ["wavy", "underline"]);
    assert.equal(await page.locator(".chapter-spell-mirror").getAttribute("aria-hidden"), "true");
    await field.scrollIntoViewIfNeeded();
    if (viewport === "desktop") {
      const rect = await mark.boundingBox();
      assert(rect && rect.width > 0 && rect.height > 0);
      const x = rect.x + rect.width / 2, y = rect.y + rect.height / 2;
      await page.mouse.move(x, y);
      await panel.getByRole("button", {name:"профессионально",exact:true}).waitFor();
      assert.equal(await panel.locator("button").first().innerText(), "профессионально");
      await page.mouse.click(x, y, {button:"right"});
      assert.equal(await field.inputValue(), "Она профессионально ответила.");
      await checked(page, 0);
      await field.press("Control+z");
      assert.equal(await field.inputValue(), "Она професионально ответила.");
      await checked(page, 1);
      // A context menu on a correct word must not change any text.
      const nativeMenu = await field.evaluate(node => {
        const rect = node.getBoundingClientRect();
        const event = new MouseEvent("contextmenu", {
          bubbles:true, cancelable:true, button:2,
          clientX:rect.right-25, clientY:rect.bottom-25,
        });
        return node.dispatchEvent(event);
      });
      assert(nativeMenu, "ordinary context menu was suppressed");
    } else {
      await field.evaluate(node => { node.focus(); node.setSelectionRange(6, 6); });
      await page.getByRole("button", {name:"Слово под курсором",exact:true}).click();
      await panel.getByRole("button", {name:"профессионально",exact:true}).waitFor();
      // The toolbar may be below the textarea. A document scroll must not
      // close the explicit correction panel or place it outside the viewport.
      await page.evaluate(() => window.scrollBy(0, 40));
      await panel.getByRole("button", {name:"профессионально",exact:true}).waitFor();
      assert(await panel.evaluate(node => {
        const rect = node.getBoundingClientRect();
        return rect.top >= 0 && rect.bottom <= innerHeight + 1 &&
          rect.left >= 0 && rect.right <= innerWidth + 1;
      }), "explicit correction panel escaped viewport");
      await panel.getByRole("button", {name:"профессионально",exact:true}).click();
      assert.equal(await field.inputValue(), "Она профессионально ответила.");
      await checked(page, 0);
    }

    // Stale suggestions cannot rewrite an edited range. Only explicit personal
    // additions are persisted, never the chapter text or detected errors.
    await field.fill("Цзянхэн");
    await checked(page, 1);
    await field.evaluate(node => { node.focus(); node.setSelectionRange(3,3); });
    await page.getByRole("button", {name:"Слово под курсором",exact:true}).click();
    await panel.getByRole("button", {name:"Добавить в словарь",exact:true}).waitFor();
    await panel.getByRole("button", {name:"Добавить в словарь",exact:true}).click();
    await checked(page, 0);
    const key = "tor.spell.ru.v1." + await script.getAttribute("data-spell-account");
    assert.deepEqual(await page.evaluate(key => JSON.parse(localStorage.getItem(key)), key), ["цзянхэн"]);
    await page.getByRole("button", {name:"Словарь: 1",exact:true}).click();
    await panel.getByRole("button", {name:"Удалить: цзянхэн",exact:true}).click();
    await checked(page, 1);
    await field.fill("професионально");
    await checked(page, 1);
    await field.evaluate(node => { node.focus(); node.setSelectionRange(3,3); });
    await page.getByRole("button", {name:"Слово под курсором",exact:true}).click();
    await field.fill("профессионально");
    await checked(page, 0);
    assert.equal(await field.inputValue(), "профессионально");
    assert.equal(await panel.isVisible(), false);
    await field.fill("Он прочитал книгу. ".repeat(2500).slice(0, 49990) + " прафесия");
    await page.waitForFunction(() => {
      const value = document.querySelector("[data-spell-status]")?.textContent;
      return value?.startsWith("Возможных ошибок:") || value === "Ошибок не обнаружено";
    }, null, {timeout:30000});
    assert.equal((await field.inputValue()).length <= 50000, true);
    assert.deepEqual(requests, [], "checking and correction must not send chapter data over network");
  } finally {
    page.off("request", onRequest);
    await toggle.uncheck();
    await field.fill(original);
    assert.equal(await field.inputValue(), original);
    assert.equal(await mark.count(), 0);
    assert.equal(await status.innerText(), "Проверка выключена");
    await toggle.check();
  }
}

module.exports = {inspectChapterSpellcheck};
