//! Turns a raw request into a checked [`Route`]. Pure, so it can be fuzzed: nothing here
//! touches the disk, the network or the shelf.
use crate::web::{self, Asset};
use bookworm_breakout::audible;
use serde::{Deserialize, de::DeserializeOwned};

pub const MAX_BODY: usize = 64 * 1024;
/// A backup carries the diary, marks and spots, so it may be bigger than any other request.
pub const MAX_RESTORE: usize = 8 << 20;
const MAX_TEXT: usize = 1024;

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Password {
    pub password: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct NewPassword {
    pub old: String,
    pub new: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct SignInStart {
    pub country: String,
    #[serde(default)]
    pub adding: bool,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct SignInFinish {
    pub address: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub index: usize,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Grab {
    pub asins: Vec<String>,
    #[serde(default)]
    pub convert: bool,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Glue {
    /// Paths under the audiobooks folder, in order.
    pub files: Vec<String>,
    /// The glued book's path under the audiobooks folder.
    pub name: String,
}

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct Fix {
    pub title: String,
    pub author: String,
    pub narrator: String,
    pub series: String,
    pub sequence: String,
    pub year: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub asin: String,
    #[serde(default)]
    pub stars: u8,
    #[serde(default)]
    pub hidden: bool,
    /// "sci-fi, re-read"
    #[serde(default)]
    pub tags: String,
    #[serde(default)]
    pub fix: Fix,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub source: String,
    pub output: String,
    pub mp3: bool,
    pub split: bool,
    pub template: String,
    pub small_downloads: bool,
    pub watch: bool,
    pub hours: u32,
    pub abs_url: String,
    /// Empty keeps the saved token, unless the address changes.
    #[serde(default)]
    pub abs_token: String,
    pub abs_library: String,
    pub ntfy: String,
    /// The second copy folder, inside the copies volume; empty for none.
    #[serde(default)]
    pub copy_to: String,
    /// Delete the locked download once its book is freed.
    #[serde(default)]
    pub delete_locked: bool,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Abs {
    pub url: String,
    #[serde(default)]
    pub token: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub book: String,
    pub file: usize,
    pub seconds: f64,
    /// The book's playback speed, kept with its spot.
    #[serde(default)]
    pub speed: Option<f64>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// A folder under the audiobooks folder.
    pub folder: String,
    pub asin: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct AudibleSpot {
    pub asin: String,
    pub seconds: f64,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Hook {
    Jellyfin,
    Plex,
    Webhook,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct HookTest {
    pub hook: Hook,
}

/// A secret left out (`null`) keeps the saved one; an empty one forgets it.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct HookSettings {
    pub jellyfin_url: String,
    #[serde(default)]
    pub jellyfin_key: Option<String>,
    pub plex_url: String,
    #[serde(default)]
    pub plex_token: Option<String>,
    #[serde(default)]
    pub webhook: Option<String>,
}

#[derive(Debug)]
pub enum Route {
    Asset(&'static Asset),
    /// The base address without its slash: send the browser to the page.
    ToPage,
    Health,
    State,
    Books {
        show: usize,
        sort: usize,
        find: String,
    },
    Status {
        since: u64,
    },
    Settings,
    Accounts,
    ApiKey,
    Cover(String),
    Export {
        html: bool,
    },
    BookmarksCsv,
    NotesMd,
    Files,
    /// Space the locked downloads and leftover `.part` files take.
    Storage,
    Stats,
    /// The last seven days from the listening diary.
    Week,
    /// Checks every freed book on disk, as a job.
    Verify,
    /// The last check's findings.
    Verified,
    /// Asks the catalog for series gaps, as a job.
    FindGaps,
    /// The last gaps found.
    Gaps,
    /// Freed folders with no ASIN, and the books they might be.
    Unclaimed,
    Claim(Claim),
    /// Settings, marks, ledgers, the diary and the player's spots as one download.
    Backup,
    /// A backup's text.
    Restore(String),
    Failed,
    RetryFailed,
    /// Deletes the locked downloads of freed books and the leftover `.part` files.
    CleanStorage,
    Listen,
    /// A path under the output folder.
    Audio(String),
    Positions,
    SavePosition(Position),
    /// Audible's last-heard spot for an ASIN.
    AudiblePosition(String),
    PushPosition(AudibleSpot),
    Setup(Password),
    Login(Password),
    Logout,
    NewApiKey,
    ChangePassword(NewPassword),
    SignInStart(SignInStart),
    SignInFinish(SignInFinish),
    DropAccount(Index),
    /// Moves the whole sign-in folder aside, as the window's "Switch account" does.
    SignOutMain,
    /// Deletes audible-cli's plain `audible.json` left next to a sealed sign-in.
    DropPlainCopy,
    Version,
    Refresh,
    Grab(Grab),
    GrabNew,
    Glue(Glue),
    Bookmarks,
    Mark(Mark),
    SaveSettings(Settings),
    AbsLibraries(Abs),
    Cancel,
    CheckNow,
    Hooks,
    SaveHooks(HookSettings),
    TestHook(HookTest),
}

impl Route {
    /// Reachable without logging in.
    pub fn public(&self) -> bool {
        matches!(
            self,
            Route::Asset(_) | Route::ToPage | Route::Health | Route::State | Route::Setup(_) | Route::Login(_)
        )
    }
}

pub type Refusal = (u16, String);

fn refuse(status: u16, why: impl Into<String>) -> Refusal {
    (status, why.into())
}

/// `%41+b` as `A b`. Bad escapes stay as they are.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => match text
                .get(i + 1..i + 3)
                .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                Some(b) => {
                    out.push(b);
                    i += 2;
                }
                None => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| decode(v))
}

/// The session token from a `Cookie` header.
pub fn cookie(header: &str) -> Option<&str> {
    header
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(name, _)| *name == crate::auth::COOKIE)
        .map(|(_, v)| v)
        .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn body<T: DeserializeOwned>(raw: &[u8]) -> Result<T, Refusal> {
    serde_json::from_slice(raw).map_err(|e| refuse(400, format!("That doesn't look right: {e}")))
}

fn short(text: &str, what: &str) -> Result<(), Refusal> {
    if text.len() > MAX_TEXT || text.chars().any(char::is_control) {
        return Err(refuse(400, format!("{what} is too long or has odd characters")));
    }
    Ok(())
}

fn asin(text: &str) -> Result<(), Refusal> {
    audible::check_asin(text).map_err(|e| refuse(400, e))
}

/// Checks the payloads that the handlers would otherwise trust.
fn validate(route: &Route) -> Result<(), Refusal> {
    match route {
        Route::Setup(p) | Route::Login(p) => short(&p.password, "The password")?,
        Route::ChangePassword(p) => {
            short(&p.old, "The password")?;
            short(&p.new, "The password")?;
        }
        Route::SignInStart(s) if !audible::LOCALES.iter().any(|l| l.country == s.country) => {
            return Err(refuse(400, "That store doesn't exist"));
        }
        Route::SignInFinish(s) if s.address.len() > 16 * 1024 => return Err(refuse(400, "That address is huge")),
        Route::Grab(g) => {
            if g.asins.is_empty() || g.asins.len() > 5000 {
                return Err(refuse(400, "Pick some books first"));
            }
            g.asins.iter().try_for_each(|a| asin(a))?;
        }
        Route::Glue(g) => {
            if g.files.len() < 2 || g.files.len() > 200 {
                return Err(refuse(400, "Glue needs at least two books"));
            }
            g.files
                .iter()
                .chain([&g.name])
                .try_for_each(|f| short(f, "A file name"))?;
        }
        Route::Mark(m) => {
            asin(&m.asin)?;
            if m.stars > 5 {
                return Err(refuse(400, "Five stars is the most"));
            }
            let f = &m.fix;
            [
                &m.tags,
                &f.title,
                &f.author,
                &f.narrator,
                &f.series,
                &f.sequence,
                &f.year,
            ]
            .into_iter()
            .try_for_each(|t| short(t, "A detail"))?;
        }
        Route::SaveSettings(s) => {
            if !(1..=168).contains(&s.hours) {
                return Err(refuse(400, "Check every 1 to 168 hours"));
            }
            [
                &s.source,
                &s.output,
                &s.template,
                &s.abs_url,
                &s.abs_token,
                &s.abs_library,
                &s.ntfy,
            ]
            .into_iter()
            .try_for_each(|t| short(t, "A setting"))?;
        }
        Route::AbsLibraries(a) => {
            short(&a.url, "The address")?;
            short(&a.token, "The token")?;
        }
        Route::Audio(path) => short(path, "The file name")?,
        Route::SaveHooks(h) => {
            let secrets = [&h.jellyfin_key, &h.plex_token, &h.webhook];
            [&h.jellyfin_url, &h.plex_url]
                .into_iter()
                .chain(secrets.into_iter().flatten())
                .try_for_each(|t| short(t, "A hook setting"))?;
            [&h.jellyfin_url, &h.plex_url]
                .into_iter()
                .chain(h.webhook.as_ref())
                .try_for_each(|u| crate::hooks::check_url(u.trim()).map_err(|e| refuse(400, e)))?;
        }
        Route::SavePosition(p) => {
            short(&p.book, "The book")?;
            if p.book.is_empty()
                || p.file >= 10_000
                || !(0.0..1e7).contains(&p.seconds)
                || p.speed.is_some_and(|s| !(0.5..=3.0).contains(&s))
            {
                return Err(refuse(400, "That spot doesn't look right"));
            }
        }
        Route::AudiblePosition(a) => asin(a)?,
        Route::Claim(c) => {
            short(&c.folder, "The folder")?;
            asin(&c.asin)?;
        }
        Route::PushPosition(p) => {
            asin(&p.asin)?;
            if !(0.0..1e7).contains(&p.seconds) {
                return Err(refuse(400, "That spot doesn't look right"));
            }
        }
        _ => {}
    }
    Ok(())
}

/// The most a request to `url` may send: a restore may send a backup, anything else little.
pub fn max_body(base: &str, url: &str) -> usize {
    match split(base, url) {
        Some((path, _)) if path == "/api/restore" => MAX_RESTORE,
        _ => MAX_BODY,
    }
}

/// Strips the base and the query: `/bookworm/api/books?x` gives `("/api/books", "x")`.
pub fn split(base: &str, url: &str) -> Option<(String, String)> {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let rest = path.strip_prefix(base)?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    Some((rest.to_owned(), query.to_owned()))
}

pub fn parse(base: &str, method: &str, url: &str, raw: &[u8]) -> Result<Route, Refusal> {
    let not_found = || refuse(404, "Nothing here but dust bunnies.");
    let (path, query) = split(base, url).ok_or_else(not_found)?;
    if raw.len() > max_body(base, url) {
        return Err(refuse(413, "That's more than a bookworm can chew"));
    }
    let number = |key: &str| {
        query_value(&query, key)
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let route = match (method, path.as_str()) {
        ("GET", "") => Route::ToPage,
        ("GET", "/api/health") => Route::Health,
        ("GET", "/api/state") => Route::State,
        ("GET", "/api/books") => Route::Books {
            show: number("show") as usize,
            sort: number("sort") as usize,
            find: query_value(&query, "q").unwrap_or_default().chars().take(200).collect(),
        },
        ("GET", "/api/status") => Route::Status { since: number("since") },
        ("GET", "/api/settings") => Route::Settings,
        ("GET", "/api/accounts") => Route::Accounts,
        ("GET", "/api/version") => Route::Version,
        ("GET", "/api/hooks") => Route::Hooks,
        ("GET", "/api/apikey") => Route::ApiKey,
        ("GET", "/api/export.csv") => Route::Export { html: false },
        ("GET", "/api/export.html") => Route::Export { html: true },
        ("GET", "/api/bookmarks.csv") => Route::BookmarksCsv,
        ("GET", "/api/notes.md") => Route::NotesMd,
        ("GET", "/api/files") => Route::Files,
        ("GET", "/api/storage") => Route::Storage,
        ("GET", "/api/stats") => Route::Stats,
        ("GET", "/api/failed") => Route::Failed,
        ("GET", "/api/week") => Route::Week,
        ("GET", "/api/verify") => Route::Verified,
        ("GET", "/api/gaps") => Route::Gaps,
        ("GET", "/api/unclaimed") => Route::Unclaimed,
        ("GET", "/api/backup") => Route::Backup,
        ("GET", "/api/listen") => Route::Listen,
        ("GET", "/api/audio") => Route::Audio(query_value(&query, "f").unwrap_or_default()),
        ("GET", "/api/position") => Route::Positions,
        ("PUT", "/api/position") => Route::SavePosition(body(raw)?),
        ("GET", "/api/audible/position") => Route::AudiblePosition(query_value(&query, "asin").unwrap_or_default()),
        ("PUT", "/api/audible/position") => Route::PushPosition(body(raw)?),
        ("GET", p) if p.starts_with("/api/cover/") => {
            let id = &p["/api/cover/".len()..];
            asin(id)?;
            Route::Cover(id.to_owned())
        }
        ("GET", p) => Route::Asset(web::asset(p).ok_or_else(not_found)?),
        ("POST", "/api/setup") => Route::Setup(body(raw)?),
        ("POST", "/api/login") => Route::Login(body(raw)?),
        ("POST", "/api/logout") => Route::Logout,
        ("POST", "/api/apikey") => Route::NewApiKey,
        ("POST", "/api/password") => Route::ChangePassword(body(raw)?),
        ("POST", "/api/signin/start") => Route::SignInStart(body(raw)?),
        ("POST", "/api/signin/finish") => Route::SignInFinish(body(raw)?),
        ("POST", "/api/accounts/drop") => Route::DropAccount(body(raw)?),
        ("POST", "/api/accounts/sign-out") => Route::SignOutMain,
        ("POST", "/api/accounts/drop-plain") => Route::DropPlainCopy,
        ("POST", "/api/refresh") => Route::Refresh,
        ("POST", "/api/grab") => Route::Grab(body(raw)?),
        ("POST", "/api/grab-new") => Route::GrabNew,
        ("POST", "/api/retry-failed") => Route::RetryFailed,
        ("POST", "/api/verify") => Route::Verify,
        ("POST", "/api/gaps") => Route::FindGaps,
        ("POST", "/api/claim") => Route::Claim(body(raw)?),
        ("POST", "/api/restore") => Route::Restore(
            String::from_utf8(raw.to_vec()).map_err(|_| refuse(400, "That isn't a Bookworm Breakout backup"))?,
        ),
        ("POST", "/api/glue") => Route::Glue(body(raw)?),
        ("POST", "/api/bookmarks") => Route::Bookmarks,
        ("POST", "/api/marks") => Route::Mark(body(raw)?),
        ("POST", "/api/settings") => Route::SaveSettings(body(raw)?),
        ("POST", "/api/abs/libraries") => Route::AbsLibraries(body(raw)?),
        ("POST", "/api/cancel") => Route::Cancel,
        ("POST", "/api/check") => Route::CheckNow,
        ("POST", "/api/storage/clean") => Route::CleanStorage,
        ("POST", "/api/hooks") => Route::SaveHooks(body(raw)?),
        ("POST", "/api/hooks/test") => Route::TestHook(body(raw)?),
        ("POST", _) => return Err(not_found()),
        _ => return Err(refuse(405, "GET or POST only")),
    };
    validate(&route)?;
    Ok(route)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_under_a_base() {
        assert!(matches!(parse("/bw", "GET", "/bw/api/health", b""), Ok(Route::Health)));
        assert!(matches!(parse("/bw", "GET", "/bw", b""), Ok(Route::ToPage)));
        assert!(matches!(parse("/bw", "GET", "/bw/", b""), Ok(Route::Asset(_))));
        assert_eq!(parse("/bw", "GET", "/api/health", b"").unwrap_err().0, 404);
        assert_eq!(parse("/bw", "GET", "/bwx/api/health", b"").unwrap_err().0, 404);
        assert!(matches!(
            parse("", "GET", "/api/status?since=7", b""),
            Ok(Route::Status { since: 7 })
        ));
    }

    #[test]
    fn state_changes_are_post_only() {
        assert_eq!(parse("", "GET", "/api/grab-new", b"").unwrap_err().0, 404);
        assert_eq!(parse("", "DELETE", "/api/grab-new", b"").unwrap_err().0, 405);
        assert!(matches!(parse("", "POST", "/api/grab-new", b""), Ok(Route::GrabNew)));
        assert_eq!(parse("", "PUT", "/api/grab-new", b"").unwrap_err().0, 405);
        let spot = br#"{"book":"A/b.m4b","file":0,"seconds":3.5}"#;
        assert!(matches!(
            parse("", "PUT", "/api/position", spot),
            Ok(Route::SavePosition(_))
        ));
        assert_eq!(parse("", "POST", "/api/position", spot).unwrap_err().0, 404);
        assert!(matches!(
            parse("", "GET", "/api/audio?f=A%2Fb.m4b", b""),
            Ok(Route::Audio(p)) if p == "A/b.m4b"
        ));
        assert!(!parse("", "GET", "/api/audio?f=x", b"").unwrap().public());
    }

    #[test]
    fn payloads_are_checked() {
        let grab = |b: &str| parse("", "POST", "/api/grab", b.as_bytes());
        assert!(grab(r#"{"asins":["B00IIS32NI"],"convert":true}"#).is_ok());
        assert!(grab(r#"{"asins":["../../etc"]}"#).is_err());
        assert!(grab(r#"{"asins":[]}"#).is_err());
        assert!(grab(r#"{"asins":["B00IIS32NI"],"sneaky":1}"#).is_err());
        assert!(parse("", "GET", "/api/cover/..%2Fx", b"").is_err());
        assert!(parse("", "POST", "/api/marks", br#"{"asin":"B00IIS32NI","stars":9}"#).is_err());
        assert!(parse("", "POST", "/api/signin/start", br#"{"country":"xx"}"#).is_err());
        assert!(parse("", "POST", "/api/signin/start", br#"{"country":"uk"}"#).is_ok());
        let big = vec![b' '; MAX_BODY + 1];
        assert_eq!(parse("", "POST", "/api/login", &big).unwrap_err().0, 413);
    }

    #[test]
    fn audible_spots_need_a_real_asin() {
        let get = |q: &str| parse("", "GET", &format!("/api/audible/position?asin={q}"), b"");
        assert!(matches!(get("B00IIS32NI"), Ok(Route::AudiblePosition(a)) if a == "B00IIS32NI"));
        for bad in [
            "",
            "B00IIS32N",
            "B00IIS32NI1",
            "B00IIS32N%2F",
            "..%2F..%2Fetc",
            "B00IIS32N%C3%A9",
        ] {
            assert_eq!(get(bad).unwrap_err().0, 400, "{bad}");
        }
        let put = |b: &str| parse("", "PUT", "/api/audible/position", b.as_bytes());
        assert!(matches!(
            put(r#"{"asin":"B00IIS32NI","seconds":61.5}"#),
            Ok(Route::PushPosition(_))
        ));
        assert!(put(r#"{"asin":"B00IIS32NI","seconds":-1}"#).is_err());
        assert!(put(r#"{"asin":"nope","seconds":1}"#).is_err());
        assert!(put(r#"{"asin":"B00IIS32NI","seconds":1,"x":0}"#).is_err());
        assert_eq!(parse("", "POST", "/api/audible/position", b"{}").unwrap_err().0, 404);
    }

    #[test]
    fn hook_settings_are_checked() {
        let save = |b: &str| parse("", "POST", "/api/hooks", b.as_bytes());
        assert!(save(r#"{"jellyfin_url":"http://jf:8096","plex_url":"","webhook":"https://h.example/x"}"#).is_ok());
        assert!(save(r#"{"jellyfin_url":"file:///etc","plex_url":""}"#).is_err());
        assert!(save(r#"{"jellyfin_url":"","plex_url":"","webhook":"gopher://x"}"#).is_err());
        assert!(save(r#"{"jellyfin_url":"","plex_url":"","jellyfin_key":"a\u0000b"}"#).is_err());
        assert!(save(r#"{"jellyfin_url":"","plex_url":"","extra":1}"#).is_err());
        let test = |b: &str| parse("", "POST", "/api/hooks/test", b.as_bytes());
        assert!(matches!(
            test(r#"{"hook":"plex"}"#),
            Ok(Route::TestHook(HookTest { hook: Hook::Plex }))
        ));
        assert!(test(r#"{"hook":"ntfy"}"#).is_err());
    }

    #[test]
    fn query_and_cookie_parsing() {
        assert_eq!(decode("a%20b+c%zz%4"), "a b c%zz%4");
        assert_eq!(query_value("q=Neal%20S&show=2", "q").as_deref(), Some("Neal S"));
        let token = "a".repeat(64);
        let header = format!("other=1; {}={token}", crate::auth::COOKIE);
        assert_eq!(cookie(&header), Some(token.as_str()));
        assert_eq!(cookie(&format!("{}=short", crate::auth::COOKIE)), None);
    }

    #[test]
    fn public_routes_are_few() {
        assert!(parse("", "GET", "/api/health", b"").unwrap().public());
        assert!(!parse("", "GET", "/api/books", b"").unwrap().public());
        assert!(!parse("", "POST", "/api/refresh", b"").unwrap().public());
    }
}
