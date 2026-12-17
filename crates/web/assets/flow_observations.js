/* Independent short-lived card observations. No storage, cookies, account IDs or history. */
(() => {
  'use strict';
  if (!('IntersectionObserver' in window)) return;
  const states = new Map();
  function compactTransport() {
    const marker = document.querySelector('meta[name="tor-flow-page"]');
    const rawTag = marker?.content;
    const count = Number(marker?.dataset.cards);
    if (!rawTag || !/^[A-Za-z0-9_-]{43}$/.test(rawTag) ||
        !Number.isInteger(count) || count < 1 || count > 128) return null;
    let tag;
    try {
      tag = Uint8Array.from(atob(rawTag.replace(/-/g, '+').replace(/_/g, '/') + '='),
        ch => ch.charCodeAt(0));
    } catch (_) { return null; }
    if (tag.length !== 32) return null;
    const rawDeferred = marker.dataset.deferredMarker;
    let deferred = null;
    if (rawDeferred !== undefined) {
      if (marker.dataset.mode !== 'compact' || rawDeferred.length > 1663 ||
          !/^[A-Za-z0-9_-]+$/.test(rawDeferred)) return null;
      try {
        deferred = Uint8Array.from(atob(rawDeferred.replace(/-/g, '+').replace(/_/g, '/')),
          ch => ch.charCodeAt(0));
      } catch (_) { return null; }
      if (deferred.length < 104 || deferred.length > 1247) return null;
    }
    const width = Math.ceil(count / 8);
    const eventKinds = ['rendered', 'view', 'click'];
    let bits = new Uint8Array(3 * width), views = new Map(), seq = 0, timer = null;
    const retryMs = [150, 400, 1200];

    async function send(frame, retry = 0, credentials = 'same-origin') {
      try {
        const response = await fetch('/api/v1/flow/observations', {
          method: 'POST', credentials, cache: 'no-store',
          referrerPolicy: 'no-referrer', keepalive: true,
          headers: {'Content-Type': 'application/octet-stream', 'X-Tor-Observation': '1'},
          body: frame
        });
        if ((response.status === 425 || response.status === 503) && retry < retryMs.length) {
          setTimeout(() => send(frame, retry + 1, credentials), retryMs[retry]);
        }
      } catch (_) {
        if (retry < retryMs.length) setTimeout(() => send(frame, retry + 1, credentials), retryMs[retry]);
      }
    }

    function flush() {
      clearTimeout(timer);
      timer = null;
      if (seq >= 3 * count || !bits.some(Boolean)) return;
      const frame = new Uint8Array(36 + bits.length + 4 * views.size);
      frame.set([1, count, 0, 0]);
      new DataView(frame.buffer).setUint16(2, ++seq, true);
      frame.set(tag, 4);
      frame.set(bits, 36);
      let at = 36 + bits.length;
      for (const index of Array.from(views.keys()).sort((a, b) => a - b)) {
        const view = views.get(index), ms = view.continuous_visible_ms;
        frame.set([128 | view.visible_percent, ms & 255, (ms >>> 8) & 255, (ms >>> 16) & 255], at);
        at += 4;
      }
      bits = new Uint8Array(3 * width);
      views = new Map();
      if (!deferred) { void send(frame); return; }
      const packet = new Uint8Array(3 + deferred.length + frame.length);
      packet[0] = 3;
      new DataView(packet.buffer).setUint16(1, deferred.length);
      packet.set(deferred, 3);
      packet.set(frame, 3 + deferred.length);
      void send(packet);
    }

    function offer(index, kind, details) {
      const type = eventKinds.indexOf(kind);
      if (!Number.isInteger(index) || index < 0 || index >= count || type < 0) return;
      const pos = type * width + (index >>> 3);
      bits[pos] |= 1 << (index & 7);
      if (type === 1) views.set(index, details);
      timer ??= setTimeout(flush, 150);
    }
    window.addEventListener('pagehide', flush);
    function startHeartbeat() {
      if (deferred || marker.dataset.heartbeat !== '1') return null;
      const interval = 30000, maxSlot = 29, begin = performance.now();
      let since = document.visibilityState === 'visible' ? begin : null;
      let slot = 1, timer = null, stopped = false;
      function schedule() {
        if (stopped || slot > maxSlot) return;
        timer = setTimeout(tick, Math.max(0, begin + slot * interval - performance.now()));
      }
      function tick() {
        if (stopped) return;
        const now = performance.now(), end = begin + slot * interval;
        if (now < end) { schedule(); return; }
        // Never catch up suspended timers or count a partial foreground window.
        if (now - end <= 2000 && document.visibilityState === 'visible' &&
            since !== null && since <= end - interval) {
          const frame = new Uint8Array(34);
          frame.set([2, slot]); frame.set(tag, 2);
          void send(frame, 0, 'omit');
        }
        slot = Math.floor((now - begin) / interval) + 1;
        schedule();
      }
      schedule();
      return {
        visibility: () => { since = document.visibilityState === 'visible' ? performance.now() : null; },
        stop: () => { stopped = true; clearTimeout(timer); }
      };
    }
    return {count, offer, flush, startHeartbeat};
  }
  const compactOnly = document.querySelector('meta[name="tor-flow-page"]')?.dataset.mode === 'compact';
  const nodes = Array.from(document.querySelectorAll(compactOnly ? '[data-flow-index]' : '[data-flow-proof]'));
  const transport = compactTransport();
  const ordinals = transport ? nodes.map(node => {
    const raw = node.getAttribute('data-flow-index');
    return raw !== null && /^(0|[1-9][0-9]{0,2})$/.test(raw) ? Number(raw) : -1;
  }) : [];
  const compact = transport && nodes.length === transport.count &&
    ordinals.every(index => index >= 0 && index < transport.count) &&
    new Set(ordinals).size === transport.count ? transport : null;
  if (compactOnly && !compact) return;
  const heartbeat = compact?.startHeartbeat();
  const endpoint = '/api/v1/flow/observations';
  function emit(state, kind, details = {}) {
    if (state.sent.has(kind)) return;
    state.sent.add(kind);
    compact?.offer(state.index, kind, details);
    if (compactOnly) return;
    const body = JSON.stringify({proof: state.proof, kind, ...details});
    async function attempt(retry) {
      try {
        const response = await fetch(endpoint, {
          method: 'POST', credentials: 'same-origin', cache: 'no-store',
          referrerPolicy: 'no-referrer', keepalive: true,
          headers: {'Content-Type': 'application/json', 'X-Tor-Observation': '1'}, body
        });
        if ((response.status === 425 || response.status === 503) && retry < 3) {
          setTimeout(() => attempt(retry + 1), [150, 400, 1200][retry]);
        }
      } catch (_) { /* An absent signal is unknown. Navigation never waits for analytics. */ }
    }
    void attempt(0);
  }
  function reset(state) {
    clearTimeout(state.timer); state.timer = null; state.since = null;
  }
  function update(state) {
    if (document.visibilityState !== 'visible' || state.ratio < 0.6 || !state.element.isConnected) {
      reset(state); return;
    }
    if (state.timer || state.sent.has('view')) return;
    state.since = performance.now();
    state.timer = setTimeout(() => {
      state.timer = null;
      const duration = performance.now() - state.since;
      if (document.visibilityState === 'visible' && state.ratio >= 0.6 && state.element.isConnected && duration >= 1000) {
        emit(state, 'view', {visible_percent: Math.floor(state.ratio * 100), continuous_visible_ms: Math.min(900000, Math.floor(duration)), foreground: true});
      }
    }, 1010);
  }
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      const state = states.get(entry.target); if (!state) continue;
      state.ratio = entry.intersectionRatio; update(state);
    }
  }, {threshold: [0, 0.6, 1]});
  for (const [index, element] of nodes.slice(0, 128).entries()) {
    const proof = element.getAttribute('data-flow-proof');
    if (!compactOnly && !/^[A-Za-z0-9_-]{43}$/.test(proof || '')) continue;
    const state = {element, proof, index: compact ? ordinals[index] : index,
      ratio: 0, timer: null, since: null, sent: new Set()};
    states.set(element, state); emit(state, 'rendered'); observer.observe(element);
    element.addEventListener('click', event => {
      const link = event.target instanceof Element ? event.target.closest('a[data-flow-link]') : null;
      if (link && element.contains(link)) {
        emit(state, 'click');
        // Submit while the document is active; never wait before navigating.
        compact?.flush();
      }
    });
  }
  document.addEventListener('visibilitychange', () => {
    heartbeat?.visibility();
    for (const state of states.values()) { reset(state); update(state); }
    // Mobile browsers may suspend timers while hidden without a pagehide event.
    if (document.visibilityState === 'hidden') compact?.flush();
  });
  window.addEventListener('pagehide', () => {
    heartbeat?.stop();
    for (const state of states.values()) reset(state);
  });
})();
