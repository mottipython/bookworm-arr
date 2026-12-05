//! Who may use the server: a password hashed with PBKDF2, session cookies, an API key,
//! the CSRF header and a brake on password guessing.
use ring::{
    digest, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::IpAddr,
    num::NonZeroU32,
    sync::Mutex,
    time::{Duration, Instant},
};

/// OWASP's 2023 figure for PBKDF2-HMAC-SHA256.
pub const ITERATIONS: u32 = 600_000;
const _: () = assert!(ITERATIONS >= 600_000, "never weaken the password hash");
pub const MIN_PASSWORD: usize = 10;
pub const COOKIE: &str = "bookworm_session";
/// Every state-changing request carries this header. A plain cross-site form can't set it.
pub const CSRF_HEADER: &str = "X-Bookworm";
/// A session ends after this long without a request...
const IDLE: Duration = Duration::from_secs(12 * 3600);
/// ...and after this long whatever happens.
pub const LIFETIME: Duration = Duration::from_secs(7 * 24 * 3600);

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    SystemRandom::new().fill(&mut buf).expect("system randomness");
    hex(&buf)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

fn sha256(text: &str) -> [u8; 32] {
    digest::digest(&digest::SHA256, text.as_bytes())
        .as_ref()
        .try_into()
        .expect("32 bytes")
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Hash {
    pub iterations: u32,
    pub salt: String,
    pub hash: String,
}

impl Hash {
    pub fn new(password: &str, iterations: u32) -> Self {
        let salt = random_hex(16);
        let mut out = [0u8; 32];
        let rounds = NonZeroU32::new(iterations.max(1)).expect("non-zero");
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            rounds,
            salt.as_bytes(),
            password.as_bytes(),
            &mut out,
        );
        Self {
            iterations,
            salt,
            hash: hex(&out),
        }
    }

    pub fn verify(&self, password: &str) -> bool {
        let (Some(rounds), Some(expected)) = (NonZeroU32::new(self.iterations), unhex(&self.hash)) else {
            return false;
        };
        pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA256,
            rounds,
            self.salt.as_bytes(),
            password.as_bytes(),
            &expected,
        )
        .is_ok()
    }
}

/// The API key, compared by digest so the comparison time says nothing about the key.
pub fn key_matches(given: &str, key: &str) -> bool {
    !key.is_empty() && sha256(given) == sha256(key)
}

pub fn csrf_ok(header: Option<&str>) -> bool {
    header == Some("1")
}

struct Session {
    born: Instant,
    seen: Instant,
}

/// Live sessions, keyed by the token's SHA-256 so a memory dump holds no usable cookie.
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<[u8; 32], Session>>);

impl Sessions {
    pub fn create(&self) -> String {
        self.create_at(Instant::now())
    }

    fn create_at(&self, now: Instant) -> String {
        let token = random_hex(32);
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, s| alive(s, now));
        map.insert(sha256(&token), Session { born: now, seen: now });
        token
    }

    pub fn check(&self, token: &str) -> bool {
        self.check_at(token, Instant::now())
    }

    fn check_at(&self, token: &str, now: Instant) -> bool {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = sha256(token);
        match map.get_mut(&key) {
            Some(s) if alive(s, now) => {
                s.seen = now;
                true
            }
            Some(_) => {
                map.remove(&key);
                false
            }
            None => false,
        }
    }

    pub fn end(&self, token: &str) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&sha256(token));
    }

    /// After a password change every cookie goes.
    pub fn end_all(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn alive(s: &Session, now: Instant) -> bool {
    now.duration_since(s.seen) < IDLE && now.duration_since(s.born) < LIFETIME
}

/// Five wrong passwords from one address, then a wait that doubles each time, up to 15 minutes.
#[derive(Default)]
pub struct Limiter(Mutex<HashMap<IpAddr, (u32, Instant)>>);

const FREE_TRIES: u32 = 5;

impl Limiter {
    /// Seconds to wait before trying again, if any.
    pub fn wait(&self, ip: IpAddr, now: Instant) -> Option<u64> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (_, until) = map.get(&ip)?;
        (*until > now).then(|| until.duration_since(now).as_secs().max(1))
    }

    pub fn failed(&self, ip: IpAddr, now: Instant) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 10_000 {
            map.retain(|_, (_, until)| *until > now);
        }
        let entry = map.entry(ip).or_insert((0, now));
        entry.0 += 1;
        if entry.0 >= FREE_TRIES {
            let doublings = (entry.0 - FREE_TRIES).min(5);
            entry.1 = now + Duration::from_secs((30u64 << doublings).min(900));
        }
    }

    pub fn succeeded(&self, ip: IpAddr) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_hash_and_verify() {
        let hash = Hash::new("correct horse battery", 1_000);
        assert!(hash.verify("correct horse battery"));
        assert!(!hash.verify("correct horse batterz"));
        assert_ne!(
            hash.hash,
            Hash::new("correct horse battery", 1_000).hash,
            "salt must differ"
        );
        let broken = Hash {
            hash: "zz".into(),
            ..hash.clone()
        };
        assert!(!broken.verify("correct horse battery"));
    }

    #[test]
    fn sessions_expire() {
        let sessions = Sessions::default();
        let start = Instant::now();
        let token = sessions.create_at(start);
        assert_eq!(token.len(), 64);
        assert!(sessions.check_at(&token, start + Duration::from_secs(60)));
        assert!(!sessions.check_at("nope", start));
        // Idle too long.
        assert!(!sessions.check_at(&token, start + IDLE + Duration::from_secs(61)));
        // Busy, but past its lifetime.
        let token = sessions.create_at(start);
        let mut t = start;
        while t < start + LIFETIME - IDLE / 2 {
            t += IDLE / 2;
            assert!(sessions.check_at(&token, t));
        }
        assert!(!sessions.check_at(&token, start + LIFETIME));
        let token = sessions.create_at(start);
        sessions.end(&token);
        assert!(!sessions.check_at(&token, start));
    }

    #[test]
    fn csrf_header_is_required() {
        assert!(csrf_ok(Some("1")));
        assert!(!csrf_ok(None));
        assert!(!csrf_ok(Some("0")));
        assert!(!csrf_ok(Some("")));
    }

    #[test]
    fn api_key_must_match_and_exist() {
        assert!(key_matches("abc", "abc"));
        assert!(!key_matches("abd", "abc"));
        assert!(!key_matches("", ""));
    }

    #[test]
    fn guessing_is_slowed_down() {
        let limiter = Limiter::default();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let now = Instant::now();
        for _ in 0..FREE_TRIES - 1 {
            limiter.failed(ip, now);
        }
        assert_eq!(limiter.wait(ip, now), None);
        limiter.failed(ip, now);
        assert_eq!(limiter.wait(ip, now), Some(30));
        limiter.failed(ip, now);
        assert_eq!(limiter.wait(ip, now), Some(60));
        assert_eq!(limiter.wait(ip, now + Duration::from_secs(61)), None);
        assert_eq!(limiter.wait("10.0.0.2".parse().unwrap(), now), None);
        limiter.succeeded(ip);
        assert_eq!(limiter.wait(ip, now), None);
    }
}
