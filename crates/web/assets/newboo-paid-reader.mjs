// H/S034: memory-only paid-reader WebCrypto, no plaintext or keys in storage.
// Browser page must be served by TOR with CSRF and an operator-pinned S3 origin.
const MAX_CIPHERTEXT_BYTES = 16 * 1024 * 1024;
const MAX_PLAINTEXT_BYTES = 1024 * 1024;
const MAX_SIGNED_SECONDS = 120;
const MAX_MEDIA_BYTES = 8 * 1024 * 1024;
const MAX_MEDIA_CIPHERTEXT_BYTES = MAX_MEDIA_BYTES + 16;
const MAX_MEDIA_DIMENSION = 8192;
const MAX_MEDIA_PIXELS = 32 * 1024 * 1024;
// Resident verified raster budget, not a bound on total Chromium process memory.
const MAX_RESIDENT_MEDIA_PIXELS = MAX_MEDIA_PIXELS;
const MAX_RESIDENT_MEDIA_BYTES = 16 * 1024 * 1024;
const verifiedMediaInfo = new WeakMap();

const fail = () => new Error("Не удалось безопасно открыть оплаченную главу.");

function requireValue(ok) {
  if (!ok) throw fail();
}

function decodeBase64Url(value) {
  requireValue(typeof value === "string" && /^[A-Za-z0-9_-]+$/.test(value));
  const raw = atob(value.replace(/-/g, "+").replace(/_/g, "/"));
  return Uint8Array.from(raw, (ch) => ch.charCodeAt(0));
}

export function readerBlocks(source) {
  // Mirror C's reader_blocks exactly: up to 200 deterministic UTF-16 anchors.
  const paragraphs = source.replace(/\r\n?/g, "\n").split("\n\n");
  const groupSize = Math.ceil(paragraphs.length / 200);
  const result = [];
  for (let i = 0; i < paragraphs.length; i += groupSize) {
    result.push(paragraphs.slice(i, i + groupSize).join("\n\n"));
  }
  return result;
}

function verifiedS3URL(raw, configuredOrigin, assetId = null) {
  requireValue(typeof raw === "string" && raw.length < 4096);
  const url = new URL(raw);
  const origin = new URL(configuredOrigin);
  requireValue(
    url.origin === origin.origin &&
      (url.protocol === "https:" ||
        (url.protocol === "http:" &&
          (url.hostname === "127.0.0.1" || url.hostname === "localhost"))) &&
      origin.pathname === "/" && !origin.username && !origin.password &&
      !url.username && !url.password && !url.hash &&
      (assetId === null
        ? /\/private\/chapter-versions\/[0-9a-f-]{36}\.enc$/.test(url.pathname)
        : url.pathname.endsWith("/private/chapter-assets/" + assetId + ".enc")) &&
      url.searchParams.has("X-Amz-Signature")
  );
  return url.toString();
}

async function decompressBounded(zipped) {
  requireValue(typeof DecompressionStream === "function");
  const stream = new Blob([zipped]).stream().pipeThrough(new DecompressionStream("gzip"));
  const reader = stream.getReader();
  let size = 0;
  const chunks = [];
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      requireValue(size <= MAX_PLAINTEXT_BYTES);
      chunks.push(value);
    }
  } catch {
    await reader.cancel().catch(() => {});
    throw fail();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.length;
  }
  return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
}

// Validate the S3 ciphertext stream before buffering it (Content-Length is
// advisory and CORS may hide it). Shared by chapter and image grants.
async function fetchVerifiedCiphertext(url, content, maxCiphertextBytes, fetchCiphertext) {
  const reply = await fetchCiphertext(url, {
    method: "GET",
    mode: "cors",
    credentials: "omit",
    redirect: "error",
    cache: "no-store",
    referrerPolicy: "no-referrer",
  });
  requireValue(reply.ok && reply.status === 200);
  // Do not buffer an untrusted S3 response before validating its real size.
  // Content-Length can be absent, wrong or inaccessible through CORS.
  const declared = reply.headers.get("content-length");
  if (declared !== null) {
    requireValue(/^(0|[1-9][0-9]*)$/.test(declared));
    requireValue(Number.isSafeInteger(Number(declared)) &&
      Number(declared) <= maxCiphertextBytes);
  }
  requireValue(reply.body && typeof reply.body.getReader === "function");
  const reader = reply.body.getReader();
  const chunks = [];
  let received = 0;
  let complete = false;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) { complete = true; break; }
      requireValue(value instanceof Uint8Array);
      received += value.byteLength;
      requireValue(received <= maxCiphertextBytes);
      chunks.push(value);
    }
  } finally {
    if (!complete) await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
  requireValue(received >= 17 &&
    (declared === null || Number(declared) === received));
  const cipher = new Uint8Array(received);
  let copied = 0;
  for (const chunk of chunks) {
    cipher.set(chunk, copied);
    copied += chunk.byteLength;
  }
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", cipher));
  const checksum = Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("");
  requireValue(checksum === content.object_sha256);
  return cipher;
}

export async function decryptPaidGrant(
  grant, chapterId, configuredS3Origin, fetchCiphertext = fetch, now = Date.now()
) {
  requireValue(
    grant?.schema === "tor.paid_delivery.v1" &&
      grant?.chapter_id === chapterId &&
      /^\d+$/.test(grant?.version_id || "") &&
      grant?.protected_mode === "pua_v1" &&
      Array.isArray(grant?.assets) && grant.assets.length === 0
  );
  return decryptChapterCipher(grant, chapterId, configuredS3Origin, fetchCiphertext, now);
}

