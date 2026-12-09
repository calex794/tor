// Appended to the existing paid ES module by pages::paid_reader_script.
// Only explicitly marked paid/Layer shells may request this private text.
async function readSelectedPaidText(root, provenance) {
  const chapter = checkedId(root.dataset.chapterId);
  const csrf = root.dataset.csrfToken;
  requireValue(root.dataset.paidVerifiedSource === "1" &&
    /^[A-Za-z0-9_-]{43}$/.test(csrf || ""));
  const expectedVersion = provenance.purchase_id ? checkedId(root.dataset.expectedVersion) : null;
  const reply = await fetch("/api/v1/reader/chapters/" + chapter + "/delivery-grants", {
    method: "POST", credentials: "same-origin", cache: "no-store",
    redirect: "error", referrerPolicy: "no-referrer",
    headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf, "Accept": "text/plain" },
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
  return { versionId, text, plaintextSha256: sha };
}
