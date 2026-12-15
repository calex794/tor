// REUSE-04A: presentation-only keyboard and dismissal behavior.
// This source is scoped to one TOC bundle; no global API or entitlement logic.
function bindTocDialog(root, trigger, modal, close, backdrop, extraFocusables) {
  const hide = () => {
    root.open = false;
    trigger.focus();
  };
  close.addEventListener("click", hide);
  backdrop.addEventListener("click", hide);
  document.addEventListener("keydown", event => {
    if (!root.open) return;
    if (event.key === "Escape") {
      event.preventDefault();
      hide();
    } else if (event.key === "Tab") {
      const nodes = [close, ...extraFocusables, ...modal.querySelectorAll("a[href]")]
        .filter(node => node.getClientRects().length > 0);
      if (!nodes.length) return;
      const first = nodes[0], last = nodes[nodes.length - 1];
      if (event.shiftKey && (document.activeElement === first ||
          !modal.contains(document.activeElement))) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (document.activeElement === last ||
          !modal.contains(document.activeElement))) {
        event.preventDefault();
        first.focus();
      }
    }
  });
}

// Private readers start from an authorized SSR window. Retain that small
// initial window for reopening, never a book-wide ID set. Cursor and policy
// validation remain entirely with each variant and its server endpoint.
function privateTocWindow(list, scroll, idOf, cursorOf, render) {
  const maxRows = 340;
  const initial = [...list.children];
  const seen = new Set(initial.map(idOf));
  let changed = false;
  function extend(side, items) {
    const incoming = new Set();
    const rows = [];
    for (const item of items) {
      if (seen.has(item.chapter_id) || incoming.has(item.chapter_id)) continue;
      incoming.add(item.chapter_id);
      rows.push(render(item));
    }
    const previous = [...list.children];
    const excess = Math.max(0, previous.length + rows.length - maxRows);
    const removed = side === "before" ? previous.slice(previous.length - excess) :
      previous.slice(0, excess);
    const retained = side === "before" ? previous.slice(0, previous.length - excess) :
      previous.slice(excess);
    const opposite = excess ? cursorOf(side === "before" ? retained.at(-1) : retained[0]) : null;
    if (excess && !opposite) return null;
    const top = scroll.getBoundingClientRect().top;
    const anchor = previous.find(row => row.getBoundingClientRect().bottom > top);
    const anchorTop = anchor?.getBoundingClientRect().top;
    // Do not evict the user's visible row if they reversed during the fetch.
    if (anchor && removed.includes(anchor)) return null;
    if (removed.some(row => row.contains(document.activeElement))) {
      scroll.focus({ preventScroll: true });
    }
    for (const row of removed) {
      seen.delete(idOf(row));
      row.remove();
    }
    const fragment = document.createDocumentFragment();
    for (const row of rows) {
      seen.add(idOf(row));
      fragment.append(row);
    }
    if (side === "before") list.prepend(fragment);
    else list.append(fragment);
    if (anchor?.isConnected) {
      scroll.scrollTop += anchor.getBoundingClientRect().top - anchorTop;
    }
    changed ||= rows.length > 0;
    return { opposite, evicted: excess, count: seen.size };
  }
  function restore() {
    if (!changed) return;
    list.replaceChildren(...initial);
    seen.clear();
    for (const row of initial) seen.add(idOf(row));
    changed = false;
  }
  return { extend, restore };
}

function centerTocRow(scroll, row) {
  const rect = row.getBoundingClientRect();
  scroll.scrollTop += rect.top - scroll.getBoundingClientRect().top -
    (scroll.clientHeight - rect.height) / 2;
}
