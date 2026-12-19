/* UI-01: presentation preferences only; never reads book, wallet, or session data. */
(function () {
  "use strict";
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
      return OPTIONS.theme.includes(theme) ? theme : DEFAULTS.theme;
    } catch (_) {
      return DEFAULTS.theme;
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
    if (!OPTIONS.theme.includes(raw?.theme)) result.theme = cookieTheme();
    return result;
  }

  let settings = load();
  const root = document.documentElement;

  // UI-03A: the private library intentionally forbids all JavaScript.
  // Mirror this non-sensitive enum to a first-party cookie so its server
  // can choose the same color scheme without weakening the private CSP.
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
// No account history, cookies, or synthetic popularity in this first package.
(function () {
  "use strict";
  document.addEventListener("DOMContentLoaded", function () {
    const input = document.getElementById("tor-header-search");
    if (!input || !input.form) return;
    const form = input.form;
    const panel = document.getElementById("tor-header-suggestions");
    const list = document.getElementById("tor-header-suggestions-list");
    const status = panel.querySelector(".site-header-search__status");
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
    }
    function close() {
      cancel();
      clearRows();
      status.textContent = "";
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
        addOption(link);
        count++;
      }
      const all = document.createElement("a");
      all.className = "site-header-search__result site-header-search__all";
      all.href = "/catalog?" + new URLSearchParams({ q: query });
      all.textContent = "Все результаты по «" + query + "»";
      addOption(all);
      open(count ? "" : "Совпадений не найдено");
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
        location.assign(options[selected].href);
      }
    });
    form.addEventListener("focusout", function (event) {
      if (!form.contains(event.relatedTarget)) close();
    });
    document.addEventListener("pointerdown", function (event) {
      if (!form.contains(event.target)) close();
    });
    form.addEventListener("submit", close);
    window.addEventListener("pagehide", close);
    window.addEventListener("pageshow", function (event) { if (event.persisted) close(); });
  });
})();
