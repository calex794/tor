/* Presentation only: a selection is never authorization for a write. */
(function () {
  "use strict";
  const MAX = 16384;
  const KEY = "tor.owner-selection.v1";
  const validId = id => typeof id === "string" && /^[1-9][0-9]{0,18}$/.test(id)
    && (id.length < 19 || id <= "9223372036854775807");

  // Strings preserve BIGINT identities beyond Number.MAX_SAFE_INTEGER.
  // "all" means the exact frozen order minus explicit exclusions.
  function selection(total, saved) {
    if (!Number.isInteger(total) || total < 0 || total > MAX) throw new RangeError("total");
    let all = false;
    let ids = new Set();
    if (saved && typeof saved.all === "boolean" && Array.isArray(saved.ids)
      && saved.ids.length <= total && saved.ids.every(validId)
      && new Set(saved.ids).size === saved.ids.length) {
      all = saved.all;
      ids = new Set(saved.ids);
    }
    const has = id => validId(id) && (all ? !ids.has(id) : ids.has(id));
    return {
      has,
      count: () => all ? total - ids.size : ids.size,
      set(id, checked) {
        if (!validId(id)) return;
        if (checked === all) ids.delete(id);
        else if (ids.size < total) ids.add(id);
      },
      selectAll() { all = true; ids.clear(); },
      clear() { all = false; ids.clear(); },
      save() { return { all, ids: [...ids] }; }
    };
  }
  function range(pageIds, anchor, current) {
    const end = pageIds.indexOf(current);
    if (end < 0) return [];
    const start = pageIds.indexOf(anchor);
    return start < 0 ? [current]
      : pageIds.slice(Math.min(start, end), Math.max(start, end) + 1);
  }
  function restore(total, token, saved) {
    return selection(total, saved && saved.token === token && saved.total === total
      ? saved.selection : null);
  }

  function listPath(token, page) {
    return typeof token === "string" && /^[A-Za-z0-9_-]{43}$/.test(token)
      && Number.isSafeInteger(page) && page >= 1
      ? "/me/books?snapshot=" + token + "&page=" + page : null;
  }

  function savedScroll(saved, token, page) {
    return saved && saved.token === token && saved.page === page
      && Number.isFinite(saved.y) && saved.y >= 0 ? saved.y : null;
  }

  if (typeof module !== "undefined" && module.exports) {
    module.exports = { selection, range, restore, listPath, savedScroll };
    return;
  }

  function bindListNavigation(form) {
    const token = form.dataset.snapshot;
    const page = Number(form.dataset.page);
    const path = listPath(token, page);
    const search = form.elements.q;
    if (!path || !search || location.pathname !== "/me/books") return;
    const scrollKey = "tor.owner-list-scroll.v1";
    const directReturn = !location.search;
    // Canonicalize first-page/deep-link SSR without a second HTTP request.
    // Back/forward now carries the exact frozen token, not a mutable query.
    try {
      if (location.pathname + location.search !== path) {
        history.replaceState(history.state, "", path);
      }
    } catch (_) { /* Ordinary GET forms remain available. */ }

    if (directReturn) {
      let y = null;
      try { y = savedScroll(JSON.parse(sessionStorage.getItem(scrollKey)), token, page); }
      catch (_) { /* Native scrolling remains available. */ }
      if (y !== null) {
        const restorePosition = () => requestAnimationFrame(() => requestAnimationFrame(() => {
          window.scrollTo(0, y);
        }));
        if (document.readyState === "complete") restorePosition();
        else window.addEventListener("load", restorePosition, { once: true });
      }
    }

    let timer;
    let composing = false;
    let submitted = false;
    const initial = search.value;
    function cancel() { clearTimeout(timer); }
    function queue() {
      cancel();
      if (composing || submitted || search.value.trim() === initial.trim()) return;
      timer = setTimeout(() => {
        if (!composing && !submitted) form.requestSubmit();
      }, 600);
    }
    search.addEventListener("compositionstart", () => { composing = true; cancel(); });
    search.addEventListener("compositionend", () => { composing = false; queue(); });
    search.addEventListener("input", event => { if (!event.isComposing) queue(); });
    form.addEventListener("submit", event => {
      cancel();
      if (submitted) event.preventDefault();
      else submitted = true;
    });
    window.addEventListener("pagehide", () => {
      cancel();
      try {
        sessionStorage.setItem(scrollKey, JSON.stringify({ token, page, y: Math.max(0, scrollY) }));
      } catch (_) { /* Blocked storage must not block navigation. */ }
    });
    window.addEventListener("pageshow", event => {
      if (event.persisted) { submitted = false; composing = false; cancel(); }
    });
  }
  function bind(root) {
    const token = root.dataset.snapshot;
    const total = Number(root.dataset.total);
    if (!/^[A-Za-z0-9_-]{43}$/.test(token || "")
      || !Number.isInteger(total) || total < 1 || total > MAX) return;
    const boxes = [...root.querySelectorAll("[data-owner-select-id]")];
    const pageIds = boxes.map(box => box.dataset.ownerSelectId);
    if (boxes.length > 100 || !pageIds.every(validId)
      || new Set(pageIds).size !== pageIds.length || boxes.length > total) return;
    const controls = root.querySelector("[data-owner-selection-controls]");
    const page = root.querySelector("[data-owner-select-page]");
    const bar = root.querySelector("[data-owner-selection-bar]");
    const counter = root.querySelector("[data-owner-selected-count]");
    const allButton = root.querySelector("[data-owner-select-all]");
    const clearButton = root.querySelector("[data-owner-clear]");
    const bulk = root.querySelector("[data-owner-bulk]");
    const team = root.querySelector("[data-owner-team]");
    const opening = root.querySelector("[data-owner-opening]");
    if (!controls || !page || !bar || !counter || !allButton || !clearButton) return;

    function updateCadence() {
      if (!bulk) return;
      const fields = bulk.querySelector("[data-owner-cadence]");
      if (!fields) return;
      const editing = bulk.elements.enabled.value === "cadence";
      fields.hidden = !editing;
      bulk.elements.interval_days.disabled = !editing;
      bulk.elements.publication_times.disabled = !editing;
    }
    if (bulk) {
      bulk.elements.enabled.addEventListener("change", updateCadence);
      updateCadence();
    }

    function read() {
      try { return JSON.parse(sessionStorage.getItem(KEY) || "null"); }
      catch (_) { return null; }
    }
    let state = restore(total, token, read());
    let anchor = null;
    function draw() {
      for (const box of boxes) box.checked = state.has(box.dataset.ownerSelectId);
      const n = boxes.filter(box => box.checked).length;
      page.disabled = boxes.length === 0;
      page.checked = boxes.length > 0 && n === boxes.length;
      page.indeterminate = n > 0 && n < boxes.length;
      const count = state.count();
      counter.textContent = "Выбрано: " + count + " из " + total;
      bar.hidden = count === 0;
      allButton.disabled = count === total;
      const saved = state.save();
      for (const form of [bulk, team, opening]) {
        if (!form) continue;
        form.elements.mode.value = saved.all ? "all_except" : "explicit";
        form.elements.ids.value = saved.ids.join(",");
        form.querySelector('button[type="submit"]').disabled = count === 0;
      }
    }
    function commit() {
      try {
        sessionStorage.setItem(KEY, JSON.stringify({
          token, total, selection: state.save()
        }));
      } catch (_) { /* Current-page selection still works with blocked storage. */ }
      draw();
    }
    boxes.forEach(box => {
      box.hidden = false;
      box.addEventListener("click", event => {
        const id = box.dataset.ownerSelectId;
        const ids = event.shiftKey ? range(pageIds, anchor, id) : [id];
        for (const target of ids) state.set(target, box.checked);
        anchor = id;
        commit();
      });
    });
    page.addEventListener("change", () => {
      for (const id of pageIds) state.set(id, page.checked);
      anchor = null;
      commit();
    });
    allButton.addEventListener("click", () => {
      state.selectAll();
      anchor = null;
      commit();
    });
    clearButton.addEventListener("click", () => {
      state.clear();
      anchor = null;
      commit();
    });
    window.addEventListener("pageshow", event => {
      if (!event.persisted) return;
      const saved = read();
      if (saved) state = restore(total, token, saved);
      anchor = null;
      updateCadence();
      draw();
    });
    controls.hidden = false;
    commit();
  }
  document.querySelectorAll("[data-owner-list]").forEach(bindListNavigation);
  document.querySelectorAll("[data-owner-selection]").forEach(bind);
})();