// FREE has its own authorization and wire schema. Reuse only the verified
// ciphertext decoder, never paid entitlements, progress or purchase events.
export async function decryptFreeGrant(
  grant, chapterId, versionId, configuredS3Origin, fetchCiphertext = fetch, now = Date.now()
) {
  requireValue(
    grant?.schema === "tor.free-encrypted-single-grant.v1" &&
      /^[1-9]\d*$/.test(chapterId || "") &&
      /^[1-9]\d*$/.test(versionId || "") &&
      grant.chapter_id === chapterId && grant.version_id === versionId &&
      /^[0-9a-f]{64}$/.test(grant.plaintext_sha256 || "")
  );
  const result = await decryptChapterCipher(
    grant, chapterId, configuredS3Origin, fetchCiphertext, now, grant.plaintext_sha256
  );
  const text = result.text.replace(/\r\n?/g, "\n");
  requireValue(text.length > 0 && !text.includes("\0") &&
    [...text].length <= 50000 && new TextEncoder().encode(text).length <= 200000);
  return { ...result, text };
}

async function decryptChapterCipher(
  grant, chapterId, configuredS3Origin, fetchCiphertext, now, expectedPlaintext = null
) {
  const content = grant?.content;
  requireValue(
    content?.cipher === "AES-256-GCM" && content.codec === "gzip" &&
      /^[0-9a-f]{64}$/.test(content.object_sha256 || "")
  );
  const expiry = Date.parse(grant.expires_at);
  requireValue(
    Number.isFinite(expiry) && expiry > now &&
      expiry - now <= (MAX_SIGNED_SECONDS + 10) * 1000
  );
  const url = verifiedS3URL(content.ciphertext_url, configuredS3Origin);
  const nonce = decodeBase64Url(content.nonce_b64u);
  const aad = decodeBase64Url(content.aad_b64u);
  const dek = decodeBase64Url(content.dek_b64u);
  requireValue(nonce.length === 12 && dek.length === 32 && aad.length >= 32);
  const aadText = new TextDecoder("utf-8", { fatal: true }).decode(aad);
  requireValue(aadText.startsWith("tor.encrypted.chapter.v1\n"));
  // The authenticated metadata is version- and object-specific.
  const parts = aadText.split("\n");
  requireValue(parts.length === 6 && parts[1] === chapterId &&
    parts[2] === grant.version_id &&
    /^[0-9a-f-]{36}$/.test(parts[3]) &&
    /^[0-9a-f]{64}$/.test(parts[4]) && parts[5] === "");
  // Reject a mismatched FREE plaintext identity before network I/O.
  // The actual ciphertext must still authenticate and hash to this value.
  requireValue(expectedPlaintext === null || expectedPlaintext === parts[4]);

  const cipher = await fetchVerifiedCiphertext(
    url, content, MAX_CIPHERTEXT_BYTES, fetchCiphertext
  );

  const key = await crypto.subtle.importKey("raw", dek, { name: "AES-GCM" }, false, ["decrypt"]);
  let zipped;
  try {
    zipped = await crypto.subtle.decrypt(
      { name: "AES-GCM", iv: nonce, additionalData: aad, tagLength: 128 },
      key, cipher
    );
  } catch {
    throw fail();
  } finally {
    dek.fill(0);
  }
  const text = await decompressBounded(zipped);
  requireValue(text.length <= 200000);
  // Bind the displayed plaintext to G's authenticated immutable AAD.
  const normalized = text.replace(/\r\n?/g, "\n");
  const plain = new Uint8Array(await crypto.subtle.digest(
    "SHA-256", new TextEncoder().encode(normalized)
  ));
  const plainHex = Array.from(plain, (b) => b.toString(16).padStart(2, "0")).join("");
  requireValue(plainHex === parts[4]);
  return { versionId: grant.version_id, text, plaintextSha256: plainHex };
}

// Inspect dimensions before asking the image decoder to allocate a large
// bitmap. Never trust a Content-Type header or an author-supplied suffix.
function boundedImageInfo(bytes) {
  const u16 = (i) => (bytes[i] << 8) | bytes[i + 1];
  const u32 = (i) => ((bytes[i] * 16777216) +
    (bytes[i + 1] << 16) + (bytes[i + 2] << 8) + bytes[i + 3]);
  let mime, width, height;
  if (bytes.length >= 33 &&
      bytes.subarray(0, 8).every((n, i) =>
        n === [137, 80, 78, 71, 13, 10, 26, 10][i]) &&
      u32(8) === 13 && String.fromCharCode(...bytes.subarray(12, 16)) === "IHDR") {
    mime = "image/png";
    width = u32(16);
    height = u32(20);
  } else if (bytes.length >= 16 && bytes[0] === 255 &&
      bytes[1] === 216 && bytes.at(-2) === 255 && bytes.at(-1) === 217) {
    let pos = 2;
    while (pos + 9 < bytes.length && pos < 262144) {
      if (bytes[pos++] !== 255) break;
      while (bytes[pos] === 255) pos++;
      const marker = bytes[pos++];
      if (marker === 0xda || marker === 0xd9) break;
      if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) continue;
      if (pos + 2 > bytes.length) break;
      const length = u16(pos);
      if (length < 2 || pos + length > bytes.length) break;
      if ([0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7,
           0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf].includes(marker)) {
        requireValue(length >= 7);
        mime = "image/jpeg";
        height = u16(pos + 3);
        width = u16(pos + 5);
        break;
      }
      pos += length;
    }
  } else if (bytes.length >= 30 &&
      String.fromCharCode(...bytes.subarray(0, 4)) === "RIFF" &&
      String.fromCharCode(...bytes.subarray(8, 12)) === "WEBP" &&
      (bytes[4] + bytes[5] * 256 + bytes[6] * 65536 +
       bytes[7] * 16777216) + 8 === bytes.length) {
    const kind = String.fromCharCode(...bytes.subarray(12, 16));
    mime = "image/webp";
    if (kind === "VP8X") {
      width = 1 + bytes[24] + (bytes[25] << 8) + (bytes[26] << 16);
      height = 1 + bytes[27] + (bytes[28] << 8) + (bytes[29] << 16);
    } else if (kind === "VP8L" && bytes[20] === 47) {
      width = 1 + bytes[21] + ((bytes[22] & 63) << 8);
      height = 1 + (bytes[22] >> 6) + (bytes[23] << 2) +
        ((bytes[24] & 15) << 10);
    } else if (kind === "VP8 " &&
        bytes[23] === 157 && bytes[24] === 1 && bytes[25] === 42) {
      width = (bytes[26] | (bytes[27] << 8)) & 16383;
      height = (bytes[28] | (bytes[29] << 8)) & 16383;
    }
  }
  requireValue(mime && Number.isInteger(width) && Number.isInteger(height) &&
    width > 0 && height > 0 &&
    width <= MAX_MEDIA_DIMENSION && height <= MAX_MEDIA_DIMENSION &&
    width * height <= MAX_MEDIA_PIXELS);
  return { mime, width, height };
}

