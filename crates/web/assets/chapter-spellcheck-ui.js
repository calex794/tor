// SPELLCHECK-01: no remote API. A single worker handles the current editor.
(function () {
  const script = document.currentScript;
  const field = document.querySelector(".author-chapter-editor textarea[name=body]");
  if (!field || field.maxLength !== 50000 || !script?.dataset.spellWorker ||
      !/^[1-9]\d*$/.test(script.dataset.spellAccount) || !window.Worker ||
      !window.ResizeObserver) return;
  const mirror = createChapterSpellMirror(field);
  if (!mirror) return;
  const key = "tor.spell.ru.v1." + script.dataset.spellAccount;
  const wordPattern = /^[А-Яа-яЁё]+(?:[-‑][А-Яа-яЁё]+)*$/u;
  const normalize = word => word.normalize("NFC").replace(/‑/g, "-").toLowerCase();
  const validWord = word => typeof word === "string" && word.length >= 2 &&
    word.length <= 64 && wordPattern.test(word);
  const make = (name, text, cls) => {
    const el = document.createElement(name);
    if (text) el.textContent = text;
    if (cls) el.className = cls;
    return el;
  };
  function button(text, handler) {
    const el = make("button", text, "ui-button ui-button--ghost");
    el.type = "button";
    el.addEventListener("click", handler);
    return el;
  }

  let personal = new Set();
  try {
    const stored = JSON.parse(localStorage.getItem(key) || "[]");
    if (Array.isArray(stored)) personal = new Set(stored.slice(0, 256).filter(validWord).map(normalize));
  } catch { /* No persistent storage available. */ }
  const ignored = new Set();
  function savePersonal() {
    try { localStorage.setItem(key, JSON.stringify([...personal])); }
    catch { /* The explicit words still work for this page. */ }
  }
  const tools = make("div", "", "chapter-spell-tools");
  const label = make("label");
  const enabled = make("input");
  enabled.type = "checkbox";
  enabled.checked = true;
  label.append(enabled, document.createTextNode(" Проверка орфографии"));
  const status = make("span", "Загрузка словаря…");
  status.dataset.spellStatus = "";
  status.setAttribute("role", "status");
  const inspect = button("Слово под курсором", () => {
    const hit = mirror.atCaret();
    if (hit && open(hit, true, inspect)) panel.querySelector("button")?.focus({preventScroll:true});
  });
  const dictionary = button("Словарь: " + personal.size, () => {
    close();
    panel.replaceChildren(make("p", "Личный словарь на этом устройстве"));
    if (!personal.size) panel.append(make("p", "Нет добавленных слов."));
    for (const word of personal) panel.append(button("Удалить: " + word, () => {
      personal.delete(word); savePersonal(); dictionary.textContent = "Словарь: " + personal.size;
      invalidate(); dictionary.focus();
    }));
    panel.append(button("Закрыть", () => { close(); dictionary.focus(); }));
    place(dictionary.getBoundingClientRect());
    panel.querySelector("button")?.focus({preventScroll:true});
  });
  tools.append(label, status, inspect, dictionary);
  field.closest(".author-editor__body-frame").after(tools);
  const panel = make("div", "", "chapter-spell-panel");
  panel.hidden = true;
  panel.setAttribute("role", "group");
  panel.setAttribute("aria-label", "Возможное исправление");
  document.body.append(panel);

  let worker = null, ready = false, revision = 0, request = 0;
  let timer = 0, hoverTimer = 0, hideTimer = 0, bootTimer = 0, suggestTimer = 0;
  let checking = false, dirty = true, checkedText = null, active = null;
  let explicitAnchor = null;
  let sent = null, pending = null, pendingApply = false;
  const suggestions = new Map();
  function close() {
    clearTimeout(hoverTimer); clearTimeout(hideTimer);
    active = null; explicitAnchor = null; pendingApply = false;
    panel.hidden = true; panel.replaceChildren();
  }
  function place(anchor) {
    panel.hidden = false;
    const margin = 8;
    panel.style.left = Math.max(margin,
      Math.min(anchor.left, innerWidth - panel.offsetWidth - margin)) + "px";
    const below = anchor.bottom + margin;
    const top = below + panel.offsetHeight <= innerHeight - margin
      ? below : anchor.top - panel.offsetHeight - margin;
    panel.style.top = Math.max(margin,
      Math.min(top, innerHeight - panel.offsetHeight - margin)) + "px";
  }
  function exact(hit) {
    return enabled.checked && checkedText === field.value &&
      hit?.token && field.value.slice(hit.token.start, hit.token.end) === hit.token.word;
  }
  function apply(hit, replacement) {
    if (!exact(hit) || !validWord(replacement) ||
        field.value.length - hit.token.word.length + replacement.length > field.maxLength) return false;
    const original = field.value;
    const selection = [field.selectionStart, field.selectionEnd, field.selectionDirection];
    const top = field.scrollTop, left = field.scrollLeft;
    const expected = original.slice(0, hit.token.start) + replacement + original.slice(hit.token.end);
    field.focus({preventScroll:true});
    field.setSelectionRange(hit.token.start, hit.token.end);
    // Browser editing command deliberately preserves the native undo stack.
    // Do not fall back to rewriting textarea.value or losing previous edits.
    let changed = false;
    try {
      changed = document.execCommand("insertText", false, replacement) && field.value === expected;
    } catch { /* Unsupported native replacement: keep the original text. */ }
    if (!changed && field.value === original) field.setSelectionRange(...selection);
    field.scrollTop = top; field.scrollLeft = left;
    if (changed) {
      if (checkedText !== null) invalidate();
      close();
    }
    return changed;
  }
  function dismissWord(hit, permanent) {
    if (!exact(hit)) return;
    const set = permanent ? personal : ignored;
    const normalized = normalize(hit.token.word);
    if (!set.has(normalized) && set.size >= 256) {
      status.textContent = "Лимит словаря — 256 слов";
      return;
    }
    set.add(normalized);
    if (permanent) {
      savePersonal();
      dictionary.textContent = "Словарь: " + personal.size;
    }
    close(); invalidate(); field.focus({preventScroll:true});
  }
  function show() {
    if (!active || !exact(active)) return close();
    const hit = active;
    const list = suggestions.get(hit.token.word);
    const restoreFocus = panel.contains(document.activeElement);
    panel.replaceChildren(make("p", hit.token.word));
    if (list === undefined) panel.append(make("p", "Поиск исправления…"));
    else if (!list.length) panel.append(make("p", "Подходящих вариантов нет."));
    else {
      for (const value of list) panel.append(button(value, () => {
        if (!apply(hit, value)) status.textContent = "Не удалось применить исправление";
      }));
      panel.append(make("p", "Правая кнопка мыши — первый вариант", "chapter-spell-hint"));
    }
    panel.append(button("Пропустить", () => dismissWord(hit, false)),
      button("Добавить в словарь", () => dismissWord(hit, true)),
      button("Закрыть", () => { close(); field.focus({preventScroll:true}); }));
    place((explicitAnchor || hit.mark).getBoundingClientRect());
    if (restoreFocus) panel.querySelector("button")?.focus({preventScroll:true});
  }
  function askSuggestion() {
    if (!ready || !active || !exact(active) || pending ||
        suggestions.has(active.token.word)) return;
    const word = active.token.word;
    pending = { revision, request: ++request, word };
    worker.postMessage({kind:"suggest", ...pending});
    suggestTimer = setTimeout(failed, 10000);
  }
  function open(hit, immediate = false, anchor = null) {
    if (!exact(hit)) return false;
    if (active?.token.start === hit.token.start && !panel.hidden) {
      clearTimeout(hideTimer);
      if (anchor) { explicitAnchor = anchor; show(); }
      if (immediate) askSuggestion();
      return true;
    }
    close();
    active = hit;
    explicitAnchor = anchor;
    show();
    if (immediate) askSuggestion();
    else hoverTimer = setTimeout(askSuggestion, 120);
    return true;
  }
  function hideSoon() {
    if (explicitAnchor) return;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(close, 450);
  }
  field.addEventListener("pointermove", event => {
    if (explicitAnchor || event.pointerType === "touch" || event.buttons) return;
    const hit = mirror.atPoint(event.clientX, event.clientY);
    if (hit) open(hit); else if (active) hideSoon();
  });
  field.addEventListener("pointerleave", () => { if (active) hideSoon(); });
  panel.addEventListener("pointerenter", () => clearTimeout(hideTimer));
  panel.addEventListener("pointerleave", () => { if (active) hideSoon(); });
  panel.addEventListener("focusin", () => clearTimeout(hideTimer));
  field.addEventListener("contextmenu", event => {
    if (event.button !== 2) return;
    const hit = mirror.atPoint(event.clientX, event.clientY);
    if (!hit || !exact(hit)) return;
    const list = suggestions.get(hit.token.word);
    // A normal context menu survives on correct words and words with no candidates.
    if (list?.length === 0) return;
    event.preventDefault();
    if (list?.length) {
      if (!apply(hit, list[0])) open(hit, true);
    } else {
      if (open(hit, true)) {
        pendingApply = true;
        askSuggestion();
      }
    }
  });
  // Touch and keyboard use an explicit caret-word button, not auto replacement.
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && !panel.hidden) {
      close(); field.focus({preventScroll:true});
    }
  });
  // Caret inspection is an explicit keyboard/touch action, not a transient
  // hover. The mark may be off-screen when the toolbar is clicked.
  function onScroll() {
    if (panel.hidden) return;
    if (explicitAnchor && active && exact(active)) place(explicitAnchor.getBoundingClientRect());
    else close();
  }
  field.addEventListener("scroll", onScroll, {passive:true});
  window.addEventListener("scroll", onScroll, {passive:true});
  window.addEventListener("resize", close);

  function queueCheck() {
    clearTimeout(timer);
    if (ready && enabled.checked && dirty && !checking) {
      timer = setTimeout(check, 220);
    }
  }
  function check() {
    if (!ready || !enabled.checked || checking || !dirty) return;
    if (field.value.length > field.maxLength) {
      status.textContent = "Текст превышает лимит"; return;
    }
    checking = true; dirty = false;
    sent = {revision, text:field.value};
    worker.postMessage({kind:"check", ...sent, personal:[...personal, ...ignored]});
    status.textContent = "Проверка…";
  }
  function invalidate() {
    revision++;
    checkedText = null;
    dirty = true;
    mirror.clear(); close();
    if (enabled.checked && ready) status.textContent = "Проверка…";
    queueCheck();
  }
  function stop() {
    clearTimeout(timer); clearTimeout(bootTimer); clearTimeout(suggestTimer);
    worker?.terminate(); worker = null; ready = false; checking = false;
    sent = null; pending = null; checkedText = null; dirty = true;
    revision++; mirror.clear(); close();
  }
  function failed() {
    stop();
    status.textContent = "Проверка недоступна";
  }
  function start() {
    if (worker || !enabled.checked) return;
    status.textContent = "Загрузка словаря…";
    try {
      worker = new Worker(script.dataset.spellWorker);
    } catch { failed(); return; }
    const current = worker;
    bootTimer = setTimeout(failed, 30000);
    worker.addEventListener("error", () => { if (worker === current) failed(); });
    worker.addEventListener("message", event => {
      if (worker !== current) return;
      const data = event.data;
      if (data.kind === "ready") {
        clearTimeout(bootTimer); ready = true; queueCheck(); return;
      }
      if (data.kind === "unavailable") return failed();
      if (data.kind === "checked" && sent && data.revision === sent.revision) {
        const previous = sent; sent = null; checking = false;
        if (previous.revision === revision && previous.text === field.value &&
            Array.isArray(data.errors) && data.errors.length <= 1500 &&
            Number.isInteger(data.total) && data.total >= data.errors.length) {
          checkedText = previous.text;
          mirror.render(checkedText, data.errors);
          status.textContent = data.total ? "Возможных ошибок: " + data.total +
            (data.truncated ? " (показано 1500)" : "") : "Ошибок не обнаружено";
        } else dirty = true;
        queueCheck(); return;
      }
      if (data.kind === "suggested" && pending &&
          data.request === pending.request && data.revision === pending.revision &&
          data.word === pending.word) {
        clearTimeout(suggestTimer);
        const word = pending.word;
        pending = null;
        const values = Array.isArray(data.suggestions) ?
          data.suggestions.filter(validWord).slice(0, 5) : [];
        if (suggestions.size >= 256) suggestions.clear();
        suggestions.set(word, values);
        if (active?.token.word === word && exact(active)) {
          if (pendingApply && values.length && apply(active, values[0])) return;
          pendingApply = false; show();
        } else askSuggestion();
        return;
      }
      if (data.kind === "rejected") failed();
    });
  }
  enabled.addEventListener("change", () => {
    if (enabled.checked) start();
    else { stop(); status.textContent = "Проверка выключена"; }
  });
  field.addEventListener("input", invalidate);
  field.form.addEventListener("reset", () => requestAnimationFrame(invalidate));
  window.addEventListener("pagehide", stop);
  window.addEventListener("pageshow", event => { if (event.persisted) start(); });
  // The custom overlay is the only spelling highlight while enabled.
  field.spellcheck = false;
  start();
})();
