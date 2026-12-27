(() => {
  "use strict";
  const root = document.querySelector("[data-free-reader]");
  // Enhance the existing confirmation link only for a verified free
  // session. Guests and readers without JS keep the server-rendered page.
  const thanks = root?.querySelector(".reader-page__thanks a");
  const article = root?.querySelector("article.chapter-content");
  const id = article?.dataset.freeProgressChapter || article?.dataset.freeS3Chapter;
  const csrf = article?.dataset.freeProgressCsrf || article?.dataset.freeS3Csrf;
  if (thanks && /^[1-9]\d*$/.test(id || "") && /^[A-Za-z0-9_-]{43}$/.test(csrf || "") &&
      thanks.getAttribute("href") === "/reader/" + id + "/thanks") {
    const action = document.createElement("button");
    action.type = "button";
    action.textContent = "Спасибо";
    const note = document.createElement("span");
    note.setAttribute("role", "status");
    thanks.replaceWith(action, note);
    action.addEventListener("click", async () => {
      if (action.disabled) return;
      action.disabled = true;
      try {
        const response = await fetch("/reader/" + id + "/thanks", {
          method: "POST", credentials: "same-origin", mode: "same-origin",
          cache: "no-store", body: new URLSearchParams({csrf_token: csrf})
        });
        const target = new URL(response.url);
        const done = target.searchParams.get("done");
        if (!response.ok || !response.redirected || target.origin !== location.origin ||
            target.pathname !== "/reader/" + id + "/thanks" ||
            !["added", "repeat"].includes(done)) throw Error();
        note.textContent = done === "added" ? "Спасибо отправлено" : "Вы уже поблагодарили автора";
        action.remove();
      } catch {
        note.textContent = "Не удалось подтвердить отправку. ";
        action.replaceWith(thanks);
        note.after(thanks);
      }
    });
  }
})();

// S047: map a one-span selection from public Markdown's global UTF-16
// source offset into the existing canonical block-relative E-12 contract.
// The PostgreSQL handler verifies the immutable edition and quote again.
(() => {
  "use strict";
  const root = document.querySelector("[data-free-reader]");
  const article = root?.querySelector("[data-free-progress-chapter]");
  const panel = root?.querySelector("[data-free-issues]");
  const form = panel?.querySelector("[data-free-issue-form]");
  if (!article || !form) return;
  const raw = (article.dataset.freeProgressBlocks || "").split(",");
  if (!raw.length || raw.length > 200) return;
  const blocks = raw.map(part => {
    const match = /^(\d+):(\d+)$/.exec(part);
    return match ? { start: Number(match[1]), length: Number(match[2]) } : null;
  });
  if (blocks.some((b, i) => !b || !Number.isSafeInteger(b.start) ||
      !Number.isSafeInteger(b.length) || b.length > 100000 ||
      b.start !== (i ? blocks[i - 1].start + blocks[i - 1].length + 2 : 0))) return;
  const quote = form.querySelector("[data-free-issue-quote]");
  const block = form.querySelector("[data-free-issue-block]");
  const startInput = form.querySelector("[data-free-issue-start]");
  const endInput = form.querySelector("[data-free-issue-end]");
  const suggestion = form.querySelector("[data-free-issue-suggestion]");
  const send = form.querySelector("[data-free-issue-submit]");
  const status = panel.querySelector("[data-free-issues-status]");
  if (!quote || !block || !startInput || !endInput || !suggestion || !send || !status) return;

  let valid = false;
  const updateButton = () => {
    send.disabled = !valid || !suggestion.value.trim();
  };
  suggestion.addEventListener("input", updateButton);
  document.addEventListener("selectionchange", () => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount !== 1) return;
    const range = sel.getRangeAt(0);
    if (!article.contains(range.commonAncestorContainer)) return;
    // A replacement selection that cannot be mapped must not silently
    // submit the previous quote.
    valid = false;
    quote.value = block.value = startInput.value = endInput.value = "";
    updateButton();
    const startNode = range.startContainer;
    const endNode = range.endContainer;
    if (startNode.nodeType !== Node.TEXT_NODE || startNode !== endNode) {
      status.textContent = "Выделите текст без разрыва и форматирования.";
      return;
    }
    const span = startNode.parentElement?.closest("span[data-md-start]");
    if (!span || !article.contains(span) || startNode !== span.firstChild) return;
    const offset = Number(span.dataset.mdStart);
    const start = offset + range.startOffset;
    const end = offset + range.endOffset;
    const selection = sel.toString();
    if (!Number.isSafeInteger(offset) || !Number.isSafeInteger(start) ||
        !Number.isSafeInteger(end) || end <= start ||
        selection.length < 1 || selection.length > 500 ||
        selection.trim() !== selection) {
      status.textContent = "Выделите короткую цитату без пробелов по краям.";
      return;
    }
    const index = blocks.findIndex(b => start >= b.start &&
      end <= b.start + b.length);
    if (index === -1) {
      status.textContent = "Выделите цитату в пределах одного фрагмента главы.";
      return;
    }
    const relativeStart = start - blocks[index].start;
    const relativeEnd = end - blocks[index].start;
    if (relativeEnd > 100000) return;
    panel.open = true;
    quote.value = selection;
    block.value = String(index + 1);
    startInput.value = String(relativeStart);
    endInput.value = String(relativeEnd);
    valid = true;
    status.textContent = "Цитата выбрана. Укажите правильный вариант.";
    updateButton();
  });
  form.addEventListener("submit", event => {
    if (!valid || !suggestion.value.trim()) {
      event.preventDefault();
      status.textContent = "Сначала выделите цитату и предложите исправление.";
    }
  });
})();
