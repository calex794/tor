// D-scoped paid TOC: server-confirmed ownership, keyset paging, no paid body.
(() => {
  "use strict";
  const reader = document.querySelector("[data-paid-chapter-reader]");
  if (!reader) return;
  const chapterId = reader.dataset.chapterId;
  const purchaseId = reader.dataset.purchaseId;
  const isId = value => typeof value === "string" && /^[1-9]\d*$/.test(value);
  if (!isId(chapterId) || !isId(purchaseId)) return;
  const roots = [...reader.querySelectorAll("[data-paid-toc], [data-paid-toc-bottom]")];
  const endpoint = "/api/v1/reader/chapters/" + chapterId + "/toc/window";
  const validCursor = value => typeof value === "string" &&
    /^(?:[1-9]\d{0,18}:)?[1-9]\d{0,9}\.[1-9]\d{0,18}$/.test(value);
  let originalBodyOverflow = null;

  for (const root of roots) {
    const trigger = root.querySelector("summary");
    const dialog = root.querySelector("[data-paid-toc-modal]");
    const viewport = root.querySelector("[data-paid-toc-scroll]");
    const list = root.querySelector(".reader-paid__toc-list");
    const close = root.querySelector("[data-paid-toc-close]");
    const backdrop = root.querySelector("[data-paid-toc-backdrop]");
    const current = root.querySelector('[data-toc-state="current"]');
    const progress = root.querySelector(".reader-paid__toc-more");
    if (!trigger || !dialog || !viewport || !list || !close || !backdrop || !current) continue;

    let request = null;
    let invalidated = false;
    const rows = [...list.children];
    const cursorOf = row => {
      if (!row || !isId(row.dataset.tocId) ||
          !/^[1-9]\d*$/.test(row.dataset.tocNo || "")) return null;
      const revision = reader.dataset.tocRevision;
      const prefix = /^[1-9]\d{0,18}$/.test(revision || "") ? revision + ":" : "";
      const cursor = prefix + row.dataset.tocNo + "." + row.dataset.tocId;
      return validCursor(cursor) ? cursor : null;
    };
    // The server deliberately returns the 100 closest D-scoped chapters.
    // If it truncated that selection, load real neighbours on either edge.
    const initialBefore = progress ? cursorOf(rows[0]) : null;
    const initialAfter = progress ? cursorOf(rows[rows.length - 1]) : null;
    const initialMessage = progress?.firstChild?.nodeValue;
    let before = initialBefore;
    let after = initialAfter;

    const validItem = x => x && typeof x === "object" &&
      isId(x.chapter_id) && Number.isSafeInteger(x.chapter_no) &&
      x.chapter_no > 0 && typeof x.title === "string" && x.title.length <= 1000 &&
      ["purchased", "free", "locked"].includes(x.access_level) &&
      (x.access_level !== "purchased" || (isId(x.purchase_id) &&
        Number.isSafeInteger(x.version_no) && x.version_no > 0));

    const render = entry => {
      const row = document.createElement("li");
      row.className = "reader-paid__toc-row";
      row.dataset.tocId = entry.chapter_id;
      row.dataset.tocNo = String(entry.chapter_no);
      let link;
      let badgeText;
      if (entry.access_level === "purchased" && entry.chapter_id === chapterId &&
          entry.purchase_id === purchaseId) {
        row.classList.add("reader-paid__toc-row--current");
        row.dataset.tocState = "current";
        link = document.createElement("span");
        link.setAttribute("aria-current", "page");
        badgeText = "Читаю · редакция " + entry.version_no;
      } else if (entry.access_level === "purchased") {
        row.classList.add("reader-paid__toc-row--owned");
        row.dataset.tocState = "owned";
        link = document.createElement("a");
        link.href = "/read/paid/" + entry.chapter_id + "?purchase_id=" + entry.purchase_id;
        link.dataset.paidTocLink = "";
        badgeText = "Куплено · редакция " + entry.version_no;
      } else if (entry.access_level === "free") {
        row.classList.add("reader-paid__toc-row--free");
        row.dataset.tocState = "free";
        link = document.createElement("a");
        link.href = "/reader/" + entry.chapter_id;
        link.dataset.freeTocLink = "";
        badgeText = "Бесплатно";
      } else {
        row.classList.add("reader-paid__toc-row--locked");
        row.dataset.tocState = "locked";
        link = document.createElement("span");
        link.className = "reader-paid__toc-locked";
        link.setAttribute("aria-disabled", "true");
        badgeText = "Не куплено";
      }
      const title = document.createElement("span");
      title.className = "reader-paid__toc-title";
      title.textContent = "Глава " + entry.chapter_no + ". " + entry.title;
      const badge = document.createElement("span");
      badge.className = "reader-paid__toc-badge reader-paid__toc-badge--" +
        (entry.access_level === "purchased" ? "owned" : entry.access_level);
      badge.textContent = badgeText;
      link.append(title, badge);
      row.append(link);
      return row;
    };

    const windowRows = privateTocWindow(list, viewport, row => row.dataset.tocId, cursorOf, render);
    const cancel = () => {
      request?.abort();
      request = null;
      windowRows.restore();
      before = invalidated ? null : initialBefore;
      after = invalidated ? null : initialAfter;
      if (!invalidated && progress?.firstChild) progress.firstChild.nodeValue = initialMessage;
    };
    const load = async side => {
      if (!root.open || request || invalidated) return;
      const cursor = side === "before" ? before : after;
      if (!validCursor(cursor)) return;
      const controller = new AbortController();
      request = controller;
      const active = () => request === controller && root.open;
      const params = new URLSearchParams({
        purchase_id: purchaseId,
        limit: "60",
        [side]: cursor
      });
      try {
        const response = await fetch(endpoint + "?" + params, {
          credentials: "same-origin",
          cache: "no-store",
          headers: { Accept: "application/json" },
          signal: controller.signal,
        });
        if (!active()) return;
        if (response.status === 409) {
          invalidated = true;
          before = null;
          after = null;
          if (progress?.firstChild) progress.firstChild.nodeValue =
            "Порядок глав изменился. Обновите страницу. Другие покупки — в ";
          return;
        }
        if (!response.ok) throw new Error("TOC page " + response.status);
        const payload = await response.json();
        if (!active()) return;
        if (!payload || !Array.isArray(payload.items) || payload.items.length > 60 ||
            !payload.items.every(validItem) ||
            (payload.next_cursor != null && !validCursor(payload.next_cursor))) {
          throw new Error("Invalid paid TOC metadata");
        }
        const result = windowRows.extend(side, payload.items);
        if (!result) return;
        if (side === "before") {
          before = payload.next_cursor;
          if (result.evicted) after = result.opposite;
        } else {
          after = payload.next_cursor;
          if (result.evicted) before = result.opposite;
        }
        if (progress?.firstChild) {
          progress.firstChild.nodeValue = "Загружено глав: " + result.count + " (в окне). Другие покупки — в ";
        }
      } catch {
        if (active() && progress?.firstChild) progress.firstChild.nodeValue =
          "Не удалось загрузить соседние главы. Прокрутите ещё раз. Другие покупки — в ";
      } finally {
        if (request === controller) request = null;
      }
    };

    viewport.addEventListener("scroll", () => {
      if (!root.open || request || invalidated) return;
      if (viewport.scrollTop < 220 && before) void load("before");
      else if (viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop < 220 && after)
        void load("after");
    }, { passive: true });

    root.addEventListener("toggle", () => {
      if (root.open) {
        cancel();
        if (originalBodyOverflow === null) originalBodyOverflow = document.body.style.overflow;
        for (const other of roots) if (other !== root) other.open = false;
        document.body.style.overflow = "hidden";
        close.focus();
        centerTocRow(viewport, current);
      } else {
        cancel();
        if (!roots.some(node => node.open)) {
          document.body.style.overflow = originalBodyOverflow ?? "";
          originalBodyOverflow = null;
          trigger.focus();
        }
      }
    });
    bindTocDialog(root, trigger, dialog, close, backdrop, [viewport]);
  }
})();
