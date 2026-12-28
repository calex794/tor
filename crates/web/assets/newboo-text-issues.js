// E-12: derive an exact source offset from the one-span selection in a free
// chapter. The server checks the stored edition and canonical quote again.
document.addEventListener("DOMContentLoaded", function () {
  const form = document.querySelector(".reader-issues form");
  const chapter = document.querySelector(".reader-private__content");
  if (!form || !chapter) return;
  const quote = form.querySelector("#issue-quote");
  const block = form.querySelector("#issue-block");
  const startInput = form.querySelector("#issue-start");
  const endInput = form.querySelector("#issue-end");
  document.addEventListener("selectionchange", function () {
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed || selection.rangeCount !== 1) return;
    const range = selection.getRangeAt(0);
    if (!chapter.contains(range.commonAncestorContainer)) return;
    quote.value = block.value = startInput.value = endInput.value = "";
    if (range.startContainer.nodeType !== Node.TEXT_NODE
        || range.endContainer.nodeType !== Node.TEXT_NODE) return;
    const startSpan = range.startContainer.parentElement.closest("[data-md-start]");
    const endSpan = range.endContainer.parentElement.closest("[data-md-start]");
    if (!startSpan || startSpan !== endSpan || !chapter.contains(startSpan)) return;
    const piece = startSpan.closest(".reader-piece");
    const index = piece ? /^p-(\d+)$/.exec(piece.id) : null;
    const sourceOffset = Number(startSpan.dataset.mdStart);
    let start = sourceOffset + range.startOffset;
    let end = sourceOffset + range.endOffset;
    let blockIndex = index ? Number(index[1]) : null;
    if (chapter.dataset.freeS3Chapter) {
      const blocks = (chapter.dataset.freeProgressBlocks || "").split(",");
      if (blocks.length > 200) return;
      const block = blocks.findIndex(value => {
        const match = /^(\d+):(\d+)$/.exec(value);
        return match && start >= Number(match[1]) && end <= Number(match[1]) + Number(match[2]);
      });
      if (block < 0) return;
      const base = Number(blocks[block].split(":")[0]);
      start -= base; end -= base; blockIndex = block + 1;
    }
    if (!blockIndex) return;
    const selected = selection.toString();
    if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end)
        || start < 0 || end <= start || end > 100000
        || !selected || selected.length > 500 || selected.trim() !== selected) return;
    const panel = form.closest("details");
    if (panel) panel.open = true;
    quote.value = selected;
    block.value = String(blockIndex);
    startInput.value = String(start);
    endInput.value = String(end);
  });
});
