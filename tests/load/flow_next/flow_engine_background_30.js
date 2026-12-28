// FLOW-SCALE fixture only: one separate real Chromium stream supplies the 100th request.
import http from 'k6/http';
import { check } from 'k6';
import execution from 'k6/execution';

const base = 'http://127.0.0.1:3089';
const rate = 99;
const duration = Number(__ENV.TOR_FLOW_SCALE_SECONDS || '30');
if (![30, 60, 180, 1800].includes(duration)) {
  throw new Error('TOR_FLOW_SCALE_SECONDS must be 30, 60, 180 or 1800 on the disposable local fixture');
}
const plannedRequests = rate * duration;
const routes = [
  ['/api/v1/books', 'catalog'],
  ['/api/v1/search/books?q=Load&limit=20', 'search'],
  ['/api/v1/books/1/toc?limit=20', 'toc'],
];
export const options = {
  discardResponseBodies: true,
  summaryTrendStats: ['avg', 'med', 'p(90)', 'p(95)', 'p(99)', 'max'],
  scenarios: {
    flow_scale_background: {
      executor: 'constant-arrival-rate', rate, timeUnit: '1s', duration: duration + 's',
      preAllocatedVUs: 140, maxVUs: 140, gracefulStop: '5s',
    },
  },
  // A diagnostic run must not appear successful just because the generator
  // kept its schedule: every planned API request must actually return 200.
  thresholds: {
    dropped_iterations: ['count==0'],
    http_reqs: ['count==' + plannedRequests],
    checks: ['rate==1'],
    http_req_failed: ['rate==0'],
  },
};

export default function () {
  const pos = execution.scenario.iterationInTest;
  // k6 may start one more iteration at the duration boundary. The fixture
  // sends only the declared positions; too few requests still fail the test.
  if (pos >= plannedRequests) return;
  const second = Math.floor(pos / rate);
  const slot = pos % rate;
  // 31 is coprime to 99; every second has 39/20/40 of the three routes.
  const rank = (31 * slot + 17 * second + 17) % rate;
  const [path, name] = routes[rank < 39 ? 0 : rank < 59 ? 1 : 2];
  const response = http.get(base + path, { tags: { name }, timeout: '5s', redirects: 0 });
  check(response, { 'fixture HTTP 200': (res) => res.status === 200 });
}
