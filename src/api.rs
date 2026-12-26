//! What each route does. The checks that need no state live in `route`; the ones that need the
//! password, sessions or folders live here.
use crate::{
    auth::{self, Hash, Limiter, Sessions},
    config::{self, Env, ServerFile},
    jobs::{Jobs, tidy},
    listen::{self, Span, Spots},
    route::{self, Route},
    updates::{self, Updates},
    watch::Wake,
    web::Resp,
};
use bookworm_breakout::{
    Options, audible, clean, platform,
    shelf::{self, Book, Report, Show, Sort, export, marks},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom},
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
        mpsc::Sender,
    },
    thread,
    time::Instant,
};

/// Who is asking, as far as the headers tell.
pub struct Caller {
    pub ip: IpAddr,
    pub token: Option<String>,
    pub api_key: Option<String>,
    /// The value of the CSRF header.
    pub csrf: Option<String>,
    /// Anything but a GET, so it needs the CSRF header.
    pub writes: bool,
    pub range: Option<String>,
}

#[derive(PartialEq)]
enum Access {
    Nobody,
    Session,
    Key,
}

pub struct App {
    pub env: Env,
    file: Mutex<ServerFile>,
    sessions: Sessions,
    limiter: Limiter,
    pub jobs: Jobs,
    books: Mutex<Vec<Book>>,
    pending: Mutex<Option<(audible::Pending, bool)>>,
    /// The last collection: the spreadsheet and the Markdown.
    bookmarks: Mutex<Option<(String, String)>>,
    /// The last self-check, for the status bar.
    pub check: Mutex<Value>,
    pub wake: Mutex<Option<Sender<Wake>>>,
    spots: Spots,
    /// Audible calls running for the player, so they can't tie up every worker.
    asking: AtomicUsize,
    updates: Updates,
    update_check: bool,
    /// The last "Check my freed books" findings.
    verified: Mutex<Option<Value>>,
    /// The last series gaps found.
    gaps: Mutex<Option<Value>>,
    /// Each player book's last saved spot and when, so the diary counts only time heard.
    heard: Mutex<HashMap<String, (Instant, usize, f64)>>,
}

/// A backup from the web app also carries the player's spots; its own password, key and hook
/// secrets stay behind.
const BACKUP_EXTRA: [&str; 1] = ["listen.json"];

/// At most this many player calls to Audible at once; the rest are told to wait.
const MAX_ASKING: usize = 2;

/// Gives back an Audible slot even if the call panics.
struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Releases the worker even if the job panics.
struct Release(Arc<App>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.reflag();
        self.0.jobs.release();
    }
}

fn book_json(b: &Book) -> Value {
    let (m, a, f) = (&b.meta, &b.audible, &b.mark.fix);
    json!({
        "asin": b.asin, "title": m.title, "author": m.author, "narrator": m.narrator,
        "series": m.series, "sequence": m.sequence, "year": m.year, "description": m.description,
        "minutes": b.minutes, "added": b.added, "percent": b.percent, "finished": b.finished,
        "downloaded": b.downloaded, "freed": b.freed, "wished": b.wished, "details": b.details(),
        "cover": b.cover_url.starts_with("https://"),
        "stars": b.mark.stars, "hidden": b.mark.hidden, "tags": b.mark.tags,
        "fix": {"title": f.title, "author": f.author, "narrator": f.narrator, "series": f.series, "sequence": f.sequence, "year": f.year},
        "audible": {"title": a.title, "author": a.author, "narrator": a.narrator, "series": a.series, "sequence": a.sequence, "year": a.year},
    })
}

/// Whether two addresses are one server, which may then get the token saved for it.
fn same_server(a: &str, b: &str) -> bool {
    let plain = |url: &str| url.trim().trim_end_matches('/').to_owned();
    plain(a) == plain(b)
}

fn web_address(url: &str) -> bool {
    url.is_empty() || url.starts_with("http://") || url.starts_with("https://")
}

impl App {
    pub fn new(env: Env) -> Result<Self, String> {
        let mut file = ServerFile::load()?;
        if file.api_key.is_empty() {
            file.api_key = auth::random_hex(32);
            file.save()?;
        }
        Ok(Self {
            env,
            file: Mutex::new(file),
            sessions: Sessions::default(),
            limiter: Limiter::default(),
            jobs: Jobs::default(),
            books: Mutex::default(),
            pending: Mutex::default(),
            bookmarks: Mutex::default(),
            check: Mutex::new(Value::Null),
            wake: Mutex::default(),
            spots: Spots::default(),
            asking: AtomicUsize::new(0),
            updates: Updates::default(),
            update_check: !updates::disabled(),
            verified: Mutex::default(),
            gaps: Mutex::default(),
            heard: Mutex::default(),
        })
    }

    pub fn ntfy(&self) -> String {
        lock(&self.file).ntfy.clone()
    }

    fn cookie(&self, token: &str, max_age: u64) -> String {
        let path = if self.env.base.is_empty() { "/" } else { &self.env.base };
        let secure = if self.env.secure_cookies { "; Secure" } else { "" };
        format!(
            "{}={token}; Path={path}; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}",
            auth::COOKIE
        )
    }

    fn logged_in(&self) -> Resp {
        let token = self.sessions.create();
        Resp::ok(json!({"ok": true})).with("Set-Cookie", self.cookie(&token, auth::LIFETIME.as_secs()))
    }

    fn access(&self, who: &Caller) -> Access {
        if who.token.as_deref().is_some_and(|t| self.sessions.check(t)) {
            Access::Session
        } else if who
            .api_key
            .as_deref()
            .is_some_and(|k| auth::key_matches(k, &lock(&self.file).api_key))
        {
            Access::Key
        } else {
            Access::Nobody
        }
    }