// A scoped D -> B -> G grant is still untrusted until its ciphertext hash,
// exact edition-specific AAD, plaintext hash, GCM tag and file signature match.
// Return only decoded in-memory Blob bytes, never a public S3 object URL.
export async function decryptPaidAsset(
  grant, chapterId, versionId, objectId, configuredS3Origin,
  fetchCiphertext = fetch, now = Date.now()
) {
  requireValue(
    grant?.schema === "tor.paid_asset_delivery.v1" &&
    grant.chapter_id === chapterId && grant.version_id === versionId &&
    grant.object_id === objectId &&
    /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(objectId) &&
    grant.content?.cipher === "AES-256-GCM" &&
    grant.content.codec === "none" &&
    /^[0-9a-f]{64}$/.test(grant.content.object_sha256 || "")
  );
  const expires = Date.parse(grant.expires_at);
  requireValue(Number.isFinite(expires) && expires > now &&
    expires - now <= (MAX_SIGNED_SECONDS + 10) * 1000);
  const url = verifiedS3URL(
    grant.content.ciphertext_url, configuredS3Origin, objectId
  );
  const nonce = decodeBase64Url(grant.content.nonce_b64u);
  const aad = decodeBase64Url(grant.content.aad_b64u);
  const dek = decodeBase64Url(grant.content.dek_b64u);
  requireValue(nonce.length === 12 && dek.length === 32 && aad.length < 256);
  const metadata = new TextDecoder("utf-8", { fatal: true }).decode(aad).split("\n");
  requireValue(metadata.length === 6 &&
    metadata[0] === "tor.encrypted.asset.v1" &&
    metadata[1] === chapterId && metadata[2] === versionId &&
    metadata[3] === objectId && /^[0-9a-f]{64}$/.test(metadata[4]) &&
    metadata[5] === "");
  const ciphertext = await fetchVerifiedCiphertext(
    url, grant.content, MAX_MEDIA_CIPHERTEXT_BYTES, fetchCiphertext
  );
  let clear;
  try {
    const key = await crypto.subtle.importKey(
      "raw", dek, { name: "AES-GCM" }, false, ["decrypt"]
    );
    clear = new Uint8Array(await crypto.subtle.decrypt(
      { name: "AES-GCM", iv: nonce, additionalData: aad, tagLength: 128 },
      key, ciphertext
    ));
  } catch {
    throw fail();
  } finally {
    dek.fill(0);
  }
  try {
    requireValue(clear.length >= 16 && clear.length <= MAX_MEDIA_BYTES);
    const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", clear));
    const hex = Array.from(hash, b => b.toString(16).padStart(2, "0")).join("");
    requireValue(hex === metadata[4]);
    const { mime, width, height } = boundedImageInfo(clear);
    const blob = new Blob([clear], { type: mime });
    const bitmap = await createImageBitmap(blob);
    try {
      requireValue(bitmap.width === width && bitmap.height === height);
    } finally {
      bitmap.close();
    }
    verifiedMediaInfo.set(blob, { width, height });
    return blob;
  } finally {
    clear.fill(0);
  }
}

export function renderPaidBlocks(container, text, onSave, onImage = null) {
  const blocks = readerBlocks(text);
  container.replaceChildren();
  blocks.forEach((block, index) => {
    const section = document.createElement("section");
    section.className = "reader-piece";
    section.id = (onSave ? "p-" : "layer-p-") + (index + 1);
    // Paid Markdown remains inert text. Only an isolated, exact
    // ![caption](asset:uuid) marker is upgraded to a private image figure.
    // No external URL, HTML, data: or arbitrary Markdown is interpreted.
    const imagePattern =
      /^!\[([^\]\r\n]{0,160})\]\(asset:([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})\)$/gm;
    let cursor = 0;
    let media = 0;
    const mediaFrames = [];
    if (onImage) {
      for (const match of block.matchAll(imagePattern)) {
        const before = block.slice(cursor, match.index);
        if (before.trim()) {
          const paragraph = document.createElement("p");
          paragraph.className = "reader-piece__text reader-markdown";
          paragraph.textContent = before.trim();
          section.append(paragraph);
        }
        const figure = document.createElement("figure");
        figure.className = "reader-content__image-block reader-paid__image-block";
        const frame = document.createElement("div");
        frame.className = "reader-content__image-frame";
        frame.textContent = "Иллюстрация загружается…";
        frame.setAttribute("role", "status");
        figure.append(frame);
        if (match[1]) {
          const caption = document.createElement("figcaption");
          caption.className = "reader-content__image-caption";
          caption.textContent = match[1];
          figure.append(caption);
        }
        section.append(figure);
        mediaFrames.push([frame, match[2], match[1]]);
        media++;
        cursor = match.index + match[0].length;
      }
    }
    if (media === 0 || block.slice(cursor).trim()) {
      const paragraph = document.createElement("p");
      paragraph.className = "reader-piece__text reader-markdown";
      paragraph.textContent = media ? block.slice(cursor).trim() : block;
      section.append(paragraph);
    }
    if (onSave) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "reader-save-button";
      button.textContent = "Сохранить место здесь";
      button.setAttribute("aria-label", "Сохранить после фрагмента " + (index + 1));
      button.addEventListener("click", () => onSave(index + 1, block.length));
      section.append(button);
    }
    container.append(section);
    for (const [frame, id, alt] of mediaFrames) onImage(frame, id, alt);
  });
  return blocks;
}

