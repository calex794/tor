// Only on authenticated chapter editor pages. No network or stored text.
(function () {
  const form = document.querySelector(".author-chapter-editor .author-editor__form");
  const field = form?.querySelector("textarea[name=body]");
  const count = form?.querySelector("[data-chapter-char-count]");
  const title = form?.querySelector("input[name=title]");
  if (!field || !count || !title || field.maxLength !== 50000) return;
  const format = value => String(value).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  const original = [title.value, field.value];
  function warn(event) {
    event.preventDefault();
    event.returnValue = "";
  }
  function refresh() {
    count.textContent = format(field.value.length) + " / " + format(field.maxLength);
    count.dataset.atLimit = String(field.value.length >= field.maxLength);
    if (title.value !== original[0] || field.value !== original[1]) {
      window.addEventListener("beforeunload", warn);
    } else {
      window.removeEventListener("beforeunload", warn);
    }
  }
  form.addEventListener("input", refresh);
  form.addEventListener("change", refresh);
  form.addEventListener("reset", () => window.requestAnimationFrame(refresh));
  form.addEventListener("submit", () => window.removeEventListener("beforeunload", warn));
  window.addEventListener("pageshow", refresh);
  refresh();
})();
