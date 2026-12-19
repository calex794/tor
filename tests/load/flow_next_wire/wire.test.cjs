'use strict';
const assert = require('node:assert/strict');
const test = require('node:test');
const fs = require('node:fs');
const path = require('node:path');
const {encode, decode, bit, mark, maskWidth} = require('./wire.js');

test('canonical wire across all widths, truncation and padding', () => {
  const token = Uint8Array.from({length: 32}, (_, i) => i + 1);
  let slots = 0;
  for (let n = 1; n <= 128; n++) {
    const masks = Array.from({length: 3}, () => new Uint8Array(maskWidth(n)));
    const evidence = new Map();
    for (let i = 0; i < n; i++) {
      mark(masks[0], i);
      if (i % 3 === 0) {
        mark(masks[1], i);
        evidence.set(i, {percent: 60 + i % 41, ms: 1000 + i, foreground: true});
      }
      if (i % 5 === 0) mark(masks[2], i);
    }
    const bytes = encode(token, n, 1, masks, evidence);
    const decoded = decode(bytes, n);
    assert.deepEqual(encode(decoded.token, n, decoded.sequence, decoded.masks, decoded.evidence), bytes);
    for (let end = 0; end < bytes.length; end++) assert.throws(() => decode(bytes.slice(0, end), n));
    assert.throws(() => decode(Uint8Array.from([...bytes, 0]), n));
    if (n % 8) {
      const bad = bytes.slice();
      bad[36 + maskWidth(n) - 1] |= 128;
      assert.throws(() => decode(bad, n));
    }
    slots += n;
  }
  assert.equal(slots, 8256);
});
test('shared 65-slot vector and invalid evidence', () => {
  const bytes = Uint8Array.from(Buffer.from(fs.readFileSync(path.join(__dirname, 'vector.hex'), 'utf8').trim(), 'hex'));
  const d = decode(bytes, 65);
  assert.equal(d.sequence, 17);
  assert.equal(bit(d.masks[0], 0), true);
  assert.equal(bit(d.masks[0], 64), true);
  assert.equal(bit(d.masks[2], 7), true);
  assert.deepEqual(d.evidence.get(64), {percent: 60, ms: 1010, foreground: true});
  for (const [offset, value] of [[0, 2], [1, 64], [2, 0], [63, 60], [63, 187], [64, 0], [65, 0]]) {
    const bad = bytes.slice(); bad[offset] = value;
    assert.throws(() => decode(bad, 65));
  }
  assert.equal(bytes.length, 67);
});