// A small lazy queue bounds private image requests
// outside the viewport. No signed URL, key, image or Blob is stored beyond
// this page. Revoke cached Blob URLs on navigation and bound resident images.
export function privateImageLoader(root, chapter, version, purchase, csrf, s3Origin) {
  let closed = false;
  let running = 0;
  const work = [];
  const live = new Map();
  let residentPixels = 0;
  let residentBytes = 0;
  const queued = new Set();
  const waitUntilOffscreen = new WeakSet();
  const MAX_VISIBLE_URLS = 12;
  let observer = null;

  const placeholder = (frame, message) => {
    frame.classList.remove("is-loaded");
    frame.classList.add("is-error");
    frame.replaceChildren(document.createTextNode(message));
    frame.setAttribute("role", "status");
  };
  const release = frame => {
    const entry = live.get(frame);
    if (!entry) return;
    live.delete(frame);
    residentPixels -= entry.pixels;
    residentBytes -= entry.bytes;
    URL.revokeObjectURL(entry.url);
  };
  const dispose = () => {
    closed = true;
    observer?.disconnect();
    for (const frame of live.keys()) release(frame);
    work.length = 0;
    queued.clear();
    known.clear();
  };
  window.addEventListener("pagehide", dispose, { once: true });
  const load = async ({ frame, id, alt }) => {
    if (closed || !frame.isConnected) return;
    try {
      const blob = root.dataset.paidVerifiedAssets === "same-origin-v1"
        ? await readSelectedPaidAsset(chapter, version, id, purchase, csrf)
        : await decryptPaidAsset(await api(
          "/api/v1/reader/chapters/" + chapter + "/assets/" + id + "/delivery-grants",
          { method: "POST", headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
            body: JSON.stringify({ purchase_id: purchase }) }
        ), chapter, version, id, s3Origin);
      if (closed || !frame.isConnected) return;
      const info = verifiedMediaInfo.get(blob);
      requireValue(info && blob.size > 0);
      const pixels = info.width * info.height;
      requireValue(pixels <= MAX_RESIDENT_MEDIA_PIXELS && blob.size <= MAX_RESIDENT_MEDIA_BYTES);
      // Account for verified dimensions and compressed bytes, not just URLs.
      // Evict before allocating another URL. Prefer frames outside the viewport.
      while (live.size >= MAX_VISIBLE_URLS ||
          residentPixels + pixels > MAX_RESIDENT_MEDIA_PIXELS ||
          residentBytes + blob.size > MAX_RESIDENT_MEDIA_BYTES) {
        const previous = [...live.keys()].find(candidate => {
          const rect = candidate.getBoundingClientRect();
          return rect.bottom <= 0 || rect.top >= window.innerHeight;
        }) || live.keys().next().value;
        requireValue(previous);
        const height = Math.round(previous.getBoundingClientRect().height);
        // Keep the reading location when replacing an already measured image.
        if (height > 0) previous.style.minHeight = Math.min(height, 760) + "px";
        release(previous);
        placeholder(previous, "Прокрутите к изображению для повторной загрузки.");
        // Re-arm only after the evicted frame has left the observation area.
        waitUntilOffscreen.add(previous);
        if (!closed && previous.isConnected) observer?.observe(previous);
      }
      const url = URL.createObjectURL(blob);
      live.set(frame, { url, pixels, bytes: blob.size });
      residentPixels += pixels;
      residentBytes += blob.size;
      const image = document.createElement("img");
      image.className = "reader-content__image";
      image.alt = alt;
      image.loading = "lazy";
      image.decoding = "async";
      image.referrerPolicy = "no-referrer";
      image.addEventListener("load", () => {
        if (closed || live.get(frame)?.url !== url) return;
        frame.style.removeProperty("min-height");
        frame.classList.add("is-loaded");
        frame.classList.remove("is-error");
        frame.removeAttribute("role");
      }, { once: true });
      image.addEventListener("error", () => {
        if (live.get(frame)?.url !== url) return;
        release(frame);
        placeholder(frame, "Не удалось отобразить иллюстрацию.");
      }, { once: true });
      image.src = url;
      frame.replaceChildren(image);
    } catch {
      release(frame);
      if (!closed && frame.isConnected) {
        placeholder(frame, "Иллюстрация недоступна. Проверьте покупку и обновите страницу.");
      }
    }
  };
  const drain = () => {
    while (!closed && running < 2 && work.length) {
      const task = work.shift();
      if (!task.frame.isConnected) { queued.delete(task.frame); continue; }
      running++;
      load(task).finally(() => {
        running--;
        queued.delete(task.frame);
        drain();
      });
    }
  };
  const schedule = (task) => {
    if (closed || queued.has(task.frame) || live.has(task.frame)) return;
    queued.add(task.frame);
    work.push(task);
    drain();
  };
  const known = new Map();
  if (typeof IntersectionObserver === "function") {
    observer = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (waitUntilOffscreen.has(entry.target)) {
          if (!entry.isIntersecting) waitUntilOffscreen.delete(entry.target);
          continue;
        }
        if (!entry.isIntersecting) continue;
        observer.unobserve(entry.target);
        const task = known.get(entry.target);
        if (task) schedule(task);
      }
    }, { rootMargin: "300px" });
  }
  return (frame, id, alt) => {
    requireValue(root.contains(frame) && known.size < 64);
    const task = { frame, id, alt };
    known.set(frame, task);
    if (observer) observer.observe(frame);
    else schedule(task);
  };
}

function checkedId(value) {
  requireValue(typeof value === "string" && /^[1-9][0-9]{0,18}$/.test(value));
  return value;
}

async function api(url, options) {
  const response = await fetch(url, {
    credentials: "same-origin",
    cache: "no-store",
    referrerPolicy: "no-referrer",
    ...options,
  });
  if (!response.ok) throw fail();
  return response.json();
}

