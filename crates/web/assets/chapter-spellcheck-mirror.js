// Native textarea remains the only editor and form control. This visual layer
// is never editable or accessible, and never handles ordinary pointer events.
function createChapterSpellMirror(field) {
  const frame = field.closest(".author-editor__body-frame");
  if (!frame) return null;
  const mirror = document.createElement("div");
  mirror.className = "chapter-spell-mirror";
  mirror.setAttribute("aria-hidden", "true");
  frame.append(mirror);
  const properties = [
    "fontFamily", "fontSize", "fontWeight", "fontStyle", "fontVariant",
    "fontStretch", "fontKerning", "fontFeatureSettings", "lineHeight",
    "letterSpacing", "wordSpacing", "textIndent", "textTransform",
    "textAlign", "direction", "whiteSpace", "overflowWrap", "wordBreak",
    "tabSize", "paddingTop", "paddingRight", "paddingBottom", "paddingLeft",
  ];
  let marks = [];
  function align() {
    const rect = field.getBoundingClientRect();
    const parent = frame.getBoundingClientRect();
    const style = getComputedStyle(field);
    for (const name of properties) mirror.style[name] = style[name];
    mirror.style.left = rect.left - parent.left - frame.clientLeft + field.clientLeft + "px";
    mirror.style.top = rect.top - parent.top - frame.clientTop + field.clientTop + "px";
    mirror.style.width = field.clientWidth + "px";
    mirror.style.height = field.clientHeight + "px";
    scroll();
  }
  function scroll() {
    mirror.scrollTop = field.scrollTop;
    mirror.scrollLeft = field.scrollLeft;
  }
  function clear() {
    mirror.replaceChildren();
    marks = [];
  }
  function render(text, errors) {
    clear();
    const fragment = document.createDocumentFragment();
    let offset = 0;
    for (const token of errors) {
      // Ignore malformed/overlapping ranges; never use HTML from the worker.
      if (!Number.isInteger(token.start) || !Number.isInteger(token.end) ||
          token.start < offset || token.end <= token.start || token.end > text.length ||
          text.slice(token.start, token.end) !== token.word) continue;
      fragment.append(document.createTextNode(text.slice(offset, token.start)));
      const mark = document.createElement("mark");
      mark.dataset.spellIndex = String(marks.length);
      mark.textContent = token.word;
      marks.push({ token, mark });
      fragment.append(mark);
      offset = token.end;
    }
    fragment.append(document.createTextNode(text.slice(offset)));
    if (!text || text.endsWith("\n")) fragment.append(document.createTextNode("\u200b"));
    mirror.append(fragment);
    align();
  }
  function atPoint(x, y) {
    const rect = mirror.getBoundingClientRect();
    if (x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom) return null;
    // Temporarily allow hit testing, without attaching any pointer handlers
    // or preventing the native selection/caret/context menu.
    let target;
    mirror.style.pointerEvents = "auto";
    try {
      target = document.elementFromPoint(x, y)?.closest("mark[data-spell-index]");
    } finally {
      mirror.style.pointerEvents = "none";
    }
    return target && mirror.contains(target) ? marks[Number(target.dataset.spellIndex)] || null : null;
  }
  function atCaret() {
    const start = field.selectionStart;
    const end = field.selectionEnd;
    return marks.find(({token}) => start >= token.start && end <= token.end &&
      (start < token.end || start === end && start === token.end)) || null;
  }
  const observer = new ResizeObserver(align);
  observer.observe(field);
  field.addEventListener("scroll", scroll, {passive:true});
  window.addEventListener("resize", align);
  document.fonts?.ready.then(align).catch(() => {});
  return { render, clear, atPoint, atCaret, align };
}