    pub fn handle(self: &Arc<Self>, route: Route, who: &Caller) -> Resp {
        let access = self.access(who);
        if !route.public() && access == Access::Nobody {
            return Resp::error(401, "Who goes there? Log in first.");
        }
        if who.writes && !auth::csrf_ok(who.csrf.as_deref()) {
            return Resp::error(403, format!("Missing the {} header.", auth::CSRF_HEADER));
        }
        let session_only = matches!(
            route,
            Route::ApiKey
                | Route::NewApiKey
                | Route::ChangePassword(_)
                | Route::SignOutMain
                | Route::DropPlainCopy
                | Route::SaveHooks(_)
                | Route::TestHook(_)
                | Route::CleanStorage
                | Route::Claim(_)
                | Route::Backup
                | Route::Restore(_)
        );
        if session_only && access != Access::Session {
            return Resp::error(403, "Only a logged-in browser can do that, not the API key.");
        }
        match route {
            Route::Asset(a) => Resp::bytes(a.mime, a.body.to_vec()),
            Route::ToPage => Resp {
                status: 308,
                ..Resp::bytes("text/plain", Vec::new())
            }
            .with("Location", format!("{}/", self.env.base)),
            Route::Health => Resp::ok(json!({"ok": true})),
            Route::State => Resp::ok(json!({
                "needs_password": lock(&self.file).password.is_none(),
                "logged_in": access == Access::Session,
            })),
            Route::Setup(p) => self.setup(&p.password),
            Route::Login(p) => self.login(who.ip, &p.password),
            Route::Logout => {
                if let Some(t) = &who.token {
                    self.sessions.end(t);
                }
                Resp::ok(json!({"ok": true})).with("Set-Cookie", self.cookie("", 0))
            }
            Route::ApiKey => Resp::ok(json!({"key": lock(&self.file).api_key})),
            Route::NewApiKey => self.new_api_key(),
            Route::ChangePassword(p) => self.change_password(who.ip, &p.old, &p.new),
            Route::Books { show, sort, find } => self.books(show, sort, &find),
            Route::Status { since } => self.status(since),
            Route::Settings => self.settings(),
            Route::SaveSettings(s) => self.save_settings(s),
            Route::Accounts => accounts(),
            Route::SignInStart(s) => self.sign_in_start(&s.country, s.adding),
            Route::SignInFinish(s) => self.sign_in_finish(s.address),
            Route::DropAccount(i) => drop_account(i.index),
            Route::SignOutMain => self.sign_out_main(),
            Route::DropPlainCopy => drop_plain_copy(),
            Route::Version => self.version(),
            Route::Refresh => self.start("Peeking at your shelf", |app| app.load()),
            Route::Grab(g) => self.grab(g.asins, g.convert),
            Route::GrabNew => self.start("Grabbing the new stuff", |app| {
                let line = app.round();
                app.jobs.say(line);
            }),
            Route::Glue(g) => self.glue(&g.files, &g.name),
            Route::Bookmarks => self.start("Collecting bookmarks", |app| app.collect_bookmarks()),
            Route::BookmarksCsv => match lock(&self.bookmarks).clone() {
                Some((csv, _)) => Resp::download("text/csv; charset=utf-8", "my-bookmarks.csv", csv),
                None => Resp::error(404, "No bookmarks collected yet. Collect them first."),
            },
            Route::NotesMd => match lock(&self.bookmarks).clone() {
                Some((_, md)) => Resp::download("text/markdown; charset=utf-8", "my-notes.md", md),
                None => Resp::error(404, "No notes collected yet. Collect them first."),
            },
            Route::Export { html } => self.export(html),
            Route::Mark(m) => self.mark(m),
            Route::AbsLibraries(a) => self.abs_libraries(a),
            Route::Cancel => {
                self.jobs.cancel();
                Resp::ok(json!({"ok": true}))
            }
            Route::CheckNow => {
                let app = Arc::clone(self);
                thread::spawn(move || crate::watch::self_check(&app));
                Resp::ok(json!({"ok": true}))
            }
            Route::Hooks => Resp::ok(lock(&self.file).hooks.public()),
            Route::SaveHooks(h) => self.save_hooks(h),
            Route::TestHook(t) => self.test_hook(t.hook),
            Route::Cover(asin) => self.cover(&asin),
            Route::Files => self.files(),
            Route::Storage => self.storage(),
            Route::Stats => Resp::ok(json!(shelf::stats::stats(&lock(&self.books)))),
            Route::Failed => self.failed(),
            Route::Week => self.week(),
            Route::Verify => self.start("Checking your freed books", |app| app.verify()),
            Route::Verified => Resp::ok(json!({ "problems": lock(&self.verified).clone() })),
            Route::FindGaps => self.start("Looking for series gaps", |app| app.find_gaps()),
            Route::Gaps => Resp::ok(json!({ "gaps": lock(&self.gaps).clone() })),
            Route::Unclaimed => self.unclaimed(),
            Route::Claim(c) => self.claim(&c.folder, &c.asin),
            Route::Backup => match shelf::backup::pack(&BACKUP_EXTRA) {
                Ok(text) => Resp::download("application/json", "bookworm-backup.json", text),
                Err(e) => Resp::error(500, format!("Couldn't make the backup: {e}")),
            },
            Route::Restore(text) => self.restore(&text),
            Route::RetryFailed => self.start("Trying the failed ones again", |app| {
                let line = app.retry_failed();
                app.jobs.say(line);
            }),
            Route::CleanStorage => self.start("Clearing out the cage", |app| app.clean_storage()),
            Route::Listen => {
                let mut books = listen::library(&self.output());
                let parts: Vec<Vec<String>> = self
                    .known_books()
                    .into_iter()
                    .filter(|b| b.parts.len() > 1)
                    .map(|b| b.parts)
                    .collect();
                listen::link_parts(&mut books, &parts);
                Resp::ok(json!({"books": books}))
            }
            Route::Audio(path) => self.audio(&path, who.range.as_deref()),
            Route::Positions => Resp::ok(self.spots.all()),
            Route::SavePosition(p) => match self.spots.save(&p.book, p.file, p.seconds, p.speed) {
                Ok(()) => {
                    self.note_heard(&p.book, p.file, p.seconds);
                    Resp::ok(json!({"ok": true}))
                }
                Err(e) => Resp::error(500, format!("Couldn't save the spot: {e}")),
            },
            Route::AudiblePosition(asin) => self.ask_audible(|| {
                let seconds = shelf::client_for(&asin)?.position(&asin)?;
                Ok(json!({"asin": asin, "seconds": seconds}))
            }),
            Route::PushPosition(p) => self.ask_audible(|| {
                shelf::client_for(&p.asin)?.set_position(&p.asin, p.seconds)?;
                Ok(json!({"ok": true}))
            }),
        }
    }

