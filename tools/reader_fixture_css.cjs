"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

// Serve the EXACT two stylesheets used by pages::layout and
// pages::newboo_stylesheet, not reader-only CSS as both URLs.
const siteCss = fs.readFileSync("crates/web/assets/site.css");
const orderedNewbooFiles = [
  "newboo-port.css",
  "newboo-home-carousel.css",
  "newboo-book-detail.css",
  "newboo-comments.css",
  "newboo-support-widget.css",
  "newboo-reader.css",
  "newboo-archive-toc.css",
  "newboo-layer-storefront.css",
  "newboo-cover-picker.css",
  "account-ui.css",
  "author-layers.css",
  "newboo-library.css",
  "tor-appearance.css",
  "tor-auth-dialog.css",
  "admin-reports.css",
  "tor-catalog-v5.css",
  "author-properties.css",
  "reader-surface.css",
  "team-storefront.css",
  "admin-seo.css",
  "chapter-spellcheck.css",
];
// Extract the actual Rust handler's include_str! order, so future changes
// cannot silently turn this Chromium smoke into a stale visual fixture.
const pageSource = fs.readFileSync("crates/web/src/pages.rs", "utf8");
assert(pageSource.includes('include_str!("../assets/newboo-paid-reader.mjs")') &&
  pageSource.includes('include_str!("../assets/newboo-paid-toc.js")'),
  "Real paid-reader asset handler must serve both module sources");
const styleSource = fs.readFileSync("crates/web/src/pages/appearance.rs", "utf8");
assert(pageSource.includes("appearance::newboo_stylesheet().await"),
  "Public CSS handler must delegate to the reviewed appearance module");
const start = styleSource.indexOf("pub async fn newboo_stylesheet()");
const end = styleSource.indexOf("pub async fn appearance_script(", start);
assert(start >= 0 && end > start, "NEwBOO Rust CSS handler missing");
const sourceOrder = [...styleSource.slice(start, end).matchAll(
  /include_str!\("\.\.\/\.\.\/assets\/([^"]+\.css)"\)/g
)].map((match) => match[1]);
assert.deepEqual(sourceOrder, orderedNewbooFiles,
  "Rust pages::newboo_stylesheet CSS list changed: update visual baseline");
const newbooCss = orderedNewbooFiles
  .map((file) => fs.readFileSync(path.join("crates/web/assets", file), "utf8"))
  .join("\n");
module.exports = {siteCss, newbooCss};
