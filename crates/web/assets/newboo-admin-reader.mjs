// S065: the site administrator's private reader. No purchase_id, direct
// wallet progress, key, signed URL or decrypted chapter is persisted.
import {
  decryptPaidGrant, decryptPaidAsset, renderPaidBlocks,
} from "/assets/paid-reader.mjs";

function requireValue(value) {
  if (!value) throw new Error("Административное чтение недоступно.");
}

async function adminGrant(chapter, csrf, imageId = null) {
  const path = "/api/v1/reader/chapters/" + chapter +
    (imageId ? "/assets/" + imageId : "") + "/delivery-grants";
  const response = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-CSRF-Token": csrf },
    credentials: "same-origin",
    redirect: "error",
    cache: "no-store",
    referrerPolicy: "no-referrer",
    body: JSON.stringify({ source: "administrator" }),
  });
  requireValue(response.ok && response.status === 200);
  return response.json();
}

// The privileged POST is audited before returning this metadata-only grant.
// As with the public loader, fetch bytes directly and verify before rendering.
async function freeEdition(payload, chapter, origin) {
  requireValue(payload.schema === "tor.free-s3-grant.v1" && payload.chapter_id === chapter &&
    /^[1-9][0-9]{0,18}$/.test(payload.version_id || "") &&
    /^[a-f0-9]{64}$/.test(payload.sha256 || "") &&
    Number.isInteger(payload.size_bytes) && payload.size_bytes > 0 && payload.size_bytes <= 200000 &&
    typeof payload.url === "string" && payload.url.length <= 4096);
  const target = new URL(payload.url), allowed = new URL(origin);
  requireValue(target.origin === allowed.origin && target.username === "" && target.password === "" &&
    target.hash === "" && (target.protocol === "https:" || target.protocol === "http:" &&
      ["localhost", "127.0.0.1"].includes(target.hostname)) &&
    target.pathname.endsWith(`/private/free-chapters/${chapter}/${payload.version_id}.md`) &&
    target.searchParams.getAll("X-Amz-Signature").length === 1 &&
    /^[a-f0-9]{64}$/.test(target.searchParams.get("X-Amz-Signature") || "") &&
    /^\d+$/.test(target.searchParams.get("X-Amz-Expires") || "") &&
    Number(target.searchParams.get("X-Amz-Expires")) <= 120);
  const controller = new AbortController(), timer = setTimeout(() => controller.abort(), 15000);
  let reader;
  try {
    const response = await fetch(target, { credentials: "omit", cache: "no-store", redirect: "error",
      mode: "cors", referrerPolicy: "no-referrer", signal: controller.signal });
    requireValue(response.status === 200 && !response.redirected && response.body);
    reader = response.body.getReader(); const parts = []; let size = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.length; requireValue(size <= payload.size_bytes); parts.push(value);
    }
    requireValue(size === payload.size_bytes);
    const bytes = new Uint8Array(size); let offset = 0;
    for (const part of parts) { bytes.set(part, offset); offset += part.length; }
    const hash = [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))]
      .map(b => b.toString(16).padStart(2, "0")).join("");
    requireValue(hash === payload.sha256);
    const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    requireValue(!text.includes("\0") && [...text].length <= 50000);
    return { versionId: payload.version_id, text };
  } finally {
    clearTimeout(timer);
    if (reader) { try { await reader.cancel(); } finally { reader.releaseLock(); } }
  }
}

async function adminUnsealed(chapter, csrf, freeOrigin) {
  const response = await fetch(
    "/api/v1/reader/chapters/" + chapter + "/odmen-unsealed", {
      method: "POST",
      headers: { "X-CSRF-Token": csrf },
      credentials: "same-origin",
      redirect: "error",
      cache: "no-store",
      referrerPolicy: "no-referrer",
    }
  );
  requireValue(response.ok && response.status === 200);
  const payload = await response.json();
  if (payload.schema === "tor.free-s3-grant.v1") return freeEdition(payload, chapter, freeOrigin);
  requireValue(payload.schema === "tor.admin_unsealed.v1" &&
    payload.chapter_id === chapter &&
    /^[1-9][0-9]{0,18}$/.test(payload.version_id || "") &&
    typeof payload.body_markdown === "string" &&
    payload.body_markdown.length > 0 && payload.body_markdown.length <= 200000);
  return { versionId: payload.version_id, text: payload.body_markdown };
}

async function adminHistory(chapter, csrf, version = null) {
  const path = "/api/v1/reader/chapters/" + chapter + "/odmen-history" +
    (version === null ? "" : "/" + version);
  const response = await fetch(path, {
    method: "POST",
    headers: { "X-CSRF-Token": csrf },
    credentials: "same-origin",
    redirect: "error",
    cache: "no-store",
    referrerPolicy: "no-referrer",
  });
  requireValue(response.ok && response.status === 200);
  return response.json();
}

