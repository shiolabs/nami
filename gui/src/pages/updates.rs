//! Updates, as a Mac's Software Update: one status, What's New, one button, and automatic updates.
//! Update Now runs `nami os-update` (nami, the catalog and the computer's part), then
//! `nami upgrade --user`. A non-admin gives an admin's password for the computer's part (polkit).

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, ParentElement, Styled, div, rgb};
use serde_json::json;

use crate::look::{Stop, px, text};
use crate::nami::{self, NamiVersion, Update};
use crate::ui::{catalog_icon, color, icon};
use crate::Shell;

/// Update Now's run title, which is also how the window knows that run.
pub const UPDATING: &str = "Updating";

/// The timer that installs updates once a day (base's on namiOS; nami's own elsewhere).
pub const TIMER: &str = "nami-update.timer";

const FEW: usize = 4;
const FEW_NOTES: usize = 6;

#[derive(Default)]
pub struct Updates {
    pub apps: Option<Result<Vec<Update>, String>>,
    pub nami: Option<Result<NamiVersion, String>>,
    pub catalog: Option<String>,
    /// This computer's version, and the one waiting for its next start.
    pub running: Option<u64>,
    pub waiting: Option<u64>,
    /// nami's version as the computer started, and the one that made what's waiting.
    pub started: Option<String>,
    pub ready: Option<String>,
    /// A newer version that couldn't start, and the one running instead (each's number and the
    /// namiOS that made it).
    pub didnt_start: Option<((u64, Option<String>), (u64, Option<String>))>,
    /// Apps namiOS starts with now that this computer's file doesn't list (it lists its apps
    /// itself), offered by an update: (package, name, namiOS version).
    pub new_apps: Vec<(String, String, String)>,
    /// Getting the newest catalog, before looking.
    pub checking: bool,
    /// When Check Now last finished here (a catalog that came with the system has no time).
    pub checked_at: Option<i64>,
    pub all_apps: bool,
    pub all_notes: bool,
}

impl Updates {
    pub fn count(&self) -> usize {
        let apps = self.apps.as_ref().and_then(|a| a.as_ref().ok()).map_or(0, Vec::len);
        apps + self.newer_nami().is_some() as usize + self.waiting.is_some() as usize
    }

    fn newer_nami(&self) -> Option<&NamiVersion> {
        self.nami.as_ref().and_then(|t| t.as_ref().ok()).filter(|t| t.newer)
    }

    fn app_list(&self) -> &[Update] {
        self.apps.as_ref().and_then(|a| a.as_ref().ok()).map_or(&[], Vec::as_slice)
    }
}

pub fn look(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let found = crate::bounded::apart(found).await.unwrap_or_default();
        let _ = this.update(cx, |g, cx| {
            keep(g, found, cx);
            g.updates.checked_at = Some(now());
        });
    })
    .detach();
}

/// What's found as the program starts (main): the Overview's Updates has it as it opens.
pub static EARLY: crate::early::Early<Updates> = crate::early::Early::new();

/// The first look, as the window opens: what was started with the program, in its first frame
/// if it's there.
pub fn look_first(g: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(found) = EARLY.ready() {
        keep(g, found, cx);
        return;
    }
    cx.spawn(async move |this, cx| {
        let Some(found) = crate::bounded::apart(|| EARLY.take_or(found)).await.flatten() else { return };
        let _ = this.update(cx, |g, cx| keep(g, found, cx));
    })
    .detach();
}

/// Each asked of nami side by side: none waits for another (nami's own update check asks the
/// internet).
pub fn found() -> Updates {
    let (running, waiting) = nami::os_versions();
    let (started, ready) = nami::os_nami_versions();
    let didnt_start = nami::os_didnt_start();
    let (apps, nami, catalog) = std::thread::scope(|s| {
        let apps = s.spawn(|| crate::page_times::took("updates: nami upgrade --dry-run", nami::updates));
        let nami = s.spawn(|| crate::page_times::took("updates: nami self-update --check", nami::nami_version));
        let catalog = crate::page_times::took("updates: nami status", nami::catalog_date);
        (apps.join().unwrap_or_else(|_| Err("nami didn't answer.".into())), nami.join().unwrap_or_else(|_| Err("nami didn't answer.".into())), catalog)
    });
    let new_apps = offered(&std::fs::read_to_string(OFFER).unwrap_or_default(), &not_now());
    Updates { apps: Some(apps), nami: Some(nami), catalog, running, waiting, started, ready, didnt_start, new_apps, ..Default::default() }
}

