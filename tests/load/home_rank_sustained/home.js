// Real homepage SSR, not SQL-only throughput. All traffic stays on loopback.
import http from 'k6/http';
import { check } from 'k6';
import exec from 'k6/execution';
import { Counter, Trend } from 'k6/metrics';
import { SharedArray } from 'k6/data';

const BASE = 'http://127.0.0.1:3097';
const eligibility = new SharedArray('static mixed eligibility', () =>
  JSON.parse(open(__ENV.HOME_MIXED_ORACLE)));
const releaseOracle = JSON.parse(open(__ENV.HOME_RELEASE_ORACLE));
const catalogueSize = Number(__ENV.HOME_LOAD_BOOKS);
if (![100000, 1000000].includes(catalogueSize) ||
    eligibility.length < catalogueSize - 1000 ||
    eligibility.length > catalogueSize + 1000 || releaseOracle.length !== 12) {
  throw new Error('incomplete mixed fixture oracle');
}
const recRequired = Boolean(__ENV.HOME_REC_FEED_ORACLE);
const recOracle = recRequired ? JSON.parse(open(__ENV.HOME_REC_FEED_ORACLE)) : {};
const recError = new Counter('home_rec_oracle_error');
const guestRecError = new Counter('home_guest_rec_oracle_error');
const memberRecError = new Counter('home_member_rec_oracle_error');
const guestMissing = new Counter('home_guest_missing_strip');
const memberMissing = new Counter('home_member_missing_strip');
const proofs = new Counter('home_proof_attributes');
const proofPages = new Counter('home_responses_with_proof');
const organicCount = new Trend('home_organic_count');
const editorialCount = new Trend('home_editorial_count');
const badRelease = new Counter('home_release_oracle_error');
const mode = __ENV.HOME_LOAD_MODE || 'control';
const cohort = __ENV.HOME_COHORT || 'mixed';
if (!['guest', 'member', 'mixed'].includes(cohort)) throw new Error('Unsupported cohort');
const rate = Number(__ENV.HOME_LOAD_RATE || '25');
const seconds = Number(__ENV.HOME_LOAD_SECONDS || '15');
if (![15, 60, 300].includes(seconds)) throw new Error('Unsupported duration');
if (!['control', 'steady', 'burst'].includes(mode) ||
    ![5, 25, 50, 100, 250, 500, 1000].includes(rate) ||
    (mode === 'burst' && rate !== 1000) ||
    (mode === 'steady' && rate === 1000)) {
  throw new Error('Unsupported isolated home load profile');
}

const attempts = new Counter('home_attempts');
const delivered = new Counter('home_complete');
const guestComplete = new Counter('home_guest_complete');
const memberComplete = new Counter('home_member_complete');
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
const phaseRequired = __ENV.HOME_PHASES_REQUIRED === '1';
const phaseNames = ['latest','releases','rising','public_covers','public_render','session',
  'mixed','mixed_covers','mixed_cdn','fallback','rec_actor','rec_feed','navigation','renewal','other'];
const phaseMissing = new Counter('home_phase_missing');
const phaseMeasured = new Counter('home_phase_measured');
const phaseTrends = {};
for (const name of phaseNames) {
  phaseTrends[name] = {
    wall: new Trend('home_phase_'+name+'_wall_ms', true),
    query: new Trend('home_phase_'+name+'_query_ms', true),
    acquire: new Trend('home_phase_'+name+'_acquire_ms', true),
    calls: new Counter('home_phase_'+name+'_calls'),
  };
}
function recordPhases(res, page, total) {
  if (!phaseRequired || !page) return;
  const raw = String(res.headers['X-Tor-Ci-Home-Phases'] || '');
  const rows = raw.split(';').map(part => part.split('='));
  const parsed = {};
  let valid = rows.length === phaseNames.length;
  for (const [name, value] of rows) {
    const v = (value || '').split(',').map(Number);
    if (!phaseNames.includes(name) || parsed[name] || v.length !== 6 ||
        !v.every(n => Number.isSafeInteger(n) && n >= 0)) valid = false;
    parsed[name] = v;
  }
  if (valid) {
    const sums = [2,3,4,5].map(i => phaseNames.reduce((sum,n) => sum + parsed[n][i], 0));
    valid = total.length === 5 && sums.every((n,i) => n === total[i]);
  }
  phaseMissing.add(valid ? 0 : 1);
  phaseMeasured.add(valid ? 1 : 0);
  if (!valid) return;
  for (const name of phaseNames) {
    const [visits,wall,queries,query,acquires,acquire] = parsed[name];
    const m = phaseTrends[name];
    m.calls.add(visits);
    if (visits > 0) m.wall.add(wall/1000);
    if (visits > 0 || queries > 0 || acquires > 0) {
      m.query.add(query/1000);
      m.acquire.add(acquire/1000);
    }
  }
}
function recordSqlx(res, page) {
  if (!sqlxRequired) return;
  const raw = String(res.headers['X-Tor-Ci-Home-Sqlx'] || '');
  const match = /^queries=(\d+),query_us=(\d+),acquires=(\d+),acquire_us=(\d+),max_acquire_us=(\d+)$/.exec(raw);
  const values = match ? match.slice(1).map(Number) : [];
  const valid = values.length === 5 && values.every(Number.isSafeInteger) &&
    values[0] > 0 && values[2] > 0 && values[3] >= values[4];
  recordPhases(res, page, values);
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
      duration: mode === 'burst' ? '1s' : `${seconds}s`,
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
    home_release_oracle_error: ['count==0'],
    ...(recRequired ? { home_rec_oracle_error: ['count==0'] } : {}),
    home_http_or_cache_error: ['count==0'],
    ...(sqlxRequired ? { home_sqlx_missing: ['count==0'] } : {}),
    ...(phaseRequired ? { home_phase_missing: ['count==0'] } : {}),
  },
};

