"use strict";
// Inspect server-rendered links in disposable PostgreSQL browser fixtures.
// No crawling, arbitrary hosts, authentication actions or transaction routes.
const assert = require("node:assert/strict");
const pages = /^\/(?:catalog|books\/[1-9]\d*|reader\/[1-9]\d*|teams(?:\/[a-z0-9_-]+)?|users\/[1-9]\d*)?$/;
const assets = /^\/assets\/[a-zA-Z0-9_/-]+\.(css|js|svg|png|webp)$/;
const admin = /^\/(?:odmen(?:\/security\/traffic)?|me(?:\/library)?)$/;
function target(source, raw, privileged) {
  const url = new URL(raw, source);
  if (url.origin !== new URL(source).origin || url.username || url.password) return null;
  const path = url.pathname;
  if (assets.test(path) && (!url.search || /^\?v=[a-zA-Z0-9_-]+$/.test(url.search))) return path + url.search;
  if (privileged && path === "/odmen/security/traffic" && url.search === "?view=errors") return path + url.search;
  if (url.search) return null;
  return (privileged ? admin : pages).test(path) ? path : null;
}
async function verify(page, privileged = false) {
  const source = new URL(page.url());
  assert(["http://127.0.0.1:3119", "http://127.0.0.1:3098"].includes(source.origin));
  const links = await page.locator("a[href],link[rel=stylesheet],script[src],img[src]").evaluateAll(
    nodes => nodes.map(node => node.href || node.src).filter(Boolean));
  const targets = new Set(links.map(raw => target(source, raw, privileged)).filter(Boolean));
  assert(targets.size > 0, "empty internal-link sample");
  assert(targets.size <= 64, "fixture link budget exceeded");
  for (const path of targets) {
    const ext = assets.exec(path.split("?")[0])?.[1];
    const reply = await page.request.get(source.origin + path, {
      maxRedirects: 0, timeout: 5000,
      headers: { Accept: ext ? "*/*" : "text/html" },
    });
    const trace = [source.pathname, path.split("?")[0], reply.status(), process.env.GITHUB_SHA || "local"].join(" ");
    try {
      assert.equal(reply.status(), 200, trace);

      const mime = reply.headers()["content-type"]?.split(";")[0];
      if (!ext) {
        assert.equal(mime, "text/html", trace);
        assert(!/<(?:title|h1)\b[^>]*>\s*(?:404\b|Страница не найдена)/iu.test(await reply.text()), trace);
      } else {
        const types = { js: ["application/javascript", "text/javascript"], css: ["text/css"],
          svg: ["image/svg+xml"], png: ["image/png"], webp: ["image/webp"] };
        assert(types[ext].includes(mime), trace);
      }
    } catch (error) {
      // Only public synthetic numeric identities and fixed route names.
      // No response text, session, arbitrary profile slug, query or headers.
      if (!privileged && /^\/books\/[1-9]\d*$/.test(source.pathname)) {
        const name = path.split("?")[0];
        const safe = /^\/(?:catalog|teams|(?:books|reader)\/[1-9]\d*)?$/.test(name)
          ? name : (ext ? "/assets/" + ext : "/profile");
        const sha = process.env.GITHUB_SHA || "";
        const revision = /^[0-9a-f]{40}$/.test(sha) ? sha : "local";
        console.error("TOR_LINK_FAILURE", source.pathname, safe, reply.status(), revision);
      }
      throw error;
    } finally { await reply.dispose(); }
  }
}
module.exports = { target, verify };
