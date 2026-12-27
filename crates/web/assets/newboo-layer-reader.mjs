// D-05/H: Layer CURRENT edition, using the same verified ciphertext +
// browser WebCrypto implementation as pinned direct purchases. No purchase
// progress, entitlement cache, signed URL or DEK is persisted.
import * as paidReader from "/assets/paid-reader.mjs";
const { loadLegacyPaidText, loadSelectedPaidText, readerBlocks, startFlowReading } = paidReader;

function requireValue(ok) {
  if (!ok) throw new Error("Не удалось безопасно открыть главу Layer.");
}

export async function startLayerReader(root) {
  const chapter = root.dataset.chapterId;
  const csrf = root.dataset.csrfToken;
  const s3Origin = root.dataset.s3Origin;
  const status = root.querySelector("[data-layer-status]");
  const article = root.querySelector("[data-layer-content]");
  requireValue(
    /^[1-9][0-9]{0,18}$/.test(chapter || "") &&
    /^[A-Za-z0-9_-]{43}$/.test(csrf || "") &&
    typeof s3Origin === "string" && s3Origin.length > 0 &&
    status && article
  );

  const { versionId, text, readingOffer } = root.dataset.paidVerifiedSource === "1"
    ? await loadSelectedPaidText(root, { source: "layer" })
    : await loadLegacyPaidText(root, { source: "layer" });

  // Render text nodes only: never interpret decrypted Markdown as HTML.
  // Purchased progress/completion APIs require a purchase_id and MUST NOT
  // be reused for a Layer-only subscription.
  let blocks;
  if (root.dataset.paidVerifiedAssets === "same-origin-v1") {
    const loadImage = paidReader.privateImageLoader(root, chapter, versionId, null, csrf, s3Origin);
    blocks = paidReader.renderPaidBlocks(article, text, null, loadImage);
  } else {
    const sections = document.createDocumentFragment();
    blocks = readerBlocks(text);
    blocks.forEach((block, index) => {
      const section = document.createElement("section");
      section.className = "reader-piece";
      section.id = "layer-p-" + (index + 1);
      const paragraph = document.createElement("p");
      paragraph.className = "reader-piece__text reader-markdown";
      paragraph.textContent = block;
      section.append(paragraph);
      sections.append(section);
    });
    article.replaceChildren(sections);
  }
  status.textContent = "";
  const stop = watchLayerPosition(article, blocks, root.dataset.layerTab, versionId, status);
  window.addEventListener("pagehide", () => {
    stop?.();
    article.replaceChildren();
    status.textContent = "Защищённая глава закрыта.";
  }, { once: true });
  window.addEventListener("pageshow", event => {
    if (event.persisted) window.location.reload();
  });
  startFlowReading(article, csrf, readingOffer);
}

// Only called after a fresh grant and verified render. Scope changes for
// every chapter and login. The version comes from the grant, never storage.
// sessionStorage is per tab. There is no cross-device Layer progress API.
export function watchLayerPosition(article, blocks, scope, version, status) {
  if (!/^[a-f0-9]{64}$/.test(scope || "") || !/^[1-9]\d{0,18}$/.test(version || "") ||
      !blocks.length || typeof paidReader.watchPaidPosition !== "function") return;
  const key = "tor.layer.v1." + scope + "." + version;
  let previous;
  try { previous = sessionStorage.getItem(key); } catch { return; }
  const valid = (id, offset) => Number.isInteger(id) && id > 0 && id <= blocks.length &&
    Number.isInteger(offset) && offset >= 0 && offset <= 100000 &&
    offset < blocks[id - 1].length && !/[\uDC00-\uDFFF]/.test(blocks[id - 1][offset]);
  const stored = {};
  if (previous !== null) {
    const match = /^([1-9]\d{0,2}):(\d{1,6})$/.exec(previous);
    if (match && valid(Number(match[1]), Number(match[2]))) {
      stored.block_id = Number(match[1]);
      stored.char_offset = Number(match[2]);
    }
  }
  let blocked = false, noticeTimer;
  const save = (id, offset, automatic) => {
    if (blocked || !valid(id, offset)) return;
    try {
      if (noticeTimer) clearTimeout(noticeTimer);
      if (sessionStorage.getItem(key) !== previous) {
        blocked = true;
        status.textContent = "Место чтения изменилось. Обновите страницу.";
        return;
      }
      const next = id + ":" + offset;
      if (next !== previous) sessionStorage.setItem(key, next);
      previous = next;
      status.textContent = "Место чтения сохранено в этой вкладке.";
      if (typeof window !== "undefined") {
        noticeTimer = window.setTimeout(() => { status.textContent = ""; }, 2500);
      }
    } catch {
      blocked = true;
      status.textContent = "Не удалось сохранить место чтения в этой вкладке.";
    }
  };
  const button = document.createElement("button");
  button.type = "button";
  button.hidden = true;
  button.className = "reader-save-button";
  button.textContent = "Сохранить место в этой вкладке";
  button.setAttribute("data-reader-bookmark", "");
  button.addEventListener("click", () => {
    button.hidden = true;
    save(Number(button.dataset.blockIndex), 0, false);
  });
  article.after(button);
  const stop = paidReader.watchPaidPosition(article, blocks, stored, save);
  return () => { stop(); if (noticeTimer) clearTimeout(noticeTimer); button.remove(); };
}

