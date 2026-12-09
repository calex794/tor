// Browser acceptance of the strict public page policy. The only allowed
// relaxation for a proof-bearing response is the exact reviewed FLOW script.
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const flow = 'sha256-' + createHash('sha256')
  .update(fs.readFileSync(path.join(__dirname, '../crates/web/assets/flow_observations.js')))
  .digest('base64');

async function assertPinnedPublicCsp(response, existingHashes, label) {
  const policy = response.headers()['content-security-policy'] || '';
  const html = await response.text();
  const directives = policy.split(';').map(d => d.trim()).filter(Boolean);
  assert.ok(directives.includes("default-src 'none'"), label + ': default CSP changed');
  assert.ok(!/unsafe-inline|unsafe-eval/.test(policy), label + ': unsafe CSP');
  const hasProof = /data-flow-proof="[A-Za-z0-9_-]{43}"/.test(html);
  const scripts = [...html.matchAll(/<script\b[^>]*\bsrc="\/assets\/flow-observations\.js(?:\?[^"]*)?"[^>]*>/g)];
  const allowed = existingHashes.map(hash => "'" + hash + "'");
  if (hasProof) {
    allowed.push("'" + flow + "'");
    assert.equal(scripts.length, 1, label + ': expected one observation asset');
    assert.ok(scripts[0][0].includes('integrity="' + flow + '"'),
      label + ': FLOW asset integrity does not match reviewed source');
    assert.ok(directives.includes("connect-src 'self'"), label + ': observation connection policy');
  } else {
    assert.equal(scripts.length, 0, label + ': unexpected FLOW script without proof');
  }
  assert.deepEqual(directives.filter(d => d.startsWith('script-src ')),
    ['script-src ' + (allowed.length ? allowed.join(' ') : "'none'")],
    label + ': unexpected script authority');
}
module.exports = { assertPinnedPublicCsp };
