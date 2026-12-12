// Real homepage SSR, not SQL-only throughput. All traffic stays on loopback.
import http from 'k6/http';
import { check } from 'k6';
import exec from 'k6/execution';
import { Counter, Trend } from 'k6/metrics';

const BASE = 'http://127.0.0.1:3097';
const mode = __ENV.HOME_LOAD_MODE || 'control';
const rate = Number(__ENV.HOME_LOAD_RATE || '25');
if (!['control', 'steady', 'burst'].includes(mode) ||
    ![25, 100, 250, 500, 1000].includes(rate) ||
    (mode === 'burst' && rate !== 1000) ||
    (mode === 'steady' && rate === 1000)) {
  throw new Error('Unsupported isolated home load profile');
}

const attempts = new Counter('home_attempts');
const delivered = new Counter('home_complete');
const missing = new Counter('home_missing_strip');
const invalid = new Counter('home_incomplete_strip');
const authority = new Counter('home_acl_or_duplicate_error');
const status = new Counter('home_http_or_cache_error');
const guests = new Counter('home_guest_requests');
const members = new Counter('home_member_requests');
const guestLatency = new Trend('home_guest_ms', true);
const memberLatency = new Trend('home_member_ms', true);
const completeLatency = new Trend('home_complete_ms', true);

const sqlxRequired = __ENV.HOME_SQLX_REQUIRED === '1';
const measured = new Counter('home_sqlx_measured');
const noEvidence = new Counter('home_sqlx_missing');
const queryCount = new Trend('home_sqlx_queries');
const queryTime = new Trend('home_sqlx_client_ms', true);
const acquireCount = new Trend('home_sqlx_acquires');
const acquireTime = new Trend('home_sqlx_acquire_total_ms', true);
const acquireMax = new Trend('home_sqlx_acquire_max_ms', true);
function recordSqlx(res, page) {
  if (!sqlxRequired) return;
  const raw = String(res.headers['X-Tor-Ci-Home-Sqlx'] || '');
  const match = /^queries=(\d+),query_us=(\d+),acquires=(\d+),acquire_us=(\d+),max_acquire_us=(\d+)$/.exec(raw);
  const values = match ? match.slice(1).map(Number) : [];
  const valid = values.length === 5 && values.every(Number.isSafeInteger) &&
    values[0] > 0 && values[2] > 0 && values[3] >= values[4];
  measured.add(page && valid ? 1 : 0);
  noEvidence.add(page && !valid ? 1 : 0);
  if (!page || !valid) return;
  queryCount.add(values[0]);
  queryTime.add(values[1]/1000);
  acquireCount.add(values[2]);
  acquireTime.add(values[3]/1000);
  acquireMax.add(values[4]/1000);
}

export const options = {
  summaryTrendStats: ['avg', 'min', 'med', 'max', 'p(90)', 'p(95)', 'p(99)'],
  scenarios: {
    homepage: mode === 'control' ? {
      executor: 'shared-iterations', vus: 1, iterations: 4, maxDuration: '30s',
    } : {
      executor: 'constant-arrival-rate', rate, timeUnit: '1s',
      duration: mode === 'burst' ? '1s' : '15s',
      preAllocatedVUs: Math.max(20, Math.min(300, Math.ceil(rate * 0.4))),
      maxVUs: Math.max(50, Math.min(1000, rate * 2)), gracefulStop: '10s',
    },
  },
  thresholds: {
    checks: ['rate==1'],
    http_req_failed: ['rate<0.01'],
    http_req_duration: ['p(95)<500'],
    dropped_iterations: ['count==0'],
    home_missing_strip: ['count==0'],
    home_incomplete_strip: ['count==0'],
    home_acl_or_duplicate_error: ['count==0'],
    home_http_or_cache_error: ['count==0'],
    ...(sqlxRequired ? { home_sqlx_missing: ['count==0'] } : {}),
  },
};

function offeredBooks(body) {
  const ids = [];
  const pattern = /data-editorial-book="(\d+)"/g;
  let match;
  while ((match = pattern.exec(body)) !== null) ids.push(Number(match[1]));
  return ids;
}

export default function () {
  // At 1000 arrivals: 500 separate guest requests, 500 different members.
  // Steady stages cycle over that population, not a single account or cookie.
  const index = exec.scenario.iterationInTest % 1000;
  const member = index % 2 === 1;
  const reader = Math.floor(index / 2) + 1;
  const hidden = member ? 4001 + ((reader - 1) % 40) : null;
  const token = member ? String(reader).padStart(43, '0') : null;
  // No cookies from a preceding VU request; no redirects to other hosts.
  http.cookieJar().clear(BASE);
  const res = http.get(BASE + '/', {
    headers: member ? { Cookie: 'tor-dev-session=' + token } : {},
    redirects: 0, timeout: '10s', responseType: 'text',
    tags: { name: member ? 'home_member' : 'home_guest' },
  });
  const body = typeof res.body === 'string' ? res.body : '';
  const page = res.status === 200 && /no-store/i.test(String(res.headers['Cache-Control'] || ''));
  recordSqlx(res, page);
  const strip = body.includes('data-promo-strip');
  const ids = offeredBooks(body);
  const unique = new Set(ids);
  const hasInvalid = unique.size !== ids.length ||
    ids.some(id => id < 4001 || id > 7000 || id === hidden);
  let required = true;
  for (let id = 4001; id <= 4040; id++) {
    if (id !== hidden && !unique.has(id)) required = false;
  }
  // With 40 top-priority books, a real member must receive 39 top cards
  // plus one lower-priority replacement; a guest must receive all 40.
  // Rotation can change order, but cannot alter this membership invariant.
  const complete = page && strip && ids.length === 40 && required && !hasInvalid;
  attempts.add(1);
  guests.add(member ? 0 : 1);
  members.add(member ? 1 : 0);
  (member ? memberLatency : guestLatency).add(res.timings.duration);
  delivered.add(complete ? 1 : 0);
  missing.add(page && !strip ? 1 : 0);
  invalid.add(page && strip && (!required || ids.length !== 40) ? 1 : 0);
  authority.add(hasInvalid ? 1 : 0);
  status.add(page ? 0 : 1);
  if (complete) completeLatency.add(res.timings.duration);
  check(res, { 'homepage with complete authorized editorial strip': () => complete });
}
