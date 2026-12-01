//! `NAMI_PAGE_TIMES=1`: how long each page of the window takes to have what it shows, logged to
//! stderr. A page is "opened" at its first frame (`opened`); each frame then says which of its
//! parts are there (`parts`), and each part is logged once, as it first is; the work behind
//! them logs how long it took (`took`).

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("NAMI_PAGE_TIMES").is_ok_and(|v| v == "1"))
}

/// When the program started (or near enough: the first thing main does).
pub fn started() -> Instant {
    static AT: OnceLock<Instant> = OnceLock::new();
    *AT.get_or_init(Instant::now)
}

struct Open {
    page: String,
    at: Instant,
    seen: Vec<&'static str>,
    whole: bool,
}

static OPEN: Mutex<Option<Open>> = Mutex::new(None);

thread_local! {
    /// Whether this frame's page said "Loading…" (`motion::looking`).
    static LOOKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A "Loading…" drawn in this frame.
pub fn looking() {
    LOOKING.with(|l| l.set(true));
}

/// Before the page's drawn: what follows is this frame's.
pub fn frame_begins() {
    LOOKING.with(|l| l.set(false));
}

/// After: whether it said "Loading…".
pub fn said_looking() -> bool {
    LOOKING.with(|l| l.get())
}

/// Each frame, the page showing (by name): its first is when it opened.
pub fn showing(page: String) {
    if !on() {
        return;
    }
    let same = OPEN.lock().ok().is_some_and(|o| o.as_ref().is_some_and(|o| o.page == page));
    if !same {
        opened(page);
    }
}

fn since_start() -> f32 {
    started().elapsed().as_secs_f32() * 1000.
}

/// A page's first frame.
pub fn opened(page: String) {
    if !on() {
        return;
    }
    eprintln!("page-times: [{:7.1}] {page}: opened", since_start());
    if let Ok(mut o) = OPEN.lock() {
        *o = Some(Open { page, at: Instant::now(), seen: Vec::new(), whole: false });
    }
}

/// What the page showing has in this frame: each part's name, and whether it's there.
pub fn parts(now: &[(&'static str, bool)]) {
    if !on() {
        return;
    }
    let Ok(mut o) = OPEN.lock() else { return };
    let Some(o) = o.as_mut() else { return };
    let ms = o.at.elapsed().as_secs_f32() * 1000.;
    for (name, there) in now {
        if *there && !o.seen.contains(name) {
            o.seen.push(name);
            eprintln!("page-times: [{:7.1}] {}: +{ms:.1} ms {name}", since_start(), o.page);
        }
    }
    if !o.whole && now.iter().all(|(_, there)| *there) {
        o.whole = true;
        eprintln!("page-times: [{:7.1}] {}: +{ms:.1} ms whole{}", since_start(), o.page, if now.is_empty() { " (nothing to wait for)" } else { "" });
    }
}

/// `work`, with how long it took logged as `what`.
pub fn took<T>(what: &str, work: impl FnOnce() -> T) -> T {
    if !on() {
        return work();
    }
    let at = Instant::now();
    let done = work();
    eprintln!("page-times: [{:7.1}]   {what} took {:.1} ms", since_start(), at.elapsed().as_secs_f32() * 1000.);
    done
}
