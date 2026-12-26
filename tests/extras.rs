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
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

const KEY: &str = "test-key";
const ASIN: &str = "B00IIS32NI";

fn temp() -> PathBuf {
    std::env::temp_dir().join(format!("bookworm-arr-extras-{}", std::process::id()))
}

/// The app runs one job at a time; tests that start or claim one take turns.
fn one_job() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A second of silence as WAV; ffprobe goes by the content, not the name.
fn audio() -> Vec<u8> {
    let (rate, samples) = (8000_u32, [128_u8; 8000]);
    let size = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
    let mut wav = [b"RIFF".as_slice(), &size(36 + samples.len()), b"WAVEfmt "].concat();
    wav.extend([16, 0, 0, 0, 1, 0, 1, 0]);
    wav.extend(rate.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend([1, 0, 8, 0]);
    wav.extend([b"data".as_slice(), &size(samples.len()), &samples].concat());
    wav
}

fn app() -> &'static Arc<App> {
    static APP: OnceLock<Arc<App>> = OnceLock::new();
    APP.get_or_init(|| {
        let root = temp();
        let _ = fs::remove_dir_all(&root);
        let books = root.join("audiobooks");
        fs::create_dir_all(books.join("Author/Book")).unwrap();
        fs::write(books.join("Author/Book/Book.m4b"), audio()).unwrap();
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
            copies: PathBuf::from("/copies"),
            trusted_proxies: Trusted::parse("").unwrap(),
        };
        Arc::new(App::new(env).unwrap())
    })
}

/// Tests that change the Audible folder take turns.
fn audible_folder() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

/// A logged-in browser's session token, made once by setting the password.
fn session() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        let resp = call(
            "POST",
            "/api/setup",
            r#"{"password":"a long enough password"}"#,
            None,
            true,
        );
        let cookie = resp.headers.iter().find(|(n, _)| *n == "Set-Cookie").unwrap().1.clone();
        route::cookie(&cookie).unwrap().to_owned()
    })
}

fn call(method: &str, url: &str, body: &str, key: Option<&str>, csrf: bool) -> Resp {
    as_caller(method, url, body, key, None, csrf)
}

fn browser(method: &str, url: &str, body: &str, csrf: bool) -> Resp {
    as_caller(method, url, body, None, Some(session()), csrf)
}

