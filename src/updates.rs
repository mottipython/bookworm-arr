//! Is there a newer bookworm-arr? GitHub's latest release, asked at most every six hours, off the request path.
use serde_json::Value;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/mottipython/bookworm-arr/releases/latest";
pub const KEEP: Duration = Duration::from_secs(6 * 3600);

/// `BOOKWORM_NO_UPDATE_CHECK=1` keeps the server from asking GitHub at all.
pub fn disabled() -> bool {
    std::env::var("BOOKWORM_NO_UPDATE_CHECK").is_ok_and(|v| v.trim() == "1")
}

#[derive(Default)]
struct Known {
    at: Option<Instant>,
    latest: Option<String>,
    asking: bool,
}

#[derive(Default)]
pub struct Updates(Mutex<Known>);

impl Updates {
    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// True when the answer is stale and nobody is asking yet; the caller then asks and calls [`Self::store`].
    pub fn due(&self, now: Instant) -> bool {
        let mut k = self.known();
        if k.asking || k.at.is_some_and(|at| now.saturating_duration_since(at) < KEEP) {
            return false;
        }
        k.asking = true;
        true
    }

    /// A failed ask keeps the last good answer and waits as long as a good one.
    pub fn store(&self, now: Instant, latest: Option<String>) {
        let mut k = self.known();
        k.at = Some(now);
        k.asking = false;
        if latest.is_some() {
            k.latest = latest;
        }
    }

    pub fn latest(&self) -> Option<String> {
        self.known().latest.clone()
    }
}

fn numbers(version: &str) -> Option<Vec<u64>> {
    let core = version.trim().trim_start_matches('v').split(['-', '+']).next()?;
    core.split('.').map(|n| n.parse().ok()).collect()
}

/// `v1.2.0` is newer than `1.1.9`; anything unreadable is not newer.
pub fn newer(latest: &str, current: &str) -> bool {
    matches!((numbers(latest), numbers(current)), (Some(a), Some(b)) if a > b)
}

/// The latest release's tag, or nothing if GitHub can't be reached or says something odd.
pub fn fetch() -> Option<String> {
    let mut reply = ureq::get(LATEST)
        .config()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("bookworm-arr/", env!("CARGO_PKG_VERSION")))
        .call()
        .ok()?;
    let text = reply.body_mut().with_config().limit(256 << 10).read_to_string().ok()?;
    let tag = serde_json::from_str::<Value>(&text).ok()?["tag_name"]
        .as_str()?
        .to_owned();
    numbers(&tag).map(|_| tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("v1.0.10", "1.0.9"));
        assert!(newer("1.1.0", "1.0.1"));
        assert!(!newer("v1.0.1", "1.0.1"));
        assert!(!newer("v1.0.0", "1.0.1"));
        assert!(!newer("nightly", "1.0.1"));
        assert!(newer("v2.0.0-rc1", "1.9.9"));
    }

    #[test]
    fn asks_once_per_six_hours() {
        let u = Updates::default();
        let t0 = Instant::now();
        assert!(u.due(t0));
        assert!(!u.due(t0), "one ask at a time");
        u.store(t0, Some("v9.9.9".into()));
        assert!(!u.due(t0 + Duration::from_secs(3600)));
        assert_eq!(u.latest().as_deref(), Some("v9.9.9"));
        let later = t0 + KEEP + Duration::from_secs(1);
        assert!(u.due(later));
        u.store(later, None);
        assert_eq!(
            u.latest().as_deref(),
            Some("v9.9.9"),
            "a failed ask keeps the old answer"
        );
        assert!(!u.due(later + Duration::from_secs(60)), "and doesn't retry at once");
    }
}