    fn setup(&self, password: &str) -> Resp {
        if password.chars().count() < auth::MIN_PASSWORD {
            return Resp::error(400, format!("At least {} characters, please.", auth::MIN_PASSWORD));
        }
        let mut file = lock(&self.file);
        if file.password.is_some() {
            return Resp::error(409, "There's already a password. Log in instead.");
        }
        file.password = Some(Hash::new(password, auth::ITERATIONS));
        if let Err(e) = file.save() {
            file.password = None;
            return Resp::error(500, format!("Couldn't save the password: {e}"));
        }
        drop(file);
        self.logged_in()
    }

    /// Checks a password against the brake; the hash runs outside the file lock.
    fn password_ok(&self, ip: IpAddr, password: &str) -> Result<(), Resp> {
        if let Some(wait) = self.limiter.wait(ip, Instant::now()) {
            return Err(Resp::error(429, format!("Too many guesses. Try again in {wait} s."))
                .with("Retry-After", wait.to_string()));
        }
        let Some(hash) = lock(&self.file).password.clone() else {
            return Err(Resp::error(409, "No password yet. Set one first."));
        };
        if hash.verify(password) {
            self.limiter.succeeded(ip);
            Ok(())
        } else {
            self.limiter.failed(ip, Instant::now());
            Err(Resp::error(401, "Nope. That's not the password."))
        }
    }

    fn login(&self, ip: IpAddr, password: &str) -> Resp {
        match self.password_ok(ip, password) {
            Ok(()) => self.logged_in(),
            Err(r) => r,
        }
    }

    fn change_password(&self, ip: IpAddr, old: &str, new: &str) -> Resp {
        if let Err(r) = self.password_ok(ip, old) {
            return r;
        }
        if new.chars().count() < auth::MIN_PASSWORD {
            return Resp::error(400, format!("At least {} characters, please.", auth::MIN_PASSWORD));
        }
        let mut file = lock(&self.file);
        // Changed on a copy, so a failed save leaves the old password in force.
        let mut changed = file.clone();
        changed.password = Some(Hash::new(new, auth::ITERATIONS));
        if let Err(e) = changed.save() {
            return Resp::error(500, e);
        }
        *file = changed;
        drop(file);
        self.sessions.end_all();
        self.logged_in()
    }

    fn new_api_key(&self) -> Resp {
        let mut file = lock(&self.file);
        // Changed on a copy, so a failed save leaves the old key in force.
        let mut changed = file.clone();
        changed.api_key = auth::random_hex(32);
        if let Err(e) = changed.save() {
            return Resp::error(500, e);
        }
        *file = changed;
        Resp::ok(json!({"key": file.api_key}))
    }

    /// Runs `work` on its own thread as the one job, unless another is running.
    pub fn start(self: &Arc<Self>, name: &str, work: impl FnOnce(&App) + Send + 'static) -> Resp {
        if let Err(e) = self.jobs.claim(name) {
            return Resp::error(409, e);
        }
        let app = Arc::clone(self);
        thread::spawn(move || {
            let release = Release(app);
            work(&release.0);
        });
        Resp::ok(json!({"started": name}))
    }

    /// Marks again which books are grabbed and freed.
    fn reflag(&self) {
        let s = self.env.settings();
        shelf::refresh(&mut lock(&self.books), &s.source, &s.output);
    }

    fn load(&self) {
        self.jobs.say("Peeking at your shelf...");
        match shelf::fetch_list() {
            Ok(books) => {
                let owned = books.iter().filter(|b| !b.wished).count();
                *lock(&self.books) = books;
                self.reflag();
                self.jobs.say(format!("Found {owned} books on your shelf."));
            }
            Err(e) => self.jobs.say(e),
        }
    }

    /// A server has no trash to empty, so a locked download that goes is deleted for good.
    fn options(s: &shelf::settings::Settings) -> Options {
        Options {
            delete_locked: true,
            ..s.options()
        }
    }

    fn storage(&self) -> Resp {
        let s = self.env.settings();
        let st = shelf::source_storage(Path::new(&s.source), Path::new(&s.output));
        Resp::ok(json!({
            "locked_files": st.locked_files, "locked_bytes": st.locked_bytes,
            "freed_files": st.freed_locked_files, "freed_bytes": st.freed_locked_bytes,
            "part_files": st.part_files, "part_bytes": st.part_bytes,
        }))
    }

    fn clean_storage(&self) {
        let s = self.env.settings();
        let st = shelf::source_storage(Path::new(&s.source), Path::new(&s.output));
        if st.cleanable_files() == 0 {
            self.jobs
                .say("Nothing to clear out: no freed book still has its locked download.");
            return;
        }
        let (gone, errors) = shelf::delete_locked_storage(&st);
        self.jobs.say(format!(
            "Deleted {} file(s), {} back.",
            gone.len(),
            shelf::format_bytes(st.cleanable_bytes())
        ));
        for e in errors {
            self.jobs.say(format!("Couldn't delete {e}"));
        }
        self.reflag();
    }

    /// One watcher round, also behind "Grab the new stuff": list, pick what's new, grab and free it.
    pub fn round(&self) -> String {
        if audible::accounts().is_empty() {
            return "Not signed in to Audible.".into();
        }
        self.load();
        let picked: Vec<(String, String)> = {
            let mut books = lock(&self.books);
            if shelf::pick_new(&mut books) == 0 {
                return "Nothing new on the shelf. The bookworm is napping. zzz".into();
            }
            books
                .iter()
                .filter(|b| b.picked)
                .map(|b| (b.asin.clone(), b.meta.title.clone()))
                .collect()
        };
        self.grab_now(&picked, true).summary(picked.len())
    }

