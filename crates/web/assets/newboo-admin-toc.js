// The administrator uses the same protected TOC dialog and keyboard behavior.
// Its bounded server-authorized window never requests a buyer's purchase TOC.
(() => {
  const root = document.querySelector("[data-admin-chapter-reader] [data-paid-toc]");
  if (!root) return;
  const trigger = root.querySelector("summary");
  const modal = root.querySelector("[data-paid-toc-modal]");
  const close = root.querySelector("[data-paid-toc-close]");
  const backdrop = root.querySelector("[data-paid-toc-backdrop]");
  const viewport = root.querySelector("[data-paid-toc-scroll]");
  const current = root.querySelector('[aria-current="page"]');
  if (!trigger || !modal || !close || !backdrop || !viewport || !current) return;
  let previousOverflow = null;
  root.addEventListener("toggle", () => {
    if (root.open) {
      previousOverflow ??= document.body.style.overflow;
      document.body.style.overflow = "hidden";
      close.focus();
      centerTocRow(viewport, current);
    } else if (previousOverflow !== null) {
      document.body.style.overflow = previousOverflow;
      previousOverflow = null;
      trigger.focus();
    }
  });
  bindTocDialog(root, trigger, modal, close, backdrop, [viewport]);
})();
