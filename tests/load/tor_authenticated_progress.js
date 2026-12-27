import http from 'k6/http';
import exec from 'k6/execution';
import { check } from 'k6';
import { Counter, Trend } from 'k6/metrics';

const base = 'http://127.0.0.1:3089';
const failures = new Counter('journey_failures');
const completed = new Counter('journeys_written');
const savedComments = new Counter('comments_written');
const publicJourneys = new Counter('public_journeys');
const publicFailures = new Counter('public_journey_failures');
const purchased = new Counter('purchased_journeys');
const purchaseFailures = new Counter('purchase_journey_failures');
const bookLatency = new Trend('perf252_public_book_ms', true);
const progressLatency = new Trend('perf252_progress_save_ms', true);
const purchaseLatency = new Trend('perf252_purchase_ms', true);

// PERF-02h runs strictly sequenced profiles on ONE disposable database.
// Each stage reserves rate * duration purchases plus one endpoint iteration.
// Subsequent profiles log into existing users and own disjoint paid ranges:
// 1..121, 122..182, 183..303. Unexpected exhaustion remains a failure.
// A journey contains multiple HTTP requests; rate is NOT raw GET/s.
const journeysPerSecond = Number(__ENV.TOR_PERF252_JOURNEYS_PER_SECOND || '25');
const profiles = {
  25: { scale: 1, seconds: 60, paidOffset: 0, paidCapacity: 121, loginExisting: false },
  50: { scale: 2, seconds: 15, paidOffset: 121, paidCapacity: 61, loginExisting: true },
  100: { scale: 4, seconds: 15, paidOffset: 182, paidCapacity: 121, loginExisting: true },
};
const profile = profiles[journeysPerSecond];
if (!profile) throw new Error('Unsupported PERF-252 mixed journey rate');
export const options = {
  summaryTrendStats: ['avg', 'min', 'med', 'max', 'p(90)', 'p(95)', 'p(99)'],
  scenarios: {
    writers: {
      executor: 'constant-arrival-rate', exec: 'authenticatedWriter',
      rate: 13 * profile.scale, timeUnit: '1s', duration: profile.seconds + 's',
      preAllocatedVUs: 24 * profile.scale, maxVUs: 32 * profile.scale,
    },
    readers: {
      executor: 'constant-arrival-rate', exec: 'publicReader',
      rate: 10 * profile.scale, timeUnit: '1s', duration: profile.seconds + 's',
      preAllocatedVUs: 16 * profile.scale, maxVUs: 24 * profile.scale,
    },
    buyers: {
      executor: 'constant-arrival-rate', exec: 'paidReader',
      rate: 2 * profile.scale, timeUnit: '1s', duration: profile.seconds + 's',
      preAllocatedVUs: 4 * profile.scale, maxVUs: 8 * profile.scale,
    },
  },
  thresholds: {
    checks: ['rate>0.99'],
    dropped_iterations: ['count==0'],
    journey_failures: ['count==0'],
    public_journey_failures: ['count==0'],
    comments_written: ['count>0'],
    journeys_written: ['count>0'],
    public_journeys: ['count>0'],
    purchased_journeys: ['count>0'],
    purchase_journey_failures: ['count==0'],
  },
};
function pageLink(html, rel) {
  const match = html.match(new RegExp('rel="' + rel + '" href="([^"]+)"'));
  if (!match) return null;
  const path = match[1].replace(/&amp;/g, '&');
  return path.startsWith('/catalog?') ? path : null;
}
function countCards(html) {
  return (html.match(/class="book-mini-card book-mini-card--compact"/g) || []).length;
}
export function publicReader() {
  const first = http.get(base + '/catalog?sort=oldest', { tags: { name: 'catalog_first' }, timeout: '10s' });
  const next = pageLink(first.body || '', 'next');
  if (!check(first, { 'first page is bounded': r =>
    r.status === 200 && countCards(r.body) === 20,
  }) || !next) { publicFailures.add(1); return; }
  const second = http.get(base + next, { tags: { name: 'catalog_second' }, timeout: '10s' });
  const back = pageLink(second.body || '', 'prev');
  if (!check(second, { 'next page is bounded': r =>
    r.status === 200 && countCards(r.body) === 20 && r.body.includes('Страница 2'),
  }) || !back) { publicFailures.add(1); return; }
  const previous = http.get(base + back, { tags: { name: 'catalog_previous' }, timeout: '10s' });
  if (!check(previous, { 'reverse navigation works': r =>
    r.status === 200 && r.body.includes('Страница 1'),
  })) { publicFailures.add(1); return; }
  for (const path of ['/books/1', '/reader/101', '/api/v1/books/1/toc']) {
    const response = http.get(base + path, { tags: { name: 'public_reading' }, timeout: '10s' });
    if (path === '/books/1') bookLatency.add(response.timings.duration);
    if (!check(response, { 'public chapter 200': r => r.status === 200 })) {
      publicFailures.add(1); return;
    }
  }
  publicJourneys.add(1);
}
function cookie(response, name) {
  const stored = response.cookies[name];
  if (stored && stored.length) return name + '=' + stored[0].value;
  const items = response.headers['Set-Cookie'];
  const values = Array.isArray(items) ? items : [items || ''];
  for (const item of values) {
    const match = item.match(new RegExp('(?:^|,\\s*)(' + name + '=[^;]+)'));
    if (match) return match[1];
  }
  return null;
}
function csrf(html) {
  const match = html.match(/name="csrf_token" value="([^"]+)"/);
  return match && match[1];
}
export function setup() {
  const users = [];
  for (let n = 1; n <= 32; n++) {
    const endpoint = profile.loginExisting ? '/login' : '/register';
    const page = http.get(base + endpoint);
    const csrfCookie = cookie(page, 'tor-dev-csrf');
    const key = csrf(page.body || '');
    if (!csrfCookie || !key) throw new Error('reader CSRF missing');
    const form = {
      email: 'perf252-' + n + '@example.invalid',
      password: 'IsolatedStrongPassword2026',
      csrf_token: key,
    };
    if (!profile.loginExisting) {
      form.display_name = 'Perf Reader ' + n;
      form.confirm_password = form.password;
    }
    // The setup VU already holds the issued CSRF cookie. Do not add a
    // second explicit Cookie header: TOR rejects duplicated cookies.
    const admitted = http.post(base + endpoint, form, {
      headers: { Origin: base }, redirects: 0, timeout: '10s',
    });
    const session = cookie(admitted, 'tor-dev-session');
    if (admitted.status !== 303 || !session) {
      throw new Error('disposable reader ' + endpoint + ' failed: ' + admitted.status);
    }
    users.push({ session, csrfCookie, csrfValue: key });
  }
  const buyers = [];
  for (let n = 1; n <= 8; n++) {
    const page = http.get(base + '/login');
    const csrfCookie = cookie(page, 'tor-dev-csrf');
    const token = csrf(page.body);
    if (!csrfCookie || !token) throw new Error('buyer login CSRF missing');
    const logged = http.post(base + '/login', {
      email: 'perf252-paid-buyer-' + n + '@tor-ci.example',
      password: 'D04VeryStrongBuyerPassword2026', csrf_token: token,
    }, { headers: { Origin: base }, redirects: 0 });
    const session = cookie(logged, 'tor-dev-session');
    if (logged.status !== 303 || !session) {
      throw new Error('buyer login failed: ' + logged.status);
    }
    buyers.push({ session, csrfCookie, csrfValue: token });
  }
  return { users, buyers };
}
// Every journey owns exactly one browser cookie jar. A successful progress
// write may renew the session cookie; subsequent GETs must consume the
// server's Set-Cookie without appending a duplicate manual Cookie header.
function actorJar(actor) {
  const jar = new http.CookieJar();
  for (const [name, pair] of [
    ['tor-dev-session', actor.session],
    ['tor-dev-csrf', actor.csrfCookie],
  ]) {
    const prefix = name + '=';
    if (!pair.startsWith(prefix)) throw new Error('invalid fixture cookie name');
    jar.set(base, name, pair.slice(prefix.length), { path: '/' });
  }
  return jar;
}