/// What an update offers on namiOS (written by namiOS's updater, as root):
/// `<package>\t<name>\t<namiOS version>` a line.
pub const OFFER: &str = "/var/lib/namios/new-default-apps";

/// The apps offered, but those the person said Not Now to (`not_now`).
pub fn offered(text: &str, not_now: &[String]) -> Vec<(String, String, String)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (a, n, v) = (f.next()?.trim(), f.next()?.trim(), f.next()?.trim());
            let plain = !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
            (plain && !not_now.iter().any(|x| x == a)).then(|| (a.to_string(), if n.is_empty() { a.to_string() } else { n.to_string() }, v.to_string()))
        })
        .collect()
}

/// Whether `attr` is offered now: what a notification's Add It may ask for.
pub fn is_offered(attr: &str) -> bool {
    offered(&std::fs::read_to_string(OFFER).unwrap_or_default(), &[]).iter().any(|(a, _, _)| a == attr)
}

/// What's said of one: "namiOS 0.27.0 adds Maps." (the notification says the same).
/// A driver for this computer's hardware (`driver` for the version): "A driver is available for
/// the NVIDIA GeForce RTX 3060."
pub fn offer_words(version: &str, name: &str) -> String {
    match version {
        DRIVER => format!("A driver is available for the {name}."),
        "" => format!("namiOS adds {name}."),
        _ => format!("namiOS {version} adds {name}."),
    }
}

/// An offer's version for a driver (namiOS's drivers.rs).
pub const DRIVER: &str = "driver";

/// What's asked under it.
pub fn offer_question(version: &str) -> &'static str {
    if version == DRIVER { "Add it to this computer? It's used after you restart." } else { "Add it for everyone on this computer?" }
}

/// The person's Not Now, a package a line (the notification's too).
fn not_now_file() -> Option<std::path::PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/state")))?;
    Some(state.join("nami/default-apps-not-now"))
}

fn not_now() -> Vec<String> {
    not_now_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

fn say_not_now(g: &mut Shell, attr: &str, cx: &mut Context<Shell>) {
    use std::io::Write;
    if let Some(f) = not_now_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new("/")));
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
            let _ = writeln!(out, "{attr}");
        }
    }
    g.updates.new_apps.retain(|(a, _, _)| a != attr);
    cx.notify();
}

/// Add It: installed for everyone, as Install on System does (its line in system.nami,
/// applied; an admin's password asked for).
pub fn add_offered(g: &mut Shell, attr: &str, cx: &mut Context<Shell>) {
    g.install_asked(attr, true, cx);
    cx.notify();
}

/// Each offered app not in the computer's file yet, with Not Now and Add It. For admins, who
/// can add it (and read the file); a notification says it too.
fn new_apps_card(g: &mut Shell, cx: &mut Context<Shell>) -> Option<Div> {
    if !g.admin() {
        return None;
    }
    let listed: Vec<String> = crate::pages::packages(&g.system).iter().map(crate::pages::entry_name).collect();
    let shown: Vec<(String, String, String)> = g.updates.new_apps.iter().filter(|(a, _, _)| !listed.contains(a)).cloned().collect();
    if shown.is_empty() {
        return None;
    }
    let n = shown.len();
    let heading = if shown.iter().all(|(_, _, v)| v == DRIVER) { "For This Computer" } else { "New in namiOS" };
    let rows: Vec<Div> = shown
        .into_iter()
        .enumerate()
        .map(|(i, (attr, name, version))| {
            let going = g.job(&attr).is_some_and(|j| matches!(j.state, crate::jobs::State::Waiting | crate::jobs::State::Going));
            let (a, b) = (attr.clone(), attr.clone());
            crate::look::group_row(i + 1 == n)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(10.))
                        .child(icon(catalog_icon(&attr).or_else(|| g.catalog.get(&attr).and_then(|f| f.icon.clone())).as_deref(), &attr, 28.))
                        .child(div().min_w_0().flex().flex_col().child(div().truncate().text_size(px(text::BODY)).child(offer_words(&version, &name))).child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(offer_question(&version)))),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(8.))
                        .child(crate::ui::grey(ElementId::Name(format!("new-app-later-{attr}").into()), "Not Now").stop(cx).on_click(cx.listener(move |g, _, _, cx| say_not_now(g, &a, cx))))
                        .child(
                            crate::ui::main_button(ElementId::Name(format!("new-app-add-{attr}").into()), if going { "Adding…" } else { "Add It" }, !going)
                                .relative()
                                // (Where the first is, for tests/vm-quick.sh to click.)
                                .when(i == 0, |d| d.child(crate::look::placed("new-app-add")))
                                .stop(cx)
                                .when(!going, |d| d.on_click(cx.listener(move |g, _, _, cx| add_offered(g, &b, cx)))),
                        ),
                )
        })
        .collect();
    Some(div().flex().flex_col().gap(px(6.)).child(crate::look::group_heading(heading)).child(crate::look::group().children(rows)))
}

