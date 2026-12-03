//! File-key AEAD envelopes for mail tokens and pending PKCE credentials.
//!
//! Purpose, issuer, subject, record hash and key identifier authenticate each envelope.

use crate::error::{AppError, AppResult};
use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::Rng as _;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{Error, ErrorKind, Read as _};
use std::path::Path;
use zeroize::Zeroizing;

pub(crate) struct TokenStore {
    cipher: XChaCha20Poly1305,
    key_id: String,
}

#[derive(Serialize)]
#[serde(tag = "purpose", rename_all = "snake_case")]
pub(crate) enum EnvelopeContext<'a> {
    Pending {
        issuer: &'a str,
        state: &'a [u8],
    },
    Session {
        issuer: &'a str,
        subject: &'a str,
        session: &'a [u8],
    },
}

impl TokenStore {
    /// Read exactly 32 raw bytes from an owner-only regular file, never a symlink.
    pub(crate) fn new(path: &Path, key_id: &str) -> std::io::Result<Self> {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        if key_id.is_empty()
            || key_id.len() > 64
            || !key_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "invalid token key identifier",
            ));
        }
        let before = std::fs::symlink_metadata(path)?;
        if !before.is_file() || before.permissions().mode() & 0o077 != 0 {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "token key must be an owner-only regular file",
            ));
        }
        let file = std::fs::File::open(path)?;
        let after = file.metadata()?;
        if before.dev() != after.dev()
            || before.ino() != after.ino()
            || !after.is_file()
            || after.permissions().mode() & 0o077 != 0
        {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "token key changed while opening",
            ));
        }
        let mut key = Zeroizing::new(Vec::new());
        file.take(33).read_to_end(&mut key)?;
        if key.len() != 32 {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "token key must contain exactly 32 raw bytes",
            ));
        }
        Ok(Self {
            cipher: XChaCha20Poly1305::new_from_slice(&key)
                .map_err(|_| Error::other("invalid token key"))?,
            key_id: key_id.to_owned(),
        })
    }

    pub(crate) fn key_id(&self) -> &str {
        &self.key_id
    }

    fn associated_data(&self, context: &EnvelopeContext<'_>) -> AppResult<Vec<u8>> {
        // Structured encoding preserves boundaries even for issuer/subject text containing NUL.
        serde_json::to_vec(&("starmin-mail-v1", &self.key_id, context)).map_err(AppError::internal)
    }

    pub(crate) fn seal<T: Serialize>(
        &self,
        context: &EnvelopeContext<'_>,
        value: &T,
    ) -> AppResult<Vec<u8>> {
        let plaintext = Zeroizing::new(serde_json::to_vec(value).map_err(AppError::internal)?);
        let mut nonce = [0u8; 24];
        rand::rng().fill_bytes(&mut nonce);
        let ciphertext = self
            .cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &plaintext,
                    aad: &self.associated_data(context)?,
                },
            )
            .map_err(|_| AppError::internal(Error::other("token encryption failed")))?;
        let mut envelope = Vec::with_capacity(1 + nonce.len() + ciphertext.len());
        envelope.push(1);
        envelope.extend_from_slice(&nonce);
        envelope.extend_from_slice(&ciphertext);
        Ok(envelope)
    }

    pub(crate) fn open<T: DeserializeOwned>(
        &self,
        context: &EnvelopeContext<'_>,
        key_id: &str,
        envelope: &[u8],
    ) -> AppResult<T> {
        if key_id != self.key_id || envelope.len() < 41 || envelope[0] != 1 {
            return Err(AppError::Unauthorized);
        }
        let plaintext = Zeroizing::new(
            self.cipher
                .decrypt(
                    <&XNonce>::try_from(&envelope[1..25]).map_err(|_| AppError::Unauthorized)?,
                    Payload {
                        msg: &envelope[25..],
                        aad: &self.associated_data(context)?,
                    },
                )
                .map_err(|_| AppError::Unauthorized)?,
        );
        // Corrupt persisted credentials are invalid sessions, never API details.
        serde_json::from_slice(&plaintext).map_err(|_| AppError::Unauthorized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn store() -> TokenStore {
        let mut key = [0; 32];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut key);
        TokenStore {
            cipher: XChaCha20Poly1305::new_from_slice(&key).unwrap(),
            key_id: "test".into(),
        }
    }
    #[test]
    fn envelopes_reject_tamper_record_purpose_key_and_truncation() {
        let store = store();
        let context = EnvelopeContext::Session {
            issuer: "https://example.com",
            subject: "test",
            session: b"record",
        };
        let envelope = store.seal(&context, &"synthetic").unwrap();
        assert_eq!(
            store.open::<String>(&context, "test", &envelope).unwrap(),
            "synthetic"
        );
        assert!(
            store
                .open::<String>(
                    &EnvelopeContext::Pending {
                        issuer: "https://example.com",
                        state: b"record"
                    },
                    "test",
                    &envelope
                )
                .is_err()
        );
        assert!(
            store
                .open::<String>(
                    &EnvelopeContext::Session {
                        issuer: "https://example.com",
                        subject: "test",
                        session: b"other"
                    },
                    "test",
                    &envelope
                )
                .is_err()
        );
        assert!(store.open::<String>(&context, "other", &envelope).is_err());
        for length in 0..envelope.len() {
            assert!(
                store
                    .open::<String>(&context, "test", &envelope[..length])
                    .is_err()
            );
        }
        for index in 0..envelope.len() {
            let mut changed = envelope.clone();
            changed[index] ^= 1;
            assert!(store.open::<String>(&context, "test", &changed).is_err());
        }
        assert_ne!(envelope, store.seal(&context, &"synthetic").unwrap());
    }

    #[test]
    fn session_identity_and_pending_issuer_cannot_be_relabelled() {
        let store = store();
        let session = EnvelopeContext::Session {
            issuer: "https://example.com",
            subject: "first",
            session: b"record",
        };
        let envelope = store.seal(&session, &"synthetic").unwrap();
        for (issuer, subject) in [
            ("https://example.org", "first"),
            ("https://example.com", "second"),
        ] {
            let changed = EnvelopeContext::Session {
                issuer,
                subject,
                session: b"record",
            };
            assert!(store.open::<String>(&changed, "test", &envelope).is_err());
        }
        let pending = EnvelopeContext::Pending {
            issuer: "https://example.com",
            state: b"record",
        };
        let envelope = store.seal(&pending, &"synthetic").unwrap();
        let changed = EnvelopeContext::Pending {
            issuer: "https://example.org",
            state: b"record",
        };
        assert!(store.open::<String>(&changed, "test", &envelope).is_err());
    }
}