    /// A line for each numbered book new in your series since the last round. The catalog is
    /// asked at most weekly per series; a series seen for the first time only notes its books.
    /// A failed look goes to the log only, never to the alert.
    pub fn series_news(&self) -> Vec<String> {
        if audible::accounts().is_empty() {
            return Vec::new();
        }
        let books: Vec<Book> = lock(&self.books).clone();
        match shelf::gaps::news(&books) {
            Ok(news) => news
                .iter()
                .map(|n| format!("New in {}: {}, {} ({})", n.series, n.number, n.title, n.asin))
                .collect(),
            Err(e) => {
                self.jobs
                    .say(format!("Couldn't look for new books in your series: {}", tidy(&e)));
                Vec::new()
            }
        }
    }

    /// Grabs the books that failed last time and haven't been freed since.
    fn retry_failed(&self) -> String {
        if audible::accounts().is_empty() {
            return "Not signed in to Audible.".into();
        }
        self.load();
        let picked: Vec<(String, String)> = {
            let mut books = lock(&self.books);
            if shelf::pick_failed(&mut books) == 0 {
                return "Nothing failed last time.".into();
            }
            books
                .iter()
                .filter(|b| b.picked)
                .map(|b| (b.asin.clone(), b.meta.title.clone()))
                .collect()
        };
        self.grab_now(&picked, true).summary(picked.len())
    }

    /// The books that failed last time, with why, for the shelf's "Retry failed" button.
    fn failed(&self) -> Resp {
        let books = lock(&self.books);
        let list: Vec<_> = shelf::failures()
            .into_iter()
            .filter_map(|(asin, why)| {
                let book = books.iter().find(|b| b.asin == asin);
                (!book.is_some_and(|b| b.freed)).then(|| {
                    let title = book.map_or_else(|| asin.clone(), |b| b.meta.title.clone());
                    json!({"asin": asin, "title": title, "why": why})
                })
            })
            .collect();
        Resp::ok(json!({ "failed": list }))
    }

    /// Adds the time between two saved spots of a book to the listening diary: forward only, in
    /// the same file or into the next, and no faster than the player's top speed, so a skip ahead
    /// isn't counted as listening.
    fn note_heard(&self, book: &str, file: usize, seconds: f64) {
        let now = Instant::now();
        let last = {
            let mut heard = lock(&self.heard);
            if heard.len() > 1000 {
                heard.clear();
            }
            heard.insert(book.to_owned(), (now, file, seconds))
        };
        let Some((then, old_file, old_seconds)) = last else {
            return;
        };
        let moved = match file.checked_sub(old_file) {
            Some(0) => seconds - old_seconds,
            Some(1) => seconds,
            _ => return,
        };
        if moved <= 0.0 || moved > now.duration_since(then).as_secs_f64() * 3.0 + 1.0 {
            return;
        }
        if let Some(asin) = listen::asin_for(&self.output(), book) {
            shelf::diary::add(&asin, moved);
        }
    }

    fn week(&self) -> Resp {
        let week = shelf::diary::week();
        let books = lock(&self.books);
        let top = week.top.as_ref().map(|(asin, seconds)| {
            let title = books
                .iter()
                .find(|b| b.asin == *asin || b.parts.contains(asin))
                .map(|b| b.meta.title.clone());
            json!({"asin": asin, "title": title.unwrap_or_else(|| asin.clone()), "seconds": seconds})
        });
        let today = shelf::diary::today();
        Resp::ok(json!({"days": week.days, "streak": week.streak, "top": top, "today": today}))
    }

    fn verify(&self) {
        let books: Vec<Book> = lock(&self.books).clone();
        let output = self.output();
        let problems = shelf::verify::verify(&books, &output, &|done, total| {
            if done % 100 == 0 || done == total {
                self.jobs.say(format!("Checked {done} of {total} freed books."));
            }
        });
        let title = |asin: &Option<String>| {
            asin.as_ref()
                .and_then(|a| books.iter().find(|b| b.asin == *a))
                .map(|b| b.meta.title.clone())
        };
        let list: Vec<Value> = problems
            .iter()
            .map(|p| {
                json!({
                    // The audiobooks folder itself shows as ".".
                    "folder": Path::new(".").join(p.folder.strip_prefix(&output).unwrap_or(&p.folder)),
                    "asin": p.asin, "book": p.book, "title": title(&p.book),
                    "trouble": p.trouble.describe(),
                })
            })
            .collect();
        self.jobs.say(if list.is_empty() {
            "Every freed book looks whole.".to_owned()
        } else {
            format!("Found {} thing(s) to look at. See Check my freed books.", list.len())
        });
        *lock(&self.verified) = Some(json!(list));
    }

    fn find_gaps(&self) {
        let books: Vec<Book> = lock(&self.books).clone();
        if books.is_empty() {
            return self.jobs.say("Look at your shelf first, then look for gaps.");
        }
        let found = shelf::gaps::find(&books);
        match found {
            Ok(gaps) => {
                self.jobs.say(format!("{} series with books missing.", gaps.len()));
                let list: Vec<Value> = gaps
                    .iter()
                    .map(|g| {
                        let store = books
                            .iter()
                            .find(|b| b.series_asin == g.series_asin)
                            .map_or("com", |b| b.store.as_str());
                        let missing: Vec<Value> = g
                            .missing
                            .iter()
                            .map(|m| {
                                json!({"number": m.number, "asin": m.asin, "title": m.title, "wished": m.wished,
                                       "store": format!("https://www.audible.{store}/pd/{}", m.asin)})
                            })
                            .collect();
                        json!({"series": g.series, "series_asin": g.series_asin, "owned": g.owned, "missing": missing})
                    })
                    .collect();
                *lock(&self.gaps) = Some(json!(list));
            }
            Err(e) => self.jobs.say(format!("Couldn't ask the catalog: {e}")),
        }
    }