// A failed HTTP response does not imply a failed PostgreSQL COMMIT.
// Reconcile exactly once from the actor-scoped purchase/version GET, never
// repeat a stale optimistic-CAS PUT automatically.
export async function savePaidProgressWithReconcile(request, endpoint, lookup, command, csrf) {
  const matches = state => state &&
    state.chapter_id === command.chapter_id &&
    state.version_id === command.version_id &&
    state.block_id === command.block_id &&
    state.char_offset === command.char_offset &&
    Number.isSafeInteger(state.revision) &&
    state.revision > command.expected_revision;
  try {
    const saved = await request(endpoint, {
      method: "PUT", keepalive: true,
      headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
      body: JSON.stringify(command),
    });
    if (matches(saved)) return { revision: saved.revision, recovered: false };
  } catch {
    // A transport error, 409 or truncated JSON can follow a successful COMMIT.
  }
  try {
    const state = await request(endpoint + "?" + lookup, {
      method: "GET", redirect: "error",
    });
    if (matches(state)) return { revision: state.revision, recovered: true };
  } catch {
    // No trusted witness: block another write instead of guessing rollback.
  }
  return null;
}

// H/S065: active controls for the standalone NEwBOO reader.
// Apply only enumerated themes and bounded numbers. Preferences live only
// in this document; encrypted chapters, keys and settings never reach storage.
export function installPaidReaderSettings(root) {
  const panel = root.querySelector("[data-paid-reader-settings]");
  if (!panel) return;
  const toggle = root.querySelector("[data-paid-settings-open]");
  const themeCycle = root.querySelector("[data-paid-theme-cycle]");
  const dialog = panel.querySelector(".reader-paid__settings-panel");
  const backdrop = panel.querySelector(".reader-paid__settings-backdrop");
  const close = dialog?.querySelector("[data-paid-settings-close]");
  const reset = panel.querySelector("[data-paid-settings-reset]");
  const font = panel.querySelector("[data-paid-font-scale]");
  const line = panel.querySelector("[data-paid-line-height]");
  const width = panel.querySelector("[data-paid-reader-width]");
  const fontOutput = panel.querySelector("[data-paid-font-output]");
  const lineOutput = panel.querySelector("[data-paid-line-output]");
  const widthOutput = panel.querySelector("[data-paid-width-output]");
  const themes = [...panel.querySelectorAll("[data-paid-theme]")];
  const fonts = [...panel.querySelectorAll("[data-paid-font-family]")];
  requireValue(toggle && themeCycle && dialog && backdrop && close && reset &&
    font && line && width && fontOutput && lineOutput &&
    themes.length === 3 && fonts.length === 2);

  const boundedValue = (input, min, max, step) => {
    const number = Number(input.value);
    requireValue(Number.isInteger(number) && number >= min &&
      number <= max && (number - min) % step === 0);
    return number;
  };
  const refresh = () => {
    const scale = boundedValue(font, 80, 140, 5);
    const spacing = boundedValue(line, 150, 220, 5);
    const pixels = boundedValue(width, 620, 980, 20);
    fontOutput.textContent = String(scale) + "%";
    lineOutput.textContent = (spacing / 100).toFixed(2);
    widthOutput.textContent = String(pixels) + " px";
    if (scale === 100) root.style.removeProperty("--paid-font-size");
    else root.style.setProperty("--paid-font-size", String(scale / 5) + "px");
    if (spacing === 185) root.style.removeProperty("--paid-line-height");
    else root.style.setProperty("--paid-line-height", String(spacing / 100));
    if (pixels === 860) root.style.removeProperty("--paid-reader-width");
    else root.style.setProperty("--paid-reader-width", String(pixels) + "px");
  };
  const selectTheme = (choice) => {
    requireValue(["system", "light", "sepia", "dark"].includes(choice));
    if (choice === "system") delete document.body.dataset.paidReaderTheme;
    else document.body.dataset.paidReaderTheme = choice;
    for (const button of themes) {
      button.setAttribute("aria-pressed",
        String(button.dataset.paidTheme === choice));
    }
    const current = {
      system: "системная", light: "светлая", sepia: "сепия", dark: "тёмная",
    }[choice];
    themeCycle.setAttribute("aria-label", "Сменить тему. Сейчас: " + current);
    themeCycle.title = "Сменить тему. Сейчас: " + current;
  };
  // The original NEwBOO dialog offers serif/sans-serif selection. Neither
  // web fonts nor a network request are required: only trusted CSS stacks.
  const selectFont = (value) => {
    requireValue(value === "serif" || value === "sans");
    if (value === "serif") root.style.removeProperty("--paid-font-family");
    else root.style.setProperty("--paid-font-family", "Arial, Helvetica, sans-serif");
    for (const button of fonts) {
      button.setAttribute("aria-pressed",
        String(button.dataset.paidFontFamily === value));
    }
  };
  // The original NEwBOO settings are modal. Make the rest of the reader
  // inert while the panel is open; do not hide any content from the DOM.
  const backdropTargets = [
    root.querySelector(".reader-topbar"),
    ...[...panel.parentElement.children].filter((child) => child !== panel),
  ].filter(Boolean);
  let previousInert = [];
  let previousOverflow = "";
  const hide = () => {
    if (panel.hidden) return;
    panel.hidden = true;
    for (const [node, wasInert] of previousInert) node.inert = wasInert;
    previousInert = [];
    document.body.style.overflow = previousOverflow;
    toggle.setAttribute("aria-expanded", "false");
    toggle.focus();
  };
  const show = () => {
    if (!panel.hidden) return;
    previousOverflow = document.body.style.overflow;
    previousInert = backdropTargets.map((node) => [node, node.inert]);
    for (const [node] of previousInert) node.inert = true;
    panel.hidden = false;
    document.body.style.overflow = "hidden";
    toggle.setAttribute("aria-expanded", "true");
    dialog.focus();
  };
  toggle.addEventListener("click", () => {
    if (panel.hidden) show();
    else hide();
  });
  close.addEventListener("click", hide);
  backdrop.addEventListener("click", hide);
  document.addEventListener("keydown", (event) => {
    if (panel.hidden) return;
    if (event.key === "Escape") {
      event.preventDefault();
      hide();
      return;
    }
    if (event.key !== "Tab") return;
    const focusable = [...dialog.querySelectorAll(
      "button:not([disabled]), input:not([disabled]), a[href]",
    )].filter((node) => node.getClientRects().length > 0);
    if (!focusable.length) {
      event.preventDefault();
      dialog.focus();
      return;
    }
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === dialog ||
      !dialog.contains(active))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && (active === last || !dialog.contains(active))) {
      event.preventDefault();
      first.focus();
    }
  });
  for (const input of [font, line, width]) {
    input.addEventListener("input", refresh);
  }
  for (const button of themes) {
    button.addEventListener("click", () => selectTheme(button.dataset.paidTheme));
  }
  for (const button of fonts) {
    button.addEventListener("click", () => selectFont(button.dataset.paidFontFamily));
  }
  // NEwBOO one-tap theme switch: changing a mode updates the same settings
  // controls. An untouched page still follows the operating system.
  themeCycle.addEventListener("click", () => {
    const effective = document.body.dataset.paidReaderTheme ||
      (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
    const next = { light: "sepia", sepia: "dark", dark: "light" }[effective];
    requireValue(next);
    selectTheme(next);
  });
  reset.addEventListener("click", () => {
    font.value = "100";
    line.value = "185";
    width.value = "860";
    refresh();
    selectTheme("system");
    selectFont("serif");
  });
  refresh();
  selectTheme("system");
  selectFont("serif");
}

