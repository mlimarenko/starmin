//! Local administrator: login and an argon2 password hash from a file.
//! Used for the first sign-in and as a fallback when SSO is unavailable.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use tokio::sync::Mutex;

const WINDOW: Duration = Duration::from_mins(15);
const MAX_FAILURES: u32 = 10;

/// Verify a password against an argon2 PHC string. A malformed hash is a refusal, not a panic.
pub(crate) fn verify_password(password: &str, phc: &str) -> bool {
    PasswordHash::new(phc).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

/// argon2id PHC string for the hash file (`starmin hash-password`).
pub(crate) fn hash_password(password: &str) -> Result<String, argon2::password_hash::Error> {
    Ok(Argon2::default()
        .hash_password(password.as_bytes())?
        .to_string())
}

/// Failed sign-ins per IP: after 10 within 15 minutes the address is temporarily blocked.
#[derive(Default)]
pub(crate) struct LoginLimiter {
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
}

impl LoginLimiter {
    pub(crate) async fn blocked(&self, ip: IpAddr) -> bool {
        let map = self.failures.lock().await;
        map.get(&ip)
            .is_some_and(|(n, since)| *n >= MAX_FAILURES && since.elapsed() < WINDOW)
    }

    pub(crate) async fn failed(&self, ip: IpAddr) {
        let mut map = self.failures.lock().await;
        map.retain(|_, (_, since)| since.elapsed() < WINDOW);
        let entry = map.entry(ip).or_insert((0, Instant::now()));
        entry.0 += 1;
    }

    pub(crate) async fn succeeded(&self, ip: IpAddr) {
        self.failures.lock().await.remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_roundtrip() {
        let phc = hash_password("correct horse").unwrap();
        assert!(verify_password("correct horse", &phc));
        assert!(!verify_password("wrong", &phc));
        assert!(!verify_password("correct horse", "not-a-hash"));
    }

    #[tokio::test]
    async fn limiter_blocks_after_max_failures() {
        let limiter = LoginLimiter::default();
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        for _ in 0..MAX_FAILURES - 1 {
            limiter.failed(ip).await;
        }
        assert!(!limiter.blocked(ip).await);
        limiter.failed(ip).await;
        assert!(limiter.blocked(ip).await);
        limiter.succeeded(ip).await;
        assert!(!limiter.blocked(ip).await);
    }
}
