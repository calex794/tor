"use strict";
const assert = require("node:assert/strict");

module.exports = async function checkManualBookmark(page, device) {
  // Compare the real control with the source NEwBOO 44px touch targets.
  // A save action must look like a button, not an underlined text link.
  const manual = page.locator("[data-reader-bookmark]");
  assert.equal(await page.locator(".reader-save-button").count(), 1);
  assert(await manual.isHidden(), "manual bookmark must not interrupt the text");
  await page.locator("#p-1").click();
  await manual.waitFor({state: "visible"});
  const saveStyle = await manual
    .evaluate((button) => {
      const style = getComputedStyle(button);
      return {
        height: button.getBoundingClientRect().height,
        decoration: style.textDecorationLine,
        display: style.display,
        border: style.borderTopStyle,
        fontWeight: Number(style.fontWeight),
        background: style.backgroundColor,
      };
    });
  assert(saveStyle.height >= 44 && saveStyle.decoration === "none" &&
    saveStyle.display === "inline-flex" && saveStyle.border === "solid" &&
    saveStyle.fontWeight >= 700 && saveStyle.background !== "rgba(0, 0, 0, 0)",
    device + ": save-position button lost original reader styling");
  await page.keyboard.press("Escape");
  assert(await manual.isHidden());
};
