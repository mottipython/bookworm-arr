//! The player's routes run end to end against a throwaway config folder and library.
use bookworm_arr::{
    api::{App, Caller},
    config::{Env, ServerFile},
    proxy::Trusted,
    route,
    web::Resp,
};
use std::{
    fs,
    io::Read,
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

const KEY: &str = "test-key";

fn temp() -> PathBuf {
    std::env::temp_dir().join(format!("bookworm-arr-listen-{}", std::process::id()))
}

fn app() -> &'static Arc<App> {
    static APP: OnceLock<Arc<App>> = OnceLock::new();
    APP.get_or_init(|| {
        let root = temp();
        let _ = fs::remove_dir_all(&root);
        let books = root.join("audiobooks");
        fs::create_dir_all(books.join("Author/Book/chapters-mp3")).unwrap();
        fs::write(books.join("Author/Book/chapters-mp3/001 - One.mp3"), b"first").unwrap();
        fs::write(books.join("Author/Book/chapters-mp3/002 - Two.mp3"), b"second").unwrap();
        fs::create_dir_all(books.join("Other/Single")).unwrap();
        fs::write(books.join("Other/Single/Single.m4b"), b"0123456789").unwrap();
        fs::write(books.join("Other/Single/notes.txt"), b"not audio").unwrap();
        let opf = |asin: &str| {
            bookworm_breakout::opf(&bookworm_breakout::Meta {
                asin: asin.into(),
                ..Default::default()
            })
        };
        fs::write(books.join("Other/Single/metadata.opf"), opf("B000000001")).unwrap();
        // Two books in one folder: its one metadata.opf can't say which file it means.
        fs::create_dir_all(books.join("Shared")).unwrap();
        fs::write(books.join("Shared/One.m4b"), b"one").unwrap();
        fs::write(books.join("Shared/Two.m4b"), b"two").unwrap();
        fs::write(books.join("Shared/metadata.opf"), opf("B000000002")).unwrap();
        fs::write(root.join("secret.mp3"), b"outside").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("secret.mp3"), books.join("Other/escape.mp3")).unwrap();
        // SAFETY: set once, before any thread reads the environment.
        unsafe { std::env::set_var("BOOKWORM_CONFIG_DIR", root.join("config")) };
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

fn call(method: &str, url: &str, body: &str, key: Option<&str>, csrf: bool, range: Option<&str>) -> Resp {
    let who = Caller {
        ip: IpAddr::from([127, 0, 0, 1]),
        token: None,
        api_key: key.map(String::from),
        csrf: csrf.then(|| "1".into()),
        writes: method != "GET",
        range: range.map(String::from),
    };
    match route::parse("", method, url, body.as_bytes()) {
        Ok(r) => app().handle(r, &who),
        Err((status, why)) => Resp::error(status, why),
    }
}

fn get(url: &str, range: Option<&str>) -> Resp {
    call("GET", url, "", Some(KEY), false, range)
}

fn header<'a>(resp: &'a Resp, name: &str) -> Option<&'a str> {
    resp.headers.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
}

fn streamed(resp: Resp) -> Vec<u8> {
    let (mut reader, len) = resp.stream.expect("a stream");
    let mut out = Vec::new();
    reader.read_to_end(&mut out).unwrap();
    assert_eq!(out.len() as u64, len);
    out
}

#[test]
fn login_is_required() {
    for url in ["/api/listen", "/api/position", "/api/audio?f=Other/Single/Single.m4b"] {
        assert_eq!(call("GET", url, "", None, false, None).status, 401, "{url}");
        assert_eq!(call("GET", url, "", Some("wrong"), false, None).status, 401, "{url}");
    }
    let spot = r#"{"book":"x","file":0,"seconds":1.5}"#;
    assert_eq!(call("PUT", "/api/position", spot, None, true, None).status, 401);
    assert_eq!(call("PUT", "/api/position", spot, Some(KEY), false, None).status, 403);
}

#[test]
fn lists_freed_books() {
    let resp = get("/api/listen", None);
    assert_eq!(resp.status, 200);
    let data: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
    let books = data["books"].as_array().unwrap();
    assert_eq!(books.len(), 4, "{books:?}");
    assert_eq!(books[0]["title"], "Book");
    assert_eq!(books[0]["author"], "Author");
    assert_eq!(books[0]["files"][1]["path"], "Author/Book/chapters-mp3/002 - Two.mp3");
    assert_eq!(books[1]["id"], "Other/Single/Single.m4b");
    assert_eq!(books[1]["asin"], "B000000001");
    assert_eq!(books[2]["id"], "Shared/One.m4b");
    assert!(
        books[2]["asin"].is_null() && books[3]["asin"].is_null(),
        "a shared folder's ID belongs to no one file"
    );
}

#[test]
fn streams_whole_files_and_ranges() {
    let url = "/api/audio?f=Other%2FSingle%2FSingle.m4b";
    let whole = get(url, None);
    assert_eq!((whole.status, whole.mime), (200, "audio/mp4"));
    assert_eq!(header(&whole, "Accept-Ranges"), Some("bytes"));
    assert_eq!(streamed(whole), b"0123456789");

    let part = get(url, Some("bytes=2-4"));
    assert_eq!(part.status, 206);
    assert_eq!(header(&part, "Content-Range"), Some("bytes 2-4/10"));
    assert_eq!(streamed(part), b"234");

    let tail = get(url, Some("bytes=-3"));
    assert_eq!(header(&tail, "Content-Range"), Some("bytes 7-9/10"));
    assert_eq!(streamed(tail), b"789");

    let open = get(url, Some("bytes=8-"));
    assert_eq!(streamed(open), b"89");

    for bad in ["bytes=10-", "bytes=5-2", "bytes=x"] {
        let resp = get(url, Some(bad));
        assert_eq!(resp.status, 416, "{bad}");
        assert_eq!(header(&resp, "Content-Range"), Some("bytes */10"));
    }
}

#[test]
fn files_outside_the_library_are_refused() {
    let secret = temp().join("secret.mp3");
    for path in [
        "../secret.mp3".to_owned(),
        "Other/../../secret.mp3".to_owned(),
        "%2E%2E/secret.mp3".to_owned(),
        secret.display().to_string(),
        "/etc/passwd".to_owned(),
        "Other/escape.mp3".to_owned(),
        "Other/Single/notes.txt".to_owned(),
        "Other/Single".to_owned(),
        "nope.mp3".to_owned(),
        String::new(),
    ] {
        let resp = get(&format!("/api/audio?f={path}"), None);
        assert_eq!(resp.status, 404, "{path}");
        assert!(resp.stream.is_none());
    }
}

#[test]
fn remembers_where_a_book_was_left() {
    let put = |body: &str| call("PUT", "/api/position", body, Some(KEY), true, None).status;
    assert_eq!(
        put(r#"{"book":"Author/Book/chapters-mp3","file":1,"seconds":42.5}"#),
        200
    );
    assert_eq!(put(r#"{"book":"x","file":0,"seconds":-1}"#), 400);
    assert_eq!(put(r#"{"book":"","file":0,"seconds":1}"#), 400);
    assert_eq!(put(r#"{"book":"x","file":0,"seconds":1,"extra":2}"#), 400);
    let data: serde_json::Value = serde_json::from_slice(&get("/api/position", None).body).unwrap();
    let spot = &data["Author/Book/chapters-mp3"];
    assert_eq!((spot["file"].as_u64(), spot["seconds"].as_f64()), (Some(1), Some(42.5)));
    let saved = fs::read_to_string(temp().join("config/listen.json")).unwrap();
    assert!(saved.contains("Author/Book/chapters-mp3"));
}
