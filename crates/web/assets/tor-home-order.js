/* UI-05: homepage-only DOM ordering. Never clone cards or manufacture observations. */
(() => {
  'use strict';
  const KEY = 'torHomeOrder.v1';
  const LEGACY_IDS = Object.freeze(['latest', 'releases', 'editorial', 'rising', 'genres']);
  const DAY_IDS = Object.freeze([...LEGACY_IDS, 'day']);
  const PREVIOUS_IDS = Object.freeze([...DAY_IDS, 'discovery']);
  const V10_IDS = Object.freeze(['latest', 'packages', 'releases', 'editorial', 'rising', 'genres', 'day', 'discovery', 'completed', 'collections']);
  const PRIOR_IDS = Object.freeze(['recommendations', 'day', 'latest', 'packages', 'releases', 'editorial', 'rising', 'discovery', 'genres', 'completed', 'collections']);
  const IDS = Object.freeze(['continue', ...PRIOR_IDS]);
  const COOKIE = 'tor-home-hidden-v1';
  const HIDABLE = new Set(IDS.filter(id => id !== 'editorial'));
  const VALID = new Set(IDS);

  function normalize(value) {
    if (!Array.isArray(value)) return IDS.slice();
    if (value.length === PRIOR_IDS.length && new Set(value).size === PRIOR_IDS.length &&
        value.every(id => PRIOR_IDS.includes(id))) return ['continue', ...value];
    for (const previous of [LEGACY_IDS, DAY_IDS, PREVIOUS_IDS, V10_IDS]) {
      if (value.length === previous.length && new Set(value).size === previous.length &&
          value.every(id => previous.includes(id))) {
        if (value.every((id, i) => id === previous[i])) return IDS.slice();
        const order = value.slice();
        for (const id of PREVIOUS_IDS) if (!order.includes(id)) order.push(id);
        if (!order.includes('packages')) order.splice(order.indexOf('latest') + 1, 0, 'packages');
        for (const id of ['completed', 'collections']) if (!order.includes(id)) order.push(id);
        return ['continue', 'recommendations', ...order];
      }
    }
    if (value.length !== IDS.length || new Set(value).size !== IDS.length ||
        !value.every(id => VALID.has(id))) {
      return IDS.slice();
    }
    return value.slice();
  }
  function read() {
    try { return normalize(JSON.parse(window.localStorage.getItem(KEY))); }
    catch (_) { return IDS.slice(); }
  }
  function write(order) {
    try { window.localStorage.setItem(KEY, JSON.stringify(order)); }
    catch (_) { /* A blocked preference store must never break reading. */ }
  }
  function readHidden() {
    const raw = String(document.cookie || '').split(';')
      .map(value => value.trim()).find(value => value.startsWith(COOKIE + '='));
    if (!raw) return new Set();
    const ids = raw.slice(COOKIE.length + 1).split('.').filter(Boolean);
    return ids.every(id => HIDABLE.has(id)) ? new Set(ids) : new Set();
  }
  function saveHidden(hidden) {
    document.cookie = COOKIE + '=' + IDS.filter(id => hidden.has(id)).join('.') +
      '; Path=/; Max-Age=31536000; SameSite=Lax' +
      (window.location.protocol === 'https:' ? '; Secure' : '');
  }
  function initReleaseTimes() {
    const feed = document.querySelector('[data-release-feed]');
    if (!feed) return;
    const times = feed.querySelectorAll('time.home-update-time[datetime]');
    if (!times.length || typeof Intl.RelativeTimeFormat !== 'function') return;
    const relative = new Intl.RelativeTimeFormat('ru', { numeric: 'always' });
    const dates = new Map(Array.from(times, node => [node, Date.parse(node.dateTime)]));
    const visible = new Set();
    let timer = null;

    function update(node, now) {
      const elapsedMinutes = Math.floor((now - dates.get(node)) / 60000);
      let label = node.title;
      if (Number.isFinite(elapsedMinutes) && elapsedMinutes >= 0) {
        if (elapsedMinutes === 0) label = 'только что';
        else if (elapsedMinutes < 60) label = relative.format(-elapsedMinutes, 'minute');
        else if (elapsedMinutes < 1440) label = relative.format(-Math.floor(elapsedMinutes / 60), 'hour');
        else label = relative.format(-Math.floor(elapsedMinutes / 1440), 'day');
      }
      if (node.textContent !== label) node.textContent = label;
    }

    function tick() {
      if (document.hidden) return;
      const now = Date.now();
      for (const node of visible) update(node, now);
    }

    if (typeof IntersectionObserver === 'function') {
      const observer = new IntersectionObserver(entries => {
        for (const entry of entries) {
          if (entry.isIntersecting) visible.add(entry.target);
          else visible.delete(entry.target);
        }
        tick();
      });
      for (const node of dates.keys()) observer.observe(node);
    } else {
      for (const node of dates.keys()) visible.add(node);
    }

    function syncTimer() {
      if (timer !== null) clearInterval(timer);
      timer = null;
      if (document.hidden) return;
      tick();
      timer = setInterval(tick, 60000);
    }

    document.addEventListener('visibilitychange', syncTimer);
    syncTimer();
  }

  function init() {
    initReleaseTimes();
    const container = document.querySelector('[data-tor-home-blocks]');
    const picker = document.querySelector('[data-tor-home-order]');
    const list = picker?.querySelector('[data-tor-home-order-list]');
    if (!container || !picker || !list) return;

    const blocks = new Map();
    for (const child of Array.from(container.children)) {
      const id = child.getAttribute('data-tor-home-block');
      if (!VALID.has(id) || blocks.has(id)) return; // malformed shell: leave SSR unchanged
      blocks.set(id, child);
    }
    if (blocks.size !== IDS.length) return;
    const items = new Map();
    for (const item of Array.from(list.children)) {
      const id = item.getAttribute('data-tor-home-order-item');
      if (!VALID.has(id) || items.has(id)) return;
      items.set(id, item);
    }
    if (items.size !== IDS.length) return;

    // Empty or disabled shelves are not user controls. Their wrappers stay
    // intact and the canonical SSR order remains the fallback without JS.
    const available = id => {
      const block = blocks.get(id);
      // The canonical latest shelf IS a section; other shelves wrap sections.
      return block.tagName === 'SECTION' || block.querySelector('section') !== null;
    };
    let order = read();
    const hidden = readHidden();
    const isShown = id => available(id) && !hidden.has(id);

    function apply() {
      const active = order.filter(isShown);
      // Only already-generated DOM nodes move: exact anchors, per-response
      // opaque proofs and the same card elements survive without cloning.
      for (const id of order) container.appendChild(blocks.get(id));
      for (const id of order) {
        const item = items.get(id);
        item.hidden = !available(id) && !hidden.has(id);
        blocks.get(id).hidden = hidden.has(id);
        const checkbox = item.querySelector('[data-tor-home-visible]');
        if (checkbox) checkbox.checked = !hidden.has(id);
        list.appendChild(item);
        const at = active.indexOf(id);
        const up = item.querySelector('[data-tor-home-direction="up"]');
        const down = item.querySelector('[data-tor-home-direction="down"]');
        if (up) up.disabled = at <= 0;
        if (down) down.disabled = at < 0 || at === active.length - 1;
      }
      picker.hidden = active.length < 1 && hidden.size === 0;
    }

    picker.addEventListener('click', event => {
      const target = event.target.closest?.('button[data-tor-home-id][data-tor-home-direction],button[data-tor-home-reset]');
      if (!target || !picker.contains(target)) return;
      if (target.hasAttribute('data-tor-home-reset')) {
        order = IDS.slice();
        if (hidden.size) {
          hidden.clear();
          saveHidden(hidden);
          write(order);
          window.location.reload();
          return;
        }
      } else {
        const id = target.getAttribute('data-tor-home-id');
        const direction = target.getAttribute('data-tor-home-direction');
        if (!VALID.has(id) || !isShown(id) || !['up', 'down'].includes(direction)) return;
        const active = order.filter(isShown);
        const index = active.indexOf(id);
        const other = active[index + (direction === 'up' ? -1 : 1)];
        if (!other) return;
        const a = order.indexOf(id), b = order.indexOf(other);
        [order[a], order[b]] = [order[b], order[a]];
      }
      apply();
      // Reparenting the settings row can drop keyboard focus. Restore it
      // to the exact control the reader activated, without jumping the page.
      // At the new boundary the Up/Down button may become disabled.
      // Keep focus inside the same row on the still-operable direction.
      const focusControl = target.disabled
        ? target.closest?.('[data-tor-home-order-item]')?.querySelector('button:not(:disabled)')
        : target;
      focusControl?.focus?.({ preventScroll: true });
      write(order);
    });
    picker.addEventListener('change', event => {
      const input = event.target;
      const id = input.getAttribute?.('data-tor-home-visible');
      if (!HIDABLE.has(id)) return;
      if (input.checked) hidden.delete(id);
      else hidden.add(id);
      saveHidden(hidden);
      window.location.reload();
    });
    window.addEventListener('storage', event => {
      if (event.key !== KEY) return;
      order = read();
      apply();
    });
    apply();
  }
  // The deferred script runs before DOMContentLoaded, so rearrangement
  // precedes the independently deferred flow impression observer.
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();
})();

