"use strict";
// PACK-DIRECT-03: real cross-origin MinIO GET in Chromium; never a live TOR route.
// The stdin fixture contains one synthetic member's capability and DEK only.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const { chromium } = require("playwright");
const { createDecipheriv } = require("node:crypto");

const SITE = "http://127.0.0.1:3098";
const S3 = "http://127.0.0.1:9000";
const raw = JSON.parse(fs.readFileSync(0, "utf8"));
let stage = "fixture";

function mark(name) {
  stage = name;
  console.log("PACK_DIRECT_BROWSER_STAGE " + name);
}

// Normalize both disposable fixtures before handing anything to Chromium.
function normalize(input) {
  assert(input.mode === "catalog" || input.mode === "synthetic");
  if (input.mode === "catalog") return input;
  const u = new URL(input.url);
  assert(input.method === "GET" && u.origin === S3 &&
    !u.username && !u.password && !u.hash &&
    /^\/tor-private-pack-browser-ci\/private\/encrypted-packs\/[0-9a-f-]{36}\.bin$/.test(u.pathname));
  assert(input.headers.length === 1 &&
    input.headers[0][0].toLowerCase() === "range" &&
    input.headers[0][1] === input.range);
  const hex = (value, size) => {
    assert(typeof value === "string" && /^(?:[0-9a-f]{2})+$/.test(value));
    const bytes = Buffer.from(value, "hex");
    if (size !== undefined) assert(bytes.length === size);
    return bytes;
  };
  // Only this synthetic fixture uses the fixed test KEK. Never pass it,
  // wrapped DEK or storage credentials to the browser.
  const wrapped = hex(input.wrapped_dek, 48);
  const kek = Buffer.alloc(32, 61);
  let dek;
  try {
    const unwrap = createDecipheriv("aes-256-gcm", kek, hex(input.wrap_nonce, 12));
    unwrap.setAAD(hex(input.wrap_aad));
    unwrap.setAuthTag(wrapped.subarray(32));
    dek = Buffer.concat([unwrap.update(wrapped.subarray(0, 32)), unwrap.final()]);
    assert(dek.length === 32);
    return {
      mode: input.mode, url: input.url, path: u.pathname,
      range: input.range, neighbor_range: input.neighbor_range,
      content_range: input.content_range, size: input.size,
      chapter: input.chapter, version: input.version, object: input.object,
      plaintext_sha256: input.plain_sha256, expected_text: input.text,
      content: {
        cipher: "AES-256-GCM", codec: "gzip",
        object_sha256: input.cipher_sha256,
        aad_b64u: hex(input.aad).toString("base64url"),
        nonce_b64u: hex(input.nonce, 12).toString("base64url"),
        dek_b64u: dek.toString("base64url")
      }
    };
  } finally {
    kek.fill(0);
    if (dek) dek.fill(0);
  }
}

function fixtureValid(f) {
  const u = new URL(f.url);
  assert(u.origin === S3 && u.pathname === f.path && !u.username && !u.password && !u.hash);
  assert(typeof f.expected_text === "string" && f.expected_text.length > 0);
  assert(/^bytes=\d+-\d+$/.test(f.neighbor_range) && f.neighbor_range !== f.range);
  assert(/^\/[a-z0-9-]+\/private\/encrypted-packs\/[a-f0-9-]+\.bin$/.test(u.pathname));
  assert(u.searchParams.get("X-Amz-SignedHeaders") === "host;range");
  assert(/^[1-9]\d*$/.test(f.chapter) && /^[1-9]\d*$/.test(f.version));
  assert(/^[a-f0-9-]{36}$/.test(f.object));
  const m = /^bytes=(\d+)-(\d+)$/.exec(f.range);
  const c = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(f.content_range);
  assert(m && c && m[1] === c[1] && m[2] === c[2]);
  const start = Number(m[1]), end = Number(m[2]), total = Number(c[3]);
  assert([start, end, total, f.size].every(Number.isSafeInteger));
  assert(start > 0 && end >= start && end < total && end - start + 1 === f.size);
  assert(f.size >= 17 && f.size <= 262144);
  assert(/^[a-f0-9]{64}$/.test(f.content.object_sha256));
  assert(/^[a-f0-9]{64}$/.test(f.plaintext_sha256));
  assert(f.content.cipher === "AES-256-GCM" && f.content.codec === "gzip");
  assert(!("ciphertext_url" in f.content));
}

