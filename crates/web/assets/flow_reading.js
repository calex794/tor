// Only a signed successful render or verified delivery supplies the offer.
// No text, chapter identifiers, account data or tokens enter browser storage.
const marker = document.head.querySelector('meta[name="tor-reading-offer"]');
const guest = marker?.dataset?.flowGuest || '';
const article = document.querySelector('[data-flow-rendered], ' +
  '[data-free-reader] [data-free-progress-chapter], ' +
  '[data-free-reader] article[data-flow-private-csrf], ' +
  '[data-free-reader] article[data-flow-reading-csrf], ' +
  (guest ? '[data-free-reader] #chapter-text' : '[data-flow-rendered]'));
const privateReader = article?.hasAttribute('data-flow-private-csrf');
const fragmented = privateReader || article?.hasAttribute('data-flow-fragmented');
const csrf = article?.dataset.flowReadingCsrf ||
  (privateReader ? article.dataset.flowPrivateCsrf : article?.dataset.freeProgressCsrf);
if (!article || !/^[A-Za-z0-9_-]{75}$/.test(marker?.content || '') ||
    (guest ? !/^[A-Za-z0-9_-]{43}$/.test(guest) : !/^[A-Za-z0-9_-]{43}$/.test(csrf || ''))) return;
const runs = fragmented ? [] : article.querySelectorAll('span[data-md-start]');
const pieces = fragmented ? [...article.querySelectorAll(privateReader ?
  ':scope > .reader-piece > .reader-piece__text' : '.reader-piece__text')]
  .filter(piece => piece.textContent.trim() && (!privateReader || piece.querySelector('span[data-md-start]'))) : [];
