"use strict";
// Test-only real browser protocol witness. Never log URLs, keys or content.
// The synthetic KEK unwrap is performed in Node, not in the browser.
const http = require("node:http");
const fs = require("node:fs");
const { createDecipheriv } = require("node:crypto");
const { chromium } = require("playwright");
const SITE = "http://127.0.0.1:3098";
const S3 = "http://127.0.0.1:9000";
const f = JSON.parse(fs.readFileSync(0, "utf8"));
function need(ok, stage) { if (!ok) throw new Error(stage); }
const hex = s => Buffer.from(s, "hex");

function browserGrant() {
  need(process.env.GITHUB_ACTIONS === "true", "scope");
  const url = new URL(f.url);
  need(f.method === "GET" && url.origin === S3 &&
    !url.username && !url.password && !url.hash &&
    /^\/tor-private-pack-browser-ci\/private\/encrypted-packs\/[0-9a-f-]{36}\.bin$/.test(url.pathname),
    "destination");
  need(url.searchParams.get("X-Amz-SignedHeaders") === "host;range" &&
    f.headers.length === 1 && f.headers[0][0].toLowerCase() === "range" &&
    f.headers[0][1] === f.range, "signature");
  const wrapped = hex(f.wrapped_dek);
  need(wrapped.length === 48, "wrap_size");
  const unwrap = createDecipheriv("aes-256-gcm", Buffer.alloc(32, 61), hex(f.wrap_nonce));
  unwrap.setAAD(hex(f.wrap_aad));
  unwrap.setAuthTag(wrapped.subarray(32));
  const dek = Buffer.concat([unwrap.update(wrapped.subarray(0, 32)), unwrap.final()]);
  need(dek.length === 32, "dek_size");
  const grant = {
    url: f.url, range: f.range, contentRange: f.content_range,
    size: f.size, cipherSha: f.cipher_sha256, plainSha: f.plain_sha256,
    nonce: f.nonce, aad: f.aad, dek: dek.toString("hex")
  };
  dek.fill(0);
  return grant;
}

async function browserRead({grant, test}) {
  const fail = code => { throw new Error(code); };
  const requireValue = (ok, code) => { if (!ok) fail(code); };
  const hex = bytes => Array.from(bytes, b => b.toString(16).padStart(2, "0")).join("");
  const unhex = s => {
    requireValue(/^(?:[0-9a-f]{2})+$/.test(s), "hex");
    return Uint8Array.from(s.match(/../g), v => Number.parseInt(v, 16));
  };
  const digest = async bytes => hex(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));
  let reply;
  try {
    reply = await fetch(grant.url, {
      method: "GET", headers: test === "missing" ? {} : { Range: grant.range },
      mode: "cors", credentials: "omit", redirect: "error", cache: "no-store",
      referrerPolicy: "no-referrer"
    });
  } catch {
    return {stage: "network_denied"};
  }
  if ([400, 403, 416].includes(reply.status)) {
    await reply.body?.cancel();
    return {stage: "provider_denied", status: reply.status};
  }
  try {
    // Content-Range is not a CORS-safelisted response header. It must
    // actually be visible to JavaScript, not just to the network debugger.
    requireValue(reply.status === 206 && !reply.redirected, "partial_status");
    requireValue(reply.headers.get("content-range") === grant.contentRange, "content_range");
    requireValue(reply.headers.get("content-length") === String(grant.size), "content_length");
    requireValue(reply.headers.get("content-encoding") === null, "content_encoding");
    requireValue(Number.isSafeInteger(grant.size) && grant.size >= 17 &&
      grant.size <= 16 * 1024 * 1024, "size_limit");
    const reader = reply.body.getReader();
    const cipher = new Uint8Array(grant.size);
    let offset = 0;
    try {
      while (true) {
        const {done, value} = await reader.read();
        if (done) break;
        requireValue(offset + value.length <= cipher.length, "cipher_bound");
        cipher.set(value, offset);
        offset += value.length;
      }
    } finally {
      await reader.cancel().catch(() => {});
      reader.releaseLock();
    }
    requireValue(offset === cipher.length, "cipher_length");
    requireValue(await digest(cipher) === grant.cipherSha, "cipher_digest");
    const dek = unhex(grant.dek);
    const nonce = unhex(grant.nonce);
    const aad = unhex(grant.aad);
    let compressed;
    try {
      requireValue(dek.length === 32 && nonce.length === 12, "key_geometry");
      const key = await crypto.subtle.importKey("raw", dek, "AES-GCM", false, ["decrypt"]);
      compressed = await crypto.subtle.decrypt(
        {name: "AES-GCM", iv: nonce, additionalData: aad, tagLength: 128}, key, cipher);
    } catch {
      fail("aead");
    } finally {
      dek.fill(0);
    }
    const parts = [];
    let length = 0;
    const raw = new Blob([compressed]).stream().pipeThrough(new DecompressionStream("gzip")).getReader();
    try {
      while (true) {
        const {done, value} = await raw.read();
        if (done) break;
        length += value.length;
        requireValue(length <= 1024 * 1024, "plaintext_bound");
        parts.push(value);
      }
    } finally {
      await raw.cancel().catch(() => {});
      raw.releaseLock();
    }
    const plain = new Uint8Array(await new Blob(parts).arrayBuffer());
    requireValue(await digest(plain) === grant.plainSha, "plain_digest");
    const text = new TextDecoder("utf-8", {fatal: true}).decode(plain);
    return {stage: "verified", text};
  } catch (error) {
    const known = ["partial_status", "content_range", "content_length", "content_encoding",
      "size_limit", "cipher_bound", "cipher_length", "cipher_digest", "hex", "aead",
      "plaintext_bound", "plain_digest"];
    return {stage: known.includes(error.message) ? error.message : "decode_failed"};
  }
}