async function adminSealedHistory(chapter, csrf, version = null, image = null) {
  const base = "/api/v1/reader/chapters/" + chapter + "/odmen-sealed-history";
  const path = version === null ? base : base + "/" + version +
    (image === null ? "/delivery-grants" :
      "/assets/" + image + "/delivery-grants");
  const response = await fetch(path, {
    method: "POST",
    headers: { "X-CSRF-Token": csrf },
    credentials: "same-origin",
    redirect: "error",
    cache: "no-store",
    referrerPolicy: "no-referrer",
  });
  requireValue(response.ok && response.status === 200);
  return response.json();
}

export async function startAdministratorReader(root) {
  const chapter = root.dataset.chapterId;
  const csrf = root.dataset.csrfToken;
  const s3Origin = root.dataset.s3Origin;
  const freeOrigin = root.dataset.freeS3Origin;
  const unsealed = root.dataset.adminUnsealed === "true";
  const status = root.querySelector("[data-admin-status]");
  const article = root.querySelector("[data-admin-content]");
  requireValue(
    /^[1-9][0-9]{0,18}$/.test(chapter || "") &&
    /^[A-Za-z0-9_-]{43}$/.test(csrf || "") &&
    typeof s3Origin === "string" && (unsealed || s3Origin.length > 0) &&
    ["true", "false"].includes(root.dataset.adminUnsealed) &&
    status && article
  );
  const liveUrls = new Map();
  let closed = false;
  let active = 0;
  let observer = null;
  const tasks = [];
  const known = new Map();
  let selectedHistorical = false;
  let renderSequence = 0;
  // Display only chapter-local version numbers, never database IDs.
  const markReady = number => {
    root.dataset.adminLoadedVersionNo = String(number);
    status.textContent = "";
  };

  const clear = () => {
    closed = true;
    observer?.disconnect();
    for (const url of liveUrls.values()) URL.revokeObjectURL(url);
    liveUrls.clear();
    tasks.length = 0;
    known.clear();
    article.replaceChildren();
    delete root.dataset.adminLoadedVersionNo;
    status.textContent = "Административная глава закрыта.";
  };
  window.addEventListener("pagehide", clear, { once: true });
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) location.reload();
  });

  let { versionId, text } = unsealed
    ? await adminUnsealed(chapter, csrf, freeOrigin)
    : await decryptPaidGrant(await adminGrant(chapter, csrf), chapter, s3Origin);
  if (closed) return;

  async function show({ frame, id, alt }) {
    if (closed || !frame.isConnected) return;
    const atVersion = versionId;
    const historical = selectedHistorical;
    const atSequence = renderSequence;
    try {
      const asset = historical
        ? await adminSealedHistory(chapter, csrf, atVersion, id)
        : await adminGrant(chapter, csrf, id);
      const blob = await decryptPaidAsset(
        asset, chapter, atVersion, id, s3Origin
      );
      if (closed || !frame.isConnected || atSequence !== renderSequence) return;
      while (liveUrls.size >= 12) {
        const [oldFrame, oldUrl] = liveUrls.entries().next().value;
        liveUrls.delete(oldFrame);
        URL.revokeObjectURL(oldUrl);
        oldFrame.textContent = "Изображение выгружено из памяти.";
      }
      const url = URL.createObjectURL(blob);
      liveUrls.set(frame, url);
      const image = document.createElement("img");
      image.className = "reader-content__image";
      image.alt = alt;
      image.loading = "lazy";
      image.referrerPolicy = "no-referrer";
      image.addEventListener("load", () => frame.classList.add("is-loaded"), { once: true });
      image.addEventListener("error", () => {
        URL.revokeObjectURL(url);
        if (liveUrls.get(frame) === url) liveUrls.delete(frame);
        frame.textContent = "Не удалось открыть иллюстрацию.";
      }, { once: true });
      image.src = url;
      frame.replaceChildren(image);
    } catch {
      if (!closed && frame.isConnected) frame.textContent = "Иллюстрация недоступна.";
    }
  }
  function drain() {
    while (!closed && active < 2 && tasks.length) {
      const task = tasks.shift();
      if (!task.frame.isConnected) continue;
      active++;
      show(task).finally(() => {
        active--;
        drain();
      });
    }
  }
  function schedule(frame) {
    const task = known.get(frame);
    if (!task || closed) return;
    known.delete(frame);
    tasks.push(task);
    drain();
  }
  if (typeof IntersectionObserver === "function") {
    observer = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        observer.unobserve(entry.target);
        schedule(entry.target);
      }
    }, { rootMargin: "300px" });
  }

  // Reuse the exact private-image marker parser. Remove the direct reader's
  // "save place" buttons: admin inspection is not a purchased reading fact.
  // Unsealed drafts may contain asset markers without B/G attachments:
  // render those markers as inert text rather than guessing private assets.
  const onImage = (frame, id, alt) => {
    requireValue(known.size < 64);
    known.set(frame, { frame, id, alt });
    if (observer) observer.observe(frame);
    else schedule(frame);
  };
  renderPaidBlocks(article, text, () => {}, unsealed ? null : onImage);
  for (const button of article.querySelectorAll(".reader-save-button")) {
    button.remove();
  }
  // All editions share a generation, so a stale response can never repaint
  // another revision or reveal private content after a later choice.
  const beginVersionChange = () => {
    const request = ++renderSequence;
    observer?.disconnect();
    tasks.length = 0;
    known.clear();
    for (const url of liveUrls.values()) URL.revokeObjectURL(url);
    liveUrls.clear();
    article.replaceChildren();
    delete root.dataset.adminLoadedVersionNo;
    return request;
  };
  status.textContent = "Текущая редакция";
  // A single visible selector merges the authorized metadata lists. Delivery
  // remains scoped to the exact selected edition and its original entitlement.
  const entries = new Map();
  async function collectHistory(load, schema, sealed) {
    try {
      const history = await load(chapter, csrf);
      requireValue(history.schema === schema && history.chapter_id === chapter &&
        Array.isArray(history.versions) && history.versions.length <= 100);
      requireValue(history.versions.every(entry =>
        /^[1-9][0-9]{0,18}$/.test(entry.version_id || "") &&
        Number.isSafeInteger(entry.version_no) && entry.version_no > 0));
      for (const entry of history.versions) {
        entries.set(entry.version_id, { ...entry, sealed });
      }
    } catch {
      // An unavailable history list does not close an already verified edition.
    }
  }
  await collectHistory(adminHistory, "tor.admin_history.v1", false);
  if (s3Origin) {
    await collectHistory(adminSealedHistory, "tor.admin_sealed_history.v1", true);
  }
  if (closed) return;
  if (!entries.size) return;
  const select = document.createElement("select");
  select.className = "ui-input";
  select.setAttribute("aria-label", "История редакций");
  const label = document.createElement("label");
  label.className = "reader-page__edition-picker";
  for (const entry of [...entries.values()].sort((a, b) => b.version_no - a.version_no)) {
    const option = document.createElement("option");
    option.value = entry.version_id;
    option.textContent = "Редакция " + entry.version_no;
    option.selected = entry.version_id === versionId;
    select.append(option);
  }
  const current = entries.get(versionId);
  if (!current) select.selectedIndex = -1;
  else markReady(current.version_no);
  label.append(select);
  status.after(label);
  select.addEventListener("change", async () => {
    const entry = entries.get(select.value);
    if (!entry || closed) return;
    const request = beginVersionChange();
    const chosen = entry.version_id;
    status.textContent = "Проверка доступа к редакции…";
    try {
      let loaded;
      if (entry.sealed) {
        const grant = await adminSealedHistory(chapter, csrf, chosen);
        requireValue(grant.schema === "tor.paid_delivery.v1" &&
          grant.chapter_id === chapter && grant.version_id === chosen);
        loaded = await decryptPaidGrant(grant, chapter, s3Origin);
      } else {
        const old = await adminHistory(chapter, csrf, chosen);
        if (old.schema === "tor.free-s3-grant.v1") {
          loaded = await freeEdition(old, chapter, freeOrigin);
        } else {
          requireValue(old.schema === "tor.admin_unsealed.v1" &&
            old.chapter_id === chapter && old.version_id === chosen &&
            typeof old.body_markdown === "string" &&
            old.body_markdown.length > 0 && old.body_markdown.length <= 200000);
          loaded = { versionId: old.version_id, text: old.body_markdown };
        }
      }
      requireValue(loaded.versionId === chosen);
      if (closed || request !== renderSequence) return;
      versionId = chosen;
      selectedHistorical = entry.sealed;
      renderPaidBlocks(article, loaded.text, () => {}, entry.sealed ? onImage : null);
      for (const button of article.querySelectorAll(".reader-save-button")) button.remove();
      markReady(entry.version_no);
    } catch {
      if (closed || request !== renderSequence) return;
      article.replaceChildren();
      status.textContent = "Не удалось открыть редакцию.";
    }
  });
}

if (typeof document !== "undefined") {
  const root = document.querySelector("[data-admin-chapter-reader]");
  if (root) {
    startAdministratorReader(root).catch(() => {
      root.querySelector("[data-admin-content]")?.replaceChildren();
      const status = root.querySelector("[data-admin-status]");
      if (status) status.textContent = "Административный доступ недоступен.";
    });
  }
}
