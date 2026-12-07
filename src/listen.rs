//! The player: freed books under the output folder, byte ranges of one file, and where each book was left.
use crate::config::{self, Result};
use bookworm_breakout::platform;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_BOOKS: usize = 5000;
const MAX_SPOTS: usize = 5000;
/// The most one ranged answer sends, so a paused player can't hold a worker for a whole book.
pub const MAX_PART: u64 = 8 << 20;

pub fn mime(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "m4b" | "m4a" => Some("audio/mp4"),
        "mp3" => Some("audio/mpeg"),
        _ => None,
    }
}

/// `relative` as a real audio file inside `root`: not absolute, no `..`, no symlink leading out.
pub fn audio_file(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = config::inside(root, relative)?;
    let missing = || format!("{relative} isn't there");
    let real = path.canonicalize().map_err(|_| missing())?;
    let real_root = root.canonicalize().map_err(|_| missing())?;
    if !real.starts_with(&real_root) {
        return Err(format!("{relative} leads outside the library"));
    }
    if !real.is_file() || mime(&real).is_none() {
        return Err(missing());
    }
    Ok(real)
}

#[derive(Debug, PartialEq)]
pub enum Span {
    Whole,
    /// First and last byte, inclusive.
    Part(u64, u64),
    Unsatisfiable,
}

/// What a `Range` header asks of a file `len` bytes long. One range only; anything else is refused.
pub fn range(header: Option<&str>, len: u64) -> Span {
    let Some(header) = header else { return Span::Whole };
    let span = || {
        let (from, to) = header.trim().strip_prefix("bytes=")?.trim().split_once('-')?;
        let number = |s: &str| {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u64>().ok())
                .flatten()
        };
        let last = len.checked_sub(1)?;
        let (start, end) = if from.is_empty() {
            let n = number(to).filter(|&n| n > 0)?;
            (len.saturating_sub(n), last)
        } else {
            let start = number(from)?;
            let end = if to.is_empty() { last } else { number(to)?.min(last) };
            (start, end)
        };
        (start <= end).then_some((start, end.min(start.saturating_add(MAX_PART - 1))))
    };
    span().map_or(Span::Unsatisfiable, |(a, b)| Span::Part(a, b))
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

/// Freed books under `root`, as the window's player finds them: a `chapters-*` folder is one book,
/// any other audio file is a book of its own. Symlinks are not followed.
pub fn library(root: &Path) -> Vec<Value> {
    let mut books = Vec::new();
    walk(root, root, 6, &mut books);
    books.sort_by_key(|b| {
        (
            b["author"].as_str().map(str::to_lowercase),
            b["title"].as_str().map(str::to_lowercase),
        )
    });
    books
}

fn walk(root: &Path, dir: &Path, depth: usize, books: &mut Vec<Value>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    let mut entries: Vec<(PathBuf, fs::FileType)> = read
        .flatten()
        .filter_map(|e| Some((e.path(), e.file_type().ok()?)))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let files: Vec<&PathBuf> = entries
        .iter()
        .filter(|(p, t)| t.is_file() && mime(p).is_some())
        .map(|(p, _)| p)
        .collect();
    // A folder's metadata.opf names one book, so its ASIN goes only with a folder of one book.
    let book = |folder: &Path, id: &Path, title: String, files: &[&PathBuf], asin: Option<String>| {
        let first = relative(root, folder);
        let author = first.split('/').next().filter(|a| *a != title && !a.is_empty());
        json!({
            "id": relative(root, id),
            "title": title,
            "author": author.unwrap_or_default(),
            "asin": asin,
            "files": files.iter().map(|f| json!({"path": relative(root, f), "name": name(f)})).collect::<Vec<_>>(),
        })
    };
    let parent = dir.parent().unwrap_or(root);
    if name(dir).starts_with("chapters-") && !files.is_empty() && dir != root {
        books.push(book(
            parent,
            dir,
            name(parent),
            &files,
            bookworm_breakout::read_asin(parent),
        ));
        return;
    }
    let asin = (files.len() == 1).then(|| bookworm_breakout::read_asin(dir)).flatten();
    for file in files {
        if books.len() >= MAX_BOOKS {
            return;
        }
        let title = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        books.push(book(dir, file, title, &[file], asin.clone()));
    }
    if depth > 0 {
        for (sub, _) in entries.iter().filter(|(_, t)| t.is_dir()) {
            walk(root, sub, depth - 1, books);
        }
    }
}

/// Sets `next` on each book in parts to the player's book holding the following part, by the
/// part ASINs in each folder's metadata.opf and the order of `parts` (each book's part ASINs).
pub fn link_parts(books: &mut [Value], parts: &[Vec<String>]) {
    let ids: BTreeMap<String, String> = books
        .iter()
        .filter_map(|b| Some((b["asin"].as_str()?.to_owned(), b["id"].as_str()?.to_owned())))
        .collect();
    let mut next = BTreeMap::new();
    for list in parts {
        // A part not freed yet is skipped, so part 1 goes on to part 3.
        let here: Vec<&String> = list.iter().filter_map(|asin| ids.get(asin)).collect();
        for pair in here.windows(2) {
            next.insert(pair[0].clone(), pair[1].clone());
        }
    }
    for book in books {
        if let Some(to) = book["id"].as_str().and_then(|id| next.get(id)) {
            book["next"] = json!(to);
        }
    }
}

