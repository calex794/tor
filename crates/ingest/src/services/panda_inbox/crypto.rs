//! AES-GCM primitives copied from tor-storage services/crypto.rs.
//! Separate key and AAD namespace; never use the paid-content KEK here.
use crate::domain::{
    panda_delivery::Lease,
    panda_inbox::{InboxError, Scope},
};
use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"PDI1";

pub struct EnvelopeKey(Zeroizing<[u8; 32]>);

impl EnvelopeKey {
    pub fn new(key: [u8; 32]) -> Result<Self, InboxError> {
        if key == [0; 32] {
            return Err(InboxError::Invalid);
        }
        Ok(Self(Zeroizing::new(key)))
    }

    pub fn seal(&self, scope: Scope, id: i64, plaintext: &[u8]) -> Result<Vec<u8>, InboxError> {
        let mut nonce = [0; 12];
        getrandom::getrandom(&mut nonce).map_err(|_| InboxError::Unavailable)?;
        let ciphertext = encrypt_raw(&self.0, &nonce, &aad(scope, id), plaintext)?;
        let mut envelope = Vec::with_capacity(16 + ciphertext.len());
        envelope.extend_from_slice(MAGIC);
        envelope.extend_from_slice(&nonce);
        envelope.extend_from_slice(&ciphertext);
        Ok(envelope)
    }

    /// Domain-separated HMAC for exact moved-receipt comparison.
    pub(super) fn moved_tag(
        &self,
        scope: Scope,
        lease: Lease,
        attempt: i64,
        target: i64,
    ) -> Result<[u8; 32], InboxError> {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.0[..])
            .map_err(|_| InboxError::Unavailable)?;
        mac.update(b"tor/panda/delivery/moved/v1");
        mac.update(&scope.bot_id.to_be_bytes());
        mac.update(scope.profile.as_bytes());
        mac.update(b"\0");
        mac.update(scope.stage.as_bytes());
        for value in [
            lease.intent,
            lease.epoch,
            lease.binding_revision,
            attempt,
            target,
        ] {
            mac.update(&value.to_be_bytes());
        }
        Ok(mac.finalize().into_bytes().into())
    }

    /// Server-side consumer only. The caller must take scope and ID from
    /// trusted persistence, never from an arbitrary HTTP request.
    pub fn open(
        &self,
        scope: Scope,
        id: i64,
        envelope: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, InboxError> {
        if envelope.len() < 32 || !envelope.starts_with(MAGIC) {
            return Err(InboxError::Invalid);
        }
        let nonce: [u8; 12] = envelope[4..16]
            .try_into()
            .map_err(|_| InboxError::Invalid)?;
        decrypt_raw(&self.0, &nonce, &aad(scope, id), &envelope[16..]).map(Zeroizing::new)
    }
}

fn aad(scope: Scope, id: i64) -> Vec<u8> {
    format!(
        "tor/panda/inbox/v1\n{}\n{}\n{}\n{}\n",
        scope.bot_id, scope.profile, scope.stage, id
    )
    .into_bytes()
}

fn encrypt_raw(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, InboxError> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| InboxError::Invalid)?;
    cipher
        .encrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| InboxError::Unavailable)
}

fn decrypt_raw(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, InboxError> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| InboxError::Invalid)?;
    cipher
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| InboxError::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticated_envelope_binds_id_and_scope() {
        let key = EnvelopeKey::new([7; 32]).unwrap();
        let scope = Scope::new(1, "admin", "test").unwrap();
        let mut envelope = key.seal(scope, 8, b"private fixture").unwrap();
        let second = key.seal(scope, 8, b"private fixture").unwrap();
        assert_ne!(envelope, second);
        assert_eq!(&*key.open(scope, 8, &envelope).unwrap(), b"private fixture");
        assert!(key.open(scope, 9, &envelope).is_err());
        let foreign = Scope::new(1, "promo", "test").unwrap();
        assert!(key.open(foreign, 8, &envelope).is_err());
        envelope[20] ^= 1;
        assert!(key.open(scope, 8, &envelope).is_err());
    }
}
