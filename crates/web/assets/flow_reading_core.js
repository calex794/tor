'use strict';
// Shared by the reader, protocol tests and the isolated browser oracle.
const FlowReadingCore = (() => {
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
      ![60000, 90000, 120000].includes(idleMs)) throw new Error('invalid reading clock or idle threshold');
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
  // A fragmented reader can show actual text without showing 60% of a
  // chapter segment at once. Preserve that distinction: foreground time
  // is not evidence that a particular segment has been covered.
  function sample(now, visible, segmentMask, hasText = segmentMask !== 0) {
    if (!inRange(now) || !Number.isInteger(segmentMask) || segmentMask < 0 ||
        segmentMask > 65535 || (last !== null && now < last)) {
      reset(); return;
    }
    const shown = visible === true && hasText === true;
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
  // At a grant boundary keep sampling continuity, without attributing
  // old time bits to the new grant. The caller retains the old snapshots.
  function rotate() {
    const frames = pending(97);
    windows.clear(); dirty.clear();
    return frames;
  }
  return {sample, activity, active, reset, pending, acknowledge, rotate, progress: () => progress,
    snapshot: () => [...windows.values()].map(f => ({...f}))};
}

// A private reader interleaves chapter text with independent save forms.
// Project only text rectangles onto a virtual vertical text axis. The threshold
// matches the existing 60% of the smaller of one segment and the viewport.
function textEvidence(pieces, width, height) {
  const empty = {segments:0, foreground:false};
  if (!(width > 0 && height > 0) || !pieces.length || pieces.length > 2048) return empty;
  let total = 0;
  for (const {box} of pieces) {
    if (!Number.isFinite(box.height) || !Number.isFinite(box.width) ||
        box.height < 0 || box.width < 0) return empty;
    total += box.height;
  }
  const segment = total / 16;
  if (!(segment > 0 && Number.isFinite(segment))) return empty;
  const seen = new Float64Array(16);
  let at = 0, foreground = false;
  for (const {box, visible} of pieces) {
    const start = at;
    at += box.height;
    if (!visible || !(box.width > 0 && box.height > 0)) continue;
    const left = Math.max(0, box.left), right = Math.min(width, box.right);
    const top = Math.max(0, box.top), bottom = Math.min(height, box.bottom);
    if (!(right > left && bottom > top)) continue;
    const fraction = Math.min(1, (right - left) / Math.min(width, box.width));
    const from = start + top - box.top, to = start + bottom - box.top;
    // At least 60% of a real text piece (or of a viewport-sized portion
    // of a long piece) is visible. Forms and empty gaps do not count.
    if (fraction * (to - from) >= Math.min(box.height, height) * 0.6) foreground = true;
    for (let i = 0; i < 16; ++i) {
      seen[i] += fraction * Math.max(0, Math.min(to, (i + 1) * segment) - Math.max(from, i * segment));
    }
  }
  const threshold = Math.min(segment, height) * 0.6;
  let mask = 0;
  for (let i = 0; i < 16; ++i) if (seen[i] >= threshold) mask |= 1 << i;
  return {segments:mask, foreground:foreground || mask !== 0};
}
function textGeometry(pieces, width, height) { return textEvidence(pieces, width, height).segments; }

return {encode, decode, encodeTransport, decodeTransport, delay, createSchedule, createTracker, textGeometry, textEvidence};
})();
if (typeof module !== 'undefined') module.exports = FlowReadingCore;