/// The ASIN of the player's book `id`: from its folder's metadata.opf, and only when that folder
/// holds one book, as one opf can't say which of several files it means.
pub fn asin_for(root: &Path, id: &str) -> Option<String> {
    let path = config::inside(root, id).ok()?;
    if path.is_dir() {
        return name(&path)
            .starts_with("chapters-")
            .then(|| bookworm_breakout::read_asin(path.parent()?))
            .flatten();
    }
    let folder = path.parent()?;
    let audio = fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()) && mime(&e.path()).is_some())
        .count();
    (audio == 1).then(|| bookworm_breakout::read_asin(folder)).flatten()
}

/// Where a book was left: which of its files and how far in.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub file: usize,
    pub seconds: f64,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
}

/// `listen.json` in the config folder, keyed by book id.
pub struct Spots {
    path: PathBuf,
    map: Mutex<BTreeMap<String, Spot>>,
}

impl Default for Spots {
    fn default() -> Self {
        Self::at(platform::config_dir().join("listen.json"))
    }
}

impl Spots {
    pub fn at(path: PathBuf) -> Self {
        let map = fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            map: Mutex::new(map),
        }
    }

    /// Reads the file again, after a restore.
    pub fn reload(&self) {
        let fresh = Self::at(self.path.clone());
        *self.map.lock().unwrap_or_else(|e| e.into_inner()) = fresh.map.into_inner().unwrap_or_default();
    }

    pub fn all(&self) -> Value {
        json!(*self.map.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Keeps the book's speed when `speed` is `None`.
    pub fn save(&self, book: &str, file: usize, seconds: f64, speed: Option<f64>) -> Result<()> {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if !map.contains_key(book)
            && map.len() >= MAX_SPOTS
            && let Some(oldest) = map.iter().min_by_key(|(_, s)| s.at).map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let speed = speed.or_else(|| map.get(book).and_then(|s| s.speed));
        map.insert(
            book.to_owned(),
            Spot {
                file,
                seconds,
                at,
                speed,
            },
        );
        let text = serde_json::to_string(&*map).map_err(|e| e.to_string())?;
        config::write_private(&self.path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let r = |h: &str| range(Some(h), 1000);
        assert_eq!(range(None, 1000), Span::Whole);
        assert_eq!(r("bytes=0-"), Span::Part(0, 999));
        assert_eq!(r("bytes=10-19"), Span::Part(10, 19));
        assert_eq!(r("bytes=990-5000"), Span::Part(990, 999));
        assert_eq!(r("bytes=999-999"), Span::Part(999, 999));
        assert_eq!(r("bytes=-100"), Span::Part(900, 999));
        assert_eq!(r("bytes=-5000"), Span::Part(0, 999));
        for bad in [
            "bytes=1000-",
            "bytes=5-4",
            "bytes=-0",
            "bytes=-",
            "bytes=a-b",
            "bytes=+1-2",
            "bytes=0-1,5-6",
            "items=0-1",
            "bytes=0x10-",
            "bytes=99999999999999999999-",
            "",
        ] {
            assert_eq!(r(bad), Span::Unsatisfiable, "{bad}");
        }
        assert_eq!(range(Some("bytes=0-"), 0), Span::Unsatisfiable);
        assert_eq!(range(Some("bytes=0-"), 1 << 40), Span::Part(0, MAX_PART - 1));
    }

    #[test]
    fn parts_follow_on_by_asin() {
        let book = |id: &str, asin: Option<&str>| json!({"id": id, "asin": asin});
        let mut books = vec![
            book("A/Seveneves Part 2/x.m4b", Some("P2")),
            book("A/Seveneves Part 1/x.m4b", Some("P1")),
            book("A/Seveneves Part 3/x.m4b", Some("P3")),
            book("A/Loose.m4b", None),
        ];
        link_parts(&mut books, &[vec!["P1".into(), "P2".into(), "P3".into()]]);
        assert_eq!(books[1]["next"], "A/Seveneves Part 2/x.m4b");
        assert_eq!(books[0]["next"], "A/Seveneves Part 3/x.m4b");
        assert!(books[2].get("next").is_none(), "the last part ends the book");
        assert!(books[3].get("next").is_none());

        let mut gap = vec![book("P1", Some("P1")), book("P3", Some("P3"))];
        link_parts(&mut gap, &[vec!["P1".into(), "P2".into(), "P3".into()]]);
        assert_eq!(gap[0]["next"], "P3", "a part not freed is skipped");
    }

    #[test]
    fn a_spot_keeps_its_speed() {
        let path = std::env::temp_dir().join(format!("bookworm-spots-{}.json", std::process::id()));
        let spots = Spots::at(path.clone());
        spots.save("b", 0, 10.0, Some(1.5)).unwrap();
        spots.save("b", 0, 20.0, None).unwrap();
        assert_eq!(Spots::at(path.clone()).all()["b"]["speed"], 1.5);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn kinds() {
        assert_eq!(mime(Path::new("a/b.M4B")), Some("audio/mp4"));
        assert_eq!(mime(Path::new("b.mp3")), Some("audio/mpeg"));
        assert_eq!(mime(Path::new("b.opf")), None);
    }
}
