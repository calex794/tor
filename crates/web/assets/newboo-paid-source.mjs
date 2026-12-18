// Appended to the existing paid ES module by pages::paid_reader_script.
// Only explicitly marked paid/Layer shells may request this private text.
async function readSelectedPaidText(root, provenance) {
  const chapter = checkedId(root.dataset.chapterId);
  const csrf = root.dataset.csrfToken;
  requireValue(root.dataset.paidVerifiedSource === "1" &&
    /^[A-Za-z0-9_-]{43}$/.test(csrf || ""));
  delete root.dataset.paidVerifiedAssets;
  const expectedVersion = provenance.purchase_id ? checkedId(root.dataset.expectedVersion) : null;
  const reply = await fetch("/api/v1/reader/chapters/" + chapter + "/delivery-grants", {
    method: "POST", credentials: "same-origin", cache: "no-store",
    redirect: "error", referrerPolicy: "no-referrer",
    headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf, "Accept": "text/plain",
      "X-Tor-Paid-Assets": "same-origin-v1" },
    body: JSON.stringify(provenance),
  });
  requireValue(reply.ok && reply.status === 200 && !reply.redirected &&
    /^text\/plain\b/i.test(reply.headers.get("content-type") || "") &&
    reply.headers.get("x-tor-paid-chapter-id") === chapter);
  const versionId = checkedId(reply.headers.get("x-tor-paid-version-id"));
  const sha = reply.headers.get("x-tor-paid-sha256");
  const sizeRaw = reply.headers.get("x-tor-paid-size");
  requireValue((expectedVersion === null || expectedVersion === versionId) &&
    /^[a-f0-9]{64}$/.test(sha || "") && /^[1-9][0-9]{0,5}$/.test(sizeRaw || ""));
  const size = Number(sizeRaw);
  requireValue(size <= 200000 && reply.body);
  const reader = reply.body.getReader(), bytes = new Uint8Array(size);
  let offset = 0, complete = false;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) { complete = true; break; }
      requireValue(value instanceof Uint8Array && offset + value.byteLength <= size);
      bytes.set(value, offset);
      offset += value.byteLength;
    }
  } finally {
    if (!complete) await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
  requireValue(offset === size);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  requireValue(Array.from(digest, b => b.toString(16).padStart(2, "0")).join("") === sha);
  const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  requireValue(text.length > 0 && !text.includes("\0") && [...text].length <= 50000);
  if (reply.headers.get("x-tor-paid-assets") === "same-origin-v1") {
    root.dataset.paidVerifiedAssets = "same-origin-v1";
  }
  return { versionId, text, plaintextSha256: sha, readingOffer: reply.headers.get("x-tor-reading-offer") || "" };
}

// Only negotiated shells use this path. No provider URL or key, no fallback.
async function readSelectedPaidAsset(chapter, version, id, purchase, csrf) {
  checkedId(chapter);
  checkedId(version);
  requireValue(/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id));
  requireValue(/^[A-Za-z0-9_-]{43}$/.test(csrf || ""));
  const provenance = purchase === null ? { source: "layer" } : { purchase_id: checkedId(purchase) };
  const reply = await fetch("/api/v1/reader/chapters/" + chapter + "/assets/" + id + "/delivery-grants", {
    method: "POST", credentials: "same-origin", cache: "no-store",
    redirect: "error", referrerPolicy: "no-referrer",
    headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf,
      "Accept": "image/png, image/jpeg, image/webp", "X-Tor-Paid-Version-Id": version },
    body: JSON.stringify(provenance),
  });
  const mime = reply.headers.get("content-type");
  const sizeRaw = reply.headers.get("x-tor-paid-asset-size");
  const sha = reply.headers.get("x-tor-paid-asset-sha256");
  requireValue(reply.ok && reply.status === 200 && !reply.redirected &&
    ["image/png", "image/jpeg", "image/webp"].includes(mime) &&
    reply.headers.get("x-tor-paid-chapter-id") === chapter &&
    reply.headers.get("x-tor-paid-version-id") === version &&
    reply.headers.get("x-tor-paid-object-id") === id &&
    reply.headers.get("cache-control") === "private, no-store" &&
    reply.headers.get("cross-origin-resource-policy") === "same-origin" &&
    /^[1-9][0-9]{0,6}$/.test(sizeRaw || "") && /^[a-f0-9]{64}$/.test(sha || ""));
  const size = Number(sizeRaw);
  requireValue(size >= 16 && size <= MAX_MEDIA_BYTES && reply.body);
  const reader = reply.body.getReader(), bytes = new Uint8Array(size);
  let offset = 0, complete = false;
  try {
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) { complete = true; break; }
        requireValue(value instanceof Uint8Array && offset + value.byteLength <= size);
        bytes.set(value, offset);
        offset += value.byteLength;
      }
    } finally {
      if (!complete) await reader.cancel().catch(() => {});
      reader.releaseLock();
    }
    requireValue(offset === size);
    const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
    requireValue(Array.from(digest, b => b.toString(16).padStart(2, "0")).join("") === sha);
    const info = boundedImageInfo(bytes);
    requireValue(info.mime === mime);
    const blob = new Blob([bytes], { type: mime });
    const bitmap = await createImageBitmap(blob);
    try {
      requireValue(bitmap.width === info.width && bitmap.height === info.height);
    } finally {
      bitmap.close();
    }
    verifiedMediaInfo.set(blob, { width: info.width, height: info.height });
    return blob;
  } finally {
    bytes.fill(0);
  }
}
