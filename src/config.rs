//! Where things live, read from the environment, and the server's own file in the config folder.
use crate::{auth::Hash, hooks::Hooks, proxy::Trusted};
use bookworm_breakout::{platform, shelf::settings};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, String>;

pub struct Env {
    pub bind: String,
    /// Path prefix for a reverse proxy, such as `/bookworm`; empty at the root.
    pub base: String,
    pub secure_cookies: bool,
    pub downloads: PathBuf,
    pub audiobooks: PathBuf,
    /// Where the optional second copy of each book may go, such as a mounted Syncthing folder.
    pub copies: PathBuf,
    pub trusted_proxies: Trusted,
}

fn var(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| default.into())
}

impl Env {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            bind: var("BOOKWORM_BIND", "127.0.0.1:8484"),
            base: base_url(&var("BOOKWORM_BASE_URL", ""))?,
            secure_cookies: var("BOOKWORM_SECURE_COOKIES", "0") == "1",
            downloads: PathBuf::from(var("BOOKWORM_DOWNLOADS", "/downloads")),
            audiobooks: PathBuf::from(var("BOOKWORM_AUDIOBOOKS", "/audiobooks")),
            copies: PathBuf::from(var("BOOKWORM_COPIES", "/copies")),
            trusted_proxies: Trusted::parse(&var("BOOKWORM_TRUSTED_PROXIES", ""))?,
        })
    }

    /// The shelf settings, with folders pulled back inside the mounted volumes.
    pub fn settings(&self) -> settings::Settings {
        let mut s = settings::load();
        if confine(&self.downloads, &s.source).is_err() {
            s.source = self.downloads.display().to_string();
        }
        if confine(&self.audiobooks, &s.output).is_err() {
            s.output = self.audiobooks.display().to_string();
        }
        if !s.copy_to.trim().is_empty() && confine(&self.copies, &s.copy_to).is_err() {
            s.copy_to.clear();
        }
        s
    }
}

/// `/bookworm/` or `bookworm` becomes `/bookworm`; only plain path characters are allowed.
pub fn base_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let ok = trimmed.split('/').all(|p| {
        !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~".contains(c))
    });
    if ok {
        Ok(format!("/{trimmed}"))
    } else {
        Err(format!(
            "BOOKWORM_BASE_URL {raw:?} should be a plain path like /bookworm"
        ))
    }
}

/// `path` as a folder inside `root`: absolute, no `..`, and no symlink leading out.
pub fn confine(root: &Path, path: &str) -> Result<PathBuf> {
    let path = Path::new(path.trim());
    let lexical = path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    if !lexical || !path.starts_with(root) {
        return Err(format!("{} must be inside {}", path.display(), root.display()));
    }
    if let (Ok(real), Ok(real_root)) = (path.canonicalize(), root.canonicalize())
        && !real.starts_with(real_root)
    {
        return Err(format!("{} leads outside {}", path.display(), root.display()));
    }
    Ok(path.to_path_buf())
}

/// A relative path from the UI, such as `Author/Book.m4b`, joined under `root`.
pub fn inside(root: &Path, relative: &str) -> Result<PathBuf> {
    let rel = Path::new(relative);
    if relative.is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("odd path {relative:?}"));
    }
    confine(root, &root.join(rel).display().to_string())
}

/// `server.json`: the password hash, API key, alert topic and hooks. Mode 600.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct ServerFile {
    pub password: Option<Hash>,
    pub api_key: String,
    /// ntfy topic address that hears about failed self-checks, such as https://ntfy.sh/my-topic.
    pub ntfy: String,
    /// Jellyfin, Plex and the webhook, secrets included.
    pub hooks: Hooks,
}

fn server_file() -> PathBuf {
    platform::config_dir().join("server.json")
}

impl ServerFile {
    /// The saved file, or a blank one if there is none yet. One that can't be read is an error:
    /// a blank one in its place would drop the password and let the next visitor set a new one.
    pub fn load() -> Result<Self> {
        let path = server_file();
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("{} can't be read ({e}); not touching it", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_private(&server_file(), text.as_bytes())
    }
}

/// For a forgotten password: sets a new random one and returns it, keeping the API key, alert
/// topic and hooks. Refuses a server.json it can't read, rather than replace it with a blank one.
/// The running server reads the file at start, so it takes a restart.
pub fn reset_password() -> Result<String> {
    let mut file = ServerFile::load()?;
    let password = crate::auth::random_hex(8);
    file.password = Some(Hash::new(&password, crate::auth::ITERATIONS));
    file.save()?;
    Ok(password)
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // A part file of its own per write: two saves at once must not rename each other's away.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = path.with_extension(format!("part{}-{n}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&part).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut file, bytes).map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(&part, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_urls_are_tidied_or_refused() {
        assert_eq!(base_url("").unwrap(), "");
        assert_eq!(base_url("/bookworm/").unwrap(), "/bookworm");
        assert_eq!(base_url("apps/bookworm").unwrap(), "/apps/bookworm");
        assert!(base_url("/../x").is_err());
        assert!(base_url("/a\"><script>").is_err());
    }

    #[test]
    fn paths_stay_inside_their_root() {
        let root = Path::new("/downloads");
        assert!(confine(root, "/downloads/books").is_ok());
        assert!(confine(root, "/downloads/../etc").is_err());
        assert!(confine(root, "/downloadsX").is_err());
        assert!(confine(root, "books").is_err());
        assert!(inside(root, "A/b.m4b").is_ok());
        assert!(inside(root, "../b.m4b").is_err());
        assert!(inside(root, "/etc/passwd").is_err());
        assert!(inside(root, "").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_of_the_root_are_refused() {
        let root = env::temp_dir().join(format!("bookworm-arr-root-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let link = root.join("out");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink("/etc", &link).unwrap();
        assert!(confine(&root, &link.display().to_string()).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
