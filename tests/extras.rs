//! Audible sync, account care and the homelab hooks, end to end against a throwaway config folder.
//! Nobody is signed in to Audible here, so nothing reaches the network.
use bookworm_arr::{
    api::{App, Caller},
    config::{Env, ServerFile},
    proxy::Trusted,
    route,
    web::Resp,
};
use serde_json::Value;
use std::{
    fs,
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

const KEY: &str = "test-key";
const ASIN: &str = "B00IIS32NI";

fn temp() -> PathBuf {
    std::env::temp_dir().join(format!("bookworm-arr-extras-{}", std::process::id()))
}

fn app() -> &'static Arc<App> {
    static APP: OnceLock<Arc<App>> = OnceLock::new();
    APP.get_or_init(|| {
        let root = temp();
        let _ = fs::remove_dir_all(&root);
        let books = root.join("audiobooks");
        fs::create_dir_all(books.join("Author/Book")).unwrap();
        fs::write(books.join("Author/Book/Book.m4b"), b"audio").unwrap();
        fs::write(
            books.join("Author/Book/metadata.opf"),
            format!(r#"<dc:identifier opf:scheme="ASIN">{ASIN}</dc:identifier>"#),
        )
        .unwrap();
        // SAFETY: set once, before any thread reads the environment.
        unsafe {
            std::env::set_var("BOOKWORM_CONFIG_DIR", root.join("config"));
            std::env::set_var("AUDIBLE_CONFIG_DIR", root.join("config/audible"));
            std::env::set_var("BOOKWORM_NO_UPDATE_CHECK", "1");
        }
        ServerFile {
            api_key: KEY.into(),
            ..ServerFile::default()
        }
        .save()
        .unwrap();
        let env = Env {
            bind: String::new(),
            base: String::new(),
            secure_cookies: false,
            downloads: root.join("downloads"),
            audiobooks: books,
            trusted_proxies: Trusted::parse("").unwrap(),
        };
        Arc::new(App::new(env).unwrap())
    })
}

fn call(method: &str, url: &str, body: &str, key: Option<&str>, csrf: bool) -> Resp {
    let who = Caller {
        ip: IpAddr::from([127, 0, 0, 1]),
        token: None,
        api_key: key.map(String::from),
        csrf: csrf.then(|| "1".into()),
        writes: method != "GET",
        range: None,
    };
    match route::parse("", method, url, body.as_bytes()) {
        Ok(r) => app().handle(r, &who),
        Err((status, why)) => Resp::error(status, why),
    }
}

fn json(resp: &Resp) -> Value {
    serde_json::from_slice(&resp.body).unwrap()
}

#[test]
fn freed_books_carry_their_asin() {
    let data = json(&call("GET", "/api/listen", "", Some(KEY), false));
    assert_eq!(data["books"][0]["asin"], ASIN);
}

#[test]
fn audible_position_needs_login_csrf_and_a_sign_in() {
    let get = format!("/api/audible/position?asin={ASIN}");
    let put = format!(r#"{{"asin":"{ASIN}","seconds":61}}"#);
    assert_eq!(call("GET", &get, "", None, false).status, 401);
    assert_eq!(call("GET", &get, "", Some("wrong"), false).status, 401);
    assert_eq!(call("PUT", "/api/audible/position", &put, None, true).status, 401);
    assert_eq!(call("PUT", "/api/audible/position", &put, Some(KEY), false).status, 403);
    assert_eq!(
        call("GET", "/api/audible/position?asin=../x", "", Some(KEY), false).status,
        400
    );
    assert_eq!(call("GET", &get, "", Some(KEY), false).status, 409);
    assert_eq!(call("PUT", "/api/audible/position", &put, Some(KEY), true).status, 409);
}