fn keep(g: &mut Shell, found: Updates, cx: &mut Context<Shell>) {
    let attrs = found.apps.as_ref().and_then(|a| a.as_ref().ok()).map(|a| a.iter().map(|u| u.attr.clone()).collect()).unwrap_or_default();
    // Keep Show All as it was.
    let (all_apps, all_notes, checked_at) = (g.updates.all_apps, g.updates.all_notes, g.updates.checked_at);
    g.updates = Updates { all_apps, all_notes, checked_at, ..found };
    g.learn_names(attrs, cx);
    cx.notify();
}

/// Gets the newest catalog when it's over an hour old (or `fresh`), then looks for what's newer.
/// What was found stays shown meanwhile.
pub fn check(g: &mut Shell, fresh: bool, cx: &mut Context<Shell>) {
    if g.updates.checking || g.run.as_ref().is_some_and(|r| r.finished.is_none()) {
        return;
    }
    let stale = fresh || g.updates.catalog.as_deref().and_then(utc_secs).is_none_or(|t| now() - t > 3600);
    g.updates.checking = true;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let found = cx.background_executor().spawn(async move {
            // Offline, the catalog here is still looked in, and the check says nami's site couldn't be reached.
            let refreshed = if stale { nami::refresh_catalog() } else { Ok(()) };
            let mut found = found();
            if let (Err(e), Some(Ok(_))) = (refreshed, &found.nami) {
                found.nami = Some(Err(e));
            }
            found
        }).await;
        let _ = this.update(cx, |g, cx| keep(g, found, cx));
    })
    .detach();
}

