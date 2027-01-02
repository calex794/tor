/* UI-01: presentation preferences only; never reads book, wallet, or session data. */
(function () {
  "use strict";
  // The legacy aggregate may also run on pages that permit other enhancements.
  // Global preferences must register handlers and mirror cookies only once.
  if (window.__torAppearanceInitialized === true) return;
  window.__torAppearanceInitialized = true;
  const KEY = "torAppearance.v1";
  const OPTIONS = Object.freeze({
    style: ["showcase", "library", "minimal"],
    theme: ["system", "light", "dark"],
    density: ["compact", "normal", "spacious"],
    catalog: ["grid", "list", "covers"]
  });
  const DEFAULTS = Object.freeze({
    style: "showcase", theme: "system", density: "normal", catalog: "grid"
  });

  function normalize(input) {
    const raw = input && typeof input === "object" && !Array.isArray(input) ? input : {};
    const result = {};
    for (const setting of Object.keys(DEFAULTS)) {
      result[setting] = OPTIONS[setting].includes(raw[setting])
        ? raw[setting] : DEFAULTS[setting];
    }
    return result;
  }

  function cookieTheme() {
    try {
      const prefix = "tor-ui-theme-v1=";
      const pair = (document.cookie || "").split(";").map(item => item.trim())
        .find(item => item.startsWith(prefix));
      const theme = pair?.slice(prefix.length);
      return OPTIONS.theme.includes(theme) ? theme : null;
    } catch (_) {
      return null;
    }
  }

  function load() {
    let raw = null;
    try {
      raw = JSON.parse(window.localStorage.getItem(KEY) || "null");
    } catch (_) {
      // The server-rendered cookie survives blocked or cleared localStorage.
    }
    const result = normalize(raw);
    // A script-free book page can explicitly choose the theme through the
    // same first-party enum cookie. Do not overwrite that choice on return.
    const cookie = cookieTheme();
    if (cookie !== null) result.theme = cookie;
    return result;
  }

  let settings = load();
  const root = document.documentElement;

  // Mirror only the presentation enum for script-free/server-rendered pages
  // and the independent Nginx fallback; never copy account data into cookies.
  function mirrorThemeCookie() {
    try {
      const secure = window.location?.protocol === "https:" ? "; Secure" : "";
      const hasThemeCookie = (document.cookie || "").split(";").some(
        item => item.trim().startsWith("tor-ui-theme-v1=")
      );
      if (settings.theme === "system") {
        // The OS theme needs no cookie. Remove a previously selected theme.
        if (hasThemeCookie) {
          document.cookie = "tor-ui-theme-v1=; Path=/; Max-Age=0; SameSite=Lax" + secure;
        }
      } else {
        document.cookie = "tor-ui-theme-v1=" + settings.theme +
          "; Path=/; Max-Age=31536000; SameSite=Lax" + secure;
      }
    } catch (_) {
      // Storage/cookies may be disabled; system theme remains the fallback.
    }
  }

  // Do not set a persistent cookie for a visitor who never changed layout.
  // Script-free PG book pages render the default showcase layout themselves.
  function mirrorStyleCookie() {
    try {
      const secure = window.location?.protocol === "https:" ? "; Secure" : "";
      const hasStyleCookie = (document.cookie || "").split(";").some(
        item => item.trim().startsWith("tor-ui-style-v1=")
      );
      if (settings.style === DEFAULTS.style) {
        if (hasStyleCookie) {
          document.cookie = "tor-ui-style-v1=; Path=/; Max-Age=0; SameSite=Lax" + secure;
        }
      } else {
        document.cookie = "tor-ui-style-v1=" + settings.style +
          "; Path=/; Max-Age=31536000; SameSite=Lax" + secure;
      }
    } catch (_) {
      // Cookie denial never blocks reading or navigation.
    }
  }

  function apply() {
    root.dataset.torStyle = settings.style;
    root.dataset.torTheme = settings.theme;
    root.dataset.torDensity = settings.density;
    root.dataset.torCatalog = settings.catalog;
    mirrorThemeCookie();
    mirrorStyleCookie();
  }

  // Persist explicit server-side choices before a system theme removes its cookie.
  if (cookieTheme() !== null) save();
  // This script intentionally loads before CSS to avoid a light/dark flash.
  apply();

  function save() {
    try {
      window.localStorage.setItem(KEY, JSON.stringify(settings));
    } catch (_) {
      // Preferences must never prevent navigation or reading.
    }
  }

  function refreshButtons(panel) {
    for (const button of panel.querySelectorAll("button[data-tor-setting][data-tor-value]")) {
      const setting = button.dataset.torSetting;
      button.setAttribute("aria-pressed", String(settings[setting] === button.dataset.torValue));
    }
  }

  document.addEventListener("DOMContentLoaded", function () {
    const panel = document.querySelector("[data-tor-appearance]");
    if (!panel) return;
    panel.hidden = false;
    refreshButtons(panel);

    panel.addEventListener("click", function (event) {
      const button = event.target.closest && event.target.closest("button[data-tor-setting][data-tor-value]");
      if (!button || !panel.contains(button)) return;
      const setting = button.dataset.torSetting;
      const value = button.dataset.torValue;
      if (!Object.prototype.hasOwnProperty.call(OPTIONS, setting) ||
          !OPTIONS[setting].includes(value)) return;
      settings = { ...settings, [setting]: value };
      apply();
      refreshButtons(panel);
      save();
    });

    panel.addEventListener("keydown", function (event) {
      if (event.key === "Escape" && panel.open) {
        panel.open = false;
        panel.querySelector("summary")?.focus();
      }
    });

    window.addEventListener("storage", function (event) {
      if (event.key !== KEY) return;
      settings = load();
      apply();
      refreshButtons(panel);
    });
  });
})();

