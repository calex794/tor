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
      const rect = button.getBoundingClientRect();
      return {
        height: rect.height,
        decoration: style.textDecorationLine,
        display: style.display,
        position: style.position,
        border: style.borderTopStyle,
        fontWeight: Number(style.fontWeight),
        background: style.backgroundColor,
        withinViewport: rect.left >= -1 && rect.top >= -1 &&
          rect.right <= innerWidth + 1 && rect.bottom <= innerHeight + 1,
      };
    });
  // Fixed positioning blockifies inline-flex into flex in Chromium.
  // Keep the touch size and visual checks; additionally prove the floating
  // control is fixed and fully inside the viewport.
  assert(saveStyle.height >= 44 && saveStyle.decoration === "none" &&
    saveStyle.position === "fixed" && saveStyle.display === "flex" &&
    saveStyle.border === "solid" && saveStyle.withinViewport &&
    saveStyle.fontWeight >= 700 && saveStyle.background !== "rgba(0, 0, 0, 0)",
    device + ": invalid floating bookmark styling " + JSON.stringify(saveStyle));
  await page.keyboard.press("Escape");
  assert(await manual.isHidden());
};
