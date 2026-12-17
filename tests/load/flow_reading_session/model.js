'use strict';
// Isolated test fixture; never served by the TOR production application.
const SLOT = 30000, SLOTS = 30, DAY = 86400000, MASK = 0x3fffffff;
function frameValid(f) {
  return Number.isSafeInteger(f.start) && f.start >= 0 && f.start % SLOTS === 0 &&
    Number.isSafeInteger(f.start + SLOTS - 1) &&
    Number.isInteger(f.foreground) && f.foreground >= 0 && f.foreground <= MASK &&
    Number.isInteger(f.engaged) && f.engaged >= 0 && f.engaged <= MASK &&
    (f.engaged & ~f.foreground) === 0 &&
    Number.isInteger(f.segments) && f.segments >= 0 && f.segments <= 65535 &&
    (f.foreground !== 0 || f.segments !== 0);
}

function encode(f) {
  if (!frameValid(f)) throw new Error('invalid reading frame');
  const bytes = new Uint8Array(19), d = new DataView(bytes.buffer);
  bytes[0] = 1;
  d.setBigUint64(1, BigInt(f.start), true);
  d.setUint32(9, f.foreground, true);
  d.setUint32(13, f.engaged, true);
  d.setUint16(17, f.segments, true);
  return bytes;
}

function decode(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length !== 19 || bytes[0] !== 1) {
    throw new Error('invalid reading frame');
  }
  const d = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const f = {start: Number(d.getBigUint64(1, true)), foreground: d.getUint32(9, true),
    engaged: d.getUint32(13, true), segments: d.getUint16(17, true)};
  if (!frameValid(f)) throw new Error('invalid reading fields');
  return f;
}

function encodeTransport(tag, payload) {
  if (!(tag instanceof Uint8Array) || tag.length !== 32) throw new Error('invalid grant tag');
  decode(payload);
  const bytes = new Uint8Array(52);
  bytes[0] = 3;
  bytes.set(tag, 1);
  bytes.set(payload, 33);
  return bytes;
}

function decodeTransport(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length !== 52 || bytes[0] !== 3) {
    throw new Error('invalid reading transport');
  }
  return {tag: bytes.slice(1, 33), frame: decode(bytes.slice(33))};
}

function delay(idleSteps) {
  return [30000, 60000, 120000, 240000, 300000][Math.min(4, Math.max(0, idleSteps))];
}

function createSchedule(start) {
  let next = start + delay(0), steps = 0;
  return {
    activity(now) { steps = 0; next = Math.min(next, now + delay(0)); },
    due(now) { return now >= next; },
    advance(now, active) {
      steps = active ? 0 : Math.min(steps + 1, 4);
      next = now + delay(steps);
    },
    next() { return next; }
  };
}

function createTracker(start, idleMs = 90000) {
  if (!Number.isSafeInteger(start) || start < 0 || !Number.isSafeInteger(start + DAY) ||
      ![60000, 90000, 120000].includes(idleMs)) throw new Error('invalid fixture clock or idle threshold');
  const windows = new Map(), dirty = new Set(), segmentSince = Array(16).fill(null);
  let progress = 0, last = null, foregroundSince = null, engagedSince = null, lastActivity = start;
  function reset() {
    last = null; foregroundSince = null; engagedSince = null; segmentSince.fill(null);
  }
  function inRange(now) {
    return Number.isSafeInteger(now) && now >= start && now < start + DAY;
  }
  function active(now) { return inRange(now) && now >= lastActivity && now - lastActivity <= idleMs; }
  function activity(now) {
    if (!inRange(now) || now < lastActivity || (last !== null && now < last)) return;
    if (now - lastActivity > idleMs) engagedSince = null;
    lastActivity = now;
  }
  function merge(slot, foreground, engaged, segments) {
    const key = Math.floor(slot / SLOTS) * SLOTS;
    const prev = windows.get(key) || {start: key, foreground: 0, engaged: 0, segments: 0};
    const bit = 1 << (slot - key);
    const next = {start: key, foreground: prev.foreground | (foreground ? bit : 0),
      engaged: prev.engaged | (engaged ? bit : 0), segments: prev.segments | segments};
    if (next.foreground === prev.foreground && next.engaged === prev.engaged &&
        next.segments === prev.segments) return;
    windows.set(key, next);
    dirty.add(key);
  }
  function sample(now, visible, segmentMask) {
    if (!inRange(now) || !Number.isInteger(segmentMask) || segmentMask < 0 ||
        segmentMask > 65535 || (last !== null && now < last)) {
      reset(); return;
    }
    const shown = visible === true && segmentMask !== 0;
    if (!shown) { reset(); return; }
    // Timer throttling or suspension cannot be backfilled. Short gaps are
    // sampled evidence only; we never claim human attention.
    if (last === null || now - last > 1500) reset();
    if (foregroundSince === null) foregroundSince = now;
    if (active(now)) {
      if (engagedSince === null) engagedSince = now;
    } else engagedSince = null;
    if (last !== null) {
      const current = Math.floor(now / SLOT), previous = Math.floor(last / SLOT);
      if (current === previous + 1) {
        const slotStart = previous * SLOT;
        if (foregroundSince <= slotStart) {
          merge(previous, true, engagedSince !== null && engagedSince <= slotStart, 0);
        }
      }
    }
    let added = 0;
    for (let i = 0; i < 16; i++) {
      const bit = 1 << i;
      if (!(segmentMask & bit)) { segmentSince[i] = null; continue; }
      if (segmentSince[i] === null) segmentSince[i] = now;
      if (!(progress & bit) && now - segmentSince[i] >= 1000) added |= bit;
    }
    if (added) {
      progress |= added;
      merge(Math.floor(now / SLOT), false, false, progress);
    }
    last = now;
  }
  function pending(limit = 4) {
    if (!Number.isInteger(limit) || limit < 1 || limit > 97) throw new Error('invalid batch limit');
    return [...dirty].sort((a, b) => a - b).slice(0, limit).map(key => encode(windows.get(key)));
  }
  function acknowledge(bytes) {
    const f = decode(bytes), current = windows.get(f.start);
    if (!current) return false;
    // An ACK for an older cumulative snapshot cannot clear newer evidence.
    if (f.foreground !== current.foreground || f.engaged !== current.engaged ||
        f.segments !== current.segments) return false;
    return dirty.delete(f.start);
  }
  return {sample, activity, active, reset, pending, acknowledge, progress: () => progress,
    snapshot: () => [...windows.values()].map(f => ({...f}))};
}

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
