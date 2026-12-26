//! What happens when `server.json` can't be read or written, against a throwaway config folder.
use bookworm_arr::{api::App, config::Env, proxy::Trusted};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// An empty config folder; the tests share the variable that names it, so they take turns.
fn config() -> (MutexGuard<'static, ()>, PathBuf) {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = std::env::temp_dir().join(format!("bookworm-arr-server-file-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // SAFETY: only the test holding the turn reads or writes the environment.
    unsafe {
        std::env::set_var("BOOKWORM_CONFIG_DIR", &dir);
        std::env::set_var("AUDIBLE_CONFIG_DIR", dir.join("audible"));
        std::env::set_var("BOOKWORM_NO_UPDATE_CHECK", "1");
    }
    (turn, dir)
}

fn start() -> Result<Arc<App>, String> {
    App::new(Env {
        bind: String::new(),
        base: String::new(),
        secure_cookies: false,
        downloads: PathBuf::from("/downloads"),
        audiobooks: PathBuf::from("/audiobooks"),
        copies: PathBuf::from("/copies"),
        trusted_proxies: Trusted::default(),
    })
    .map(Arc::new)
}

#[test]
fn a_server_file_that_cannot_be_read_stops_the_start() {
    let (_turn, dir) = config();
    let path = dir.join("server.json");
    for broken in ["{ not json", ""] {
        fs::write(&path, broken).unwrap();
        let why = start().err().expect("starting would drop the password");
        assert!(why.contains("server.json"), "{why}");
        assert_eq!(fs::read_to_string(&path).unwrap(), broken, "the file is left alone");
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(start().is_err());
    fs::remove_dir(&path).unwrap();
    assert!(start().is_ok(), "no file yet is a first run");
    assert!(path.is_file());
}
