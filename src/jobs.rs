//! One long job at a time (a grab, a bust-out, a glue...), with a log the browser polls.
use bookworm_breakout::shelf::Report;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const KEEP: usize = 500;

#[derive(Default)]
struct State {
    busy: Option<String>,
    lines: VecDeque<(u64, String)>,
    next: u64,
    progress: Option<f32>,
}

#[derive(Default)]
pub struct Jobs {
    state: Mutex<State>,
    cancel: AtomicBool,
}

/// Download addresses carry signed query strings; the log never shows them.
pub fn tidy(line: &str) -> String {
    line.split(' ')
        .map(|word| match word.find("://").and_then(|_| word.find('?')) {
            Some(q) => format!("{}?…", &word[..q]),
            None => word.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Jobs {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Claims the worker for `name`, or says what it is busy with.
    pub fn claim(&self, name: &str) -> Result<(), String> {
        let mut state = self.state();
        if let Some(busy) = &state.busy {
            return Err(format!("Hang on, the bookworm is busy: {busy}"));
        }
        state.busy = Some(name.into());
        state.progress = None;
        self.cancel.store(false, Ordering::Relaxed);
        Ok(())
    }

    pub fn release(&self) {
        let mut state = self.state();
        state.busy = None;
        state.progress = None;
    }

    pub fn busy(&self) -> bool {
        self.state().busy.is_some()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn say(&self, line: impl Into<String>) {
        self.log(line.into());
    }

    /// Log lines after `since`, the job's name and its progress.
    pub fn status(&self, since: u64) -> Value {
        let state = self.state();
        let lines: Vec<Value> = state
            .lines
            .iter()
            .filter(|(n, _)| *n > since)
            .map(|(n, l)| json!({"n": n, "line": l}))
            .collect();
        json!({"busy": state.busy, "progress": state.progress, "lines": lines, "last": state.next})
    }
}

impl Report for Jobs {
    fn log(&self, line: String) {
        let mut state = self.state();
        state.next += 1;
        let n = state.next;
        state.lines.push_back((n, tidy(&line)));
        if state.lines.len() > KEEP {
            state.lines.pop_front();
        }
    }

    fn progress(&self, done: f32) {
        self.state().progress = Some(done.clamp(0.0, 1.0));
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_at_a_time() {
        let jobs = Jobs::default();
        jobs.claim("grab").unwrap();
        assert!(jobs.claim("glue").unwrap_err().contains("grab"));
        jobs.cancel();
        assert!(jobs.cancelled());
        jobs.release();
        jobs.claim("glue").unwrap();
        assert!(!jobs.cancelled());
    }

    #[test]
    fn log_is_paged_and_capped() {
        let jobs = Jobs::default();
        for i in 0..KEEP + 10 {
            jobs.say(format!("line {i}"));
        }
        let all = jobs.status(0);
        assert_eq!(all["lines"].as_array().unwrap().len(), KEEP);
        let tail = jobs.status(KEEP as u64 + 8);
        assert_eq!(tail["lines"][0]["line"], format!("line {}", KEEP + 8));
    }

    #[test]
    fn signed_addresses_are_cut() {
        assert_eq!(
            tidy("fail https://cdn.example/x.aaxc?sig=abc&t=1 broke"),
            "fail https://cdn.example/x.aaxc?… broke"
        );
        assert_eq!(tidy("done  /audiobooks/A?/B"), "done  /audiobooks/A?/B");
    }
}