// Bound synchronous layout work. An oversized reader is still readable;
// its telemetry is unknown rather than a guessed segment mask.
if (fragmented ? !pieces.length || pieces.length > 2048 : !runs.length) return;
const api = '/api/v1/flow/observations';
const {createTracker, createSchedule, encodeTransport, textEvidence} = FlowReadingCore;
const headers = {'X-Tor-Observation': '1', ...(guest ? {'X-Tor-Reading-Guest':guest} : {})};
const options = {method: 'POST', credentials: 'same-origin', mode: 'same-origin',
  cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer'};
let current, successor, tracker, schedule, interval, anchor;
let stopped = false, hidden = false, controlPending = false, sending = false;
let retryAt = 0, retryCount = 0, rotation = 0, frozen = null;
const now = () => Math.floor(anchor + performance.now());
const visible = () => !hidden && document.visibilityState === 'visible' && !document.prerendering;

const emptyGeometry = {segments:0, foreground:false};
function geometry() {
  if (!article.isConnected || !visible() || getComputedStyle(article).visibility !== 'visible') return emptyGeometry;
  const box = article.getBoundingClientRect();
  if (box.height <= 0 || box.width <= 0 || box.bottom <= 0 || box.top >= innerHeight) return emptyGeometry;
  if (fragmented) {
    // Each piece contains only rendered Markdown. The intervening save forms
    // and spacing are not part of the virtual, contiguous chapter.
    return textEvidence(pieces.map(piece => ({
      box: piece.getBoundingClientRect(),
      visible: piece.isConnected && getComputedStyle(piece).visibility === 'visible'
    })), innerWidth, innerHeight);
  }
  const width = Math.max(0, Math.min(box.right, innerWidth) - Math.max(box.left, 0));
  const top = runs[0].getBoundingClientRect().top;
  const size = (runs[runs.length - 1].getBoundingClientRect().bottom - top) / 16;
  const area = Math.min(size, innerHeight) * Math.min(box.width, innerWidth);
  if (!(area > 0)) return emptyGeometry;
  let mask = 0;
  for (let i = 0; i < 16; ++i) {
    const y = top + i * size;
    const height = Math.max(0, Math.min(y + size, innerHeight) - Math.max(y, 0));
    if (width * height >= area * 0.6) mask |= 1 << i;
  }
  return {segments:mask, foreground:mask !== 0};
}
function measure(time) {
  const evidence = geometry();
  tracker.sample(time, visible(), evidence.segments, evidence.foreground);
}

function stop() {
  stopped = true;
  clearInterval(interval);
  tracker?.reset();
  frozen = null;
  current = successor = null;
  for (const name of activities) window.removeEventListener(name, activity, true);
  document.removeEventListener('visibilitychange', visibility);
  window.removeEventListener('pagehide', hide);
  window.removeEventListener('pageshow', show);
}

function permission(value) {
  const {grant, issued_at, expires_at, server_time_ms} = value;
  if (!/^[A-Za-z0-9_-]{43}$/.test(grant || '') ||
      ![issued_at, expires_at, server_time_ms].every(Number.isSafeInteger) ||
      issued_at * 1000 > server_time_ms || expires_at * 1000 <= server_time_ms ||
      expires_at - issued_at > 900) throw new Error('invalid grant');
  const bytes = Uint8Array.from(atob(grant.replace(/-/g, '+').replace(/_/g, '/') + '='),
    c => c.charCodeAt(0));
  return {grant, bytes, expires: expires_at * 1000, issued: issued_at * 1000, server_time_ms};
}

async function authorize() {
  if (!visible() || stopped || controlPending || performance.now() < retryAt) return;
  if (fragmented && !current && !geometry().foreground) return;
  controlPending = true;
  try {
    const request = current ? {action:'renew', grant:current.grant} :
      {action:'start', offer:marker.content};
    const response = await fetch(api, {...options, signal:AbortSignal.timeout(6000),
      headers:{...headers, 'Content-Type':'application/vnd.tor.reading+json',
        ...(guest ? {} : {'X-CSRF-Token':csrf})},
      body:JSON.stringify(request)});
    if (stopped) return;
    if ([400, 403, 410, 415].includes(response.status)) return stop();
    if (response.status !== 200) throw new Error('permission unavailable');
    const next = permission(await response.json());
    if (stopped) return;
    retryCount = 0;
    if (current) {
      if (next.grant === current.grant) {
        retryAt = performance.now() + 30000;
      } else {
        successor = next;
        rotation = Math.ceil(next.issued / 30000) * 30000;
      }
    } else {
      anchor = next.server_time_ms - performance.now();
      current = next;
      tracker = createTracker(now());
      schedule = createSchedule(now());
      measure(now());
    }
  } catch (_) {
    if (++retryCount >= 5) return stop();
    retryAt = performance.now() + 1000 * (2 ** retryCount);
  } finally { controlPending = false; }
}

// Keep one immutable request until ACK. A retry or late ACK cannot erase
// measurements added during that request. No client-side durable backlog.
async function flush() {
  if (sending || !current || stopped) return;
  if (!frozen) {
    const snapshots = tracker.pending(11);
    if (!snapshots.length) return;
    frozen = {snapshots, grant:current, attempts:0};
  }
  const batch = frozen;
  const body = new Uint8Array(batch.snapshots.length * 52);
  batch.snapshots.forEach((frame, i) => body.set(encodeTransport(batch.grant.bytes, frame), i * 52));
  sending = true;
  let again = false;
  try {
    const response = await fetch(api, {...options, keepalive:true, body,
      signal:AbortSignal.timeout(7000), headers:{...headers, 'Content-Type':'application/octet-stream'}});
    if (stopped) return;
    if (response.status === 204) {
      for (const frame of batch.snapshots) tracker.acknowledge(frame);
      frozen = null;
      again = !visible() || !!successor;
    } else if ([400, 403, 410, 415, 429].includes(response.status)) {
      return stop();
    }
  } catch (_) {
    // Unknown delivery, retain the exact bytes for the next attempt.
  } finally {
    sending = false;
    if (frozen && !stopped && ++batch.attempts <= 3) setTimeout(flush, 500 * (2 ** batch.attempts));
    if (again) void flush();
  }
}

function tick() {
  if (stopped) return;
  const text = fragmented ? pieces : runs;
  if (!article.isConnected || !article.contains(text[0]) ||
      !article.contains(text[text.length - 1])) return stop();
  if (!visible()) return;
  if (!current) { void authorize(); return; }
  const time = now();
  if (time >= current.expires && !successor) return stop();
  if (!successor && time >= current.expires - 110000) void authorize();
  measure(time);
  if (successor && time >= rotation) {
    // Flush the last completed slot with the old tag. A fresh grant
    // must never claim a whole interval from before its issuance.
    if (frozen || tracker.pending(1).length) {
      if (time >= current.expires) return stop();
      void flush();
    } else {
      tracker.rotate();
      current = successor;
      successor = null;
    }
  }
  if (schedule.due(time)) {
    schedule.advance(time, tracker.active(time));
    void flush();
  }
}

function activity(event) {
  if (!tracker || !visible() || !event.isTrusted) return;
  tracker.activity(now());
  schedule.activity(now());
}
function visibility() {
  tracker?.reset();
  if (visible()) tick();
  else void flush();
}
function hide() {
  hidden = true;
  clearInterval(interval);
  tracker?.reset();
  void flush();
}
function show() {
  if (stopped) return;
  hidden = false;
  clearInterval(interval);
  tick();
  if (!stopped) interval = setInterval(tick, 1000);
}
const activities = ['scroll', 'keydown', 'pointerdown', 'touchstart'];
for (const name of activities) window.addEventListener(name, activity, {capture:true, passive:true});
document.addEventListener('visibilitychange', visibility);
window.addEventListener('pagehide', hide);
window.addEventListener('pageshow', show);
show();