import {installPaidComments} from "./paid-comments.mjs";

// E-12 paid: only after a D-verified S3 grant has decrypted its B-pinned
// edition. The user explicitly sends a bounded quote; no full body, S3 key
// or DEK travels in the correction request or is retained in storage.
export function installPaidIssueReporter(root, article, blocks, chapter, purchase, version, csrf) {
  const section = document.createElement("details");
  section.className = "reader-issues";
  section.setAttribute("data-paid-issues", "");
  const heading = document.createElement("summary");
  heading.textContent = "Сообщить об ошибке";
  const help = document.createElement("p");
  help.textContent = "Выделите текст в главе. Автор получит только этот фрагмент и предложение.";
  const form = document.createElement("form");
  const quoteLabel = document.createElement("label");
  quoteLabel.textContent = "Цитата из купленной редакции";
  const quote = document.createElement("textarea");
  quote.name = "quote";
  quote.readOnly = true;
  quote.required = true;
  quote.maxLength = 500;
  quoteLabel.append(quote);
  const typeLabel = document.createElement("label");
  typeLabel.textContent = "Тип ошибки";
  const type = document.createElement("select");
  type.name = "issue_type";
  for (const [value, label] of [
    ["typo", "Опечатка"], ["formatting", "Оформление"],
    ["broken_link", "Нерабочая ссылка"], ["factual", "Фактическая ошибка"],
    ["continuity", "Несогласованность"], ["other", "Другое"],
  ]) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = label;
    type.append(option);
  }
  typeLabel.append(type);
  const suggestionLabel = document.createElement("label");
  suggestionLabel.textContent = "Предложение";
  const suggestion = document.createElement("textarea");
  suggestion.name = "suggested_text";
  suggestion.required = true;
  suggestion.maxLength = 1000;
  suggestionLabel.append(suggestion);
  const submit = document.createElement("button");
  submit.type = "submit";
  submit.textContent = "Отправить автору";
  const receipt = document.createElement("p");
  receipt.setAttribute("role", "status");
  receipt.setAttribute("aria-live", "polite");
  form.append(quoteLabel, typeLabel, suggestionLabel, submit, receipt);
  section.append(heading, help, form);
  article.insertAdjacentElement("afterend", section);
  let selectionSource = null;
  let availableBlocks = blocks;
  const onSelection = () => {
    if (!availableBlocks) return;
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed || selection.rangeCount !== 1) return;
    const range = selection.getRangeAt(0);
    if (range.startContainer.nodeType !== Node.TEXT_NODE ||
        range.endContainer.nodeType !== Node.TEXT_NODE ||
        range.startContainer !== range.endContainer) return;
    const paragraph = range.startContainer.parentElement.closest(".reader-piece__text");
    if (!paragraph || !article.contains(paragraph) || !paragraph.contains(range.endContainer)) return;
    const piece = paragraph.closest(".reader-piece");
    const match = /^p-(\d+)$/.exec(piece?.id || "");
    if (!match) return;
    const blockIndex = Number(match[1]);
    // Image-marker blocks are rendered as several trimmed paragraphs;
    // their DOM positions are not stable source offsets. Fail closed.
    if (paragraph.textContent !== availableBlocks[blockIndex - 1]) return;
    const selected = selection.toString();
    if (selected.length < 1 || selected.length > 500 ||
        selected.trim() !== selected ||
        range.endOffset <= range.startOffset || range.endOffset > 100000) return;
    selectionSource = {
      block_index: blockIndex,
      selection_start: range.startOffset,
      selection_end: range.endOffset,
      quote: selected,
    };
    section.open = true;
    quote.value = selected;
    receipt.textContent = "";
  };
  document.addEventListener("selectionchange", onSelection);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!availableBlocks || !selectionSource) {
      receipt.textContent = "Сначала выделите цитату в главе.";
      return;
    }
    const proposed = suggestion.value.trim();
    if (!proposed || proposed.length > 1000) {
      receipt.textContent = "Укажите предложение длиной до 1000 символов.";
      return;
    }
    submit.disabled = true;
    receipt.textContent = "Проверяем покупку и цитату…";
    try {
      const response = await api(
        "/api/v1/reader/chapters/" + chapter + "/text-issues",
        {
          method: "POST",
          headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
          body: JSON.stringify({
            purchase_id: purchase,
            version_id: version,
            ...selectionSource,
            issue_type: type.value,
            suggested_text: proposed,
          }),
        }
      );
      requireValue(response.status === "sent" || response.status === "repeat");
      receipt.textContent = response.status === "sent"
        ? "Сообщение отправлено владельцу книги."
        : "Такое сообщение уже отправлялось.";
    } catch {
      receipt.textContent = "Не удалось отправить. Проверьте доступ и повторите.";
    } finally {
      submit.disabled = false;
    }
  });
  window.addEventListener("pagehide", () => {
    document.removeEventListener("selectionchange", onSelection);
    availableBlocks = null;
    selectionSource = null;
    section.remove();
  }, { once: true });
  return section;
}