async function run() {
  const f = normalize(raw);
  fixtureValid(f);
  // This is the already configured MinIO CI CORS origin. No proxy, route
  // interception, CORS override, extra permissions, cookies or real chapters.
  const server = http.createServer((req, res) => {
    if (req.method !== "GET" || req.url !== "/") { res.writeHead(404).end(); return; }
    res.writeHead(200, {
      "Content-Type": "text/html; charset=utf-8",
      "Cache-Control": "no-store",
      "Content-Security-Policy": "default-src 'none'; connect-src " + S3,
      "Referrer-Policy": "no-referrer",
    });
    res.end("<!doctype html><meta charset=utf-8><title>PACK test</title>");
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(3098, "127.0.0.1", resolve);
  });
  let browser;
  try {
    mark("chromium");
    browser = await chromium.launch({headless: true});
    const context = await browser.newContext({serviceWorkers: "block"});
    const page = await context.newPage();
    assert((await page.goto(SITE)).status() === 200);
    let externalGets = 0, wrong = false;
    page.on("request", r => {
      const u = new URL(r.url());
      if (u.origin === SITE) return;
      if (u.origin !== S3 || u.pathname !== f.path) wrong = true;
      if (r.method() === "GET") externalGets++;
      else if (r.method() !== "OPTIONS") wrong = true;
    });

    mark("exact_get_and_decode");
    const [receipt, result] = await Promise.all([
      page.waitForResponse(r => r.url() === f.url && r.request().method() === "GET",
        {timeout: 20000}),
      page.evaluate(async fixture => {
        const check = (v, name) => { if (!v) throw new Error(name); };
        const b64 = s => Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")),
          c => c.charCodeAt(0));
        const digest = async bytes => Array.from(
          new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)),
          b => b.toString(16).padStart(2, "0")).join("");
        async function bounded(stream, limit) {
          check(stream, "missing stream");
          const reader = stream.getReader();
          const out = new Uint8Array(limit);
          let offset = 0;
          try {
            for (;;) {
              const {done, value} = await reader.read();
              if (done) return out.slice(0, offset);
              check(offset + value.length <= limit, "body limit");
              out.set(value, offset);
              offset += value.length;
            }
          } finally {
            await reader.cancel().catch(() => {});
            reader.releaseLock();
          }
        }
        async function verifyResponse(response, meta) {
          check(response.status === 206, "206 required");
          check(response.headers.get("content-range") === meta.content_range, "range mismatch");
          check(response.headers.get("content-length") === String(meta.size), "length mismatch");
          check(response.headers.get("content-encoding") === null, "encoded response");
          const bytes = await bounded(response.body, meta.size);
          check(bytes.length === meta.size, "body length");
          return bytes;
        }
        async function decode(bytes, meta) {
          const content = meta.content;
          check(await digest(bytes) === content.object_sha256, "cipher digest");
          const aad = b64(content.aad_b64u);
          const expectedAad = ["tor.encrypted.chapter.v1", meta.chapter, meta.version,
            meta.object, meta.plaintext_sha256, ""].join("\n");
          check(new TextDecoder("utf-8", {fatal:true}).decode(aad) === expectedAad, "edition AAD");
          const key = b64(content.dek_b64u), nonce = b64(content.nonce_b64u);
          check(key.length === 32 && nonce.length === 12, "key shape");
          const cryptoKey = await crypto.subtle.importKey("raw", key, "AES-GCM", false, ["decrypt"]);
          key.fill(0);
          const gz = await crypto.subtle.decrypt(
            {name:"AES-GCM", iv:nonce, additionalData:aad, tagLength:128}, cryptoKey, bytes);
          const stream = new Blob([gz]).stream().pipeThrough(new DecompressionStream("gzip"));
          const plain = await bounded(stream, 200000);
          check(await digest(plain) === meta.plaintext_sha256, "plaintext digest");
          const text = new TextDecoder("utf-8", {fatal:true}).decode(plain);
          check(text.length > 0 && [...text].length <= 50000, "text bounds");
          return text;
        }
        async function rejects(work) {
          try { await work(); } catch { return; }
          throw new Error("negative control accepted");
        }
        const fetchOptions = {method:"GET", mode:"cors", credentials:"omit",
          cache:"no-store", redirect:"error", referrerPolicy:"no-referrer",
          signal:AbortSignal.timeout(15000), headers:{Range:fixture.range}};
        const response = await fetch(fixture.url, fetchOptions);
        const bytes = await verifyResponse(response, fixture);
        check(await decode(bytes, fixture) === fixture.expected_text, "wrong chapter");
        // Exercise the same verification on malformed responses, with the
        // real downloaded ciphertext. These controls are not provider I/O.
        const h = {"Content-Range":fixture.content_range, "Content-Length":String(fixture.size)};
        for (const [status, headers, body] of [
          [200,h,bytes],
          [206,{"Content-Length":String(fixture.size)},bytes],
          [206,{...h,"Content-Range":"bytes 0-0/1"},bytes],
          [206,{...h,"Content-Length":String(fixture.size+1)},bytes],
          [206,{...h,"Content-Encoding":"gzip"},bytes],
          [206,h,bytes.slice(0,-1)],
          [206,h,new Uint8Array(fixture.size+1)],
        ]) {
          await rejects(() => verifyResponse(new Response(body,{status,headers}), fixture));
        }
        const damaged = bytes.slice();
        damaged[0] ^= 1;
        await rejects(() => decode(damaged, fixture));
        const change = s => (s[0] === "A" ? "B" : "A") + s.slice(1);
        for (const field of ["dek_b64u","nonce_b64u","aad_b64u"]) {
          const meta = {...fixture, content:{...fixture.content,
            [field]:change(fixture.content[field])}};
          await rejects(() => decode(bytes, meta));
        }
        await rejects(() => decode(bytes, {...fixture,version:fixture.version+"0"}));
        await rejects(() => decode(bytes, {...fixture,plaintext_sha256:"00".repeat(32)}));
        await rejects(() => decode(bytes, {...fixture,content:{...fixture.content,
          object_sha256:"00".repeat(32)}}));
        return true;
      }, f),
    ]);
    assert(result && receipt.status() === 206 && externalGets === 1 && !wrong);
    const headers = await receipt.allHeaders();
    assert(headers["content-range"] === f.content_range);
    assert(headers["content-length"] === String(f.size));
    assert(!headers["content-encoding"]);
    assert(headers["access-control-allow-origin"] === SITE ||
      headers["access-control-allow-origin"] === "*");
    const exposed = (headers["access-control-expose-headers"] || "")
      .toLowerCase().split(",").map(x => x.trim());
    assert(exposed.includes("*") || exposed.includes("content-range"));
    assert(exposed.includes("*") || exposed.includes("content-encoding"));
    const requestHeaders = await receipt.request().allHeaders();
    assert(requestHeaders.range === f.range && requestHeaders.origin === SITE);
    assert(!requestHeaders.cookie && !requestHeaders.authorization && !requestHeaders.referer);

    mark("altered_requests");
    const denied = await page.evaluate(async fixture => {
      for (const headers of [{}, {Range:fixture.neighbor_range}]) {
        let response;
        try {
          response = await fetch(fixture.url, {headers, mode:"cors", credentials:"omit",
            cache:"no-store", redirect:"error", referrerPolicy:"no-referrer",
            signal:AbortSignal.timeout(10000)});
        } catch { continue; } // CORS may hide a provider denial.
        if (![400,403,416].includes(response.status)) return false;
        if (response.body) await response.body.cancel();
      }
      return true;
    }, f);
    assert(denied && !wrong && externalGets === 3);
    await context.close();
    console.log("PACK_DIRECT_BROWSER_EXACT get=1 head=0");
    console.log("PACK_DIRECT_BROWSER_PASS");
  } finally {
    if (browser) await browser.close();
    await new Promise(resolve => server.close(resolve));
  }
}
// Do not print Playwright errors: they may embed the signed URL or fixture.
run().catch(() => { console.log("PACK_DIRECT_BROWSER_STAGE failed_" + stage); process.exitCode = 1; });