let reportedVerifyFailure = false;

export function paidReader(data) {
  // Unique across every VU, even when the scheduler reuses VUs under load.
  const iteration = exec.scenario.iterationInTest;
  if (iteration >= profile.paidCapacity) { purchaseFailures.add(1); return; }
  const ordinal = profile.paidOffset + iteration + 1;
  const actor = data.buyers[(ordinal - 1) % data.buyers.length];
  const chapter = (2000000 + ordinal).toString();
  const version = (3000000 + ordinal).toString();
  const jar = actorJar(actor);
  const headers = {
    Origin: base,
    'x-csrf-token': actor.csrfValue,
    'Content-Type': 'application/json',
    'idempotency-key': ('P' + String(ordinal).padStart(8, '0')).padEnd(42, 'A') + '8',
  };
  const body = JSON.stringify({
    chapter_id: chapter, expected_version_id: version, expected_price_minor: 100,
  });
  const first = http.post(base + '/api/v1/purchases', body, {
    jar, headers, tags: { name: 'paid_checkout' }, timeout: '10s',
  });
  purchaseLatency.add(first.timings.duration);
  if (!check(first, { 'paid checkout succeeds once': r => r.status === 200 })) {
    purchaseFailures.add(1); return;
  }
  const receipt = first.json();
  if (receipt.replayed || receipt.chapter_id !== chapter ||
      receipt.version_id !== version || !receipt.purchase_id) {
    purchaseFailures.add(1); return;
  }
  if (ordinal % 10 === 0) {
    const replay = http.post(base + '/api/v1/purchases', body, {
      jar, headers, tags: { name: 'paid_idempotent_replay' }, timeout: '10s',
    });
    if (!check(replay, { 'retry does not charge again': r =>
      r.status === 200 && r.json().replayed === true &&
      r.json().purchase_id === receipt.purchase_id,
    })) { purchaseFailures.add(1); return; }
  }
  const uri = base + '/api/v1/me/progress/purchased?purchase_id=' +
    receipt.purchase_id + '&chapter_id=' + chapter + '&version_id=' + version;
  const access = http.get(uri, {
    jar, headers, tags: { name: 'paid_pinned_read' }, timeout: '10s',
  });
  if (!check(access, { 'pinned paid edition is accessible': r =>
    r.status === 200 && r.json().version_id === version,
  })) { purchaseFailures.add(1); return; }
  purchased.add(1);
}
export function authenticatedWriter(data) {
  const user = data.users[(__VU - 1) % data.users.length];
  const jar = actorJar(user);
  const headers = { Origin: base };
  const lookup = http.get(base + '/api/v1/me/progress/free?chapter_id=401', { jar, headers, tags: { name: 'progress_read' } });
  if (!check(lookup, { 'progress read': r => r.status === 200 })) {
    // No response body, headers, cookies, or reader identifiers in CI.
    console.error('progress_read_failed status=' + lookup.status + ' duration_ms=' + Math.round(lookup.timings.duration));
    failures.add(1);
    return;
  }
  const prior = lookup.json();
  const position = Number(prior.revision) + 1;
  const saved = http.put(base + '/api/v1/me/progress/free', JSON.stringify({
    chapter_id: '401', version_id: '501', block_id: 1,
    char_offset: position, expected_revision: prior.revision,
  }), { jar, headers: Object.assign({}, headers, { 'x-csrf-token': user.csrfValue, 'Content-Type': 'application/json' }), tags: { name: 'progress_write' } });
  progressLatency.add(saved.timings.duration);
  if (!check(saved, { 'progress saved': r => r.status === 200 })) { failures.add(1); return; }
  const receipt = saved.json();
  if (receipt.revision !== position) { failures.add(1); return; }
  // The actual server renewal must leave exactly one cookie of each name,
  // not two values for the same name or another actor's credentials.
  const stored = jar.cookiesForURL(base + '/api/v1/me/progress/free');
  const sessionCount = (stored['tor-dev-session'] || []).length;
  const csrfCount = (stored['tor-dev-csrf'] || []).length;
  if (!check(stored, { 'single session and csrf cookie after save': () =>
    sessionCount === 1 && csrfCount === 1,
  })) { failures.add(1); return; }
  const verify = http.get(base + '/api/v1/me/progress/free?chapter_id=401', { jar, headers, tags: { name: 'progress_verify' } });
  if (!check(verify, { 'progress persisted': r => r.status === 200 })) {
    if (!reportedVerifyFailure) {
      // One bounded diagnostic per VU. Never emit response bodies or tokens.
      console.warn('progress verify status=' + verify.status +
        ' session_cookie_count=' + sessionCount + ' csrf_cookie_count=' + csrfCount);
      reportedVerifyFailure = true;
    }
    failures.add(1);
    return;
  }
  const persisted = verify.json();
  if (persisted.revision !== receipt.revision || persisted.char_offset !== position) {
    failures.add(1);
    return;
  }
  // Isolated test book: every fifth journey reads and publishes a comment.
  if ((__ITER + __VU) % 5 === 0) {
    const discussion = http.get(base + '/books/1/comments', {
      jar,
      headers,
      tags: { name: 'reader_discussion_list' },
    });
    if (!check(discussion, { 'comments readable': r => r.status === 200 })) {
      failures.add(1);
      return;
    }
    // Use the real server-issued one-use command key from the HTML form.
    const issuedKey = discussion.body.match(/name="command_key" value="([A-Za-z0-9_-]{43})"/);
    if (!issuedKey) {
      failures.add(1);
      return;
    }
    const body = 'PERF252 LOAD reader ' + __VU + ' iteration ' + __ITER +
      ' stage ' + journeysPerSecond;
    const posted = http.post(base + '/books/1/comments', {
      body,
      command_key: issuedKey[1],
      csrf_token: user.csrfValue,
    }, {
      jar,
      headers,
      redirects: 0,
      tags: { name: 'reader_comment_create' },
    });
    if (!check(posted, { 'comment created': r => r.status === 303 })) {
      failures.add(1);
      return;
    }
    const reloaded = http.get(base + '/books/1/comments', {
      jar,
      headers,
      tags: { name: 'reader_comment_verify' },
    });
    if (!check(reloaded, {
      'comment persisted in rendered list': r => r.status === 200 && r.body.includes(body),
    })) {
      failures.add(1);
      return;
    }
    savedComments.add(1);
  }
  completed.add(1);
}
