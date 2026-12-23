//! A key for content too large, or written too often, to pass through DPAPI
//! itself: random, and kept only as DPAPI sealed it for the current Windows
//! user. Content is sealed with AES-256-GCM, and named by a keyed fingerprint
//! that says nothing about it to anyone without the key.

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use crate::dpapi::{protect_current_user, unprotect_current_user, DpapiError, EncryptedSecret};

/// Half seals, half names; neither is ever used for the other.
const SECRET_BYTES: usize = 64;

/// What sealing adds to the size of a content.
pub const SEAL_OVERHEAD: usize = NONCE_LEN + 16;

/// A key ready to use. Its `Debug` says only that there is one.
pub struct ContentKey {
    seal: LessSafeKey,
    name: hmac::Key,
}

impl std::fmt::Debug for ContentKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ContentKey([REDACTED])")
    }
}

impl ContentKey {
    /// A new key and the form of it to keep on disk, which opens only for the
    /// current Windows user and with the same `purpose`.
    pub fn generate(purpose: &[u8]) -> Result<(Self, EncryptedSecret), DpapiError> {
        let mut secret = Zeroizing::new([0; SECRET_BYTES]);
        SystemRandom::new()
            .fill(secret.as_mut_slice())
            .map_err(|_| DpapiError::ProtectFailed)?;
        let kept = protect_current_user(secret.as_slice(), purpose)?;
        Ok((Self::of(secret.as_slice())?, kept))
    }

    /// Opens a key [`Self::generate`] made.
    pub fn open(kept: &EncryptedSecret, purpose: &[u8]) -> Result<Self, DpapiError> {
        Self::of(&unprotect_current_user(kept, purpose)?)
    }

    fn of(secret: &[u8]) -> Result<Self, DpapiError> {
        if secret.len() != SECRET_BYTES {
            return Err(DpapiError::InvalidCiphertext);
        }
        let (seal, name) = secret.split_at(SECRET_BYTES / 2);
        let seal =
            UnboundKey::new(&AES_256_GCM, seal).map_err(|_| DpapiError::InvalidCiphertext)?;
        Ok(Self {
            seal: LessSafeKey::new(seal),
            name: hmac::Key::new(hmac::HMAC_SHA256, name),
        })
    }

    /// Seals `content` for one place, which `context` names: sealed bytes
    /// moved elsewhere no longer open. `None` only without random numbers.
    pub fn seal(&self, context: &[u8], content: &[u8]) -> Option<Vec<u8>> {
        // Drawn anew each time; one key seals far too little to repeat one.
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut sealed = Vec::with_capacity(content.len() + SEAL_OVERHEAD);
        sealed.extend_from_slice(&nonce);
        sealed.extend_from_slice(content);
        let tag = self
            .seal
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(context),
                &mut sealed[NONCE_LEN..],
            )
            .ok()?;
        sealed.extend_from_slice(tag.as_ref());
        Some(sealed)
    }

    /// Opens what [`Self::seal`] made with the same key and `context`; `None`
    /// for anything else, down to a single changed bit.
    pub fn unseal(&self, context: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let (nonce, body) = sealed.split_at_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let mut content = Zeroizing::new(body.to_vec());
        let length = self
            .seal
            .open_in_place(nonce, Aad::from(context), &mut content)
            .ok()?
            .len();
        content.truncate(length);
        Some(content)
    }

    /// The same for the same `content` and key, and of no use without the key:
    /// a plain hash of something short can be found by trying.
    pub fn fingerprint(&self, content: &[u8]) -> [u8; 32] {
        let mut name = [0; 32];
        name.copy_from_slice(hmac::sign(&self.name, content).as_ref());
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(seed: u8) -> ContentKey {
        ContentKey::of(&[seed; SECRET_BYTES]).unwrap()
    }

    #[test]
    fn what_is_sealed_opens_whole_and_only_where_it_belongs() {
        let key = key(1);
        for content in [&b""[..], b"rahasia", &vec![7; 3 << 20]] {
            let sealed = key.seal(b"text:1", content).unwrap();
            assert_eq!(sealed.len(), content.len() + SEAL_OVERHEAD);
            assert_eq!(key.unseal(b"text:1", &sealed).unwrap().as_slice(), content);
            assert!(key.unseal(b"text:2", &sealed).is_none(), "moved");
            assert!(super::tests::key(2).unseal(b"text:1", &sealed).is_none());
        }
        let sealed = key.seal(b"a", b"rahasia").unwrap();
        assert!(!sealed.windows(7).any(|part| part == b"rahasia"));
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert!(key.unseal(b"a", &changed).is_none(), "bit of byte {at}");
        }
        for short in [0, 1, NONCE_LEN, SEAL_OVERHEAD - 1] {
            assert!(key.unseal(b"a", &sealed[..short]).is_none());
        }
    }

    #[test]
    fn the_same_content_is_sealed_differently_each_time_and_named_alike() {
        let key = key(1);
        assert_ne!(key.seal(b"a", b"x"), key.seal(b"a", b"x"));
        assert_eq!(key.fingerprint(b"x"), key.fingerprint(b"x"));
        assert_ne!(key.fingerprint(b"x"), key.fingerprint(b"y"));
        assert_ne!(
            key.fingerprint(b"x"),
            super::tests::key(2).fingerprint(b"x")
        );
        assert_eq!(format!("{key:?}"), "ContentKey([REDACTED])");
    }

    #[cfg(windows)]
    #[test]
    fn a_kept_key_opens_for_its_purpose_alone() {
        let (key, kept) = ContentKey::generate(b"test:one").unwrap();
        let sealed = key.seal(b"a", b"rahasia").unwrap();
        let again = ContentKey::open(&kept, b"test:one").unwrap();
        assert_eq!(again.unseal(b"a", &sealed).unwrap().as_slice(), b"rahasia");
        assert_eq!(again.fingerprint(b"x"), key.fingerprint(b"x"));
        assert_eq!(
            ContentKey::open(&kept, b"test:two").unwrap_err(),
            DpapiError::UnprotectFailed
        );
        // Something else sealed for the same purpose is not a key.
        let other = protect_current_user(b"short", b"test:one").unwrap();
        assert_eq!(
            ContentKey::open(&other, b"test:one").unwrap_err(),
            DpapiError::InvalidCiphertext
        );
        assert_ne!(
            ContentKey::generate(b"test:one").unwrap().1.as_bytes(),
            kept.as_bytes()
        );
    }
}
