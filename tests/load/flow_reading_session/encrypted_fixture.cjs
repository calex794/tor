'use strict';
// Disposable synthetic ciphertext shared by the reader and Layer TOC oracles.
const {randomBytes, randomUUID, createHash, createCipheriv} = require('node:crypto');
const {gzipSync} = require('node:zlib');
const sha = bytes => createHash('sha256').update(bytes).digest('hex');

function encrypted({origin, body, chapter = '7', version = '23', free = false, fault = ''}) {
  const digest = sha(body);
  const id = randomUUID(), key = randomBytes(32), iv = randomBytes(12);
  const aad = Buffer.from(['tor.encrypted.chapter.v1', chapter, version, id, digest, ''].join('\n'));
  const aes = createCipheriv('aes-256-gcm', key, iv);
  aes.setAAD(aad);
  const bytes = Buffer.concat([aes.update(gzipSync(body)), aes.final(), aes.getAuthTag()]);
  // Recalculate the transport checksum after tampering to exercise GCM.
  if (fault === 'auth') bytes[bytes.length - 1] ^= 1;
  const path = '/private/chapter-versions/' + id + '.enc';
  const grant = {
    schema: free ? 'tor.free-encrypted-single-grant.v1' : 'tor.paid_delivery.v1',
    chapter_id: chapter, version_id: version, expires_at: new Date(Date.now() + 90000).toISOString(),
    ...(free ? {plaintext_sha256: digest} : {protected_mode: 'pua_v1', assets: []}),
    content: {
      cipher: 'AES-256-GCM', codec: 'gzip', object_sha256: sha(bytes),
      ciphertext_url: origin + path + '?X-Amz-Signature=' + randomBytes(32).toString('hex'),
      nonce_b64u: iv.toString('base64url'), aad_b64u: aad.toString('base64url'),
      dek_b64u: key.toString('base64url')
    }
  };
  return {grant, bytes, path};
}

module.exports = {encrypted, sha};