// SEARCH-V2.1. The native GET form stays usable when script-free CSP applies.
// History is local to this tab and the current account; popularity uses existing live-ranked cards.
(function () {
  "use strict";
  document.addEventListener("DOMContentLoaded", function () {
    const input = document.getElementById("tor-header-search");
    if (!input || !input.form) return;
    const form = input.form;
    const panel = document.getElementById("tor-header-suggestions");
    const list = document.getElementById("tor-header-suggestions-list");
    const status = panel.querySelector(".site-header-search__status");
    const historyPanel = document.getElementById("tor-header-search-history");
    const scope = form.dataset.searchScope;
    const historyKey = scope ? "tor-search-history-v1:" + scope : null;
    function historyItems() {
      if (!historyKey) return [];
      try {
        const data = JSON.parse(sessionStorage.getItem(historyKey) || "[]");
        return Array.isArray(data) ? data.filter(q => typeof q === "string" &&
          [...q].length >= 2 && [...q].length <= 80).slice(0, 10) : [];
      } catch (_) { return []; }
    }
    function saveHistory(items) {
      if (!historyKey) return;
      try { sessionStorage.setItem(historyKey, JSON.stringify(items.slice(0, 10))); }
      catch (_) { /* storage disabled; the search itself still works */ }
    }
    function remember(raw) {
      const term = raw.trim();
      if ([...term].length < 2 || [...term].length > 80) return;
      saveHistory([term, ...historyItems().filter(q => q !== term)]);
    }
    function renderHistory() {
      historyPanel.replaceChildren();
      const items = input.value.trim() ? [] : historyItems();
      historyPanel.hidden = !items.length;
      if (!items.length) return;
      const heading = document.createElement("div");
      heading.className = "site-header-search__history-heading";
      const title = document.createElement("span");
      title.textContent = "Недавние запросы";
      const clear = document.createElement("button");
      clear.type = "button";
      clear.textContent = "Очистить";
      clear.addEventListener("click", function () { saveHistory([]); renderHistory(); });
      heading.append(title, clear);
      historyPanel.append(heading);
      for (const term of items) {
        const row = document.createElement("div");
        row.className = "site-header-search__history-row";
        const link = document.createElement("a");
        link.href = "/catalog?" + new URLSearchParams({ q: term, sort: "relevance" });
        link.textContent = term;
        link.addEventListener("click", function () { remember(term); });
        const remove = document.createElement("button");
        remove.type = "button";
        remove.textContent = "×";
        remove.setAttribute("aria-label", "Удалить запрос " + term);
        remove.addEventListener("click", function () {
          saveHistory(historyItems().filter(q => q !== term));
          renderHistory();
        });
        row.append(link, remove);
        historyPanel.append(row);
      }
    }
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-controls", list.id);
    input.setAttribute("aria-expanded", "false");
    let timer, controller, sequence = 0, selected = -1;
    let options = [];
    function cancel() {
      sequence++;
      clearTimeout(timer);
      if (controller) controller.abort();
      controller = undefined;
    }
    function clearRows() {
      options = [];
      selected = -1;
      input.removeAttribute("aria-activedescendant");
      list.replaceChildren();
      list.classList.remove("site-header-search__popular");
    }
    function close() {
      cancel();
      clearRows();
      status.textContent = "";
      historyPanel.replaceChildren();
      historyPanel.hidden = true;
      panel.hidden = true;
      input.setAttribute("aria-expanded", "false");
    }
    function open(message) {
      status.textContent = message;
      panel.hidden = false;
      input.setAttribute("aria-expanded", "true");
    }
    function highlight(node, text, query) {
      const lower = text.toLocaleLowerCase("ru");
      const needle = query.toLocaleLowerCase("ru");
      if (!needle) { node.textContent = text; return; }
      let from = 0;
      let at = lower.indexOf(needle, from);
      while (at !== -1) {
        node.append(document.createTextNode(text.slice(from, at)));
        const mark = document.createElement("mark");
        mark.textContent = text.slice(at, at + needle.length);
        node.append(mark);
        from = at + needle.length;
        at = lower.indexOf(needle, from);
      }
      node.append(document.createTextNode(text.slice(from)));
    }
    function addOption(link) {
      link.id = "tor-header-option-" + options.length;
      link.setAttribute("role", "option");
      link.setAttribute("aria-selected", "false");
      link.tabIndex = -1;
      list.append(link);
      options.push(link);
    }
    function showResults(items, query) {
      clearRows();
      list.classList.toggle("site-header-search__popular", !query);
      let count = 0;
      for (const book of items.slice(0, 8)) {
        if (!book || typeof book.id !== "string" ||
            !/^[1-9][0-9]{0,19}$/.test(book.id) || typeof book.title !== "string") continue;
        const link = document.createElement("a");
        link.className = "site-header-search__result";
        link.href = "/books/" + book.id;
        const cover = document.createElement("span");
        cover.className = "site-header-search__cover";
        cover.setAttribute("aria-hidden", "true");
        cover.textContent = "◇";
        if (book.cover === true) {
          const image = document.createElement("img");
          image.alt = "";
          image.width = 30;
          image.height = 45;
          image.decoding = "async";
          image.addEventListener("error", function () { cover.textContent = "◇"; }, { once: true });
          image.src = "/covers/" + book.id + "/card.webp";
          cover.replaceChildren(image);
        }
        const text = document.createElement("span");
        text.className = "site-header-search__text";
        const title = document.createElement("span");
        title.className = "site-header-search__title";
        highlight(title, book.title, query);
        text.append(title);
        const secondary = book.matched_alias || book.original_title || book.author;
        if (typeof secondary === "string" && secondary && secondary !== book.title) {
          const subtitle = document.createElement("span");
          subtitle.className = "site-header-search__author";
          highlight(subtitle, secondary, query);
          text.append(subtitle);
        }
        const metadata = document.createElement("span");
        metadata.className = "site-header-search__metadata";
        const details = [];
        if (typeof book.work_rating === "string" && /^[1-5]\.\d{2}$/.test(book.work_rating)) {
          details.push("★ " + book.work_rating.replace(".", ","));
          metadata.title = "Оценка произведения";
        }
        if (Number.isSafeInteger(book.chapter_count) && book.chapter_count >= 0) {
          details.push("Глав: " + book.chapter_count);
        }
        if (details.length) {
          metadata.textContent = details.join(" · ");
          text.append(metadata);
        }
        link.append(cover, text);
        if (book.access_level === "adult" || book.access_level === "pro_adult") {
          const age = document.createElement("span");
          age.className = "site-header-search__age";
          age.textContent = book.access_level === "adult" ? "18+" : "21+";
          link.append(age);
        }
        link.addEventListener("click", function () { if (query) remember(query); });
        addOption(link);
        count++;
      }
      if (query) {
        const all = document.createElement("a");
        all.className = "site-header-search__result site-header-search__all";
        all.href = "/catalog?" + new URLSearchParams({ q: query, sort: "relevance" });
        all.textContent = "Все результаты по «" + query + "»";
        all.addEventListener("click", function () { remember(query); });
        addOption(all);
        open(count ? "" : "Совпадений не найдено");
      } else {
        open(count ? "Популярные книги" : "Введите название книги или имя автора");
      }
    }
    async function request(query, stamp) {
      controller = new AbortController();
      try {
        const response = await fetch("/api/v1/search/suggestions?" +
          new URLSearchParams({ q: query }), {
          credentials: "same-origin", cache: "no-store", signal: controller.signal,
          headers: { Accept: "application/json" }
        });
        if (!response.ok) throw new Error("search unavailable");
        const items = await response.json();
        if (!Array.isArray(items)) throw new Error("invalid search response");
        if (stamp === sequence) showResults(items, query);
      } catch (error) {
        if (stamp === sequence && error.name !== "AbortError") {
          clearRows();
          open("Подсказки недоступны. Нажмите Enter для полного поиска.");
        }
      }
    }
    function schedule() {
      cancel();
      clearRows();
      const query = input.value.trim();
      renderHistory();
      if (!query) {
        const stamp = sequence;
        open("Введите название книги или имя автора");
        timer = setTimeout(function () { request("", stamp); }, 100);
        return;
      }
      if ([...query].length < 2) {
        open("Введите не менее двух символов");
        return;
      }
      const stamp = sequence;
      open("Поиск…");
      timer = setTimeout(function () { request(query, stamp); }, 270);
    }
    input.addEventListener("focus", schedule);
    input.addEventListener("input", schedule);
    input.addEventListener("keydown", function (event) {
      if (event.key === "Escape") {
        if (!panel.hidden) {
          event.preventDefault();
          close();
        }
      } else if (!panel.hidden && options.length &&
                 (event.key === "ArrowDown" || event.key === "ArrowUp")) {
        event.preventDefault();
        if (selected !== -1) options[selected].setAttribute("aria-selected", "false");
        selected = selected === -1
          ? (event.key === "ArrowDown" ? 0 : options.length - 1)
          : (selected + (event.key === "ArrowDown" ? 1 : -1) + options.length) % options.length;
        const current = options[selected];
        current.setAttribute("aria-selected", "true");
        input.setAttribute("aria-activedescendant", current.id);
        current.scrollIntoView({ block: "nearest" });
      } else if (event.key === "Enter" && selected !== -1 && !panel.hidden) {
        event.preventDefault();
        remember(input.value);
        location.assign(options[selected].href);
      }
    });
    form.addEventListener("focusout", function (event) {
      if (!form.contains(event.relatedTarget)) close();
    });
    document.addEventListener("pointerdown", function (event) {
      if (!form.contains(event.target)) close();
    });
    form.addEventListener("submit", function () { remember(input.value); close(); });
    window.addEventListener("pagehide", close);
    window.addEventListener("pageshow", function (event) {
      if (event.persisted) {
        close();
        // Recheck the session before displaying a previous account's local history.
        if (scope) location.reload();
      }
    });
  });
})();

