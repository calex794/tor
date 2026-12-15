// C-03/H: reader-centered public chapter metadata, with bidirectional loading.
// The TOC contains no chapter body and never grants access to paid editions.
(() => {
  "use strict";
  const root = document.querySelector("[data-free-reader] [data-free-toc]");
  if (!root) return;
  const bookId = root.dataset.freeTocBook;
  const currentId = root.dataset.freeTocChapter;
  const list = root.querySelector("[data-free-toc-list]");
  const viewport = root.querySelector("[data-free-toc-scroll]");
  const status = root.querySelector("[data-free-toc-status]");
  const total = root.querySelector("[data-free-toc-total]");
  const close = root.querySelector("[data-free-toc-close]");
  const summary = root.querySelector("summary");
  const backdrop = root.querySelector("[data-free-toc-backdrop]");
  const modal = root.querySelector("[data-free-toc-modal]");
  if (!/^[1-9]\d*$/.test(bookId || "") ||
      !/^[1-9]\d*$/.test(currentId || "") ||
      !list || !viewport || !status || !total || !close ||
      !summary || !backdrop || !modal) return;

  // 99 initial rows plus four pages; never retain the entire book in the DOM.
  const MAX_ROWS = 339;
  let request = null;
  let revisionPrefix = "";
  let initialized = false;
  let before = null;
  let after = null;
  let oldBodyOverflow = "";
  const seen = new Set();
  const validCursor = value => value == null || (
    typeof value === "string" && /^(?:[1-9]\d{0,18}:)?[1-9]\d{0,9}\.[1-9]\d{0,18}$/.test(value)
  );
  const api = "/api/v1/books/" + bookId + "/toc/window";
  const makeRow = entry => {
    const row = document.createElement("li");
    row.className = "reader-free-toc__row";
    row.dataset.chapterId = entry.chapter_id;
    row.dataset.chapterNo = String(entry.chapter_no);
    const label = "Глава " + entry.chapter_no + ". " + entry.title;
    const node = entry.chapter_id === currentId
      ? document.createElement("span") : document.createElement("a");
    node.textContent = label;
    if (entry.chapter_id === currentId) {
      row.classList.add("reader-free-toc__row--current");
      node.setAttribute("aria-current", "page");
      const badge = document.createElement("small");
      badge.textContent = "Читается";
      row.append(node, badge);
    } else {
      node.href = "/reader/" + entry.chapter_id;
      const badge = document.createElement("small");
      badge.textContent = entry.access_level === "paid" ? "Платная · нужен доступ" : "Бесплатно";
      row.append(node, badge);
    }
    return row;
  };
  const validItem = entry => entry && typeof entry === "object" &&
    typeof entry.chapter_id === "string" &&
    /^[1-9]\d*$/.test(entry.chapter_id) &&
    Number.isSafeInteger(entry.chapter_no) && entry.chapter_no > 0 &&
    typeof entry.title === "string" && entry.title.length <= 1000 &&
    ["free", "paid"].includes(entry.access_level);

  const cursorOf = row => revisionPrefix + row.dataset.chapterNo + "." + row.dataset.chapterId;
  const resetWindow = () => {
    request?.abort();
    request = null;
    initialized = false;
    before = after = null;
    revisionPrefix = "";
    seen.clear();
    list.replaceChildren();
    total.textContent = "Главы книги";
    status.textContent = "Оглавление загружается при открытии.";
  };
  const center = row => {
    const bounds = row.getBoundingClientRect();
    viewport.scrollTop += bounds.top - viewport.getBoundingClientRect().top -
      (viewport.clientHeight - bounds.height) / 2;
  };

  const load = async (direction) => {
    if (request || !root.open) return;
    const cursor = direction === "before" ? before : after;
    if (direction !== "around" && !cursor) return;
    const controller = new AbortController();
    request = controller;
    status.textContent = "Загрузка глав…";
    const params = new URLSearchParams({ limit: direction === "around" ? "99" : "60" });
    if (direction === "around") params.set("around_chapter_id", currentId);
    else params.set(direction, cursor);
    let restart = false;
    const active = () => request === controller && root.open;
    try {
      const response = await fetch(api + "?" + params, {
        headers: { Accept: "application/json" },
        credentials: "same-origin",
        cache: "no-store",
        signal: controller.signal,
      });
      if (!active()) return;
      // Preserve the server's display-order revision gate; never walk stale
      // or guessed ordering after the server invalidates a cursor.
      if (response.status === 400 && direction !== "around") {
        resetWindow();
        restart = true;
        return;
      }
      if (!response.ok) throw new Error("TOC HTTP " + response.status);
      const payload = await response.json();
      if (!active()) return;
      if (!payload || !Array.isArray(payload.items) || payload.items.length > 100 ||
          !payload.items.every(validItem) ||
          !validCursor(payload.before_cursor) || !validCursor(payload.after_cursor) ||
          (payload.total_chapters != null &&
            (!Number.isSafeInteger(payload.total_chapters) || payload.total_chapters < 0))) {
        throw new Error("Invalid TOC response");
      }
      const prefixes = [payload.before_cursor, payload.after_cursor].filter(Boolean)
        .map(value => value.includes(":") ? value.split(":")[0] + ":" : "");
      if (direction === "around") {
        if (!payload.items.some(entry => entry.chapter_id === currentId) ||
            prefixes.some(prefix => prefix !== prefixes[0])) throw new Error("Invalid anchor");
        revisionPrefix = prefixes[0] || "";
      } else if (prefixes.some(prefix => prefix !== revisionPrefix)) {
        throw new Error("Invalid TOC revision");
      }

      const incoming = new Set();
      const newEntries = payload.items.filter(entry => {
        if (seen.has(entry.chapter_id) || incoming.has(entry.chapter_id)) return false;
        incoming.add(entry.chapter_id);
        return true;
      });
      const oldRows = [...list.children];
      const excess = Math.max(0, oldRows.length + newEntries.length - MAX_ROWS);
      const evicted = direction === "before" ? oldRows.slice(oldRows.length - excess) :
        oldRows.slice(0, excess);
      const top = viewport.getBoundingClientRect().top;
      const anchor = oldRows.find(row => row.getBoundingClientRect().bottom > top);
      const anchorTop = anchor?.getBoundingClientRect().top;
      // A user may reverse direction during a slow request. Do not remove
      // their visible anchor; the same cursor remains retryable on next scroll.
      if (anchor && evicted.includes(anchor)) {
        status.textContent = "Загружено глав: " + seen.size + " (в окне)";
        return;
      }
      if (evicted.some(row => row.contains(document.activeElement))) {
        viewport.focus({ preventScroll: true });
      }
      // Remove first so even the transient live DOM stays bounded.
      for (const row of evicted) {
        seen.delete(row.dataset.chapterId);
        row.remove();
      }
      const fragment = document.createDocumentFragment();
      for (const entry of newEntries) {
        seen.add(entry.chapter_id);
        fragment.append(makeRow(entry));
      }
      if (direction === "before") {
        list.prepend(fragment);
        before = payload.before_cursor;
        if (excess) after = cursorOf(list.lastElementChild);
      } else {
        list.append(fragment);
        after = payload.after_cursor;
        if (excess) before = cursorOf(list.firstElementChild);
        if (direction === "around") {
          before = payload.before_cursor;
          const reading = [...list.children].find(row => row.dataset.chapterId === currentId);
          if (!reading) throw new Error("Current chapter is not visible");
          center(reading);
          if (payload.total_chapters != null) {
            total.textContent = "Всего глав: " + payload.total_chapters;
          }
          initialized = true;
        }
      }
      if (anchor?.isConnected && direction !== "around") {
        viewport.scrollTop += anchor.getBoundingClientRect().top - anchorTop;
      }
      status.textContent = "Загружено глав: " + seen.size + " (в окне)";
    } catch {
      if (active()) status.textContent = "Не удалось загрузить главы. Прокрутите ещё раз.";
    } finally {
      if (request === controller) request = null;
      if (restart && root.open) void load("around");
    }
  };

  const onScroll = () => {
    if (!initialized || request || !root.open) return;
    if (viewport.scrollTop < 240 && before) {
      void load("before");
    } else if (viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop < 240 && after) {
      void load("after");
    }
  };
  root.addEventListener("toggle", () => {
    if (root.open) {
      oldBodyOverflow = document.body.style.overflow;
      document.body.style.overflow = "hidden";
      close.focus();
      const reading = [...list.children].find(row => row.dataset.chapterId === currentId);
      if (!initialized || !reading) {
        resetWindow();
        void load("around");
      } else center(reading);
    } else {
      document.body.style.overflow = oldBodyOverflow;
      // Small centered windows may be reused. Release expanded windows and
      // cancel pending loads on dismissal; reopening starts at this chapter.
      if (request || list.children.length > 99 || !seen.has(currentId)) resetWindow();
      summary.focus();
    }
  });
  viewport.addEventListener("scroll", onScroll, { passive: true });
  bindTocDialog(root, summary, modal, close, backdrop, [viewport]);
})();
