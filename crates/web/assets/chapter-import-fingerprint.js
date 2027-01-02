'use strict';

// S023: incremental SHA-256 for the established Rust content fingerprint.
// Web Crypto digests whole buffers only. Keep the 64-byte block and 64-word
// schedule, not the complete canonical chapter stream. This is a content
// integrity commitment, not an authentication or key-derivation primitive.
// Standard FIPS 180-4 constants; differential tests use Node's native crypto.
const SHA256_K = Uint32Array.of(
  0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
  0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
  0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
  0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
  0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
  0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
  0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
  0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
);
const rotate = (word, bits) => (word >>> bits) | (word << (32 - bits));

class ImportSha256 {
  constructor() {
    this.state = Uint32Array.of(0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,
      0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19);
    this.block = new Uint8Array(64);
    this.words = new Uint32Array(64);
    this.used = 0;
    this.length = 0;
    this.finalized = false;
  }

  compress(bytes, offset) {
    const w = this.words;
    for (let i = 0; i < 16; i++, offset += 4) {
      w[i] = (bytes[offset] << 24) | (bytes[offset+1] << 16)
        | (bytes[offset+2] << 8) | bytes[offset+3];
    }
    for (let i = 16; i < 64; i++) {
      const x = w[i-15], y = w[i-2];
      const s0 = rotate(x, 7) ^ rotate(x, 18) ^ (x >>> 3);
      const s1 = rotate(y, 17) ^ rotate(y, 19) ^ (y >>> 10);
      w[i] = w[i-16] + s0 + w[i-7] + s1;
    }
    let [a,b,c,d,e,f,g,h] = this.state;
    for (let i = 0; i < 64; i++) {
      const s1 = rotate(e, 6) ^ rotate(e, 11) ^ rotate(e, 25);
      const choice = (e & f) ^ (~e & g);
      const t1 = (h + s1 + choice + SHA256_K[i] + w[i]) | 0;
      const s0 = rotate(a, 2) ^ rotate(a, 13) ^ rotate(a, 22);
      const majority = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (s0 + majority) | 0;
      h = g; g = f; f = e; e = (d + t1) | 0;
      d = c; c = b; b = a; a = (t1 + t2) | 0;
    }
    const s = this.state;
    s[0] += a; s[1] += b; s[2] += c; s[3] += d;
    s[4] += e; s[5] += f; s[6] += g; s[7] += h;
  }

  update(bytes) {
    if (this.finalized || !(bytes instanceof Uint8Array)) throw new Error('Invalid hash input');
    this.length += bytes.length;
    if (!Number.isSafeInteger(this.length)) throw new Error('Hash length overflow');
    let offset = 0;
    if (this.used) {
      const count = Math.min(64 - this.used, bytes.length);
      this.block.set(bytes.subarray(0, count), this.used);
      this.used += count;
      offset = count;
      if (this.used !== 64) return this;
      this.compress(this.block, 0);
      this.used = 0;
    }
    while (offset + 64 <= bytes.length) {
      this.compress(bytes, offset);
      offset += 64;
    }
    this.block.set(bytes.subarray(offset), 0);
    this.used = bytes.length - offset;
    return this;
  }

  digest() {
    if (this.finalized) throw new Error('Hash already finalized');
    this.finalized = true;
    const block = this.block;
    block[this.used++] = 0x80;
    block.fill(0, this.used);
    if (this.used > 56) {
      this.compress(block, 0);
      block.fill(0);
    }
    new DataView(block.buffer).setBigUint64(56, BigInt(this.length) * 8n);
    this.compress(block, 0);
    const out = new Uint8Array(32);
    const view = new DataView(out.buffer);
    for (let i = 0; i < 8; i++) view.setUint32(i * 4, this.state[i]);
    return out;
  }
}

function importHex(bytes) {
  return Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('');
}

function importU64(value) {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, BigInt(value));
  return bytes;
}

// Same domain, signed i64 book id (positive), u64 count, i32 number,
// u64 UTF-8 field lengths and bytes as books::chapter_file_import::fingerprint.
class ImportContentFingerprint {
  constructor(book, count, publicBook, publishNow) {
    const id = BigInt(book);
    if (id <= 0n || id > 9223372036854775807n || !Number.isSafeInteger(count) || count < 1
      || count > 1000000 || (!publicBook && publishNow)) throw new Error('Некорректный отпечаток импорта.');
    this.encoder = new TextEncoder();
    this.hash = new ImportSha256();
    this.hash.update(this.encoder.encode('tor-chapter-import-v1')).update(importU64(id)).update(importU64(count));
    this.domain = publicBook ? (publishNow ? 'tor-public-chapter-immediate-append-v1'
      : 'tor-public-chapter-append-v1') : null;
    this.expected = count;
    this.count = 0;
  }

  updatePart(bytes, count) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    if (bytes.length < 12 || view.getUint32(8) !== count) throw new Error('Некорректная часть импорта.');
    let offset = 12;
    for (let i = 0; i < count; i++) {
      if (offset + 10 > bytes.length) throw new Error('Неполная запись.');
      const title = view.getUint16(offset + 4);
      const body = view.getUint32(offset + 6);
      if (offset + 10 + title + body > bytes.length) throw new Error('Неполная запись.');
      this.hash.update(bytes.subarray(offset, offset + 4));
      offset += 10;
      this.hash.update(importU64(title)).update(bytes.subarray(offset, offset + title));
      offset += title;
      this.hash.update(importU64(body)).update(bytes.subarray(offset, offset + body));
      offset += body;
      this.count++;
    }
    if (offset !== bytes.length || this.count > this.expected) throw new Error('Некорректная часть импорта.');
  }

  digest() {
    if (this.count !== this.expected) throw new Error('Выбор глав изменился.');
    const content = this.hash.digest();
    return importHex(this.domain
      ? new ImportSha256().update(this.encoder.encode(this.domain)).update(content).digest()
      : content);
  }
}

// Hash exactly the accumulated server metadata, including occupied numbers
// with hidden titles. The SQL seal uses the same fixed-width row hashes.
function reviewedImportTocDigest(book, entries) {
  const encoder = new TextEncoder();
  const integer = value => {
    const bytes = new Uint8Array(4);
    new DataView(bytes.buffer).setInt32(0, value);
    return bytes;
  };
  const whole = new ImportSha256().update(encoder.encode('tor-import-toc-v1')).update(importU64(book));
  for (const row of entries) {
    const state = encoder.encode(row.state);
    const title = row.title === null ? null : encoder.encode(row.title);
    const digest = new ImportSha256().update(integer(row.number)).update(importU64(row.orderKey))
      .update(integer(state.length)).update(state).update(integer(title === null ? -1 : title.length));
    if (title !== null) digest.update(title);
    whole.update(digest.digest());
  }
  return importHex(whole.digest());
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = { ImportSha256, ImportContentFingerprint, importHex, reviewedImportTocDigest };
}