// Only the existing owner edit form: warn before losing unsaved title or text.
// Never store chapter contents, and never interfere with a valid form submit.
document.addEventListener("DOMContentLoaded", function () {
  const form = document.getElementById("author-edit-chapter-form");
  if (!form) return;
  const fields = [form.elements.namedItem("title"), form.elements.namedItem("body")];
  if (fields.some(field => !field)) return;
  const original = fields.map(field => field.value);
  function warn(event) {
    event.preventDefault();
    event.returnValue = "";
  }
  function refresh() {
    if (fields.some((field, index) => field.value !== original[index])) {
      window.addEventListener("beforeunload", warn);
    } else {
      window.removeEventListener("beforeunload", warn);
    }
  }
  form.addEventListener("input", refresh);
  form.addEventListener("change", refresh);
  form.addEventListener("submit", function () {
    window.removeEventListener("beforeunload", warn);
  });
  window.addEventListener("pageshow", refresh);
});

// Book description UI: keep the native maxlength, count its UTF-16 units,
// and size the textarea locally. No network, storage or new asset route.
document.addEventListener("DOMContentLoaded", function () {
  const field = document.getElementById("book-description");
  const count = document.getElementById("book-description-count");
  if (!field || !count || !field.form || field.maxLength !== 4000) return;
  const format = value => String(value).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  function refresh() {
    count.textContent = format(field.value.length) + " / " + format(field.maxLength);
    count.dataset.atLimit = String(field.value.length >= field.maxLength);
    if (!field.getClientRects().length) return;
    const previousScroll = field.scrollTop;
    field.style.height = "auto";
    const borders = field.offsetHeight - field.clientHeight;
    field.style.height = (field.scrollHeight + borders) + "px";
    field.scrollTop = previousScroll;
  }
  field.addEventListener("input", refresh);
  field.addEventListener("change", refresh);
  field.form.addEventListener("reset", () => window.requestAnimationFrame(refresh));
  window.addEventListener("pageshow", refresh);
  window.addEventListener("resize", refresh);
  window.addEventListener("hashchange", () => window.requestAnimationFrame(refresh));
  document.addEventListener("bp:tabchange", refresh);
  refresh();
});