fn as_caller(method: &str, url: &str, body: &str, key: Option<&str>, token: Option<&str>, csrf: bool) -> Resp {
    let who = Caller {
        ip: IpAddr::from([127, 0, 0, 1]),
        token: token.map(String::from),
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
    let _turn = audible_folder();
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

fn audible_dir() -> PathBuf {
    temp().join("config/audible")
}

#[test]
fn signing_out_is_for_a_logged_in_browser_and_keeps_a_backup() {
    let _one = one_job();
    let _turn = audible_folder();
    for path in ["/api/accounts/sign-out", "/api/accounts/drop-plain"] {
        assert_eq!(call("POST", path, "", None, true).status, 401, "{path}");
        assert_eq!(call("POST", path, "", Some(KEY), true).status, 403, "{path}");
        assert_eq!(browser("POST", path, "", false).status, 403, "{path}");
        assert_eq!(call("GET", path, "", Some(KEY), false).status, 404, "{path}");
    }
    assert_eq!(browser("POST", "/api/accounts/sign-out", "", true).status, 409);
    assert_eq!(browser("POST", "/api/accounts/drop-plain", "", true).status, 404);

    fs::create_dir_all(audible_dir()).unwrap();
    fs::write(audible_dir().join("bookworm-sign-in.sealed"), b"sealed").unwrap();
    fs::write(audible_dir().join("audible.json"), b"{}").unwrap();
    assert_eq!(
        json(&call("GET", "/api/accounts", "", Some(KEY), false))["plain_left"],
        true
    );
    assert_eq!(browser("POST", "/api/accounts/drop-plain", "", true).status, 200);
    assert!(!audible_dir().join("audible.json").exists());
    assert!(audible_dir().join("bookworm-sign-in.sealed").exists());
    assert_eq!(
        json(&call("GET", "/api/accounts", "", Some(KEY), false))["plain_left"],
        false
    );

    let resp = browser("POST", "/api/accounts/sign-out", "", true);
    assert_eq!(resp.status, 200, "{}", String::from_utf8_lossy(&resp.body));
    let backup = PathBuf::from(json(&resp)["backup"].as_str().unwrap());
    assert!(backup.join("bookworm-sign-in.sealed").exists());
    assert!(backup.starts_with(temp().join("config")));
    assert!(!audible_dir().exists());
}

#[test]
fn version_without_asking_github() {
    assert_eq!(call("GET", "/api/version", "", None, false).status, 401);
    let v = json(&call("GET", "/api/version", "", Some(KEY), false));
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["checks"], false);
    assert_eq!(v["latest"], Value::Null);
}

#[test]
fn hooks_need_login_and_csrf_and_never_show_secrets() {
    let save = r#"{"jellyfin_url":"http://jellyfin:8096","jellyfin_key":"jf-secret-key","plex_url":"http://plex:32400","plex_token":"plex-secret-token","webhook":"https://discord.com/api/webhooks/1/hook-secret"}"#;
    assert_eq!(call("GET", "/api/hooks", "", None, false).status, 401);
    assert_eq!(call("POST", "/api/hooks", save, None, true).status, 401);
    assert_eq!(call("POST", "/api/hooks", save, Some(KEY), false).status, 403);
    assert_eq!(
        call("POST", "/api/hooks/test", r#"{"hook":"plex"}"#, None, true).status,
        401
    );
    assert_eq!(
        call("POST", "/api/hooks/test", r#"{"hook":"plex"}"#, Some(KEY), false).status,
        403
    );
    assert_eq!(
        call("POST", "/api/hooks", save, Some(KEY), true).status,
        403,
        "the API key can't change hooks"
    );
    assert_eq!(
        call("POST", "/api/hooks/test", r#"{"hook":"plex"}"#, Some(KEY), true).status,
        403
    );
    let bad = r#"{"jellyfin_url":"file:///etc/passwd","plex_url":""}"#;
    assert_eq!(browser("POST", "/api/hooks", bad, true).status, 400);

    let saved = browser("POST", "/api/hooks", save, true);
    assert_eq!(saved.status, 200);
    let shown = call("GET", "/api/hooks", "", Some(KEY), false);
    for body in [&saved.body, &shown.body] {
        let text = String::from_utf8_lossy(body);
        for secret in ["jf-secret-key", "plex-secret-token", "hook-secret"] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }
    let h = json(&shown);
    assert_eq!(
        (h["jellyfin_key_set"].as_bool(), h["webhook_discord"].as_bool()),
        (Some(true), Some(true))
    );
    assert_eq!(h["plex_url"], "http://plex:32400");

    let file = temp().join("config/server.json");
    assert!(fs::read_to_string(&file).unwrap().contains("plex-secret-token"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let forget = r#"{"jellyfin_url":"","plex_url":"","webhook":""}"#;
    assert_eq!(browser("POST", "/api/hooks", forget, true).status, 200);
    let h = json(&call("GET", "/api/hooks", "", Some(KEY), false));
    assert_eq!(
        (h["webhook_set"].as_bool(), h["plex_token_set"].as_bool()),
        (Some(false), Some(false))
    );
    assert_eq!(
        browser("POST", "/api/hooks/test", r#"{"hook":"webhook"}"#, true).status,
        400
    );
    assert_eq!(
        browser("POST", "/api/hooks/test", r#"{"hook":"jellyfin"}"#, true).status,
        400
    );
}

#[test]
fn second_copy_stays_inside_the_copies_volume() {
    // A restore rewrites settings.json, so this takes turns with it.
    let _one = one_job();
    let s = json(&browser("GET", "/api/settings", "", false));
    let save = |copy_to: &str| {
        let body = serde_json::json!({
            "source": s["source"], "output": s["output"], "mp3": false, "split": false,
            "template": s["template"], "small_downloads": false, "watch": false, "hours": 6,
            "abs_url": "", "abs_library": "", "ntfy": "", "copy_to": copy_to,
        });
        browser("POST", "/api/settings", &body.to_string(), true).status
    };
    assert_eq!(save("/etc"), 400);
    assert_eq!(save("/copies/../etc"), 400);
    assert_eq!(save("/copies/sync"), 200);
    assert_eq!(
        json(&browser("GET", "/api/settings", "", false))["copy_to"],
        "/copies/sync"
    );
    assert_eq!(save(""), 200);
}

#[test]
fn storage_cleanup_deletes_only_freed_downloads_and_needs_a_browser() {
    let _one = one_job();
    app();
    let downloads = temp().join("downloads");
    fs::create_dir_all(&downloads).unwrap();
    let freed = downloads.join(format!("{ASIN}_Book-AAX_44_128.aaxc"));
    let voucher = freed.with_extension("voucher");
    let locked = downloads.join("B000000002_Other-AAX_44_128.aax");
    let part = downloads.join("B000000003_Half.part");
    for f in [&freed, &voucher, &locked, &part] {
        fs::write(f, audio()).unwrap();
    }
    // A recent .part may still be downloading.
    let yesterday = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    let half = fs::File::options().write(true).open(&part).unwrap();
    half.set_modified(yesterday).unwrap();
    let s = json(&call("GET", "/api/storage", "", Some(KEY), false));
    assert_eq!(
        (
            s["locked_files"].as_u64(),
            s["freed_files"].as_u64(),
            s["part_files"].as_u64()
        ),
        (Some(2), Some(1), Some(1))
    );

    assert_eq!(call("POST", "/api/storage/clean", "{}", Some(KEY), true).status, 403);
    assert_eq!(browser("POST", "/api/storage/clean", "{}", true).status, 200);
    // Wait for the job to finish, so it doesn't hold the one job slot from the other tests.
    for _ in 0..100 {
        if json(&call("GET", "/api/status", "", Some(KEY), false))["busy"] == serde_json::Value::Null {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(
        !freed.exists() && !voucher.exists() && !part.exists(),
        "freed download, voucher and .part deleted"
    );
    assert!(locked.exists(), "a book not freed yet keeps its download");
}

#[test]
fn stats_and_failed_lists_need_a_login() {
    app();
    for path in ["/api/stats", "/api/failed"] {
        assert_eq!(call("GET", path, "", None, false).status, 401, "{path}");
    }
    let s = json(&call("GET", "/api/stats", "", Some(KEY), false));
    assert!(s["books"].is_u64() && s["podcasts"]["episodes"].is_u64(), "{s}");
    let f = json(&call("GET", "/api/failed", "", Some(KEY), false));
    assert!(f["failed"].is_array(), "{f}");
}

#[test]
fn backup_is_for_a_logged_in_browser_and_round_trips() {
    // A restore rewrites the diary, so these take turns.
    let _one = one_job();
    assert_eq!(call("GET", "/api/backup", "", Some(KEY), false).status, 403);
    browser(
        "PUT",
        "/api/position",
        r#"{"book":"Other/x.m4b","file":0,"seconds":42}"#,
        true,
    );
    let backup = browser("GET", "/api/backup", "", false);
    assert_eq!(backup.status, 200);
    let text = String::from_utf8(backup.body).unwrap();
    assert!(text.contains("bookworm-breakout backup") && text.contains("listen.json"));
    assert!(!text.contains("api_key"), "the server's own secrets stay behind");

    assert_eq!(call("POST", "/api/restore", &text, Some(KEY), true).status, 403);
    assert_eq!(browser("POST", "/api/restore", "not a backup", true).status, 400);
    let restored = browser("POST", "/api/restore", &text, true);
    assert_eq!(restored.status, 200);
    let lines = json(&restored)["lines"].to_string();
    assert!(
        lines.contains("listen.json") && !lines.contains("pick another"),
        "{lines}"
    );
    assert!(temp().join("config/before-restore.json").exists());
}

#[test]
fn claiming_stays_in_the_library_and_needs_a_book_on_the_shelf() {
    let claim = |folder: &str| {
        browser(
            "POST",
            "/api/claim",
            &format!(r#"{{"folder":"{folder}","asin":"{ASIN}"}}"#),
            true,
        )
    };
    assert_eq!(
        call(
            "POST",
            "/api/claim",
            r#"{"folder":"Author/Book","asin":"B00IIS32NI"}"#,
            Some(KEY),
            true
        )
        .status,
        403
    );
    assert_eq!(claim("../../etc").status, 400);
    assert_eq!(claim("Nowhere").status, 400);
    let answer = claim("Author/Book");
    assert_eq!(answer.status, 400, "nobody is signed in, so the shelf has no such book");
    let unclaimed = browser("GET", "/api/unclaimed", "", false);
    assert_eq!(unclaimed.status, 200);
    assert_eq!(
        json(&unclaimed)["folders"],
        serde_json::json!([]),
        "Author/Book has its ID"
    );
}

#[test]
fn listening_in_the_browser_fills_the_diary() {
    // A restore rewrites the diary, so these take turns.
    let _one = one_job();
    let spot = |seconds: f64| {
        browser(
            "PUT",
            "/api/position",
            &format!(r#"{{"book":"Author/Book/Book.m4b","file":0,"seconds":{seconds}}}"#),
            true,
        )
    };
    assert_eq!(spot(10.0).status, 200);
    assert_eq!(spot(10.5).status, 200);
    assert_eq!(spot(5000.0).status, 200, "a skip ahead is saved but not counted");
    let week = json(&browser("GET", "/api/week", "", false));
    assert_eq!(week["days"][6], 0.5, "{week}");
    assert_eq!(week["top"]["asin"], ASIN);
    assert_eq!(week["streak"], 1);
    assert!(
        week["today"].as_u64().unwrap() > 20_000,
        "the server's day number labels the bars"
    );
}

#[test]
fn a_forgotten_password_is_reset_and_the_rest_kept() {
    let _turn = one_job();
    app();
    let new = bookworm_arr::config::reset_password().unwrap();
    assert_eq!(new.len(), 16);
    let file = ServerFile::load().unwrap();
    assert!(file.password.as_ref().unwrap().verify(&new));
    assert_eq!(file.api_key, KEY, "the API key stays");
    let path = std::env::var("BOOKWORM_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap()
        .join("server.json");
    let good = fs::read_to_string(&path).unwrap();
    fs::write(&path, "{ not json").unwrap();
    assert!(
        bookworm_arr::config::reset_password().is_err(),
        "an unreadable file is left alone"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
    fs::write(&path, good).unwrap();
}

#[test]
fn a_wrong_paste_keeps_the_sign_in_going() {
    let _turn = one_job();
    let _audible = audible_folder();
    let start = browser("POST", "/api/signin/start", r#"{"country":"us"}"#, true);
    assert_eq!(start.status, 200);
    let finish = |address: &str| {
        let body = serde_json::json!({ "address": address }).to_string();
        browser("POST", "/api/signin/finish", &body, true).status
    };
    assert_eq!(finish("https://example.com/not-it"), 400);
    assert_eq!(
        finish("still not it"),
        400,
        "the sign-in in progress is still there, not 409 'start first'"
    );
}

#[test]
fn a_busy_bookworm_keeps_the_sign_in_going() {
    let _turn = one_job();
    let _audible = audible_folder();
    let start = browser("POST", "/api/signin/start", r#"{"country":"us"}"#, true);
    assert_eq!(start.status, 200);
    let finish = || {
        let body = r#"{"address":"https://www.amazon.com/ap/maplanding?openid.oa2.authorization_code=abc"}"#;
        let resp = browser("POST", "/api/signin/finish", body, true);
        (resp.status, json(&resp)["error"].as_str().unwrap().to_owned())
    };
    // The job is held throughout, so nothing goes to Amazon.
    app().jobs.claim("Grab").unwrap();
    let tries = [finish(), finish()];
    app().jobs.release();
    for (status, why) in tries {
        assert_eq!(status, 409);
        assert!(why.contains("busy"), "{why}");
    }
}

#[test]
fn a_watcher_round_waits_its_turn() {
    let _turn = one_job();
    let _audible = audible_folder();
    app().jobs.claim("Grab").unwrap();
    let done = bookworm_arr::watch::round(app());
    app().jobs.release();
    assert!(!done, "refused while a job runs, so the watcher tries again soon");
    assert!(
        bookworm_arr::watch::round(app()),
        "nobody is signed in: next try after a whole interval"
    );
}

#[test]
fn a_mark_saved_before_the_shelf_is_loaded_keeps_the_chapter_names() {
    use bookworm_breakout::shelf::{Book, marks};
    // A restore rewrites the marks, so these take turns.
    let _one = one_job();
    app();
    let asin = "B000000009";
    let mark = marks::Mark {
        fix: marks::Fix {
            chapters: vec!["Dedication".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    marks::save(asin, &mark).unwrap();
    let body = format!(r#"{{"asin":"{asin}","stars":4}}"#);
    assert_eq!(call("POST", "/api/marks", &body, Some(KEY), true).status, 200);
    let mut books = [Book {
        asin: asin.into(),
        ..Default::default()
    }];
    marks::attach(&mut books);
    assert_eq!(books[0].mark.stars, 4);
    assert_eq!(books[0].mark.fix.chapters, ["Dedication"]);
}

#[test]
fn marks_saved_at_the_same_time_are_all_kept() {
    use bookworm_breakout::shelf::{Book, marks};
    let _one = one_job();
    app();
    let asins: Vec<String> = (0..40).map(|n| format!("B1000000{n:02}")).collect();
    std::thread::scope(|scope| {
        for some in asins.chunks(5) {
            scope.spawn(move || {
                for asin in some {
                    let body = format!(r#"{{"asin":"{asin}","stars":5}}"#);
                    assert_eq!(call("POST", "/api/marks", &body, Some(KEY), true).status, 200);
                }
            });
        }
    });
    let mut books: Vec<Book> = asins
        .iter()
        .map(|asin| Book {
            asin: asin.clone(),
            ..Default::default()
        })
        .collect();
    marks::attach(&mut books);
    let kept = books.iter().filter(|b| b.mark.stars == 5).count();
    assert_eq!(kept, asins.len());
}

/// A pretend Audiobookshelf that answers one request and hands back its text.
fn listening() -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let heard = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
        }
        let _ =
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{\"libraries\":[]}");
        String::from_utf8_lossy(&request).into_owned()
    });
    (url, heard)
}

#[test]
fn the_audiobookshelf_token_goes_only_to_the_address_it_was_saved_for() {
    // A restore rewrites settings.json, so this takes turns with it.
    let _one = one_job();
    let s = json(&browser("GET", "/api/settings", "", false));
    let save = |url: &str, token: &str| {
        let body = serde_json::json!({
            "source": s["source"], "output": s["output"], "mp3": false, "split": false,
            "template": s["template"], "small_downloads": false, "watch": false, "hours": 6,
            "abs_url": url, "abs_token": token, "abs_library": "", "ntfy": "",
        });
        assert_eq!(
            call("POST", "/api/settings", &body.to_string(), Some(KEY), true).status,
            200
        );
        json(&call("GET", "/api/settings", "", Some(KEY), false))["abs_token_set"] == true
    };
    let libraries = |url: &str| {
        let body = serde_json::json!({ "url": url }).to_string();
        call("POST", "/api/abs/libraries", &body, Some(KEY), true).status
    };

    let (home, heard) = listening();
    assert!(save(&home, "abs-secret"));
    assert_eq!(
        libraries(&format!("{home}/")),
        200,
        "the saved address gets the saved token"
    );
    assert!(heard.join().unwrap().contains("Bearer abs-secret"));

    let (other, heard) = listening();
    let status = libraries(&other);
    let _ = std::net::TcpStream::connect(other.trim_start_matches("http://"));
    assert!(
        !heard.join().unwrap().contains("abs-secret"),
        "another address got the token"
    );
    assert_eq!(status, 400);

    assert!(save(&format!("{home}/"), ""), "the same address keeps its token");
    assert!(!save(&other, ""), "a new address must not inherit the token");
    save("", "");
}