// The selected-source function declaration is appended by the existing Rust asset handler.
export const loadSelectedPaidText = (root, body) => readSelectedPaidText(root, body);

// The delivery offer is deliberately carried separately from the grant JSON.
// The caller mounts only after successful cryptographic verification/render.
export async function loadLegacyPaidText(root, body) {
  const reply = await fetch("/api/v1/reader/chapters/" + root.dataset.chapterId + "/delivery-grants", {
    method: "POST", credentials: "same-origin", cache: "no-store",
    redirect: "error", referrerPolicy: "no-referrer",
    headers: {"Content-Type":"application/json", "X-CSRF-Token":root.dataset.csrfToken},
    body: JSON.stringify(body),
  });
  requireValue(reply.status === 200 && reply.ok && !reply.redirected);
  const decoded = await decryptPaidGrant(await reply.json(), root.dataset.chapterId, root.dataset.s3Origin);
  return {...decoded, readingOffer:reply.headers?.get?.("x-tor-reading-offer") || ""};
}

export function startFlowReading(article, csrf, offer) {
  if (!article?.isConnected || !article.querySelector(".reader-piece__text") ||
      !/^[A-Za-z0-9_-]{75}$/.test(offer || "") ||
      !/^[A-Za-z0-9_-]{43}$/.test(csrf || "") ||
      document.head.querySelector('meta[name="tor-reading-offer"]')) return;
  article.dataset.flowRendered = "1";
  article.dataset.flowFragmented = "1";
  article.dataset.flowReadingCsrf = csrf;
  const marker = document.createElement("meta");
  marker.name = "tor-reading-offer";
  marker.content = offer;
  const script = document.createElement("script");
  script.src = "/assets/flow-observations.js?reading=3";
  document.head.append(marker, script);
}
// No storage and no grants here. Reuse the purchase-bound writer after
// a deliberate scroll. Restoring a cursor or opening a dialog is not a read.
export function watchPaidPosition(article, blocks, stored, save) {
  const pieces = [...article.querySelectorAll(".reader-piece")];
  const events = new AbortController();
  const options = { passive: true, signal: events.signal };
  let timer = 0, intent = 0, dirty = false;
  const line = () => window.innerHeight * 0.32;
  // A rendered image marker changes the text-node offsets. For that block
  // only, stay at its known start rather than estimating a Markdown offset.
  const textNode = i => {
    const node = pieces[i].querySelector(".reader-piece__text")?.firstChild;
    return node?.nodeType === Node.TEXT_NODE && node.data === blocks[i] ? node : null;
  };
  const top = (node, offset) => {
    const range = document.createRange();
    range.setStart(node, offset);
    range.collapse(true);
    return range.getBoundingClientRect().top;
  };
  const restore = () => {
    if (location.hash || intent || window.scrollY > 15 || !article.isConnected) return;
    const i = stored.block_id - 1;
    if (!pieces[i] || !Number.isInteger(stored.char_offset) ||
        stored.char_offset < 0 || stored.char_offset > blocks[i].length) return;
    const node = textNode(i);
    const y = node ? top(node, stored.char_offset) : pieces[i].getBoundingClientRect().top;
    window.scrollTo({ top: window.scrollY + y - line(), behavior: "instant" });
    article.dataset.paidProgressRestored = "1";
  };
  if (stored.block_id) requestAnimationFrame(restore);
  const mark = () => { intent = performance.now() + 1800; };
  window.addEventListener("wheel", mark, options);
  window.addEventListener("touchmove", mark, options);
  window.addEventListener("pointerdown", event => {
    if (event.clientX >= document.documentElement.clientWidth) mark();
  }, options);
  window.addEventListener("keydown", event => {
    if (["PageDown", "PageUp", "Home", "End", "ArrowDown", "ArrowUp", " "].includes(event.key) &&
        !event.target.closest?.("input,textarea,select,button,summary,[role=dialog]")) mark();
  }, options);
  const flush = () => {
    clearTimeout(timer);
    if (!dirty || !article.isConnected || !pieces.length) return;
    dirty = false;
    let i = 0, end = pieces.length - 1;
    while (i < end) {
      const mid = Math.ceil((i + end) / 2);
      if (pieces[mid].getBoundingClientRect().top <= line()) i = mid;
      else end = mid - 1;
    }
    const node = textNode(i);
    let offset = 0, high = node ? Math.min(100000, node.length - 1) : 0;
    while (offset < high) {
      const mid = Math.ceil((offset + high) / 2);
      if (top(node, mid) <= line()) offset = mid;
      else high = mid - 1;
    }
    if (node && offset && /[\uDC00-\uDFFF]/.test(node.data[offset])) offset--;
    save(i + 1, offset, true);
  };
  window.addEventListener("scroll", () => {
    if (!intent || performance.now() > intent) return;
    dirty = true;
    clearTimeout(timer);
    timer = setTimeout(flush, 1200);
  }, options);
  document.addEventListener("visibilitychange", () => { if (document.hidden) flush(); }, options);
  return () => { flush(); events.abort(); };
}

