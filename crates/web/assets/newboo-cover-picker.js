/* Local adaptation of NEwBOO backend/app/web/static/js/book-settings.js.
 * Only the cover picker; no external requests or inline executable content. */
(() => {
  "use strict";
  const allowedTypes = new Set(["image/jpeg", "image/png", "image/webp"]);
  const invalidMessage = "Выберите изображение JPG, PNG или WebP до 8 МиБ.";
  const genericType = type => type === "" || type === "application/octet-stream";
  const valid = (file, bookUpload) => file && file.size > 0 && file.size <= 8 * 1024 * 1024 &&
    (allowedTypes.has(file.type) || (bookUpload && genericType(file.type)));
  const pickers = [];

  for (const picker of document.querySelectorAll("[data-cover-picker]")) {
    const input = picker.querySelector("[data-cover-picker-input]");
    const image = picker.querySelector("[data-cover-picker-image]");
    const placeholder = picker.querySelector("[data-cover-picker-placeholder]");
    const filename = picker.querySelector("[data-cover-picker-filename]");
    const error = picker.querySelector("[data-cover-picker-error]");
    if (!input || !image || !placeholder || !filename || !error) continue;
    const link = input.form?.querySelector("[data-cover-import-url]");
    // Only the book endpoint resolves generic MIME hints from the actual bytes.
    const bookUpload = /^\/me\/books\/\d+\/cover$/.test(input.form?.getAttribute("action") || "");
    const initial = {
      src: image.getAttribute("src"),
      imageHidden: image.hidden,
      placeholderHidden: placeholder.hidden,
      filename: filename.textContent,
      selected: picker.classList.contains("book-cover-picker--selected"),
    };
    let preview = null;
    function releasePreview() {
      if (preview) URL.revokeObjectURL(preview);
      preview = null;
    }
    function restoreInitial() {
      releasePreview();
      if (initial.src === null) image.removeAttribute("src");
      else image.setAttribute("src", initial.src);
      image.hidden = initial.imageHidden;
      placeholder.hidden = initial.placeholderHidden;
      filename.textContent = initial.filename;
      picker.classList.toggle("book-cover-picker--selected", initial.selected);
    }

    input.addEventListener("change", () => {
      const file = input.files && input.files.length === 1 ? input.files[0] : null;
      error.textContent = "";
      if (!file) {
        restoreInitial();
        return;
      }
      if (!valid(file, bookUpload)) {
        input.value = "";
        restoreInitial();
        error.textContent = invalidMessage;
        return;
      }
      if (link) link.value = "";
      releasePreview();
      preview = URL.createObjectURL(file);
      image.src = preview;
      image.hidden = false;
      placeholder.hidden = true;
      filename.textContent = file.name;
      picker.classList.add("book-cover-picker--selected");
    });

    function paste(file) {
      // Reject before replacing the current selection. The same file input,
      // multipart form, server validation and moderation own all uploads.
      if (!valid(file, bookUpload)) {
        error.textContent = invalidMessage;
        return;
      }
      try {
        const transfer = new DataTransfer();
        transfer.items.add(file);
        input.files = transfer.files;
      } catch {
        error.textContent = "Не удалось вставить изображение. Выберите файл вручную.";
        return;
      }
      input.dispatchEvent(new Event("change", { bubbles: true }));
    }

    // One source per save. A URL is fetched only by the authenticated server
    // on submit; never hotlink it or silently send requests while typing.
    if (link) link.addEventListener("input", () => {
      if (link.value.trim()) {
        input.value = "";
        restoreInitial();
      }
      error.textContent = "";
    });
    if (input.form) input.form.addEventListener("submit", event => {
      if (!input.files?.length && !link?.value.trim()) {
        event.preventDefault();
        error.textContent = "Выберите файл или вставьте ссылку на изображение.";
      }
    });

    // The properties pane offers a native form reset; restore the initial
    // approved image (or empty state) without contacting storage.
    if (input.form) input.form.addEventListener("reset", () => {
      restoreInitial();
      error.textContent = "";
    });
    pickers.push({ picker, input, error, paste, bookUpload });
    window.addEventListener("pagehide", event => {
      // A page kept in the back-forward cache still owns its preview.
      if (!event.persisted) releasePreview();
    });
  }

  if (!pickers.length) return;
  document.addEventListener("paste", event => {
    if (event.defaultPrevented || !event.clipboardData) return;
    const target = event.target;
    // Do not steal normal text editing, even if the clipboard also has an image.
    if (target instanceof Element &&
        (target.isContentEditable || target.closest("textarea, input:not([type=file]), [role=textbox]"))) return;
    const active = pickers.find(entry => entry.picker.contains(target)) ||
      (pickers.length === 1 ? pickers[0] : null);
    if (!active || active.input.disabled) return;

    // Read only data explicitly supplied by the user's paste event.
    // Never read the clipboard proactively or download HTML/image URLs.
    let files = Array.from(event.clipboardData.files || []);
    if (!files.length) {
      files = Array.from(event.clipboardData.items || [])
        .filter(item => item.kind === "file")
        .map(item => item.getAsFile()).filter(Boolean);
    }
    const images = files.filter(file => file.type.startsWith("image/") ||
      (active.bookUpload && genericType(file.type) && /\.(jpe?g|png|webp)$/i.test(file.name)));
    if (!images.length) return;
    event.preventDefault();
    if (images.length !== 1) {
      active.error.textContent = "Вставьте только одно изображение обложки.";
      return;
    }
    active.paste(images[0]);
  });
})();