    fn unclaimed(&self) -> Resp {
        let s = self.env.settings();
        let output = PathBuf::from(&s.output);
        let books = lock(&self.books);
        let title = |asin: &str| shelf::claim::meta_for(&books, asin).map(|m| m.title);
        let folders: Vec<Value> = shelf::claim::unclaimed(&books, &output, &s.template)
            .into_iter()
            .map(|u| {
                let guess = u
                    .suggested
                    .as_deref()
                    .and_then(|a| Some(json!({"asin": a, "title": title(a)?})));
                json!({"folder": u.folder.strip_prefix(&output).unwrap_or(&u.folder), "guess": guess})
            })
            .collect();
        let mut owned: Vec<(String, String)> = books
            .iter()
            .filter(|b| !b.wished)
            .flat_map(|b| std::iter::once(&b.asin).chain(&b.parts))
            .filter_map(|a| Some((a.clone(), title(a)?)))
            .collect();
        owned.sort_by_key(|(_, t)| t.to_lowercase());
        let owned: Vec<Value> = owned
            .into_iter()
            .map(|(asin, title)| json!({"asin": asin, "title": title}))
            .collect();
        Resp::ok(json!({"folders": folders, "books": owned}))
    }

    /// Writes a book's metadata.opf into an ID-less folder the user has said holds that book.
    fn claim(&self, folder: &str, asin: &str) -> Resp {
        let output = self.output();
        let real = config::inside(&output, folder).and_then(|p| {
            let real = p.canonicalize().map_err(|_| format!("{folder} isn't there"))?;
            let root = output.canonicalize().map_err(|e| e.to_string())?;
            if real.starts_with(&root) && real.is_dir() {
                Ok(real)
            } else {
                Err(format!("{folder} isn't a folder in the library"))
            }
        });
        let folder_path = match real {
            Ok(p) => p,
            Err(e) => return Resp::error(400, e),
        };
        let Some(meta) = shelf::claim::meta_for(&lock(&self.books), asin) else {
            return Resp::error(400, "That ASIN isn't a book or part on your shelf.");
        };
        if let Err(e) = shelf::claim::claim(&folder_path, &meta) {
            let hint = if e.contains("Read-only") || e.contains("ermission") {
                " The audiobooks volume may be mounted read-only."
            } else {
                ""
            };
            return Resp::error(409, format!("Couldn't write the ID: {e}.{hint}"));
        }
        self.reflag();
        Resp::ok(json!({"ok": true, "title": meta.title}))
    }

    /// Puts a backup in place. Folders stay inside this container's volumes, whatever the
    /// backup's computer used.
    fn restore(&self, text: &str) -> Resp {
        let lines = match shelf::backup::unpack(text, &BACKUP_EXTRA) {
            Ok(lines) => lines,
            Err(e) => return Resp::error(400, e),
        };
        self.env.settings().save();
        self.spots.reload();
        marks::attach(&mut lock(&self.books));
        self.reflag();
        let lines: Vec<String> = lines
            .into_iter()
            .filter(|l| !l.ends_with("pick another on the Bust out tab."))
            .collect();
        Resp::ok(json!({"ok": true, "lines": lines}))
    }

    fn grab_now(&self, picked: &[(String, String)], convert: bool) -> shelf::Tally {
        let s = self.env.settings();
        let metas = shelf::metas(&lock(&self.books));
        let (options, abs) = (Self::options(&s), s.shelf());
        let mut books = lock(&self.books).clone();
        for book in &mut books {
            book.picked = picked.iter().any(|(asin, _)| *asin == book.asin);
        }
        let output = convert.then_some(Path::new(&s.output));
        for line in shelf::preflight::check(&books, Path::new(&s.source), output, &options, s.small_downloads) {
            self.jobs.say(format!("Heads up: {line}"));
        }
        let out = convert.then_some((Path::new(&s.output), &options, &metas, &abs));
        let tally = shelf::grab_books(&self.jobs, picked, Path::new(&s.source), s.small_downloads, out);
        if convert {
            self.tell_hooks(&tally, picked);
        }
        tally
    }

    /// Jellyfin, Plex and the webhook hear about freed books; a hook failing only makes a log line.
    fn tell_hooks(&self, tally: &shelf::Tally, picked: &[(String, String)]) {
        let hooks = lock(&self.file).hooks.clone();
        let titles: Vec<String> = picked.iter().map(|(_, t)| t.clone()).collect();
        for line in hooks.after_round(tally.freed, tally.failed, &titles) {
            match line {
                Ok(l) => self.jobs.say(l),
                Err(e) => {
                    eprintln!("{e}");
                    self.jobs.say(e);
                }
            }
        }
    }

    fn save_hooks(&self, new: route::HookSettings) -> Resp {
        let mut file = lock(&self.file);
        let mut hooks = file.hooks.clone();
        if let Err(e) = hooks.update(new) {
            return Resp::error(400, e);
        }
        let old = std::mem::replace(&mut file.hooks, hooks);
        if let Err(e) = file.save() {
            file.hooks = old;
            return Resp::error(500, e);
        }
        Resp::ok(file.hooks.public())
    }

    /// Fires one saved hook on its own thread; the answer lands in the log.
    fn test_hook(self: &Arc<Self>, hook: route::Hook) -> Resp {
        let hooks = lock(&self.file).hooks.clone();
        if !hooks.ready(hook) {
            return Resp::error(400, "Fill that hook in and save it first.");
        }
        let app = Arc::clone(self);
        thread::spawn(move || match hooks.test(hook) {
            Ok(line) => app.jobs.say(line),
            Err(e) => app.jobs.say(e),
        });
        Resp::ok(json!({"ok": true}))
    }

    fn grab(self: &Arc<Self>, asins: Vec<String>, convert: bool) -> Resp {
        let picked: Vec<(String, String)> = {
            let books = lock(&self.books);
            asins
                .into_iter()
                .map(|a| {
                    let title = books
                        .iter()
                        .find(|b| b.asin == a)
                        .map_or_else(|| a.clone(), |b| b.meta.title.clone());
                    (a, title)
                })
                .collect()
        };
        let name = if convert { "Grab & bust out" } else { "Grab" };
        self.start(name, move |app| {
            app.grab_now(&picked, convert);
        })
    }