if (typeof document !== "undefined") {
  const root = document.querySelector("[data-layer-chapter-reader]");
  if (root) {
    const observeEnd = installLayerToc(root);
    startLayerReader(root).then(() => observeEnd?.()).catch(() => {
      const status = root.querySelector("[data-layer-status]");
      if (status) status.textContent = "Доступ к главе недоступен. Проверьте подписку.";
      const article = root.querySelector("[data-layer-content]");
      if (article) article.replaceChildren();
    });
  }
}


// D-05/H: Layer TOC is navigation metadata, never an alternative paid grant.
function installLayerToc(root) {
  const detail = root.querySelector("[data-layer-toc]");
  const modal = detail?.querySelector("[data-layer-toc-modal]");
  const scroll = detail?.querySelector("[data-layer-toc-scroll]");
  const list = detail?.querySelector("[data-layer-toc-list]");
  const close = detail?.querySelector("[data-layer-toc-close]");
  const backdrop = detail?.querySelector("[data-layer-toc-backdrop]");
  const trigger = detail?.querySelector("summary");
  const status = detail?.querySelector("[data-layer-toc-status]");
  const current = list?.querySelector('[data-toc-state="current"]');
  if (!detail || !modal || !scroll || !list || !close ||
      !backdrop || !trigger || !status || !current) return;

  const id = root.dataset.chapterId;
  const validId = value => typeof value === "string" &&
    /^[1-9][0-9]{0,18}$/.test(value);
  const validCursor = value => typeof value === "string" &&
    /^(?:[1-9][0-9]{0,18}:)?[1-9][0-9]{0,9}\.[1-9][0-9]{0,18}$/.test(value);
  if (!validId(id)) return;
  const endpoint = "/api/v1/reader/layer/" + id + "/toc/window";
  const revision = root.dataset.tocRevision;
  const prefix = /^[1-9][0-9]{0,18}$/.test(revision || "") ? revision + ":" : "";
  const initial = prefix + current.dataset.tocNo + "." + current.dataset.tocId;
  if (!validCursor(initial)) return;
  const seen = new Set([current.dataset.tocId]);
  let before = initial, after = initial;
  let loading = false, opened = false;
  let previousOverflow = "";

  function safeItem(item) {
    return item && validId(item.chapter_id) &&
      Number.isSafeInteger(item.chapter_no) && item.chapter_no > 0 &&
      typeof item.title === "string" && item.title.length <= 1000 &&
      ["layer", "free", "archived_free"].includes(item.access_level);
  }
  function render(item) {
    const row = document.createElement("li");
    row.className = "reader-paid__toc-row";
    row.classList.add(item.access_level === "layer" ?
      "reader-paid__toc-row--owned" : "reader-paid__toc-row--free");
    row.dataset.tocId = item.chapter_id;
    row.dataset.tocNo = String(item.chapter_no);
    row.dataset.tocState = item.access_level;
    const link = document.createElement("a");
    // An ordinary-deleted FREE book cannot be reopened via public /reader.
    // The private endpoint requires an old paid Layer origin and frozen V1.
    link.href = (item.access_level === "layer" ? "/read/layer/" :
      item.access_level === "archived_free" ? "/read/layer/free/" : "/reader/") +
      item.chapter_id;
    const title = document.createElement("span");
    title.className = "reader-paid__toc-title";
    title.textContent = "Глава " + item.chapter_no + ". " + item.title;
    const badge = document.createElement("span");
    badge.className = "reader-paid__toc-badge reader-paid__toc-badge--" +
      (item.access_level === "layer" ? "owned" : "free");
    badge.textContent = item.access_level === "layer" ? "Layer" :
      item.access_level === "archived_free" ? "Архив Layer" : "Бесплатно";
    link.append(title, badge);
    row.append(link);
    return row;
  }
  const article = root.querySelector("[data-layer-content]");
  let nav = null, topNav = null;
  let expired = false;
  function showAdjacent() {
    if (!article?.childElementCount || expired) return;
    const adjacent = document.createDocumentFragment();
    for (const [row, rel, label] of [
      [current.previousElementSibling, "prev", "Предыдущая"],
      [current.nextElementSibling, "next", "Следующая"],
    ]) {
      // Only reuse a link rendered from the server-checked TOC window.
      const source = row?.querySelector("a[href]");
      if (!source) continue;
      const link = document.createElement("a");
      link.rel = rel;
      link.href = source.getAttribute("href");
      link.textContent = label;
      link.setAttribute("aria-label", label + " глава");
      adjacent.append(link);
    }
    if (!adjacent.childElementCount) return;
    if (!nav) {
      nav = document.createElement("nav");
      nav.className = "chapter-navigation";
      topNav = nav.cloneNode(false);
      topNav.dataset.readerNav = "top";
      topNav.setAttribute("aria-label", "Главы над текстом");
      nav.dataset.readerNav = "bottom";
      nav.setAttribute("aria-label", "Главы под текстом");
      article.before(topNav);
      article.after(nav);
    }
    topNav.replaceChildren(adjacent.cloneNode(true));
    nav.replaceChildren(adjacent);
  }
  async function load(side) {
    if (loading || expired) return;
    const cursor = side === "before" ? before : after;
    if (!validCursor(cursor)) return;
    loading = true;
    status.textContent = "Загрузка глав…";
    const top = scroll.scrollTop, height = scroll.scrollHeight;
    try {
      const params = new URLSearchParams({ [side]: cursor, limit: "36" });
      const reply = await fetch(endpoint + "?" + params, {
        credentials: "same-origin", cache: "no-store",
        headers: { Accept: "application/json" }
      });
      if ([401, 403, 404, 409].includes(reply.status)) {
        expired = true;
        nav?.remove();
        topNav?.remove();
        list.replaceChildren(current);
        before = null;
        after = null;
        status.textContent = reply.status === 409
          ? "Порядок глав изменился. Обновите страницу."
          : "Доступ к главам изменился. Обновите страницу.";
        return;
      }
      if (!reply.ok) throw new Error("Layer access unavailable");
      const page = await reply.json();
      if (!page || !Array.isArray(page.items) || page.items.length > 36 ||
          !page.items.every(safeItem) ||
          (page.next_cursor != null && !validCursor(page.next_cursor))) {
        throw new Error("Invalid Layer TOC response");
      }
      const fragment = document.createDocumentFragment();
      for (const item of page.items) {
        if (seen.has(item.chapter_id)) continue;
        seen.add(item.chapter_id);
        fragment.append(render(item));
      }
      if (side === "before") {
        list.prepend(fragment);
        scroll.scrollTop = top + scroll.scrollHeight - height;
        before = page.next_cursor;
      } else {
        list.append(fragment);
        after = page.next_cursor;
      }
      showAdjacent();
      status.textContent = "Доступно в оглавлении: " + seen.size + " глав";
    } catch {
      status.textContent = "Не удалось загрузить соседние главы. Повторите прокрутку.";
    } finally {
      loading = false;
    }
  }
  const initialWindow = async () => {
    if (opened || expired || loading) return;
    opened = true;
    if (before === initial) await load("before");
    if (after === initial) await load("after");
    // A failed side keeps its starting cursor. Allow a retry on reopen.
    if (before === initial || after === initial) opened = false;
  };
  const hide = () => { detail.open = false; trigger.focus(); };
  close.addEventListener("click", hide);
  backdrop.addEventListener("click", hide);
  detail.addEventListener("toggle", () => {
    if (detail.open) {
      previousOverflow = document.body.style.overflow;
      document.body.style.overflow = "hidden";
      close.focus();
      current.scrollIntoView({ block: "center", inline: "nearest" });
      void initialWindow();
    } else {
      document.body.style.overflow = previousOverflow;
      trigger.focus();
    }
  });
  scroll.addEventListener("scroll", () => {
    if (!detail.open || loading) return;
    if (before && scroll.scrollTop < 200) void load("before");
    else if (after && scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop < 200)
      void load("after");
  }, { passive: true });
  document.addEventListener("keydown", event => {
    if (!detail.open) return;
    if (event.key === "Escape") {
      event.preventDefault(); hide();
    } else if (event.key === "Tab") {
      const nodes = [close, scroll, ...modal.querySelectorAll("a[href]")].filter(
        node => node.getClientRects().length
      );
      const first = nodes[0], last = nodes[nodes.length - 1];
      if (!first || !last) return;
      if (event.shiftKey && (document.activeElement === first ||
          !modal.contains(document.activeElement))) {
        event.preventDefault(); last.focus();
      } else if (!event.shiftKey && (document.activeElement === last ||
          !modal.contains(document.activeElement))) {
        event.preventDefault(); first.focus();
      }
    }
  });
  // Both positions depend on the authorized window, including on long
  // chapters. Never request it before the text grant has succeeded.
  return () => {
    showAdjacent();
    void initialWindow();
  };
}
