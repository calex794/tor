'use strict';
// FLOW-NEXT-08 isolated protocol experiment. Never included in the live application.
(() => {
function maskWidth(n) {
  if (!Number.isInteger(n) || n < 1 || n > 128) throw new Error('card count');
  return Math.ceil(n / 8);
}

function bit(mask, i) { return (mask[i >> 3] & (1 << (i & 7))) !== 0; }

function mark(mask, i) { mask[i >> 3] |= 1 << (i & 7); }

function checkMasks(masks, count) {
  const width = maskWidth(count);
  if (masks.length !== 3 || masks.some(m => m.length !== width)) throw new Error('mask width');
  const extra = count % 8;
  if (extra && masks.some(m => m[width - 1] >> extra)) throw new Error('padding');
  if (!masks.some(m => m.some(v => v !== 0))) throw new Error('empty batch');
}

function encode(token, count, sequence, masks, evidence) {
  checkMasks(masks, count);
  if (token.length !== 32 || !Number.isInteger(sequence) || sequence < 1 || sequence > 3 * count)
    throw new Error('header');
  const views = [];
  for (let i = 0; i < count; i++) {
    if (!bit(masks[1], i)) continue;
    const v = evidence.get(i);
    if (!v || !Number.isInteger(v.percent) || v.percent < 60 || v.percent > 100 ||
        !Number.isInteger(v.ms) || v.ms < 1000 || v.ms > 900000 || v.foreground !== true)
      throw new Error('view evidence');
    views.push(128 | v.percent, v.ms & 255, (v.ms >> 8) & 255, (v.ms >> 16) & 255);
  }
  const bytes = new Uint8Array(36 + 3 * maskWidth(count) + views.length);
  bytes.set([1, count, sequence & 255, sequence >> 8], 0);
  bytes.set(token, 4);
  masks.forEach((m, j) => bytes.set(m, 36 + j * m.length));
  bytes.set(views, 36 + 3 * maskWidth(count));
  return bytes;
}

function decode(bytes, expectedCount) {
  const w = maskWidth(expectedCount);
  if (bytes.length < 36 + 3 * w || bytes.length > 596 ||
      bytes[0] !== 1 || bytes[1] !== expectedCount) throw new Error('header');
  const sequence = bytes[2] | (bytes[3] << 8);
  const masks = [0, 1, 2].map(j => bytes.slice(36 + j * w, 36 + (j + 1) * w));
  checkMasks(masks, expectedCount);
  const evidence = new Map();
  let at = 36 + 3 * w;
  for (let i = 0; i < expectedCount; i++) {
    if (!bit(masks[1], i)) continue;
    if (at + 4 > bytes.length) throw new Error('short evidence');
    evidence.set(i, {percent: bytes[at] & 127, foreground: (bytes[at] & 128) !== 0,
      ms: bytes[at + 1] | (bytes[at + 2] << 8) | (bytes[at + 3] << 16)});
    at += 4;
  }
  if (at !== bytes.length) throw new Error('trailing bytes');
  const token = bytes.slice(4, 36);
  // Re-encoding validates all semantic bounds and canonical structure.
  encode(token, expectedCount, sequence, masks, evidence);
  return {token, sequence, masks, evidence};
}

function sender(env, token, count) {
  const blank = () => Array.from({length: 3}, () => new Uint8Array(maskWidth(count)));
  const seen = blank();
  let pending = blank(), evidence = new Map(), timer = null, sequence = 0;
  async function attempt(bytes, retry) {
    const controller = new env.AbortController();
    const timeout = env.setTimeout(() => controller.abort(), 3000);
    let again = false;
    try {
      const response = await env.fetch('/flow-next-fixture/batch', {
        method: 'POST', credentials: 'same-origin', cache: 'no-store',
        referrerPolicy: 'no-referrer', keepalive: true, signal: controller.signal,
        headers: {'Content-Type': 'application/octet-stream'}, body: bytes
      });
      again = response.status === 425 || response.status === 503;
    } catch (_) { again = true; }
    finally { env.clearTimeout(timeout); }
    // Same sequence and bytes after a lost response. Terminal loss is unknown.
    if (again && retry < 3)
      env.setTimeout(() => void attempt(bytes, retry + 1), [150, 400, 1200][retry]);
  }
  function flush() {
    if (timer !== null) env.clearTimeout(timer);
    timer = null;
    if (!pending.some(m => m.some(v => v))) return;
    const bytes = encode(token, count, ++sequence, pending, evidence);
    pending = blank(); evidence = new Map();
    void attempt(bytes, 0);
  }
  function queue(i, kind, v) {
    if (!Number.isInteger(i) || i < 0 || i >= count || kind < 0 || kind > 2 ||
        bit(seen[kind], i)) return;
    mark(seen[kind], i); mark(pending[kind], i);
    if (kind === 1) evidence.set(i, v);
    if (kind === 2) flush();
    else if (timer === null) timer = env.setTimeout(flush, 75);
  }
  return {queue, flush};
}

function observe(env) {
  const doc = env.document;
  const root = doc.querySelector('[data-fn-token]');
  if (!root || !env.IntersectionObserver) return;
  const raw = root.getAttribute('data-fn-token');
  if (!/^[0-9a-f]{64}$/.test(raw)) return;
  const token = Uint8Array.from(raw.match(/../g), v => parseInt(v, 16));
  const elements = [...root.querySelectorAll('[data-fn-slot]')];
  const count = elements.length;
  if (!count || count > 128 ||
      elements.some((el, i) => el.getAttribute('data-fn-slot') !== String(i))) return;
  const output = sender(env, token, count);
  const states = new Map();
  let active = true;
  function reset(s) {
    if (s.timer !== null) env.clearTimeout(s.timer);
    s.timer = null; s.since = null;
  }
  function eligible(s) {
    return active && doc.visibilityState === 'visible' && s.element.isConnected && s.ratio >= 0.6;
  }
  function update(s) {
    if (!eligible(s)) { reset(s); return; }
    if (s.done || s.timer !== null) return;
    s.since = env.performance.now();
    s.timer = env.setTimeout(() => {
      // Consume pending geometry transitions before certifying continuity.
      consume(observer.takeRecords());
      if (!eligible(s) || s.since === null || env.performance.now() - s.since < 1000) return;
      s.timer = null; s.done = true;
      output.queue(s.index, 1, {percent: Math.floor(s.ratio * 100),
        ms: Math.min(900000, Math.floor(env.performance.now() - s.since)), foreground: true});
    }, 1010);
  }
  function consume(entries) {
    for (const entry of entries) {
      const s = states.get(entry.target);
      if (s) { s.ratio = entry.intersectionRatio; update(s); }
    }
  }
  const observer = new env.IntersectionObserver(consume, {threshold: [0, 0.6, 1]});
  elements.forEach((element, index) => {
    const s = {element, index, ratio: 0, since: null, timer: null, done: false};
    states.set(element, s);
    output.queue(index, 0);
    observer.observe(element);
    element.addEventListener('click', event => {
      const link = event.target instanceof env.Element ? event.target.closest('a[data-fn-link]') : null;
      if (link && element.contains(link)) output.queue(index, 2);
    });
  });
  doc.addEventListener('visibilitychange', () => {
    for (const s of states.values()) { reset(s); update(s); }
  });
  env.addEventListener('pagehide', () => {
    active = false;
    for (const s of states.values()) reset(s);
    output.flush();
  });
  env.addEventListener('pageshow', () => {
    active = true;
    for (const s of states.values()) { reset(s); update(s); }
  });
}
if (typeof module !== 'undefined') module.exports = {encode, decode, bit, mark, maskWidth, observe};
else observe(globalThis);
})();
