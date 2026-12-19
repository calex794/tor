// D-05 / BR-060: archived FREE version of an ordinarily deleted Book.
// A public /reader or free-grant request is NEVER an alternative delivery
// source. The server selects immutable V1 using the paid Layer origin.
function requireSafe(value) {
  if (!value) throw new Error("Архивная глава недоступна.");
}

async function readBounded(response, limit, maximum = 200000) {
  const reader = response.body?.getReader();
  requireSafe(reader && limit > 0 && limit <= maximum);
  const chunks = [];
  let size = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      requireSafe(value instanceof Uint8Array);
      size += value.byteLength;
      requireSafe(size <= limit);
      chunks.push(value);
    }
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const part of chunks) {
    bytes.set(part, offset);
    offset += part.byteLength;
  }
  return bytes;
}

function appendLayerText(sections, text) {
  for (const block of text.replace(/\r\n?/g, "\n").split(/\n\s*\n/)) {
    if (!block.trim()) continue;
    const p = document.createElement("p");
    p.className = "reader-piece__text reader-markdown";
    p.textContent = block;
    sections.append(p);
  }
}

// Match the publication contract, not arbitrary Markdown or external URLs.
const layerImageMarker = /^!\[([^\]\r\n]{0,160})\]\(asset:([a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12})\)$/;
const layerImageLimit = 8 * 1024 * 1024;

async function renderLayerImages(sections, text, chapter, version, csrf) {
  const groups = new Map();
  let plain = [];
  for (const line of text.split("\n")) {
    const marker = layerImageMarker.exec(line);
    if (!marker) {
      plain.push(line);
      continue;
    }
    appendLayerText(sections, plain.join("\n").replace(/^\n+|\n+$/g, ""));
    plain = [];
    const [, alt, id] = marker;
    if (!groups.has(id)) groups.set(id, []);
    requireSafe(groups.size <= 64);
    const image = document.createElement("img");
    image.alt = alt;
    image.className = "reader-markdown__image";
    image.decoding = "async";
    groups.get(id).push(image);
    sections.append(image);
  }
  appendLayerText(sections, plain.join("\n").replace(/^\n+|\n+$/g, ""));
  // Sequential, bounded fetches. Repeated markers reuse the same verified
  // image bytes. Never expose a signed URL, DEK or external image request.
  for (const [id, images] of groups) {
    const path = "/api/v1/reader/layer/free/" + chapter + "/assets/" + version + "/" + id;
    const response = await fetch(path, {
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      redirect: "error",
      referrerPolicy: "no-referrer",
      headers: { "X-CSRF-Token": csrf, "Accept": "image/png, image/jpeg, image/webp" }
    });
    requireSafe(response.ok && response.status === 200 && !response.redirected);
    const type = response.headers.get("content-type");
    requireSafe(["image/png", "image/jpeg", "image/webp"].includes(type));
    requireSafe(response.headers.get("cache-control") === "no-store" &&
      response.headers.get("cross-origin-resource-policy") === "same-origin");
    const bytes = await readBounded(response, layerImageLimit, layerImageLimit);
    requireSafe(bytes.byteLength >= 16);
    const objectUrl = URL.createObjectURL(new Blob([bytes], { type }));
    try {
      await Promise.all(images.map(async image => {
        image.src = objectUrl;
        await image.decode();
      }));
    } finally {
      URL.revokeObjectURL(objectUrl);
    }
  }
}

