// Browser acceptance of the strict public page policy. The only allowed
// relaxation for a proof-bearing response is the exact reviewed FLOW script,
// after the exact global UI pins required on canonical book documents.
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const flow = 'sha256-' + createHash('sha256')
  .update(fs.readFileSync(path.join(__dirname, '../crates/web/assets/flow_observations.js')))
  .digest('base64');

const assets = name => fs.readFileSync(path.join(__dirname, '../crates/web/assets', name));
const sha256 = bytes => 'sha256-' + createHash('sha256').update(bytes).digest('base64');

async function assertPinnedPublicCsp(response, existingHashes, label,
  globalUi = /^\/books\/[1-9][0-9]*$/.test(new URL(response.url()).pathname)) {
  const policy = response.headers()['content-security-policy'] || '';
  const html = await response.text();
  const directives = policy.split(';').map(d => d.trim()).filter(Boolean);
  assert.ok(directives.includes("default-src 'none'"), label + ': default CSP changed');
  assert.ok(!/unsafe-inline|unsafe-eval/.test(policy), label + ': unsafe CSP');
  const hasProof = /data-flow-proof="[A-Za-z0-9_-]{43}"/.test(html);
  const scripts = [...html.matchAll(/<script\b[^>]*\bsrc="\/assets\/flow-observations\.js(?:\?[^"]*)?"[^>]*>/g)];
  const allowed = existingHashes.map(hash => "'" + hash + "'");
  if (globalUi) {
    const appearance = assets('tor-appearance.js').toString('utf8');
    const boundary = appearance.indexOf('\n// SEARCH-V2.1.');
    assert(boundary > 0 && boundary === appearance.lastIndexOf('\n// SEARCH-V2.1.'));
    const pins = [sha256(appearance.slice(0, boundary)), sha256(assets('newboo-support-widget.js'))];
    const tags = [...html.matchAll(/<script[^>]+(?:appearance\.js\?preferences=1|support-widget\.js\?v=)[^>]+integrity="(sha256-[A-Za-z0-9+/=]+)"/g)]
      .map(match => match[1]);
    assert.deepEqual(tags, pins, label + ': global UI asset integrity');
    allowed.push(...pins.map(pin => "'" + pin + "'"));
    assert.ok(directives.includes("connect-src 'self'"), label + ': global UI connection policy');
  }
  assert.ok(!directives.some(d => /^script-src-(elem|attr)\s/.test(d)),
    label + ': unexpected script policy override');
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