/// Seconds since 1970 of `2026-11-18 08:03` (UTC, as `nami status` says the catalog's time).
fn utc_secs(at: &str) -> Option<i64> {
    let (date, time) = at.split_once(' ')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (h, min) = time.split_once(':')?;
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    Some(days * 86400 + h.parse::<i64>().ok()? * 3600 + min.get(..2)?.parse::<i64>().ok()? * 60)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

const RESTART: &str = "/etc/nami-os/update/restart";

/// `script`, or its old /etc/tray-os/ path on a config repo not updated yet.
fn script_at(script: &'static str) -> String {
    let old = script.replace("/etc/nami-os/", "/etc/tray-os/");
    if !std::path::Path::new(script).exists() && std::path::Path::new(&old).exists() { old } else { script.to_string() }
}

/// For whoever may change it, as system.nami says (`updates: manual`, or the timer in `without:`);
/// for anyone else, as it's set up now (on a Mac, launchd's job: nami's src/auto_update.rs).
pub fn automatic(g: &Shell) -> bool {
    if g.may_change() {
        let without = super::list_at(&g.system, "without").iter().any(|w| w == TIMER);
        g.system["updates"].as_str() != Some("manual") && !without
    } else if cfg!(target_os = "macos") {
        std::path::Path::new("/Library/LaunchDaemons/dev.namios.update.plist").exists()
    } else {
        std::path::Path::new("/etc/systemd/system/timers.target.wants").join(TIMER).exists()
    }
}

pub fn set_automatic(g: &mut Shell, on: bool, cx: &mut Context<Shell>) {
    let op = if !on {
        json!({ "set": { "path": ["updates"], "value": "manual" } })
    } else if super::list_at(&g.system, "without").iter().any(|w| w == TIMER) {
        json!({ "remove": { "path": ["without"], "value": TIMER } })
    } else {
        json!({ "unset": { "path": ["updates"] } })
    };
    g.edit_saying(true, op, if on { "Turning on automatic updates." } else { "Turning off automatic updates." }, cx);
}

/// What Update Now runs, each with what's said while it goes.
fn steps(g: &Shell) -> Vec<(String, Vec<String>)> {
    let u = &g.updates;
    let mut steps = Vec::new();
    let newer = u.newer_nami().map(|t| t.latest.clone());
    // The computer's part: on namiOS always (its apps come with it); elsewhere for whoever may
    // change it, or a newer nami (an admin's password asked for).
    if g.nami_os || g.may_change() || newer.is_some() {
        let said = match (&newer, g.nami_os) {
            (Some(v), true) => format!("Installing namiOS {v}"),
            (None, true) => "Updating namiOS".to_string(),
            (Some(v), false) => format!("Installing nami {v}"),
            (None, false) => "Updating the system's apps".to_string(),
        };
        steps.push((said, vec!["os-update".into()]));
    }
    // (An AUR package's update is its own: asked on its row.)
    if u.app_list().iter().any(|a| !nami::is_aur(&a.attr)) {
        steps.push(("Updating your apps".to_string(), vec!["upgrade".into(), "--user".into()]));
    }
    steps
}

fn update_now(g: &mut Shell, cx: &mut Context<Shell>) {
    let cmds = steps(g).into_iter().map(|(_, args)| (args, None)).collect();
    super::hide_details("updates-failed");
    g.start(UPDATING, cmds, cx);
}

enum State {
    Checking,
    Updating,
    Failed(String),
    CouldntCheck(String),
    Restart,
    Available,
    UpToDate,
}

fn state(g: &Shell) -> State {
    let u = &g.updates;
    match g.run.as_ref().filter(|r| r.title == UPDATING) {
        Some(r) if r.finished.is_none() => return State::Updating,
        Some(r) => {
            if let Some(Err(e)) = &r.finished {
                return State::Failed(e.clone());
            }
        }
        None => {}
    }
    if u.waiting.is_some() {
        return State::Restart;
    }
    if u.checking || u.apps.is_none() || u.nami.is_none() {
        return State::Checking;
    }
    if u.newer_nami().is_some() || !u.app_list().is_empty() {
        return State::Available;
    }
    match (&u.nami, &u.apps) {
        (Some(Err(e)), _) | (_, Some(Err(e))) => State::CouldntCheck(e.clone()),
        _ => State::UpToDate,
    }
}

fn size_words(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb >= 1000. { format!("{:.1} GB", mb / 1000.) } else { format!("{} MB", mb.ceil().max(1.) as u64) }
}

fn product(g: &Shell) -> &'static str {
    if g.nami_os { "namiOS" } else { "nami" }
}