/* HOME-V10: cyclic shelves, pointer inertia, no cloned observation nodes. */
(() => {
  'use strict';
  if (typeof window.matchMedia !== 'function' || typeof document.querySelectorAll !== 'function') return;
  function init() {
    const motion = window.matchMedia('(prefers-reduced-motion: reduce)');
    const tracks = document.querySelectorAll(
      '[data-tor-home-blocks] .home-shelf__track, .tor-promo-strip__track, .home-group-track, .home-active-track, .home-continue-track'
    );
    for (const track of tracks) {
      // Mixed decorative shelves keep real cards first; use native scrolling only.
      if (track.children.length < 3 || track.classList.contains('home-padded-track')) continue;
      let drag = null, frame = 0, speed = 0, suppressClick = false;
      const gap = () => parseFloat(getComputedStyle(track).columnGap) || 0;
      const stride = node => node.getBoundingClientRect().width + gap();
      const loops = () => track.scrollWidth - track.clientWidth > 2 * stride(track.firstElementChild);
      const stop = () => { if (frame) cancelAnimationFrame(frame); frame = 0; speed = 0; };
      // Move only the element crossing the viewport boundary. Its proof,
      // index, listener, focusability and identity all remain unchanged.
      function shift(delta) {
        let next = track.scrollLeft + delta;
        if (loops()) {
          for (let i = 0; i < track.children.length && next < 0; i++) {
            const last = track.lastElementChild;
            if (last.contains(document.activeElement)) break;
            next += stride(last);
            track.prepend(last);
          }
          for (let i = 0; i < track.children.length && next > track.scrollWidth - track.clientWidth; i++) {
            const first = track.firstElementChild;
            if (first.contains(document.activeElement)) break;
            next -= stride(first);
            track.append(first);
          }
        }
        track.scrollLeft = Math.max(0, Math.min(next, track.scrollWidth - track.clientWidth));
      }
      track.classList.add('home-v10-loop');
      track.addEventListener('pointerdown', e => {
        if (!e.isPrimary || e.button !== 0) return;
        stop();
        suppressClick = false;
        if (e.target.closest('button,input,select,textarea')) return;
        drag = { id: e.pointerId, x: e.clientX, y: e.clientY, t: performance.now(), moved: false };
      });
      track.addEventListener('pointermove', e => {
        if (!drag || drag.id !== e.pointerId) return;
        const dx = drag.x - e.clientX;
        if (!drag.moved) {
          if (Math.abs(e.clientY - drag.y) > 8 && Math.abs(e.clientY - drag.y) > Math.abs(dx)) {
            drag = null; return;
          }
          if (Math.abs(dx) < 6) return;
          drag.moved = true;
          track.setPointerCapture(e.pointerId);
          track.classList.add('is-dragging');
        }
        if (e.cancelable) e.preventDefault();
        const now = performance.now();
        const dt = Math.max(8, now - drag.t);
        speed = Math.max(-2.2, Math.min(2.2, dx / dt));
        shift(dx);
        drag.x = e.clientX;
        drag.y = e.clientY;
        drag.t = now;
      });
      function finish(e, cancelled) {
        if (!drag || drag.id !== e.pointerId) return;
        const moved = drag.moved;
        const idle = performance.now() - drag.t;
        drag = null;
        track.classList.remove('is-dragging');
        suppressClick = moved && !cancelled;
        if (cancelled || !moved || idle > 90 || motion.matches) { stop(); return; }
        let previous = performance.now();
        function coast(now) {
          const dt = Math.min(40, now - previous);
          previous = now;
          speed *= Math.exp(-dt / 145);
          if (Math.abs(speed) < 0.025 || document.hidden || motion.matches) { stop(); return; }
          shift(speed * dt);
          frame = requestAnimationFrame(coast);
        }
        frame = requestAnimationFrame(coast);
      }
      track.addEventListener('pointerup', e => finish(e, false));
      track.addEventListener('pointercancel', e => finish(e, true));
      track.addEventListener('lostpointercapture', e => finish(e, true));
      track.addEventListener('click', e => {
        if (!suppressClick || e.detail === 0) return;
        suppressClick = false;
        e.preventDefault();
        e.stopImmediatePropagation();
      }, true);
      track.addEventListener('wheel', e => {
        if (e.ctrlKey || Math.abs(e.deltaX) <= Math.abs(e.deltaY)) return;
        if (!loops()) return;
        stop();
        e.preventDefault();
        const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? track.clientWidth : 1;
        shift(e.deltaX * unit);
      }, { passive: false });
      track.addEventListener('keydown', e => {
        if (e.target !== track || !['ArrowLeft', 'ArrowRight'].includes(e.key)) return;
        stop();
        e.preventDefault();
        shift((e.key === 'ArrowLeft' ? -1 : 1) * stride(track.firstElementChild));
      });
      document.addEventListener('visibilitychange', () => { if (document.hidden) stop(); });
    }
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();
})();