function expectedCampaign(id) {
  let lo=0, hi=eligibility.length;
  while (lo<hi) {
    const mid=lo+Math.floor((hi-lo)/2);
    const row=eligibility[mid];
    if (row[0]===id) return row[1];
    if (row[0]<id) lo=mid+1; else hi=mid;
  }
  return -1;
}

function inspect(body, hidden) {
  const match = /<section\b[^>]*\bdata-promo-strip(?:\s|>)[\s\S]*?<\/section>/.exec(body);
  const scope = match ? match[0] : '';
  const tags = scope.match(/<article\b[^>]*>/g) || [];
  const seen = new Set();
  let organic = 0, editorial = 0, invalid = false;
  for (const tag of tags) {
    const org = /\bdata-home-organic-book="(\d+)"/.exec(tag);
    const ad = /\bdata-editorial-book="(\d+)"/.exec(tag);
    const campaign = /\bdata-editorial-campaign="(\d+)"/.exec(tag);
    if (Boolean(org) === Boolean(ad) || Boolean(ad) !== Boolean(campaign)) {
      invalid = true; continue;
    }
    const id = Number((org || ad)[1]);
    if (!Number.isSafeInteger(id) || id<1 ||
        seen.has(id) || hidden.includes(id)) {
      invalid = true; continue;
    }
    seen.add(id);
    const expected = expectedCampaign(id);
    if (org) {
      organic++;
      if (expected !== 0) invalid = true;
    } else {
      editorial++;
      if (expected <= 0 || expected !== Number(campaign[1])) invalid = true;
    }
  }
  if (editorial > 10 || tags.length > 40) invalid = true;
  return {strip:Boolean(match), organic, editorial, invalid,
          full:tags.length===40 && seen.size===40 && organic>=30 && editorial<=10};
}
function releaseParity(body) {
  const match = /<section\b[^>]*\bhome-release-section\b[^>]*>[\s\S]*?<\/section>/.exec(body);
  if (!match) return false;
  // A card can contain multiple links to the same book; ordered unique
  // canonical hrefs identify actual rendered book membership.
  const ids = [];
  const seen = new Set();
  const links = /\bhref="\/books\/(\d+)"/g;
  let link;
  while ((link = links.exec(match[0])) !== null) {
    const id = Number(link[1]);
    if (!seen.has(id)) { seen.add(id); ids.push(id); }
  }
  return ids.length===releaseOracle.length && ids.every((id,i)=>id===releaseOracle[i]);
}

function recParity(body, member, reader) {
  if (!recRequired) return true;
  const panel = /<section\b[^>]*\bdata-rec-panel\b[^>]*>[\s\S]*?<\/section>/.exec(body);
  if (!panel) return false;
  const expected = recOracle[member ? String(reader) : 'guest'];
  const cards = panel[0].match(/<article\b[^>]*\bdata-rec-card\b[^>]*>[\s\S]*?<\/article>/g) || [];
  if (!expected || cards.length !== expected.length) return false;
  return cards.every((card,i) => {
    const link = /data-rec-link data-flow-link href="\/books\/(\d+)"/.exec(card);
    const revision = /name="expected_revision" value="(\d+)"/.exec(card);
    return link && Number(link[1])===expected[i][0] &&
      (member ? revision && Number(revision[1])===expected[i][1] : !revision);
  });
}

export default function () {
  // At 1000 arrivals: 500 separate guest requests, 500 different members.
  // Steady stages cycle over that population, not a single account or cookie.
  const index = exec.scenario.iterationInTest % 1000;
  const member = cohort === 'member' || (cohort === 'mixed' && index % 2 === 1);
  const reader = cohort === 'member' ? index % 500 + 1 : Math.floor(index / 2) + 1;
  const hidden = member ? [4051 + ((reader - 1) % 40), 99961 + ((reader - 1) % 40)] : [];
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
  const shelf = inspect(body, hidden);
  const releaseOk = page && releaseParity(body);
  const recOk = page && recParity(body, member, reader);
  recError.add(page && !recOk ? 1 : 0);
  guestRecError.add(page && !member && !recOk ? 1 : 0);
  memberRecError.add(page && member && !recOk ? 1 : 0);
  guestMissing.add(page && !member && !shelf.strip ? 1 : 0);
  memberMissing.add(page && member && !shelf.strip ? 1 : 0);
  // Count proof attributes, never export or log opaque proof tokens.
  const proofCount = page ? (body.match(/\bdata-flow-proof="[^"]+"/g) || []).length : 0;
  proofs.add(proofCount);
  proofPages.add(proofCount > 0 ? 1 : 0);
  const complete = page && shelf.strip && shelf.full && !shelf.invalid && releaseOk && recOk;
  organicCount.add(shelf.organic);
  editorialCount.add(shelf.editorial);
  badRelease.add(page && !releaseOk ? 1 : 0);
  attempts.add(1);
  guests.add(member ? 0 : 1);
  members.add(member ? 1 : 0);
  (member ? memberLatency : guestLatency).add(res.timings.duration);
  delivered.add(complete ? 1 : 0);
  guestComplete.add(!member && complete ? 1 : 0);
  memberComplete.add(member && complete ? 1 : 0);
  missing.add(page && !shelf.strip ? 1 : 0);
  invalid.add(page && shelf.strip && !shelf.full ? 1 : 0);
  authority.add(shelf.invalid ? 1 : 0);
  status.add(page ? 0 : 1);
  if (complete) completeLatency.add(res.timings.duration);
  check(res, { 'complete authorized mixed home and exact release shelf': () => complete });
}