export async function startPaidReader(root) {
  const chapter = checkedId(root.dataset.chapterId);
  const purchase = checkedId(root.dataset.purchaseId);
  const csrf = root.dataset.csrfToken;
  const s3Origin = root.dataset.s3Origin;
  requireValue(/^[A-Za-z0-9_-]{43}$/.test(csrf || ""));
  const status = root.querySelector("[data-paid-status]");
  const article = root.querySelector("[data-paid-content]");
  const resume = root.querySelector("[data-paid-resume]");
  const completion = root.querySelector("[data-paid-completion]");
  requireValue(status && article && resume && completion);
  status.textContent = "Загружаем главу…";
  const { versionId, text, plaintextSha256, readingOffer } = root.dataset.paidVerifiedSource === "1"
    ? await loadSelectedPaidText(root, { purchase_id: purchase })
    : await loadLegacyPaidText(root, { purchase_id: purchase });
  let revision = 0;
  const url = "/api/v1/me/progress/purchased";
  const lookup = new URLSearchParams({
    chapter_id: chapter, purchase_id: purchase, version_id: versionId,
  });
  const stored = await api(url + "?" + lookup.toString());
  requireValue(stored.chapter_id === chapter && stored.version_id === versionId &&
    Number.isSafeInteger(stored.revision) && stored.revision >= 0);
  revision = stored.revision;
  const showPrivateImage = privateImageLoader(
    root, chapter, versionId, purchase, csrf, s3Origin
  );
  let pending = null, finishing = false, queued = null;
  let progressBlocked = false;
  // The C-owned cursor is monotonic: an identical or older button click must
  // never issue a second CAS PUT and incorrectly block later progress.
  let acknowledgedPlace = stored.block_id == null ? null :
    { blockId: stored.block_id, charOffset: stored.char_offset };
  const save = (blockId, charOffset, automatic = false) => {
    if (finishing || progressBlocked || blockId < 1 || blockId > last + 1) return;
    // The existing PUT recognizes the exact end of the last nonblank
    // block as a completion. Reserve that position for the explicit POST.
    const block = blocks[blockId - 1];
    charOffset = Math.min(100000, charOffset, block.length - (blockId === last + 1 ? 1 : 0));
    if (charOffset && /[\uDC00-\uDFFF]/.test(block[charOffset])) charOffset--;
    if (pending) {
      queued = [blockId, charOffset, automatic];
      return;
    }
    if (acknowledgedPlace &&
        (blockId < acknowledgedPlace.blockId ||
         (blockId === acknowledgedPlace.blockId &&
          charOffset <= acknowledgedPlace.charOffset))) {
      if (!automatic) resume.textContent = "Место уже сохранено здесь или дальше.";
      return;
    }
    pending = savePaidProgressWithReconcile(
      api, url, lookup.toString(), {
        chapter_id: chapter, purchase_id: purchase, version_id: versionId,
        block_id: blockId, char_offset: charOffset, expected_revision: revision,
      }, csrf
    ).then(result => {
      if (result) {
        revision = result.revision;
        acknowledgedPlace = { blockId, charOffset };
        resume.textContent = result.recovered
          ? "Место чтения подтверждено после восстановления связи." : "Место сохранено.";
      } else {
        progressBlocked = true;
        resume.textContent = "Не удалось подтвердить сохранение. Обновите страницу и проверьте доступ.";
      }
    }).finally(() => {
      pending = null;
      const next = queued;
      queued = null;
      if (next) save(...next);
    });
  };
  const blocks = renderPaidBlocks(article, text, save, showPrivateImage);
  const last = blocks.findLastIndex(block => block.trim());
  requireValue(last >= 0);
  const stopTracking = watchPaidPosition(article, blocks, stored, save);
  installPaidIssueReporter(root, article, blocks, chapter, purchase, versionId, csrf);
  void installPaidComments(root, article, blocks, chapter, purchase, versionId, csrf);
  // A BFCache return must ask D again, not resurrect decrypted text and Blob
  // URLs from a previously authorized purchase that may have been refunded.
  window.addEventListener("pagehide", () => {
    stopTracking();
    article.replaceChildren();
    status.textContent = "Защищённая глава закрыта.";
  }, { once: true });
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) window.location.reload();
  });
  if (stored.block_id && document.getElementById("p-" + stored.block_id)) {
    const anchor = document.createElement("a");
    anchor.href = "#p-" + stored.block_id;
    anchor.textContent = "К сохранённому месту";
    resume.replaceChildren(anchor);
  } else {
    resume.textContent = "";
  }
  // A bookmark or download is not proof of completion. Only this separate,
  // user-initiated action may request a C completion from a G-sealed anchor.
  const finishUrl = "/api/v1/me/progress/purchased/complete";
  const capability = await api(finishUrl + "?" + lookup.toString());
  completion.hidden = false;
  if (capability.completed) {
    completion.textContent = "Глава уже отмечена прочитанной.";
  } else if (!capability.available) {
    completion.textContent = "Для этой редакции отметка прочтения пока недоступна.";
  } else {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "button reader-paid__finish";
    button.textContent = "Глава прочитана";
    const message = document.createElement("span");
    message.setAttribute("role", "status");
    message.setAttribute("aria-live", "polite");
    button.addEventListener("click", async () => {
      button.disabled = true;
      message.textContent = "Сохраняем прочтение…";
      finishing = true;
      try {
        if (pending) await pending;
        if (progressBlocked) {
          message.textContent = "Обновите страницу перед отметкой о прочтении.";
          return;
        }
        const result = await api(finishUrl, {
          method: "POST",
          headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
          body: JSON.stringify({
            chapter_id: chapter, purchase_id: purchase, version_id: versionId,
            block_id: last + 1, char_offset: blocks[last].length,
            expected_revision: revision, plaintext_sha256: plaintextSha256,
          }),
        });
        requireValue(result.status === "completed" || result.status === "already_completed");
        completion.replaceChildren(document.createTextNode("Глава отмечена прочитанной. "));
        const ranking = document.createElement("a");
        ranking.href = "/me/rankings";
        ranking.textContent = "Открыть мой рейтинг";
        ranking.className = "text-link";
        completion.append(ranking);
      } catch {
        button.disabled = false;
        finishing = false;
        message.textContent = "Не удалось отметить главу. Проверьте доступ и повторите.";
      }
    });
    completion.replaceChildren(button, message);
  }
  status.textContent = "";
  startFlowReading(article, csrf, readingOffer);
}

if (typeof document !== "undefined") {
  const root = document.querySelector("[data-paid-chapter-reader]");
  if (root) {
    installPaidReaderSettings(root);
    startPaidReader(root).catch(() => {
      const status = root.querySelector("[data-paid-status]");
      if (status) status.textContent = "Не удалось открыть главу. Проверьте доступ и повторите попытку.";
      const article = root.querySelector("[data-paid-content]");
      if (article) article.replaceChildren();
    });
  }
}