fn status(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let busy = g.run.as_ref().is_some_and(|r| r.finished.is_none()) || g.busy();
    let changed = !g.before.is_empty();
    let product = product(g);
    let current = g.updates.nami.as_ref().and_then(|n| n.as_ref().ok()).map_or_else(String::new, |n| n.current.clone());
    // A newer namiOS that couldn't start: the computer is the one before, whatever nami is now.
    let current = g.updates.didnt_start.as_ref().and_then(|(_, (_, v))| v.clone()).unwrap_or(current);
    let mark = |turning: bool| {
        div().size(px(44.)).flex_none().rounded(crate::look::round(12.)).bg(crate::ui::ink(0x10)).flex().items_center().justify_center().child(if turning {
            crate::motion::spinner("updates-spin", 22., color::muted(), true)
        } else {
            crate::icons::glyph("updates", 22., color::muted()).into_any_element()
        })
    };
    let words = |title: String, line: String| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(title))
            // Always a line's room, so nothing under it jumps as the words change.
            .child(div().min_h(px(18.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(line))
    };
    let row = |turning: bool| div().flex().items_center().gap(px(14.)).child(mark(turning));
    let state = state(g);
    let top = match &state {
        State::Checking => row(true).child(words("Checking for updates…".into(), last_checked(g).map(|c| format!("Last checked {c}")).unwrap_or_default())),
        State::UpToDate => {
            let checked = last_checked(g).map(|c| format!(" · Last checked {c}")).unwrap_or_default();
            row(false)
                .child(words("Your computer is up to date.".into(), format!("{product} {current}{checked}")))
                .child(crate::ui::grey("updates-check", "Check Now").stop(cx).on_click(cx.listener(|g, _, _, cx| check(g, true, cx))))
        }
        State::CouldntCheck(why) => {
            let why = why.clone();
            return div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    row(false)
                        .child(words("Couldn't check for updates.".into(), "Check your internet connection, then try again.".into()))
                        .child(crate::ui::main_button("updates-check-again", "Try Again", true).stop(cx).on_click(cx.listener(|g, _, _, cx| check(g, true, cx)))),
                )
                .child(div().pl(px(58.)).child(details("updates-check-failed", why)));
        }
        State::Restart => {
            let v = g.updates.ready.clone().unwrap_or(current.clone());
            let ready = if v.is_empty() { "An update for namiOS is ready.".to_string() } else { format!("namiOS {v} is ready.") };
            let can = std::path::Path::new(&script_at(RESTART)).exists();
            row(false)
                .child(words("Restart to finish updating.".into(), format!("{ready} Nothing closes until you restart.")))
                .when(can, |d| d.child(crate::ui::main_button("updates-restart", "Restart Now", true).stop(cx).on_click(cx.listener(|_, _, _, cx| {
                    // A restart that doesn't happen is said, not kept quiet.
                    cx.spawn(async move |this, cx| {
                        let ran = cx.background_executor().spawn(async { std::process::Command::new(script_at(RESTART)).output() }).await;
                        let why = match ran {
                            Ok(o) if o.status.success() => return,
                            Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
                            Err(e) => e.to_string(),
                        };
                        let _ = this.update(cx, |g, cx| {
                            g.problem = Some(crate::Problem::of("The computer couldn't restart.", why));
                            cx.notify();
                        });
                    })
                    .detach();
                }))))
        }
        State::Available => {
            let u = &g.updates;
            let n = u.app_list().len();
            let apps = (n > 0).then(|| format!("{n} app update{}", if n == 1 { "" } else { "s" }));
            let (title, line) = match u.newer_nami() {
                Some(t) => (
                    format!("{product} {} is ready to install.", t.latest),
                    [Some(format!("{product} {}{}", t.latest, t.size.map(|s| format!(" ({})", size_words(s))).unwrap_or_default())), apps].into_iter().flatten().collect::<Vec<_>>().join(" and "),
                ),
                None => ("Updates are available.".to_string(), apps.unwrap_or_default()),
            };
            let can = !busy && !changed;
            row(false)
                .child(words(title, if changed { "Apply or discard your other changes first.".into() } else { line }))
                .child(crate::ui::main_button("updates-now", "Update Now", can).stop(cx).when(can, |b| b.on_click(cx.listener(|g, _, _, cx| update_now(g, cx)))))
        }
        State::Updating => {
            let (line, part) = g.run.as_ref().map(|r| going(g, r)).unwrap_or_default();
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(row(true).child(words("Updating…".into(), line)))
                .child(div().pl(px(58.)).child(crate::motion::bar("updates-bar", part, 4., color::accent())));
        }
        State::Failed(why) => {
            let why = why.clone();
            return div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    row(false)
                        .child(words("The update couldn't be installed.".into(), "Try again later. Nothing on your computer changed.".into()))
                        .child(crate::ui::main_button("updates-again", "Try Again", !busy).stop(cx).when(!busy, |b| b.on_click(cx.listener(|g, _, _, cx| update_now(g, cx))))),
                )
                .child(div().pl(px(58.)).child(details("updates-failed", why)));
        }
    };
    top
}

/// nami's output behind Show Details, without the store paths that landed before it.
fn details(id: &'static str, said: String) -> Div {
    let said: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty() && crate::progress::landed(l).is_none()).collect();
    let said = said[said.len().saturating_sub(6)..].join("\n");
    let shown = super::showing_details(id);
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .text_size(px(text::CALLOUT))
                .text_color(rgb(color::muted()))
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(color::text())))
                .child(if shown { "Hide Details" } else { "Show Details" })
                .child(crate::icons::glyph("chevron", 12., color::muted()))
                .on_click(move |_, window, _| super::flip_details(id, window)),
        )
        .when(shown && !said.is_empty(), |d| d.child(div().text_size(px(text::META)).font_family("Geist Mono").text_color(rgb(color::muted())).child(said)))
}

