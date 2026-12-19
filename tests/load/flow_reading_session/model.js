'use strict';
// Isolated test fixture; never served by the TOR production application.
const {encode, decode, encodeTransport, decodeTransport, delay, createSchedule, createTracker} = typeof module !== 'undefined'
  ? require('../../../crates/web/assets/flow_reading_core.js') : FlowReadingCore;
const DAY = 86400000;
function mountFixture({root, endpoint, tag, idleMs = 90000}) {
  if (!(tag instanceof Uint8Array) || tag.length !== 32) throw new Error('invalid fixture tag');
  const grantTag = tag.slice();
  const elements = [...root.querySelectorAll('[data-reading-segment]')];
  if (elements.length !== 16 || elements.some((el, i) => el.dataset.readingSegment !== String(i))) {
    throw new Error('invalid fixture segment roster');
  }
  // Fixture only: use a wall clock anchor plus monotonic elapsed time. The
  // production clock and chapter scope must instead be bound by server proof.
  const anchor = Date.now() - performance.now();
  const clock = () => Math.floor(anchor + performance.now());
  const start = clock(), tracker = createTracker(start, idleMs), schedule = createSchedule(start);
  const inflight = new Set();
  let interval = null, stopped = false;
  function geometry() {
    let mask = 0;
    if (document.visibilityState !== 'visible') return mask;
    for (let i = 0; i < elements.length; i++) {
      const el = elements[i], rect = el.getBoundingClientRect();
      if (!el.isConnected || rect.width <= 0 || rect.height <= 0 ||
          getComputedStyle(el).visibility !== 'visible') continue;
      const x = Math.max(0, Math.min(rect.right, innerWidth) - Math.max(rect.left, 0));
      const y = Math.max(0, Math.min(rect.bottom, innerHeight) - Math.max(rect.top, 0));
      const max = Math.min(rect.width, innerWidth) * Math.min(rect.height, innerHeight);
      if (max > 0 && x * y / max >= 0.6) mask |= 1 << i;
    }
    return mask;
  }
  function measure() { tracker.sample(clock(), document.visibilityState === 'visible', geometry()); }
  async function flush() {
    const jobs = [];
    // Bound concurrent requests and retained snapshots; one in flight per
    // window. Unacknowledged snapshots remain dirty for a later attempt.
    for (const bytes of tracker.pending(4)) {
      const key = decode(bytes).start;
      if (inflight.has(key) || inflight.size >= 4) continue;
      inflight.add(key);
      jobs.push((async () => {
        try {
          const response = await fetch(endpoint, {method: 'POST', credentials: 'omit',
            cache: 'no-store', referrerPolicy: 'no-referrer', keepalive: true,
            headers: {'Content-Type': 'application/octet-stream', 'x-tor-observation': '1'},
            body: encodeTransport(grantTag, bytes)});
          if (response.status === 204) tracker.acknowledge(bytes);
        } catch (_) {
          // No acknowledgement: delivery is unknown, not zero or success.
        } finally { inflight.delete(key); }
      })());
    }
    await Promise.all(jobs);
  }
  function tick() {
    if (stopped) return;
    const now = clock();
    if (now >= start + DAY) { stop(); return; }
    measure();
    if (schedule.due(now)) {
      schedule.advance(now, document.visibilityState === 'visible' && tracker.active(now));
      void flush();
    }
  }
  function onActivity(event) {
    if (!event.isTrusted || document.visibilityState !== 'visible') return;
    const now = clock();
    tracker.activity(now); schedule.activity(now);
  }
  function onVisibility() {
    tracker.reset();
    if (document.visibilityState === 'hidden') void flush();
    else measure();
  }
  function startTimer() {
    if (interval !== null || stopped) return;
    tracker.reset(); measure();
    interval = setInterval(tick, 1000);
  }
  function onPagehide() {
    tracker.reset();
    clearInterval(interval); interval = null;
    void flush();
  }
  function onPageshow(event) {
    if (event.persisted) startTimer();
  }
  const events = ['scroll', 'pointerdown', 'keydown', 'touchstart'];
  function stop() {
    stopped = true; onPagehide();
    for (const name of events) window.removeEventListener(name, onActivity, true);
    document.removeEventListener('visibilitychange', onVisibility);
    window.removeEventListener('pagehide', onPagehide);
    window.removeEventListener('pageshow', onPageshow);
  }
  for (const name of events) window.addEventListener(name, onActivity, {capture: true, passive: true});
  document.addEventListener('visibilitychange', onVisibility);
  window.addEventListener('pagehide', onPagehide);
  window.addEventListener('pageshow', onPageshow);
  startTimer();
  return {flush, stop, progress: tracker.progress, snapshot: tracker.snapshot};
}
const api = {encode, decode, encodeTransport, decodeTransport, delay, createSchedule, createTracker, mountFixture};
if (typeof module !== 'undefined') module.exports = api;
else window.FlowReadingSessionFixture = api;
