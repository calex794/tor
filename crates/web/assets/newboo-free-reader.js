// Shared reader preferences. Only display choices are stored; never chapter text.
(() => {
  "use strict";

  const root = document.querySelector("body.reader-standalone .reader-page");
  if (!root) return;

  // The normal cover remains a Book link. Only the separate "i" control
  // toggles a preview on touch or with the keyboard. No click/read telemetry.
  const closeShelfPreviews = (except) => {
    for (const card of root.querySelectorAll('[data-reader-shelf-card][data-flipped="true"]')) {
      if (card === except) continue;
      card.removeAttribute("data-flipped");
      card.querySelector("[data-reader-shelf-info]")?.setAttribute("aria-expanded", "false");
    }
  };
  root.addEventListener("click", (event) => {
    const button = event.target.closest?.("[data-reader-shelf-info]");
    if (button) {
      const card = button.closest("[data-reader-shelf-card]");
      if (!card) return;
      const open = card.getAttribute("data-flipped") !== "true";
      closeShelfPreviews(card);
      if (open) card.setAttribute("data-flipped", "true");
      else card.removeAttribute("data-flipped");
      button.setAttribute("aria-expanded", String(open));
    } else if (!event.target.closest?.("[data-reader-shelf-card]")) {
      closeShelfPreviews();
    }
  });
  document.addEventListener("click", (event) => {
    if (!root.contains(event.target)) closeShelfPreviews();
  });
  root.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeShelfPreviews();
  });

  const panel = document.querySelector("[data-reader-settings]");
  const opener = root.querySelector("[data-reader-settings-open]");
  const themeCycle = root.querySelector("[data-reader-theme-cycle]");
  const dialog = panel?.querySelector(".reader-free-settings__panel");
  const backdrop = panel?.querySelector("[data-reader-settings-backdrop]");
  const close = panel?.querySelector("[data-reader-settings-close]");
  const reset = panel?.querySelector("[data-reader-settings-reset]");
  const fontInput = panel?.querySelector("[data-reader-font-scale]");
  const lineInput = panel?.querySelector("[data-reader-line-height]");
  const widthInput = panel?.querySelector("[data-reader-width]");
  const gap = panel?.querySelector("[data-reader-gap]");
  const themes = [...(panel?.querySelectorAll("[data-reader-theme]") || [])];
  const fonts = [...(panel?.querySelectorAll("[data-reader-font-family]") || [])];
  if (!panel || !opener || !themeCycle || !dialog || !backdrop || !close ||
      !reset || !fontInput || !lineInput || !widthInput || !gap ||
      themes.length !== 4 || fonts.length !== 2) return;

  const STORAGE_KEY = "readerSettings";
  const DEFAULTS = Object.freeze({
    theme: "system", fontFamily: "serif", fontScale: 100,
    lineHeight: 185, readerWidth: 860, paragraphGap: 100
  });
  const allowedThemes = ["system", "light", "sepia", "dark"];
  const allowedFonts = ["serif", "sans"];
  const bounded = (raw, min, max, step, fallback) => {
    const value = Number(raw);
    return Number.isFinite(value)
      ? min + Math.round((Math.max(min, Math.min(max, value)) - min) / step) * step
      : fallback;
  };
  const normalize = (raw) => ({
    theme: allowedThemes.includes(raw.theme) ? raw.theme : DEFAULTS.theme,
    fontFamily: allowedFonts.includes(raw.fontFamily) ? raw.fontFamily : DEFAULTS.fontFamily,
    fontScale: bounded(raw.fontScale, 80, 140, 5, DEFAULTS.fontScale),
    lineHeight: bounded(raw.lineHeight, 150, 220, 5, DEFAULTS.lineHeight),
    paragraphGap: bounded(raw.paragraphGap, 0, 200, 10, DEFAULTS.paragraphGap),
    readerWidth: bounded(raw.readerWidth, 620, 980, 20, DEFAULTS.readerWidth),
    // The source reader supports pagination; retain its preference without
    // enabling an unported reader engine in TOR.
    renderMode: raw.renderMode === "paginated" ? "paginated" : "scroll",
  });
  const readStored = () => {
    try {
      const saved = JSON.parse(window.localStorage.getItem(STORAGE_KEY) || "null");
      if (!saved || typeof saved !== "object" || Array.isArray(saved)) return DEFAULTS;
      // NEwBOO stores font scale and line height as multipliers, not percentages.
      return normalize({
        theme: saved.theme,
        fontFamily: saved.fontFamily,
        fontScale: Number(saved.fontScale) * 100,
        lineHeight: Number(saved.lineHeight) * 100,
        readerWidth: saved.readerWidth,
        paragraphGap: Number(saved.paragraphGap) * 100,
        renderMode: saved.renderMode,
      });
    } catch {
      return DEFAULTS;
    }
  };
  let settings = readStored();
  const effectiveTheme = () => settings.theme === "system"
    ? (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light")
    : settings.theme;
  const setPressed = (buttons, attribute, choice) => {
    for (const button of buttons) {
      button.setAttribute("aria-pressed", String(button.getAttribute(attribute) === choice));
    }
  };
  const output = (selector, value) => {
    const node = panel.querySelector(selector);
    if (node) node.textContent = value;
  };
  const apply = (persist) => {
    const rootStyle = root.style;
    if (settings.theme === "system") delete document.documentElement.dataset.freeReaderTheme;
    else document.documentElement.dataset.freeReaderTheme = settings.theme;
    rootStyle.setProperty("--free-font-scale", String(settings.fontScale / 100));
    rootStyle.setProperty("--free-line-height", String(settings.lineHeight / 100));
    rootStyle.setProperty("--free-reader-width", String(settings.readerWidth) + "px");
    rootStyle.setProperty("--free-font-family", settings.fontFamily === "serif"
      ? 'Georgia, "Times New Roman", serif'
      : 'Arial, "Helvetica Neue", sans-serif');
    rootStyle.setProperty("--reader-paragraph-gap", String(settings.paragraphGap / 100) + "em");
    gap.value = String(settings.paragraphGap);
    output("[data-reader-gap-output]", (settings.paragraphGap / 100).toFixed(1) + " em");
    fontInput.value = String(settings.fontScale);
    lineInput.value = String(settings.lineHeight);
    widthInput.value = String(settings.readerWidth);
    output("[data-reader-font-output]", String(settings.fontScale) + "%");
    output("[data-reader-line-output]", (settings.lineHeight / 100).toFixed(2));
    output("[data-reader-width-output]", String(settings.readerWidth) + " px");
    setPressed(themes, "data-reader-theme", settings.theme);
    setPressed(fonts, "data-reader-font-family", settings.fontFamily);
    const names = { light: "светлая", sepia: "сепия", dark: "тёмная" };
    themeCycle.setAttribute("aria-label", "Сменить тему. Сейчас: " + names[effectiveTheme()]);
    if (persist) {
      try {
        window.localStorage.setItem(STORAGE_KEY, JSON.stringify({
          theme: settings.theme,
          fontFamily: settings.fontFamily,
          fontScale: settings.fontScale / 100,
          lineHeight: settings.lineHeight / 100,
          readerWidth: settings.readerWidth,
          paragraphGap: settings.paragraphGap / 100,
          renderMode: settings.renderMode === "paginated" ? "paginated" : "scroll",
        }));
      } catch {
        // Preferences are optional; reading works when storage is unavailable.
      }
    }
  };
  const update = (patch) => {
    settings = normalize({ ...settings, ...patch });
    apply(true);
  };

  const outside = [...document.body.children].filter(node => node !== panel);
  let oldInert = [];
  let oldOverflow = "";
  const hide = () => {
    if (panel.hidden) return;
    panel.hidden = true;
    for (const [node, inert] of oldInert) node.inert = inert;
    oldInert = [];
    document.body.style.overflow = oldOverflow;
    opener.setAttribute("aria-expanded", "false");
    opener.focus();
  };
  const show = () => {
    if (!panel.hidden) return;
    oldOverflow = document.body.style.overflow;
    oldInert = outside.map((node) => [node, node.inert]);
    for (const [node] of oldInert) node.inert = true;
    panel.hidden = false;
    document.body.style.overflow = "hidden";
    opener.setAttribute("aria-expanded", "true");
    dialog.focus();
  };
  opener.addEventListener("click", show);
  close.addEventListener("click", hide);
  backdrop.addEventListener("click", hide);
  document.addEventListener("keydown", (event) => {
    if (panel.hidden) return;
    if (event.key === "Escape") {
      event.preventDefault();
      hide();
    } else if (event.key === "Tab") {
      const focusable = [...dialog.querySelectorAll("button:not([disabled]), input:not([disabled])")]
        .filter((node) => node.getClientRects().length > 0);
      if (!focusable.length) {
        event.preventDefault();
        dialog.focus();
        return;
      }
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && (document.activeElement === first ||
          document.activeElement === dialog || !dialog.contains(document.activeElement))) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (document.activeElement === last ||
          !dialog.contains(document.activeElement))) {
        event.preventDefault();
        first.focus();
      }
    }
  });
  for (const button of themes) {
    button.addEventListener("click", () => update({ theme: button.dataset.readerTheme }));
  }
  for (const button of fonts) {
    button.addEventListener("click", () => update({ fontFamily: button.dataset.readerFontFamily }));
  }
  fontInput.addEventListener("input", () => update({ fontScale: Number(fontInput.value) }));
  lineInput.addEventListener("input", () => update({ lineHeight: Number(lineInput.value) }));
  gap.addEventListener("input", () => update({ paragraphGap: Number(gap.value) }));
  widthInput.addEventListener("input", () => update({ readerWidth: Number(widthInput.value) }));
  reset.addEventListener("click", () => update(DEFAULTS));
  themeCycle.addEventListener("click", () => {
    const next = { light: "sepia", sepia: "dark", dark: "light" }[effectiveTheme()];
    update({ theme: next });
  });
  apply(false);
  root.dataset.freeSettingsReady = "1";
})();