/// What Update Now is doing, and how far it is (None: not known yet).
fn going(g: &Shell, r: &crate::Run) -> (String, Option<f32>) {
    let steps = steps_of(g, r);
    let n = r.cmds.len().max(1);
    let doing = steps.get(r.step).cloned().unwrap_or_else(|| "Updating".to_string());
    let p = crate::progress::Progress::read(&r.lines[r.step_at.min(r.lines.len())..]);
    let within = (p.total > 0).then(|| p.done as f32 / p.total as f32);
    let part = within.map(|w| (r.step as f32 + w) / n as f32).or_else(|| (r.step > 0).then(|| r.step as f32 / n as f32));
    let secs = r.since.elapsed().as_secs_f32();
    let left = part.filter(|p| *p > 0.15 && secs > 10.).map(|p| secs * (1. - p) / p);
    let line = match (left, p.total > 0 && p.done < p.total) {
        (Some(s), _) if s < 60. => format!("{doing}… Less than a minute remaining."),
        (Some(s), _) => format!("{doing}… About {} minutes remaining.", (s / 60.).ceil() as u64),
        (None, true) => format!("{doing}… Downloading {}.", size_words((p.mib * 1.048576e6) as u64)),
        (None, false) => format!("{doing}…"),
    };
    (line, part)
}

/// What each of a run's commands is said as (it was planned with what was known then).
fn steps_of(g: &Shell, r: &crate::Run) -> Vec<String> {
    let planned = steps(g);
    r.cmds
        .iter()
        .map(|(args, _)| planned.iter().find(|(_, a)| a == args).map(|(s, _)| s.clone()).unwrap_or_else(|| if args.first().is_some_and(|a| a == "upgrade") { "Updating your apps".into() } else { "Updating".into() }))
        .collect()
}

/// nami's release notes, as Updates shows them: a paragraph, `## ` a heading, `- ` a point.
fn notes(said: &str, all: bool) -> (Div, bool) {
    let lines: Vec<&str> = said.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let more = lines.len() > FEW_NOTES && !all;
    let shown = if more { &lines[..FEW_NOTES] } else { &lines[..] };
    let body = div().flex().flex_col().gap(px(6.)).children(shown.iter().enumerate().map(|(i, l)| {
        let plain = |t: &str| t.replace("**", "");
        if let Some(h) = l.strip_prefix("## ") {
            div().when(i > 0, |d| d.pt(px(6.))).text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(plain(h))
        } else if let Some(point) = l.strip_prefix("- ") {
            div().flex().gap(px(8.)).text_size(px(text::BODY)).child(div().flex_none().text_color(rgb(color::muted())).child("•")).child(div().flex_1().min_w_0().child(plain(point)))
        } else {
            div().text_size(px(text::BODY)).child(plain(l))
        }
    }));
    (body, more)
}

fn show_all(id: &'static str, label: String, cx: &mut Context<Shell>, open: impl Fn(&mut Shell) + 'static) -> AnyElement {
    crate::ui::link(id, label)
        .text_size(px(text::CALLOUT))
        .on_click(cx.listener(move |g, _, _, cx| {
            open(g);
            cx.notify();
        }))
        .into_any_element()
}

