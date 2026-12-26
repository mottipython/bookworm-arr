//! What happens when `server.json` can't be read or written, against a throwaway config folder.
use bookworm_arr::{
    api::{App, Caller},
    config::Env,
    proxy::Trusted,
    route,
    web::Resp,
};
use serde_json::Value;
use std::{
    fs,
    net::IpAddr,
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

fn call(app: &Arc<App>, method: &str, url: &str, body: &str, token: Option<&str>, key: Option<&str>) -> Resp {
    let who = Caller {
        ip: IpAddr::from([127, 0, 0, 1]),
        token: token.map(String::from),
        api_key: key.map(String::from),
        csrf: Some("1".into()),
        writes: method != "GET",
        range: None,
    };
    app.handle(route::parse("", method, url, body.as_bytes()).unwrap(), &who)
}

fn log_in(app: &Arc<App>) -> String {
    let resp = call(
        app,
        "POST",
        "/api/setup",
        r#"{"password":"a long enough password"}"#,
        None,
        None,
    );
    let cookie = &resp.headers.iter().find(|(n, _)| *n == "Set-Cookie").unwrap().1;
    route::cookie(cookie).unwrap().to_owned()
}

#[test]
fn an_api_key_that_cannot_be_saved_leaves_the_old_one_working() {
    let (_turn, dir) = config();
    let app = start().unwrap();
    let token = log_in(&app);
    let key = |app: &Arc<App>| {
        let resp = call(app, "GET", "/api/apikey", "", Some(&token), None);
        serde_json::from_slice::<Value>(&resp.body).unwrap()["key"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let old = key(&app);
    // A folder in the file's place makes the save fail, for root too.
    let path = dir.join("server.json");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(call(&app, "POST", "/api/apikey", "", Some(&token), None).status, 500);
    assert_eq!(key(&app), old);
    assert_eq!(call(&app, "GET", "/api/books", "", None, Some(&old)).status, 200);
}