    fn glue(self: &Arc<Self>, files: &[String], name: &str) -> Resp {
        let root = &self.env.audiobooks;
        let files: Result<Vec<PathBuf>, String> = files
            .iter()
            .map(|f| {
                config::inside(root, f).and_then(|p| {
                    if p.is_file() {
                        Ok(p)
                    } else {
                        Err(format!("{f} isn't there"))
                    }
                })
            })
            .collect();
        let files = match files {
            Ok(f) => f,
            Err(e) => return Resp::error(400, e),
        };
        let output = match config::inside(root, name) {
            Ok(p) if p.exists() => return Resp::error(409, "A file with that name is already there."),
            Ok(p) => p,
            Err(e) => return Resp::error(400, e),
        };
        let ext = |p: &Path| p.extension().map(|e| e.to_string_lossy().to_lowercase());
        if ext(&output) != ext(&files[0]) {
            return Resp::error(
                400,
                "Give the glued book the same kind of file name ending as the others.",
            );
        }
        self.start("Gluing", move |app| {
            app.jobs.say(format!("Gluing {} books...", files.len()));
            let progress = |p| {
                app.jobs.progress(p);
                !app.jobs.cancelled()
            };
            app.jobs.say(match bookworm_breakout::glue(&files, &output, &progress) {
                Err(e) if e == bookworm_breakout::CANCELLED => "Chickened out of the gluing.".into(),
                Err(e) => format!("Couldn't glue: {e}"),
                Ok(line) => line,
            });
        })
    }

    fn collect_bookmarks(&self) {
        self.jobs.say("Collecting your bookmarks and clips...");
        let books: Vec<Book> = lock(&self.books).iter().filter(|b| !b.wished).cloned().collect();
        if books.is_empty() {
            return self.jobs.say("Look at your shelf first, then collect the bookmarks.");
        }
        match shelf::notes::collect(&self.jobs, &books.iter().collect::<Vec<_>>()) {
            Some(found) => {
                let rows = shelf::notes::csv_rows(&found);
                *lock(&self.bookmarks) = Some((export::bookmarks_csv(&rows), shelf::notes::markdown_all(&found)));
                self.jobs.say(format!(
                    "Collected {} bookmarks and clips from {} books. Download them from Gear up.",
                    rows.len(),
                    found.len()
                ));
            }
            None => self.jobs.say("Chickened out of the bookmark export."),
        }
    }

    fn books(&self, show: usize, sort: usize, find: &str) -> Resp {
        let show_by = Show::ALL.get(show).map_or(Show::All, |s| s.0);
        let sort_by = Sort::ALL.get(sort).map_or(Sort::Author, |s| s.0);
        let find = find.to_lowercase();
        let books = lock(&self.books);
        let mut shown: Vec<Book> = books
            .iter()
            .filter(|b| show_by.wants(b))
            .filter(|b| {
                let m = &b.meta;
                find.is_empty()
                    || [&m.title, &m.author, &m.narrator, &m.series]
                        .iter()
                        .any(|t| t.to_lowercase().contains(&find))
                    || b.mark.tags.iter().any(|t| t.to_lowercase().contains(&find))
            })
            .cloned()
            .collect();
        shelf::sort(&mut shown, sort_by);
        Resp::ok(json!({
            "loaded": !books.is_empty(),
            "total": books.iter().filter(|b| !b.wished).count(),
            "books": shown.iter().map(book_json).collect::<Vec<_>>(),
            "shows": Show::ALL.map(|s| s.1),
            "sorts": Sort::ALL.map(|s| s.1),
        }))
    }

    fn status(&self, since: u64) -> Resp {
        let mut status = self.jobs.status(since);
        status["check"] = lock(&self.check).clone();
        status["signed_in"] = (!audible::accounts().is_empty()).into();
        Resp::ok(status)
    }

    fn settings(&self) -> Resp {
        let s = self.env.settings();
        Resp::ok(json!({
            "source": s.source, "output": s.output, "mp3": s.mp3, "split": s.split,
            "template": s.template, "small_downloads": s.small_downloads,
            "watch": s.tray, "hours": s.tray_hours,
            "abs_url": s.abs_url, "abs_library": s.abs_library, "abs_token_set": !s.abs_token.is_empty(),
            "ntfy": lock(&self.file).ntfy, "copy_to": s.copy_to, "delete_locked": s.trash_locked,
            "downloads": self.env.downloads, "audiobooks": self.env.audiobooks, "copies": self.env.copies,
            "has_bookmarks": lock(&self.bookmarks).is_some(),
        }))
    }