fn whats_new(g: &mut Shell, cx: &mut Context<Shell>) -> Vec<Div> {
    let u = &g.updates;
    let mut out = Vec::new();
    // Waiting for a restart: the notes of the nami that made it, if not the one the computer started with.
    let notes_of = match u.newer_nami() {
        Some(t) => t.notes.clone().map(|n| (t.latest.clone(), n)),
        None if u.waiting.is_some() => u.nami.as_ref().and_then(|t| t.as_ref().ok()).filter(|t| u.started.as_ref().is_some_and(|s| *s != t.current)).and_then(|t| t.notes.clone().map(|n| (t.current.clone(), n))),
        None => None,
    };
    if let Some((v, said)) = notes_of {
        let (body, more) = notes(&said, u.all_notes);
        let mut card = crate::look::group().px(px(crate::look::shape::MODULE_INSET + 4.)).py(px(14.)).child(body);
        if more {
            card = card.child(div().pt(px(8.)).child(show_all("updates-notes-all", "Show All".into(), cx, |g| g.updates.all_notes = true)));
        }
        out.push(div().flex().flex_col().gap(px(6.)).child(crate::look::group_heading(&format!("What's New in {} {v}", product(g)))).child(card));
    } else if <crate::os::Active as crate::os::Os>::has_whats_new() {
        // Nothing coming: what's new in the version that's running, in its own window (as after
        // the update that brought it).
        let running = u.started.clone().or_else(|| u.nami.as_ref().and_then(|t| t.as_ref().ok()).map(|t| t.current.clone()));
        let label = match running {
            Some(v) => format!("What's New in {} {v}", product(g)),
            None => format!("What's New in {}", product(g)),
        };
        let open = crate::ui::link("updates-whats-new", label).text_size(px(text::BODY)).on_click(|_, _, _| <crate::os::Active as crate::os::Os>::open_whats_new());
        out.push(crate::look::group().child(crate::look::group_row(true).child(open)));
    }
    let apps = g.updates.app_list().to_vec();
    if !apps.is_empty() {
        let n = apps.len();
        let shown = if g.updates.all_apps || n <= FEW + 1 { n } else { FEW };
        let rows: Vec<Div> = apps
            .iter()
            .take(shown)
            .enumerate()
            .map(|(i, u)| {
                crate::look::group_row(i + 1 == shown && shown == n)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.))
                            .child(icon(catalog_icon(&u.attr).or_else(|| g.catalog.get(&u.attr).and_then(|f| f.icon.clone())).as_deref(), &u.attr, 28.))
                            .child(div().min_w_0().truncate().text_size(px(text::BODY)).child(g.app_name(&u.attr)))
                            .when(u.attr.starts_with("flathub:"), |d| d.child(crate::ui::flathub_label())),
                    )
                    .child(div().flex_none().text_size(px(text::CALLOUT)).font_family("Geist Mono").text_color(rgb(color::muted())).child(format!("{} → {}", u.from, u.to)))
                    .when(nami::is_aur(&u.attr), |r| r.child(super::community::update_button(g, ElementId::NamedInteger("updates-aur".into(), i as u64), &u.attr, cx)))
            })
            .collect();
        let mut card = crate::look::group().children(rows);
        if shown < n {
            card = card.child(crate::look::group_row(true).child(show_all("updates-apps-all", format!("Show All {n}"), cx, |g| g.updates.all_apps = true)));
        }
        out.push(div().flex().flex_col().gap(px(6.)).child(crate::look::group_heading("App Updates")).child(card));
    }
    out
}

/// What Updates says of a newer version that couldn't start: by the namiOS that made each when
/// both say and they differ (as the boot splash says it going back), else by their numbers.
fn didnt_start_words(failed: (u64, Option<&str>), running: (u64, Option<&str>)) -> String {
    match (failed.1, running.1) {
        (Some(f), Some(r)) if f != r => format!("namiOS {f} couldn't start, so this computer uses {r}."),
        _ => format!("namiOS version {} couldn't start, so this computer uses version {}.", failed.0, running.0),
    }
}

/// A newer version that couldn't start (nobody could log in to it, so the one before started
/// by itself): said under the status until an update brings another to try. Not while one is
/// waiting for a restart (that's the next try).
fn didnt_start_card(g: &Shell) -> Option<Div> {
    let ((f, fv), (r, rv)) = g.updates.didnt_start.clone()?;
    if g.updates.waiting.is_some() {
        return None;
    }
    let said = didnt_start_words((f, fv.as_deref()), (r, rv.as_deref()));
    Some(
        crate::look::group().px(px(crate::look::shape::MODULE_INSET + 4.)).py(px(12.)).child(
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(div().pt(px(1.)).child(crate::icons::glyph("info", 16., color::muted())))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(text::BODY)).child(said))
                        .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("namiOS tries again with the next update.")),
                ),
        ),
    )
}

fn automatic_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    use crate::ui::{said_switch, setting_card as card, setting_row as row, switch};
    let may = g.may_change();
    let on = automatic(g);
    let label = "Install updates automatically";
    let hint = match (on, g.nami_os) {
        (true, true) => "Updates download in the background. namiOS finishes updating the next time you restart.",
        (true, false) => "nami and the system's apps update once a day, in the background.",
        (false, _) => "Updates install only when you click Update Now.",
    };
    let toggle = said_switch(switch(ElementId::Name("updates-automatic".into()), on), label, on);
    let toggle = if may { toggle.stop(cx).on_click(cx.listener(move |g, _, _, cx| set_automatic(g, !on, cx))).into_any_element() } else { toggle.into_any_element() };
    div().flex().flex_col().gap(px(10.)).children(super::lock_row(g, "updates-unlock", cx)).child(super::locked(!may, card("", vec![row(label, hint, toggle, true)])))
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let top = status(g, cx);
    let mut page = div().flex().flex_col().gap(px(18.)).child(crate::look::group().px(px(crate::look::shape::MODULE_INSET + 4.)).py(px(16.)).child(top));
    page = page.children(didnt_start_card(g));
    page = page.children(new_apps_card(g, cx));
    // While updating or failed, what's coming stays listed under it.
    page = page.children(whats_new(g, cx));
    page = page.child(automatic_card(g, cx));
    if flathub_apps(g) {
        page = page.child(crate::look::footnote("Flathub apps update here, and by themselves once a day."));
    }
    if !g.install_file.apps.is_empty() {
        page = page.child(crate::pages::app_updates::section(g, cx));
    }
    page
}