async function run() {
  const grant = browserGrant();
  const server = http.createServer((req, res) => {
    if (req.method !== "GET" || req.url !== "/") { res.writeHead(404).end(); return; }
    res.writeHead(200, {
      "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store",
      "Content-Security-Policy": "default-src 'none'; connect-src " + S3,
      "Referrer-Policy": "no-referrer"
    }).end("<!doctype html><meta charset=utf-8><title>PACK protocol witness</title>");
  });
  let browser;
  try {
    await new Promise((resolve, reject) => {
      server.once("error", reject);
      server.listen(3098, "127.0.0.1", resolve);
    });
    browser = await chromium.launch({headless: true});
    const context = await browser.newContext({serviceWorkers: "block"});
    const page = await context.newPage();
    let gets = 0, heads = 0, other = false;
    page.on("request", r => {
      const u = new URL(r.url());
      if (u.origin === S3) {
        if (r.method() === "GET") gets++;
        else if (r.method() === "HEAD") heads++;
        else if (r.method() !== "OPTIONS") other = true;
      } else if (u.origin !== SITE) other = true;
    });
    need((await page.goto(SITE)).status() === 200, "shell");
    const positive = await page.evaluate(browserRead, {grant, test: "exact"});
    if (positive.stage !== "verified") {
      console.log("PACK_DIRECT_BROWSER_FAILURE stage=" + positive.stage);
      throw new Error("positive");
    }
    need(positive.text === f.text, "exact_text");
    need(gets === 1 && heads === 0 && !other, "one_direct_get");
    console.log("PACK_DIRECT_BROWSER_EXACT get=1 head=0");

    for (const [test, modified, allowed] of [
      ["missing", grant, ["network_denied", "provider_denied"]],
      ["neighbor", {...grant, range: f.neighbor_range}, ["network_denied", "provider_denied"]],
      ["wrong_range_metadata", {...grant, contentRange: "bytes 0-1/2"}, ["content_range"]],
      ["wrong_cipher_digest", {...grant, cipherSha: "00".repeat(32)}, ["cipher_digest"]],
      ["wrong_dek", {...grant, dek: "00".repeat(32)}, ["aead"]],
      ["wrong_plain_digest", {...grant, plainSha: "00".repeat(32)}, ["plain_digest"]]
    ]) {
      const result = await page.evaluate(browserRead, {grant: modified, test});
      need(allowed.includes(result.stage) && result.text === undefined, "negative_" + test);
      console.log("PACK_DIRECT_BROWSER_DENIED case=" + test);
    }
    need(heads === 0 && !other, "unexpected_network");
    // Raw provider denial is established separately by PACK-DIRECT-01;
    // a CORS-blocked browser response alone cannot establish that property.
    console.log("PACK_DIRECT_BROWSER_PASS");
    await context.close();
  } finally {
    if (browser) await browser.close();
    if (server.listening) await new Promise(resolve => server.close(resolve));
  }
}

run().catch(() => { console.log("PACK_DIRECT_BROWSER_FAILED"); process.exitCode = 1; });
