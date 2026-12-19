// Private archived-reader TOC: canonical keyset seek, never a public book list.
// Included only in the finalized ordinary-deletion archive's self-hosted script.
(() => {
  "use strict";
  const root = document.querySelector("[data-archive-toc]");
  if (!root) return;
  const trigger = root.querySelector("summary");
  const modal = root.querySelector("[data-archive-toc-modal]");
  const scroll = root.querySelector("[data-archive-toc-scroll]");
  const list = root.querySelector(".archive-toc__list");
  const current = root.querySelector(".archive-toc__row--current");
  const close = root.querySelector("[data-archive-toc-close]");
  const backdrop = root.querySelector("[data-archive-toc-backdrop]");
  const status = root.querySelector("[data-archive-toc-status]");
  if (!trigger || !modal || !scroll || !list || !current ||
      !close || !backdrop || !status) return;

  const positiveId = value => typeof value === "string" &&
    /^[1-9][0-9]{0,18}$/.test(value);
  const cursorValid = value => typeof value === "string" &&
    /^[1-9][0-9]{0,9}\.[1-9][0-9]{0,18}$/.test(value);
  const chapterId = root.dataset.archiveTocChapter;
  if (!positiveId(chapterId)) return;
  const endpoint = "/api/v1/me/library/saved/" + chapterId + "/toc/window";
  const paidEnabled = root.dataset.archivePaidAvailable === "1";
  const initialBefore = cursorValid(root.dataset.archiveTocBefore) ? root.dataset.archiveTocBefore : null;
  const initialAfter = cursorValid(root.dataset.archiveTocAfter) ? root.dataset.archiveTocAfter : null;
  let before = initialBefore, after = initialAfter;
  let request = null;
  const cursorOf = row => {
    const cursor = row && row.dataset.archiveTocNo + "." + row.dataset.archiveTocId;
    return cursorValid(cursor) ? cursor : null;
  };
  let oldOverflow = "";

  const validItem = item => item && typeof item === "object" &&
    positiveId(item.chapter_id) && Number.isSafeInteger(item.chapter_no) &&
    item.chapter_no > 0 && typeof item.title === "string" && item.title.length <= 1000 &&
    (item.saved_free_version_no == null ||
      (Number.isSafeInteger(item.saved_free_version_no) && item.saved_free_version_no > 0)) &&
    (item.purchased == null || (
      positiveId(item.purchased.purchase_id) &&
      Number.isSafeInteger(item.purchased.version_no) && item.purchased.version_no > 0
    )) && (item.saved_free_version_no != null || item.purchased != null);

  function createItem(item) {
    const row = document.createElement("li");
    row.className = "archive-toc__row";
    row.dataset.archiveTocId = item.chapter_id;
    row.dataset.archiveTocNo = String(item.chapter_no);
    if (item.chapter_id === chapterId) row.classList.add("archive-toc__row--current");
    const title = document.createElement("span");
    title.className = "archive-toc__title";
    title.textContent = "Глава " + item.chapter_no + ". " + item.title;
    const choices = document.createElement("span");
    choices.className = "archive-toc__choices";
    if (item.saved_free_version_no != null) {
      const link = document.createElement("a");
      link.href = "/me/library/saved/" + item.chapter_id;
      if (item.chapter_id === chapterId) link.setAttribute("aria-current", "page");
      link.textContent = "Закреплённая бесплатная V" + item.saved_free_version_no;
      choices.append(link);
    }
    if (item.purchased != null) {
      const purchase = item.purchased;
      const link = paidEnabled ? document.createElement("a") :
        document.createElement("span");
      if (paidEnabled) {
        link.href = "/read/paid/" + item.chapter_id +
          "?purchase_id=" + purchase.purchase_id;
      }
      link.textContent = "Купленная V" + purchase.version_no +
        (paidEnabled ? "" : " — недоступно");
      choices.append(link);
    }
    row.append(title, choices);
    return row;
  }

  const windowRows = privateTocWindow(list, scroll, row => row.dataset.archiveTocId, cursorOf, createItem);
  function cancel() {
    request?.abort();
    request = null;
    windowRows.restore();
    before = initialBefore;
    after = initialAfter;
    status.textContent = "";
  }
  async function load(side) {
    if (!root.open || request) return;
    const cursor = side === "before" ? before : after;
    if (!cursorValid(cursor)) return;
    const controller = new AbortController();
    request = controller;
    const active = () => request === controller && root.open;
    status.textContent = "Загрузка соседних глав…";
    try {
      const params = new URLSearchParams({ [side]: cursor, limit: "60" });
      const reply = await fetch(endpoint + "?" + params, {
        credentials: "same-origin",
        cache: "no-store",
        headers: { Accept: "application/json" },
        signal: controller.signal,
      });
      if (!active()) return;
      if (!reply.ok) throw new Error("Archive TOC access unavailable");
      const page = await reply.json();
      if (!active()) return;
      if (!page || !Array.isArray(page.items) || page.items.length > 60 ||
          !page.items.every(validItem) ||
          (page.next_cursor != null && !cursorValid(page.next_cursor))) {
        throw new Error("Invalid archive TOC metadata");
      }
      const result = windowRows.extend(side, page.items);
      if (!result) {
        status.textContent = "Прокрутите ещё раз.";
        return;
      }
      if (side === "before") {
        before = page.next_cursor;
        if (result.evicted) after = result.opposite;
      } else {
        after = page.next_cursor;
        if (result.evicted) before = result.opposite;
      }
      status.textContent = "Загружено сохранённых глав: " + result.count + " (в окне)";
    } catch {
      if (active()) status.textContent = "Не удалось загрузить соседние главы. Повторите прокрутку.";
    } finally {
      if (request === controller) request = null;
    }
  }

  root.addEventListener("toggle", () => {
    if (root.open) {
      cancel();
      oldOverflow = document.body.style.overflow;
      document.body.style.overflow = "hidden";
      close.focus();
      centerTocRow(scroll, current);
    } else {
      cancel();
      document.body.style.overflow = oldOverflow;
      trigger.focus();
    }
  });
  scroll.addEventListener("scroll", () => {
    if (!root.open || request) return;
    if (before && scroll.scrollTop < 220) void load("before");
    else if (after && scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop < 220)
      void load("after");
  }, { passive: true });
  bindTocDialog(root, trigger, modal, close, backdrop, [scroll]);
})();