// One transient fallback action for a whole chapter. The authenticated
// renderer owns the form or purchase callback. This hook only picks a block.
(() => {
  "use strict";
  const article = document.querySelector("[data-free-piece-offsets], [data-paid-content], [data-layer-content], [data-free-private-revision]");
  if (!article) return;
  const root = article.closest("[data-free-reader], [data-paid-chapter-reader], [data-layer-chapter-reader]");
  if (!root) return;
  let bookmark = null;
  let openedScrollX = 0, openedScrollY = 0;
  const control = () => bookmark ??= root.querySelector("[data-reader-bookmark]");
  const picker = control()?.querySelector('select[name="block_index"]');
  let selected = null;
  if (picker) {
    control().hidden = true;
    selected = document.createElement("input");
    selected.type = "hidden";
    selected.name = picker.name;
    picker.closest("label").replaceWith(selected);
  }
  const close = () => {
    if (bookmark && !bookmark.hidden) bookmark.hidden = true;
  };
  const show = (piece, keyboard) => {
    const item = control();
    const id = /^(?:layer-)?p-([1-9]\d{0,2})$/.exec(piece?.id || "")?.[1];
    if (!item || !id || Number(id) > 200 || !article.contains(piece)) return;
    if (selected) selected.value = id;
    item.dataset.blockIndex = id;
    item.hidden = false;
    if (keyboard) (item.querySelector("button") || item).focus({preventScroll:true});
    openedScrollX = window.scrollX;
    openedScrollY = window.scrollY;
  };
  article.tabIndex = 0;
  article.setAttribute("aria-keyshortcuts", "Enter");
  article.setAttribute("aria-description", "Нажмите на абзац или нажмите Enter, чтобы сохранить место.");
  document.addEventListener("click", event => {
    if (control()?.contains(event.target)) return;
    close();
    if (!article.contains(event.target) || event.target.closest("a, button, summary, input, textarea") ||
        !window.getSelection()?.isCollapsed) return;
    const span = event.target.closest("span[data-md-start]");
    if (span && article.dataset?.freePrivateRevision !== undefined) {
      const starts = (article.dataset.freeProgressBlocks || "").split(",");
      const index = starts.findLastIndex(entry => Number(entry.split(":")[0]) <= Number(span.dataset.mdStart));
      show(article.querySelector("#p-" + (index + 1)), false);
    } else {
      show(event.target.closest(".reader-piece"), false);
    }
  });
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && control()?.contains(event.target)) {
      article.focus({preventScroll:true});
    }
    if (event.key === "Escape") close();
    if (event.key !== "Enter" || event.target !== article || event.repeat) return;
    const pieces = article.querySelectorAll(article.dataset?.freePrivateRevision !== undefined ? 'span[id^="p-"]' : ".reader-piece");
    if (!pieces.length) return;
    const y = window.innerHeight * 0.32;
    let low = 0, high = pieces.length - 1;
    while (low < high) {
      const mid = Math.ceil((low + high) / 2);
      if (pieces[mid].getBoundingClientRect().top <= y) low = mid;
      else high = mid - 1;
    }
    event.preventDefault();
    show(pieces[low], true);
  });
  // Focus can scroll the article before Enter, with the scroll event
  // delivered afterwards. Ignore that queued event, but close on any
  // subsequent movement. No paragraph geometry reads or document scan.
  window.addEventListener("scroll", () => {
    if (bookmark && !bookmark.hidden &&
        (window.scrollX !== openedScrollX || window.scrollY !== openedScrollY)) close();
  }, {passive:true});
  window.addEventListener("pagehide", close);
})();