// Properties tabs change the pane, not the document's scroll destination.
// Native query links remain usable without JS, including on the separate Promo route.
document.addEventListener("DOMContentLoaded", function () {
  const layout = document.querySelector(".bp-layout[data-bp-default]");
  if (!layout?.dataset?.bpDefault || layout.dataset.bpDefault === "promo") return;
  const tabs = layout.querySelector(".bp-tabs");
  if (!tabs) return;
  const allowed = new Set(["main", "origin", "access", "release", "team"]);
  function currentPane() {
    // Older cover, status and form-return fragments remain supported.
    let target;
    try {
      target = document.getElementById(decodeURIComponent(window.location.hash.slice(1)));
    } catch (_) { /* malformed fragments fall back to the tab query */ }
    const section = target?.closest(".bp-sections > section");
    if (section && layout.contains(section)) {
      const key = section.id.slice(3);
      if (key === "cover") return "main";
      if (key === "status") return "release";
      if (allowed.has(key)) return key;
    }
    const query = new URLSearchParams(window.location.search).get("tab");
    return allowed.has(query) ? query : "main";
  }
  function select(pane) {
    layout.dataset.bpActive = pane;
    for (const link of tabs.querySelectorAll("a[data-bp-tab]")) {
      if (link.dataset.bpTab === pane) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    }
    document.dispatchEvent(new Event("bp:tabchange"));
  }
  tabs.addEventListener("click", function (event) {
    const link = event.target.closest("a[data-bp-tab]");
    if (!link || !allowed.has(link.dataset.bpTab) || event.defaultPrevented ||
        event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const url = new URL(link.href);
    if (url.origin !== window.location.origin ||
        (url.pathname !== window.location.pathname &&
         url.pathname + "/covers" !== window.location.pathname)) return;
    event.preventDefault();
    const previousY = window.scrollY;
    if (url.href !== window.location.href) window.history.pushState(null, "", url.href);
    select(link.dataset.bpTab);
    if (window.scrollY !== previousY) window.scrollTo({ top: previousY, behavior: "instant" });
  });
  const restore = () => select(currentPane());
  window.addEventListener("popstate", restore);
  window.addEventListener("hashchange", restore);
  restore();
});

// Only the existing guest access form: open preview fields when they become
// relevant. Native details remain available for preparing future settings.
document.addEventListener("DOMContentLoaded", function () {
  const mode = document.getElementById("book-guest-mode");
  const preview = document.querySelector("[data-guest-preview]");
  if (!mode || !preview || !mode.form || !mode.form.contains(preview)) return;
  const sync = () => { preview.open = mode.value === "login_preview"; };
  mode.addEventListener("change", sync);
  mode.form.addEventListener("reset", () => window.requestAnimationFrame(sync));
  if (mode.value === "login_preview") preview.open = true;
});

// One native submission; do not simulate transactions with sequential requests.
document.addEventListener("DOMContentLoaded", function () {
  const form = document.querySelector("[data-access-form]");
  if (!form) return;
  const save = form.querySelector("[data-access-save]");
  if (!save) return;
  const age = form.elements.namedItem("requested_level");
  const expected = form.querySelector('[name="expected_level"]');
  const confirm = form.querySelector('[name="age_confirm"]');
  const confirmation = form.querySelector("[data-age-confirm]");
  const snapshot = () => JSON.stringify([...new FormData(form)].filter(([name]) =>
    name !== "age_confirm"));
  const initial = snapshot();
  const refresh = () => {
    if (age && expected && confirm && confirmation) {
      const changed = age.value !== expected.value;
      confirmation.hidden = !changed;
      confirm.required = changed;
      if (!changed) confirm.checked = false;
    }
    save.disabled = snapshot() === initial;
  };
  form.addEventListener("input", refresh);
  form.addEventListener("change", refresh);
  form.addEventListener("reset", () => requestAnimationFrame(refresh));
  form.addEventListener("invalid", event => {
    const preview = event.target.closest("details");
    if (preview) preview.open = true;
  }, true);
  window.addEventListener("pageshow", refresh);
  refresh();
});

// Other ordinary property panes use the same native single-save behavior.
document.addEventListener("DOMContentLoaded", function () {
  for (const form of document.querySelectorAll("[data-property-save-form]")) {
    const save = form.querySelector("[data-property-save]");
    if (!save) continue;
    const snapshot = () => JSON.stringify([...new FormData(form)]);
    const initial = snapshot();
    const refresh = () => { save.disabled = snapshot() === initial; };
    form.addEventListener("input", refresh);
    form.addEventListener("change", refresh);
    form.addEventListener("reset", () => requestAnimationFrame(refresh));
    form.addEventListener("invalid", event => {
      const details = event.target.closest("details");
      if (details) details.open = true;
    }, true);
    window.addEventListener("pageshow", refresh);
    refresh();
  }
});

// BOOK-PROPERTIES V8: keep the native mode field and protected forms authoritative.
document.addEventListener("DOMContentLoaded", function () {
  const opening = document.querySelector("[data-bp-opening]");
  const mode = opening?.querySelector('[name="mode"]');
  const toggle = opening?.querySelector("[data-bp-opening-toggle]");
  if (mode && toggle) {
    let last = mode.value === "off" ? "inherit" : mode.value;
    const sync = () => {
      if (mode.value !== "off") last = mode.value;
      toggle.checked = mode.value !== "off";
    };
    toggle.addEventListener("change", () => {
      mode.value = toggle.checked ? last : "off";
      mode.dispatchEvent(new Event("change", { bubbles: true }));
    });
    mode.addEventListener("change", sync);
    opening.addEventListener("reset", () => requestAnimationFrame(sync));
    opening.querySelector("[data-bp-opening-switch-label]").hidden = false;
    opening.querySelector("[data-bp-opening-fallback]").hidden = true;
    opening.dataset.bpEnhanced = "true";
    sync();
  }
  for (const form of document.querySelectorAll("[data-bp-shares]")) {
    const inputs = [...form.querySelectorAll('input[name^="share_"]')];
    const total = form.querySelector("[data-bp-share-total]");
    const save = form.querySelector('button[type="submit"]');
    const sync = () => {
      const sum = inputs.reduce((n, field) => n + field.valueAsNumber, 0);
      total.textContent = Number.isFinite(sum) ? sum + "%" : "—";
      const valid = sum === 100 && inputs.every(field => field.validity.valid);
      total.dataset.invalid = String(!valid);
      save.disabled = !valid || !inputs.some(field => field.value !== field.defaultValue);
    };
    form.addEventListener("input", sync);
    form.addEventListener("reset", () => requestAnimationFrame(sync));
    sync();
  }
});

// Enhance only the real properties taxonomy inputs. Without JS, comma-separated
// text remains fully usable. The original form value and reset stay authoritative.
document.addEventListener("DOMContentLoaded", function () {
  for (const field of document.querySelectorAll("[data-bp-tags]")) {
    const value = field.querySelector("input[name]");
    const label = field.querySelector("label");
    if (!value || !label || !value.form) continue;
    const chips = document.createElement("div");
    chips.className = "bp-tag-chips";
    const entry = document.createElement("input");
    entry.type = "text";
    entry.className = "ui-input bp-tag-entry";
    entry.id = value.id;
    entry.placeholder = "Добавить через Enter или запятую";
    entry.maxLength = value.maxLength;
    entry.autocomplete = "off";
    value.removeAttribute("id");
    value.hidden = true;
    value.tabIndex = -1;
    field.append(chips);
    chips.append(entry);
    const items = () => value.value.split(",").map(s => s.trim()).filter(Boolean);
    const render = () => {
      for (const chip of chips.querySelectorAll(".bp-tag-chip")) chip.remove();
      for (const [index, item] of items().entries()) {
        const chip = document.createElement("span");
        chip.className = "bp-tag-chip";
        chip.textContent = item;
        const remove = document.createElement("button");
        remove.type = "button";
        remove.textContent = "×";
        remove.setAttribute("aria-label", "Удалить " + item);
        remove.addEventListener("click", () => update(items().filter((_, i) => i !== index)));
        chip.append(remove);
        chips.insertBefore(chip, entry);
      }
    };
    const update = list => {
      if (list.length > 16 || list.some(item => item.length > 200) || list.join(", ").length > value.maxLength) {
        entry.setCustomValidity("Не более 16 значений, до 200 символов каждое.");
        entry.reportValidity();
        return false;
      }
      entry.setCustomValidity("");
      value.value = list.join(", ");
      render();
      value.dispatchEvent(new Event("input", { bubbles: true }));
      return true;
    };
    const commit = () => {
      const additions = entry.value.split(",").map(s => s.trim()).filter(Boolean);
      if (!additions.length || update([...new Set([...items(), ...additions])])) {
        entry.value = "";
        entry.setCustomValidity("");
      }
    };
    entry.addEventListener("keydown", event => {
      if (!event.isComposing && event.key === "Enter") { event.preventDefault(); commit(); }
    });
    entry.addEventListener("input", event => {
      entry.setCustomValidity("");
      if (!event.isComposing && entry.value.includes(",")) commit();
    });
    entry.addEventListener("blur", commit);
    value.form.addEventListener("submit", event => {
      commit();
      if (!entry.validity.valid) event.preventDefault();
    });
    value.form.addEventListener("reset", () => requestAnimationFrame(() => {
      entry.value = "";
      entry.setCustomValidity("");
      render();
    }));
    render();
  }
});

// The unsaved book has one native POST. Switching sections never disables or
// replaces controls: imported and manually entered values all submit together.
document.addEventListener("DOMContentLoaded", function () {
  const form = document.getElementById("new-book-form");
  const nav = document.getElementById("new-book-tabs");
  if (!form || !nav) return;
  const layout = form.closest(".account-layout");
  const sidebar = layout?.querySelector(".account-sidebar");
  const tabs = [...nav.querySelectorAll("[data-new-book-tab]")];
  const panes = [...form.querySelectorAll("[data-new-book-pane]")];
  if (!tabs.length || tabs.length !== panes.length || tabs.some(tab =>
    !panes.some(pane => pane.dataset.newBookPane === tab.dataset.newBookTab))) return;
  function select(key, preserveViewport = false) {
    const previousY = window.scrollY;
    if (layout && preserveViewport && previousY > 0) {
      // Preserve the scroll range and sticky sidebar before hiding a tall pane.
      // Reserve only the minimum required height; the footer may move naturally.
      const root = document.scrollingElement;
      const bounds = layout.getBoundingClientRect();
      const trailing = Math.max(0, root.scrollHeight - previousY - bounds.bottom);
      const sidebarFloor = sidebar && getComputedStyle(sidebar).position === "sticky"
        ? sidebar.getBoundingClientRect().bottom - bounds.top : 0;
      const floor = Math.max(0, root.clientHeight - bounds.top - trailing, sidebarFloor);
      layout.style.setProperty("--new-book-scroll-floor", `${Math.ceil(floor)}px`);
    } else {
      layout?.style.removeProperty("--new-book-scroll-floor");
    }
    for (const tab of tabs) {
      const active = tab.dataset.newBookTab === key;
      tab.setAttribute("aria-selected", String(active));
      tab.tabIndex = active ? 0 : -1;
    }
    for (const pane of panes) {
      pane.setAttribute("role", "tabpanel");
      pane.hidden = pane.dataset.newBookPane !== key;
    }
    document.dispatchEvent(new Event("bp:tabchange"));
    if (preserveViewport && window.scrollY !== previousY) {
      window.scrollTo({ top: previousY, behavior: "instant" });
    }
  }
  for (const tab of tabs) {
    tab.addEventListener("click", () => select(tab.dataset.newBookTab, true));
    tab.addEventListener("keydown", event => {
      const index = tabs.indexOf(tab);
      let target;
      if (event.key === "ArrowRight") target = tabs[(index + 1) % tabs.length];
      else if (event.key === "ArrowLeft") target = tabs[(index + tabs.length - 1) % tabs.length];
      else if (event.key === "Home") target = tabs[0];
      else if (event.key === "End") target = tabs[tabs.length - 1];
      else return;
      event.preventDefault();
      select(target.dataset.newBookTab, true);
      target.focus({ preventScroll: true });
      // Reveal a keyboard-selected tab horizontally, never by scrolling the page.
      const view = nav.getBoundingClientRect();
      const item = target.getBoundingClientRect();
      if (item.left < view.left) nav.scrollBy({ left: item.left - view.left, behavior: "instant" });
      else if (item.right > view.right) nav.scrollBy({ left: item.right - view.right, behavior: "instant" });
    });
  }
  // Native constraint validation still checks hidden controls. Reveal the
  // first invalid control's pane before the browser focuses/reports it.
  form.addEventListener("invalid", event => {
    const first = [...form.elements].find(control => control.willValidate && !control.validity.valid);
    if (first !== event.target) return;
    const pane = first.closest("[data-new-book-pane]");
    if (pane) select(pane.dataset.newBookPane);
  }, true);
  window.addEventListener("scroll", () => {
    if (window.scrollY === 0) layout?.style.removeProperty("--new-book-scroll-floor");
  }, { passive: true });
  window.addEventListener("resize", () => layout?.style.removeProperty("--new-book-scroll-floor"));
  nav.hidden = false;
  select(tabs[0].dataset.newBookTab);
});

// Team book selection is server-rendered, and stays usable without script.
document.addEventListener("DOMContentLoaded", function () {
  const dialog = document.querySelector("dialog[data-team-book-picker]");
  if (!dialog || typeof dialog.showModal !== "function") return;
  const close = dialog.querySelector("[data-picker-close]");
  dialog.close();
  dialog.showModal();
  dialog.addEventListener("cancel", function (event) {
    if (!close) return;
    event.preventDefault();
    window.location.assign(close.href);
  });
});

// S020. Filtering is local. Hidden rows remain in the native revision POST.
document.addEventListener("DOMContentLoaded", function () {
  const form = document.querySelector("[data-creator-promo]");
  if (!form) return;
  const tools = form.querySelector("[data-pool-tools]");
  const count = form.querySelector("[data-pool-count]");
  const cards = form.querySelector("[data-pool-cards]");
  const query = tools?.querySelector("input");
  const add = tools?.querySelector("button");
  if (!query || !add || !count || !cards) return;
  const rows = [...form.querySelectorAll("[data-pool-row]")];
  const entries = rows.map(row => {
    const field = row.querySelector("input");
    const title = row.querySelector("strong").textContent;
    const card = document.createElement("div");
    const cover = document.createElement("span");
    cover.setAttribute("aria-hidden", "true");
    cover.textContent = Array.from(title)[0] || "";
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "×";
    remove.setAttribute("aria-label", "Убрать из пула: " + title);
    remove.addEventListener("click", () => {
      const next = card.nextElementSibling || card.previousElementSibling;
      field.checked = false;
      field.dispatchEvent(new Event("change", { bubbles: true }));
      (next?.querySelector("button") || form.querySelector("summary")).focus();
    });
    card.append(cover, row.querySelector("span").cloneNode(true), remove);
    return { row, field, card, title: title.toLocaleLowerCase("ru") };
  });
  const refresh = () => {
    const term = query.value.trim().toLocaleLowerCase("ru").replace(/^.*\/books\//, "");
    let selected = 0;
    let available = 0;
    for (const { row, field, card, title } of entries) {
      row.hidden = field.checked || !(title.includes(term) || row.dataset.id === term);
      if (field.checked) {
        selected++;
        if (!card.parentNode) cards.append(card);
      } else {
        card.remove();
        if (!row.hidden) available++;
      }
    }
    count.textContent = String(selected);
    add.disabled = !available;
  };
  add.addEventListener("click", () => {
    for (const row of rows) if (!row.hidden) row.querySelector("input").checked = true;
    form.dispatchEvent(new Event("input", { bubbles: true }));
    refresh();
  });
  query.addEventListener("keydown", event => {
    if (event.key === "Enter") event.preventDefault();
  });
  query.addEventListener("input", refresh);
  form.addEventListener("change", refresh);
  form.addEventListener("reset", () => requestAnimationFrame(refresh));
  tools.hidden = false;
  refresh();
});
