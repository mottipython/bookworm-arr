//! The watcher: every few hours a read-only self-check, then grab and free whatever is new and
//! look for new numbered books in your series. A failed self-check and series news are pushed to
//! the ntfy topic from the settings.
use crate::{api::App, jobs::tidy};
use bookworm_breakout::{audible, shelf};
use serde_json::json;
use std::{
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub enum Wake {
    /// The settings changed: work out the next round again.
    Reschedule,
}

/// The first round waits a little after start, so the network and volumes are up.
const FIRST: Duration = Duration::from_secs(120);

/// A round that found another job running tries again this soon, not a whole interval later.
const RETRY: Duration = Duration::from_secs(300);

pub fn run(app: Arc<App>) {
    let (tx, rx) = mpsc::channel();
    *app.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    let mut last: Option<Instant> = None;
    let mut retry: Option<Instant> = None;
    let started = Instant::now();
    loop {
        let s = app.env.settings();
        let every = Duration::from_secs(u64::from(s.tray_hours.clamp(1, 168)) * 3600);
        let due = retry.unwrap_or_else(|| last.map_or(started + FIRST, |l| l + every));
        // With watching off, look again now and then in case it is switched on.
        let wait = if s.tray {
            due.saturating_duration_since(Instant::now())
        } else {
            Duration::from_secs(3600)
        };
        match rx.recv_timeout(wait) {
            Ok(Wake::Reschedule) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) if !s.tray => continue,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        if round(&app) {
            (last, retry) = (Some(now), None);
        } else {
            retry = Some(now + RETRY);
        }
    }
}

/// The self-check, then a round as the one job. False when another job was in the way.
pub fn round(app: &Arc<App>) -> bool {
    if app.jobs.busy() {
        return false;
    }
    if !self_check(app) {
        return true;
    }
    let started = app.start("The watcher's round", |app| {
        let line = app.round();
        app.jobs.say(line);
        let news = app.series_news();
        for line in &news {
            app.jobs.say(line.clone());
        }
        let topic = app.ntfy();
        if !news.is_empty()
            && !topic.is_empty()
            && let Err(e) = alert(
                &topic,
                "New in your series",
                "default",
                "books,bookworm",
                &news.join("\n"),
            )
        {
            eprintln!("Couldn't reach ntfy: {}", tidy(&e));
        }
    });
    started.status == 200
}

/// Runs the self-check, keeps the result for the status bar and alerts on failure. True when it passed.
pub fn self_check(app: &App) -> bool {
    // Nobody signed in yet is not worth an alert.
    let signed_in = !audible::accounts().is_empty();
    let steps = if signed_in {
        shelf::self_check()
    } else {
        vec![("sign-in", Err("not signed in to Audible yet".into()))]
    };
    let failed = steps
        .iter()
        .find_map(|(step, r)| r.as_ref().err().map(|e| (*step, tidy(e))));
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let list: Vec<_> = steps
        .iter()
        .map(|(step, r)| json!({"step": step, "ok": r.is_ok(), "error": r.as_ref().err().map(|e| tidy(e))}))
        .collect();
    *app.check.lock().unwrap_or_else(|e| e.into_inner()) = json!({"at": at, "steps": list});
    let Some((step, error)) = failed else {
        return true;
    };
    if !signed_in {
        return false;
    }
    let line = format!("Self-check failed at {step}: {error}");
    eprintln!("{line}");
    let topic = app.ntfy();
    if !topic.is_empty()
        && let Err(e) = alert(&topic, "Bookworm self-check failed", "high", "warning,bookworm", &line)
    {
        eprintln!("Couldn't reach ntfy: {}", tidy(&e));
    }
    false
}

fn alert(topic: &str, title: &str, priority: &str, tags: &str, text: &str) -> Result<(), String> {
    let reply = ureq::post(topic)
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        // Followed, a redirect turns the POST into a GET, which publishes nothing yet answers 200.
        .max_redirects(0)
        .build()
        .header("Title", title)
        .header("Priority", priority)
        .header("Tags", tags)
        .send(text)
        .map_err(|e| e.to_string())?;
    if reply.status().is_redirection() {
        return Err("it answered with a redirect; give the address it leads to".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn an_alert_lost_to_a_redirect_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let topic = format!("http://{}/topic", listener.local_addr().unwrap());
        // As ntfy behind an http to https redirect: the page answers a GET, but only a POST publishes.
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let first = lines.next().unwrap_or_default();
                lines.take_while(|l| !l.is_empty()).for_each(drop);
                let head = if first.starts_with("POST ") {
                    "301 Moved Permanently\r\nLocation: /page"
                } else {
                    "200 OK"
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        assert!(alert(&topic, "Title", "default", "books", "text").is_err());
    }
}