async function openLayerFree(root) {
  const chapter = root.dataset.chapterId;
  const csrf = root.dataset.csrfToken;
  const origin = root.dataset.s3Origin;
  const status = root.querySelector("[data-layer-free-status]");
  const article = root.querySelector("[data-layer-free-content]");
  requireSafe(/^[1-9][0-9]{0,18}$/.test(chapter || ""));
  requireSafe(/^[A-Za-z0-9_-]{43}$/.test(csrf || ""));
  requireSafe(typeof origin === "string" && origin.length > 0);
  requireSafe(status && article);

  const reply = await fetch("/api/v1/reader/layer/free/" + chapter + "/grant", {
    method: "POST",
    credentials: "same-origin",
    cache: "no-store",
    redirect: "error",
    referrerPolicy: "no-referrer",
    headers: { "X-CSRF-Token": csrf, "Accept": "application/json, text/plain",
      "X-Tor-Layer-Assets": "same-origin-v1" }
  });
  requireSafe(!reply.redirected);
  let version, sha256, size, bytes, readingOffer = '';
  let illustrated = false;
  const sourceReply = reply.status === 200 &&
    /^text\/plain\b/i.test(reply.headers.get("content-type") || "");
  if (sourceReply || reply.status === 404) {
    // Encrypted historical source returns exact verified plaintext directly.
    // The existing 404 legacy PACK path independently reauthorizes D/B/G.
    // No error from the encrypted source is a public/SINGLE fallback.
    const pack = sourceReply ? reply : await fetch("/api/v1/reader/layer/free/" + chapter + "/pack", {
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      redirect: "error",
      referrerPolicy: "no-referrer",
      headers: { "X-CSRF-Token": csrf, "Accept": "text/plain" }
    });
    requireSafe(pack.status === 200 && pack.ok && !pack.redirected);
    requireSafe(/^text\/plain\b/i.test(pack.headers.get("content-type") || ""));
    illustrated = sourceReply && pack.headers.get("x-tor-layer-assets") === "same-origin-v1";
    readingOffer = pack.headers.get("x-tor-reading-offer") || "";
    version = pack.headers.get("x-tor-free-version-id");
    sha256 = pack.headers.get("x-tor-free-sha256");
    const sizeRaw = pack.headers.get("x-tor-free-size");
    requireSafe(/^[1-9][0-9]{0,18}$/.test(version || ""));
    requireSafe(typeof sha256 === "string" && /^[a-f0-9]{64}$/.test(sha256));
    requireSafe(/^[1-9][0-9]{0,5}$/.test(sizeRaw || ""));
    size = Number(sizeRaw);
    requireSafe(Number.isSafeInteger(size) && size > 0 && size <= 200000);
    bytes = await readBounded(pack, size);
  } else {
    requireSafe(reply.ok && reply.status === 200);
    requireSafe(/^application\/json\b/i.test(reply.headers.get("content-type") || ""));
    readingOffer = reply.headers.get("x-tor-reading-offer") || "";
    const grant = await reply.json();
    requireSafe(grant?.schema === "tor.layer-free-s3-grant.v1");
    requireSafe(grant.chapter_id === chapter);
    requireSafe(/^[1-9][0-9]{0,18}$/.test(grant.version_id || ""));
    requireSafe(typeof grant.size_bytes === "number" &&
      Number.isSafeInteger(grant.size_bytes) &&
      grant.size_bytes > 0 && grant.size_bytes <= 200000);
    requireSafe(typeof grant.sha256 === "string" && /^[a-f0-9]{64}$/.test(grant.sha256));
    requireSafe(typeof grant.url === "string" && grant.url.length < 4096);
    version = grant.version_id;
    sha256 = grant.sha256;
    size = grant.size_bytes;
    const target = new URL(grant.url);
    const allowed = new URL(origin);
    const expires = target.searchParams.get("X-Amz-Expires");
    requireSafe(target.origin === allowed.origin &&
      (target.protocol === "https:" ||
        (target.protocol === "http:" && ["localhost", "127.0.0.1"].includes(target.hostname))) &&
      !target.username && !target.password && !target.hash);
    requireSafe(target.pathname.endsWith(
      "/private/free-chapters/" + chapter + "/" + version + ".md"));
    requireSafe(target.searchParams.getAll("X-Amz-Signature").length === 1 &&
      /^[a-f0-9]{64}$/.test(target.searchParams.get("X-Amz-Signature") || "") &&
      /^\d+$/.test(expires || "") &&
      Number(expires) >= 30 && Number(expires) <= 120);
    const data = await fetch(target.href, {
      method: "GET",
      credentials: "omit",
      mode: "cors",
      cache: "no-store",
      redirect: "error",
      referrerPolicy: "no-referrer"
    });
    requireSafe(data.status === 200 && data.ok && !data.redirected);
    bytes = await readBounded(data, size);
  }
  requireSafe(bytes.byteLength === size);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  const hex = [...new Uint8Array(digest)].map(byte =>
    byte.toString(16).padStart(2, "0")).join("");
  requireSafe(hex === sha256);
  const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);

  // Only an explicitly verified encrypted response can render private images.
  // Legacy Markdown and all non-canonical image/HTML syntax remain inert.
  const sections = document.createDocumentFragment();
  if (illustrated) {
    await renderLayerImages(sections, text, chapter, version, csrf);
  } else {
    appendLayerText(sections, text);
  }
  article.replaceChildren(sections);
  status.textContent = "Архивная редакция · защищённое чтение";
  // Analytics is optional. Its unavailable script must not destroy text.
  if (/^[A-Za-z0-9_-]{75}$/.test(readingOffer)) {
    void import("/assets/newboo-paid-reader.mjs").then(({startFlowReading}) =>
      startFlowReading(article, csrf, readingOffer)).catch(() => {});
  }
}

if (typeof document !== "undefined") {
  const root = document.querySelector("[data-layer-free-reader]");
  if (root) {
    openLayerFree(root).catch(() => {
      const status = root.querySelector("[data-layer-free-status]");
      const article = root.querySelector("[data-layer-free-content]");
      if (article) article.replaceChildren();
      if (status) status.textContent = "Архивное чтение недоступно. Проверьте подписку.";
    });
  }
}