/// When it last looked (the catalog's time; none for one that came with the system, 1970's).
fn last_checked(g: &Shell) -> Option<String> {
    let catalog = g.updates.catalog.as_deref().and_then(utc_secs).filter(|t| *t > 365 * 86400);
    catalog.into_iter().chain(g.updates.checked_at).max().map(|t| super::app_updates::when(t as u64))
}

fn flathub_apps(g: &Shell) -> bool {
    crate::pages::packages(&g.user).iter().any(|e| crate::pages::entry_name(e).starts_with("flathub:"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_catalogs_time() {
        assert_eq!(utc_secs("1970-01-01 00:00"), Some(0));
        assert_eq!(utc_secs("2026-11-18 08:03"), Some(1_794_988_980));
        assert_eq!(utc_secs("2024-02-29 23:59 UTC"), Some(1_709_251_140));
        assert_eq!(utc_secs("yesterday"), None);
    }

    #[test]
    fn a_version_that_couldnt_start_is_said_by_its_namios() {
        assert_eq!(didnt_start_words((6, Some("0.26.1")), (5, Some("0.26.0"))), "namiOS 0.26.1 couldn't start, so this computer uses 0.26.0.");
        // The same namiOS (a change of the computer's own), or one that doesn't say: by number.
        assert_eq!(didnt_start_words((6, Some("0.26.1")), (5, Some("0.26.1"))), "namiOS version 6 couldn't start, so this computer uses version 5.");
        assert_eq!(didnt_start_words((6, Some("0.26.1")), (5, None)), "namiOS version 6 couldn't start, so this computer uses version 5.");
        assert_eq!(nami::didnt_start_of("6 5\n"), Some((6, 5)));
        assert_eq!(nami::didnt_start_of(""), None);
        assert_eq!(nami::didnt_start_of("6"), None);
        assert_eq!(nami::didnt_start_of("6 five"), None);
        assert_eq!(nami::didnt_start_of("6 5 4"), None);
    }

    #[test]
    fn new_apps_an_update_offers() {
        let text = "gnome-maps\tMaps\t0.27.0\ngnome-weather\t\t0.27.0\n../etc\tX\t1\nbad line\n";
        assert_eq!(offered(text, &[]), [("gnome-maps".to_string(), "Maps".to_string(), "0.27.0".to_string()), ("gnome-weather".to_string(), "gnome-weather".to_string(), "0.27.0".to_string())]);
        // Not Now: not shown again to that person.
        assert_eq!(offered(text, &["gnome-maps".into()]).len(), 1);
        assert_eq!(offer_words("0.27.0", "Maps"), "namiOS 0.27.0 adds Maps.");
        assert_eq!(offer_words("", "Maps"), "namiOS adds Maps.");
        assert_eq!(offer_words(DRIVER, "NVIDIA GeForce RTX 3060"), "A driver is available for the NVIDIA GeForce RTX 3060.");
        assert_eq!(offered("nvidia\tNVIDIA GeForce RTX 3060\tdriver\n", &[])[0].2, DRIVER);
    }

    #[test]
    fn sizes_in_words() {
        assert_eq!(size_words(24_300_000), "25 MB");
        assert_eq!(size_words(1_200), "1 MB");
        assert_eq!(size_words(1_450_000_000), "1.4 GB");
    }

    #[test]
    fn notes_fold_after_a_few_lines() {
        let said = "Intro.\n\n## Updates\n- One\n- Two\n- Three\n## Desktop\n- Four\n- Five\n- Six\n- Seven";
        assert!(notes(said, false).1);
        assert!(!notes(said, true).1);
        assert!(!notes("- Only this.", false).1);
    }
}