    fn save_settings(&self, new: route::Settings) -> Resp {
        let (source, output) = match (
            config::confine(&self.env.downloads, &new.source),
            config::confine(&self.env.audiobooks, &new.output),
        ) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => return Resp::error(400, e),
        };
        let copy_to = match new.copy_to.trim() {
            "" => String::new(),
            folder => match config::confine(&self.env.copies, folder) {
                Ok(path) => path.display().to_string(),
                Err(e) => return Resp::error(400, e),
            },
        };
        if !web_address(&new.abs_url) || !web_address(&new.ntfy) {
            return Resp::error(400, "Addresses should start with http:// or https://");
        }
        let mut s = self.env.settings();
        s.source = source.display().to_string();
        s.output = output.display().to_string();
        s.copy_to = copy_to;
        s.trash_locked = new.delete_locked;
        (s.mp3, s.split, s.small_downloads) = (new.mp3, new.split, new.small_downloads);
        s.template = if new.template.trim().is_empty() {
            bookworm_breakout::DEFAULT_TEMPLATE.into()
        } else {
            new.template.trim().into()
        };
        (s.tray, s.tray_hours) = (new.watch, new.hours);
        // As with the hooks, a new address can't be used to collect the old token.
        if !same_server(&new.abs_url, &s.abs_url) {
            s.abs_token.clear();
        }
        (s.abs_url, s.abs_library) = (new.abs_url.trim().into(), new.abs_library.trim().into());
        if !new.abs_token.is_empty() {
            s.abs_token = new.abs_token.trim().into();
        }
        s.save();
        let mut file = lock(&self.file);
        file.ntfy = new.ntfy.trim().into();
        if let Err(e) = file.save() {
            return Resp::error(500, e);
        }
        drop(file);
        self.reflag();
        if let Some(wake) = lock(&self.wake).as_ref() {
            let _ = wake.send(Wake::Reschedule);
        }
        Resp::ok(json!({"ok": true}))
    }

    fn sign_in_start(&self, country: &str, adding: bool) -> Resp {
        match audible::start_sign_in(country) {
            Ok(pending) => {
                let url = pending.url.clone();
                *lock(&self.pending) = Some((pending, adding));
                Resp::ok(json!({"url": url}))
            }
            Err(e) => Resp::error(500, e),
        }
    }

    fn sign_in_finish(self: &Arc<Self>, address: String) -> Resp {
        // A wrong paste is refused before the sign-in in progress is used up, so it can be pasted again.
        if let Err(e) = audible::code_from(address.trim()) {
            return Resp::error(400, tidy(&e));
        }
        const NOT_STARTED: &str = "Start the sign-in first.";
        if lock(&self.pending).is_none() {
            return Resp::error(409, NOT_STARTED);
        }
        // The address holds a one-time code: it is used here and never logged or kept.
        self.start("Signing in", move |app| {
            // Taken only once the job runs, so a refusal while another is busy doesn't use it up.
            let Some((pending, adding)) = lock(&app.pending).take() else {
                return app.jobs.say(NOT_STARTED);
            };
            let auth = audible::finish_sign_in(&pending, address.trim());
            drop(address);
            let signed = if adding {
                auth.and_then(|a| a.store_extra()).map(|_| ())
            } else {
                auth.and_then(|a| a.store())
                    .and_then(|()| audible::saved_activation_bytes().map(|_| ()))
            };
            app.jobs.say(match signed {
                Ok(()) if adding => "Another account joined the party. Look again on the shelf.".into(),
                Ok(()) => "Signed in. Go raid your shelf.".into(),
                Err(e) => e,
            });
        })
    }

    fn export(&self, html: bool) -> Resp {
        let books = lock(&self.books);
        let owned: Vec<&Book> = books.iter().filter(|b| !b.wished).collect();
        if html {
            Resp::download("text/html; charset=utf-8", "my-audiobooks.html", export::html(&owned))
        } else {
            Resp::download("text/csv; charset=utf-8", "my-audiobooks.csv", export::csv(&owned))
        }
    }

    fn mark(&self, m: route::Mark) -> Resp {
        let f = m.fix;
        // Held to the end: each save rewrites the whole marks file, so two at once would lose one.
        let mut books = lock(&self.books);
        // The page doesn't edit chapter names; keep any that are saved, also before the shelf is loaded.
        let mut saved = [Book {
            asin: m.asin.clone(),
            ..Book::default()
        }];
        marks::attach(&mut saved);
        let [saved] = saved;
        let mark = marks::Mark {
            stars: m.stars,
            hidden: m.hidden,
            tags: marks::tags(&m.tags),
            fix: marks::Fix {
                title: f.title,
                author: f.author,
                narrator: f.narrator,
                series: f.series,
                sequence: f.sequence,
                year: f.year,
                chapters: saved.mark.fix.chapters,
            },
        };
        if let Err(e) = marks::save(&m.asin, &mark) {
            return Resp::error(500, format!("Couldn't save: {e}"));
        }
        if let Some(book) = books.iter_mut().find(|b| b.asin == m.asin) {
            book.meta = mark.fix.apply(&book.audible);
            book.mark = mark;
        }
        Resp::ok(json!({"ok": true}))
    }

    fn abs_libraries(&self, a: route::Abs) -> Resp {
        if !web_address(&a.url) || a.url.is_empty() {
            return Resp::error(400, "The address should start with http:// or https://");
        }
        let saved = self.env.settings();
        let token = if !a.token.is_empty() {
            a.token
        } else if same_server(&a.url, &saved.abs_url) {
            saved.abs_token
        } else {
            return Resp::error(400, "That's a new address, so give its API token too.");
        };
        let server = shelf::abs::Server {
            url: a.url,
            token,
            library: String::new(),
        };
        match server.libraries() {
            Ok(list) => Resp::ok(
                json!({"libraries": list.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>()}),
            ),
            Err(e) => Resp::error(502, tidy(&e)),
        }
    }

    /// The shelf as last looked at, or before the first look since start, the cached listing.
    fn known_books(&self) -> Vec<Book> {
        let books = lock(&self.books).clone();
        if books.is_empty() { shelf::cached_books() } else { books }
    }

    fn cover(&self, asin: &str) -> Resp {
        let file = platform::cache_dir().join("covers").join(clean(asin));
        let bytes = fs::read(&file).ok().or_else(|| {
            // A part has its book's cover.
            let url = self
                .known_books()
                .into_iter()
                .find(|b| b.asin == asin || b.parts.iter().any(|p| p == asin))?
                .cover_url;
            let bytes = fetch_cover(&url)?;
            let _ = fs::create_dir_all(file.parent()?);
            let _ = fs::write(&file, &bytes);
            Some(bytes)
        });
        let mime = match bytes.as_deref() {
            Some([0xff, 0xd8, ..]) => "image/jpeg",
            Some([0x89, b'P', b'N', b'G', ..]) => "image/png",
            _ => return Resp::error(404, "No cover."),
        };
        Resp::bytes(mime, bytes.unwrap_or_default()).with("Cache-Control", "private, max-age=86400".into())
    }

    fn output(&self) -> PathBuf {
        PathBuf::from(self.env.settings().output)
    }

    /// One file of a freed book, or the part of it the player asked for.
    fn audio(&self, path: &str, range: Option<&str>) -> Resp {
        let opened = listen::audio_file(&self.output(), path)
            .ok()
            .and_then(|p| Some((listen::mime(&p)?, fs::File::open(&p).ok()?)));
        let Some((mime, mut file)) = opened else {
            return Resp::error(404, "Nothing to play there.");
        };
        let len = file.metadata().map_or(0, |m| m.len());
        let resp = match listen::range(range, len) {
            Span::Whole => Resp::stream(200, mime, Box::new(file), len),
            Span::Part(start, end) => {
                if file.seek(SeekFrom::Start(start)).is_err() {
                    return Resp::error(500, "Couldn't read the file.");
                }
                let part = end - start + 1;
                Resp::stream(206, mime, Box::new(file.take(part)), part)
                    .with("Content-Range", format!("bytes {start}-{end}/{len}"))
            }
            Span::Unsatisfiable => {
                Resp::error(416, "That part of the file doesn't exist.").with("Content-Range", format!("bytes */{len}"))
            }
        };
        resp.with("Accept-Ranges", "bytes".into())
    }

    /// The main sign-in folder, added accounts included, moved aside with a timestamp.
    fn sign_out_main(&self) -> Resp {
        let dir = platform::audible_dir();
        if audible::accounts().is_empty() {
            return Resp::error(409, "Nobody is signed in.");
        }
        if !audible::auth_file().starts_with(&dir) {
            return Resp::error(409, "BOOKWORM_AUDIBLE_AUTH picks the sign-in; change that instead.");
        }
        if let Err(e) = self.jobs.claim("Signing out") {
            return Resp::error(409, e);
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let backup = dir.with_file_name(format!("Audible-signed-out-{stamp}"));
        let moved = fs::rename(&dir, &backup);
        if moved.is_ok() {
            lock(&self.books).clear();
            *lock(&self.pending) = None;
        }
        self.jobs.release();
        match moved {
            Ok(()) => {
                self.jobs
                    .say(format!("Signed out. The old sign-in is kept in {}.", backup.display()));
                Resp::ok(json!({"ok": true, "backup": backup}))
            }
            Err(e) => Resp::error(500, format!("Couldn't sign out: {e}")),
        }
    }

    /// The running version and GitHub's latest release; a stale answer is refreshed in the background.
    fn version(self: &Arc<Self>) -> Resp {
        if self.update_check && self.updates.due(Instant::now()) {
            let app = Arc::clone(self);
            thread::spawn(move || app.updates.store(Instant::now(), updates::fetch()));
        }
        let latest = self.updates.latest();
        Resp::ok(json!({
            "version": updates::CURRENT,
            "latest": latest,
            "newer": latest.as_deref().is_some_and(|l| updates::newer(l, updates::CURRENT)),
            "checks": self.update_check,
        }))
    }

    /// One call to Audible for the player, on this worker, with at most [`MAX_ASKING`] at a time.
    fn ask_audible(&self, call: impl FnOnce() -> Result<Value, String>) -> Resp {
        if audible::accounts().is_empty() {
            return Resp::error(409, "Not signed in to Audible.");
        }
        if self.asking.fetch_add(1, Ordering::SeqCst) >= MAX_ASKING {
            self.asking.fetch_sub(1, Ordering::SeqCst);
            return Resp::error(503, "Audible is already being asked. Try again in a moment.")
                .with("Retry-After", "5".into());
        }
        let _slot = Slot(&self.asking);
        match call() {
            Ok(v) => Resp::ok(v),
            Err(e) => Resp::error(502, tidy(&e)),
        }
    }

    /// Freed books under the audiobooks folder, for the glue picker.
    fn files(&self) -> Resp {
        let mut found = Vec::new();
        glueable(&self.env.audiobooks, &self.env.audiobooks, 5, &mut found);
        found.sort();
        Resp::ok(json!({"files": found}))
    }
}

fn fetch_cover(url: &str) -> Option<Vec<u8>> {
    if !url.starts_with("https://") {
        return None;
    }
    let mut reply = ureq::get(url)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build()
        .call()
        .ok()?;
    reply.body_mut().with_config().limit(2 << 20).read_to_vec().ok()
}

fn glueable(root: &Path, dir: &Path, depth: usize, found: &mut Vec<String>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if found.len() >= 5000 {
            return;
        }
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            glueable(root, &path, depth - 1, found);
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|e| ["m4b", "m4a", "mp3"].contains(&e.to_string_lossy().to_lowercase().as_str()))
            && let Ok(rel) = path.strip_prefix(root)
        {
            found.push(rel.display().to_string());
        }
    }
}

fn accounts() -> Resp {
    let list: Vec<Value> = audible::accounts()
        .iter()
        .map(|p| json!(audible::Auth::load(p).map_or_else(|_| "an account".into(), |a| a.label())))
        .collect();
    let stores: Vec<&str> = audible::LOCALES.iter().map(|l| l.country).collect();
    let plain_left = audible::plain_copy_left().is_some();
    Resp::ok(json!({"accounts": list, "stores": stores, "plain_left": plain_left}))
}

fn drop_plain_copy() -> Resp {
    let Some(plain) = audible::plain_copy_left() else {
        return Resp::error(404, "There's no plain copy next to a sealed sign-in.");
    };
    match fs::remove_file(&plain) {
        Ok(()) => Resp::ok(json!({"ok": true})),
        Err(e) => Resp::error(500, format!("Couldn't remove it: {e}")),
    }
}

/// Signs out an added account by renaming its file, as the window does; the main one stays.
fn drop_account(index: usize) -> Resp {
    let list = audible::accounts();
    let Some(path) = list.get(index).filter(|_| index > 0) else {
        return Resp::error(400, "That one can't be signed out here.");
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match fs::rename(path, path.with_file_name(format!("{name}.signed-out-{stamp}"))) {
        Ok(()) => Resp::ok(json!({"ok": true})),
        Err(e) => Resp::error(500, format!("Couldn't sign out: {e}")),
    }
}
