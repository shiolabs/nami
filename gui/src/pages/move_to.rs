//! Move to namiOS, off namiOS: what it is, and a namiOS USB drive the ISO is written to by the
//! Installer's writer (`nami-gui namios-write`), with their apps and settings on its NAMIOS drive
//! for Install namiOS (gui/src/stick/seed.rs). Their files
//! come over afterwards: Backups, or Transfer Your Files on namiOS.
//! On namiOS, NAMI_GUI_AS=other-linux previews it; making a USB drive then only says what it would do.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, Entity, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div, img, rgb};

use crate::disks::Disk;
use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Stop, px, text};
use crate::release::Release;
use crate::seed::Seed;
use crate::ui::{button, color, destructive_button};
use crate::{Page, Shell};

/// What a USB drive needs to hold: the ISO, as it is (its size not known yet, any drive).
fn least(release: &Option<Result<Release, String>>) -> u64 {
    match release {
        Some(Ok(r)) => r.size,
        _ => 0,
    }
}

/// The USB drive to ask for: one as big as the download, as drives are sold.
fn whole_gb(b: u64) -> String {
    crate::disks::size_to_ask(b)
}

#[derive(Default)]
pub enum Work {
    #[default]
    Idle,
    /// `child`: the USB drive's writer, behind the password prompt.
    Going { progress: PathBuf, step: String, done: u64, total: u64, child: Option<std::process::Child> },
    Done,
    Failed(String),
}

impl Work {
    fn going(&self) -> bool {
        matches!(self, Work::Going { .. })
    }
}

pub struct MoveTo {
    pub name: Entity<TextInput>,
    pub release: Option<Result<Release, String>>,
    pub disks: Vec<Disk>,
    pub picked: Option<String>,
    /// Make USB Drive was pressed: the drive it would erase, asked about first.
    pub confirming: Option<Disk>,
    pub usb: Work,
    pub previewed: Option<String>,
    pub tab: usize,
    watching: bool,
}

impl MoveTo {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        let name = cx.new(|cx| TextInput::new(cx, "namios", &default_name(), false));
        cx.observe(&name, |_, _, cx| cx.notify()).detach();
        MoveTo { name, release: None, disks: Vec::new(), picked: None, confirming: None, usb: Work::Idle, previewed: None, tab: 0, watching: false }
    }
}

/// The latest namiOS, looked up once; drives watched while it shows.
pub fn look(g: &mut Shell, cx: &mut Context<Shell>) {
    forget_trial();
    if g.move_to.release.as_ref().is_none_or(|r| r.is_err()) {
        g.move_to.release = None;
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async { crate::release::latest() }).await;
            let _ = this.update(cx, |g, cx| {
                g.move_to.release = Some(r);
                cx.notify();
            });
        })
        .detach();
    }
    if std::mem::replace(&mut g.move_to.watching, true) {
        return;
    }
    cx.spawn(async move |this, cx| {
        let mut tick = 0u32;
        loop {
            let shown = this.update(cx, |g, cx| {
                let m = &mut g.move_to;
                let busy = m.usb.going();
                if g.page != Page::MoveToNamios && !busy {
                    m.watching = false;
                    return false;
                }
                follow(g, cx);
                true
            });
            if !matches!(shown, Ok(true)) {
                break;
            }
            if tick % 7 == 0 {
                let d = cx.background_executor().spawn(async { crate::disks::list() }).await;
                let _ = this.update(cx, |g, cx| {
                    let m = &mut g.move_to;
                    if m.disks != d && !m.usb.going() {
                        if m.picked.as_ref().is_some_and(|p| !d.iter().any(|x| &x.path == p)) {
                            m.picked = None;
                        }
                        if m.picked.is_none() {
                            let least = least(&m.release);
                            m.picked = d.iter().find(|x| x.bytes >= least).map(|x| x.path.clone());
                        }
                        m.disks = d;
                        if m.confirming.as_ref().is_some_and(|c| !(m.picked.as_deref() == Some(c.path.as_str()) && m.disks.contains(c))) {
                            m.confirming = None;
                        }
                        cx.notify();
                    }
                });
            }
            tick += 1;
            cx.background_executor().timer(Duration::from_millis(300)).await;
        }
    })
    .detach();
}

fn follow(g: &mut Shell, cx: &mut Context<Shell>) {
    let m = &mut g.move_to;
    let usb_was = m.usb.going();
    read_progress(&mut m.usb);
    if usb_was || m.usb.going() {
        cx.notify();
    }
}

fn read_progress(w: &mut Work) {
    let Work::Going { progress, step, done, total, child } = w else { return };
    let said: Option<serde_json::Value> = std::fs::read_to_string(&*progress).ok().and_then(|t| serde_json::from_str(t.trim()).ok());
    if let Some(v) = said {
        match v["step"].as_str().unwrap_or("") {
            "done" => {
                let p = progress.clone();
                let _ = std::fs::remove_file(&p);
                let _ = std::fs::remove_dir_all(p.with_extension("seed"));
                *w = Work::Done;
                return;
            }
            "error" => {
                let m = v["message"].as_str().unwrap_or("Something went wrong. Try again.").to_string();
                let p = progress.clone();
                let _ = std::fs::remove_file(&p);
                let _ = std::fs::remove_dir_all(p.with_extension("seed"));
                *w = Work::Failed(if m == "stopped" { "Stopped.".into() } else { m });
                return;
            }
            s => {
                *step = s.to_string();
                *done = v["done"].as_u64().unwrap_or(0);
                if let Some(t) = v["total"].as_u64().filter(|t| *t > 0) {
                    *total = t;
                }
            }
        }
    }
    // The password prompt said no, or the writer stopped without a word.
    if let Some(c) = child {
        if let Ok(Some(status)) = c.try_wait() {
            *child = None;
            if step == "start" {
                *w = Work::Failed(if status.success() { "The USB drive couldn't be made. Try again.".into() } else { "Making a USB drive needs an administrator's password. Try again, and enter it when asked.".into() });
            }
        }
    }
}

pub fn step_said(step: &str, done: u64, total: u64) -> (&'static str, Option<f32>) {
    let part = Some(done as f32 / total.max(1) as f32);
    match step {
        "write" => ("Downloading namiOS…", part),
        "check" => ("Verifying the USB drive…", part),
        "prepare" => ("Preparing the USB drive…", None),
        "seed" => ("Adding your apps and settings…", None),
        _ => ("Waiting for permission…", None),
    }
}

// --- What's handed to namiOS -------------------------------------------------------------

/// This computer's time zone, language and keyboard, for namiOS's setup to offer first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Here {
    pub timezone: Option<String>,
    pub language: Option<String>,
    pub keyboard: Option<String>,
}

impl Here {
    pub fn now() -> Here {
        let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
        let timezone = std::fs::read_to_string("/etc/timezone").ok().map(|t| t.trim().to_string()).filter(|t| plain(t)).or_else(|| std::fs::read_link("/etc/localtime").ok().and_then(|l| zone_of_link(&l)));
        let language = std::env::var("LANG").ok().and_then(|l| language_of(&l));
        let keyboard = keyboard_of(&read("/etc/default/keyboard")).or_else(|| keyboard_of(&read("/etc/X11/xorg.conf.d/00-keyboard.conf"))).or_else(|| keyboard_of(&read("/etc/vconsole.conf")));
        Here { timezone, language, keyboard }
    }
}

/// A word a file can hold as it is, and the login screen may show.
fn plain(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || "_-+./@".contains(c))
}

/// /etc/localtime's link (`/usr/share/zoneinfo/Europe/Copenhagen`): its zone.
pub fn zone_of_link(link: &Path) -> Option<String> {
    let s = link.to_string_lossy();
    let zone = s.split_once("zoneinfo/")?.1.trim_start_matches("posix/").trim_start_matches("right/");
    (plain(zone) && zone.contains('/') || zone == "UTC").then(|| zone.to_string())
}

/// LANG (`da_DK.UTF-8`): the locale namiOS takes, when it's a language's.
pub fn language_of(lang: &str) -> Option<String> {
    let l = lang.trim();
    let base = l.split(['.', '@']).next().unwrap_or("");
    if base.is_empty() || matches!(base, "C" | "POSIX") || !plain(l) {
        return None;
    }
    Some(if l.contains('.') { l.to_string() } else { format!("{l}.UTF-8") })
}

/// The keyboard layout a system file says: Debian's `XKBLAYOUT="dk"`, Fedora's and Arch's
/// `Option "XkbLayout" "dk"`, or the console's `KEYMAP=dk`. The first of several.
pub fn keyboard_of(text: &str) -> Option<String> {
    for line in text.lines().map(str::trim) {
        let value = if let Some(v) = line.strip_prefix("XKBLAYOUT=").or_else(|| line.strip_prefix("KEYMAP=")) {
            v.trim_matches(['"', '\''])
        } else if line.starts_with("Option") && line.contains("\"XkbLayout\"") {
            line.split('"').nth(3).unwrap_or("")
        } else {
            continue;
        };
        let first = value.split(',').next().unwrap_or("").trim();
        if !first.is_empty() && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Some(first.to_string());
        }
    }
    None
}

pub fn hostname_of(typed: &str) -> String {
    let mut out = String::new();
    for c in typed.trim().chars() {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            'A'..='Z' => out.push(c.to_ascii_lowercase()),
            ' ' | '-' | '_' | '.' if !out.is_empty() && !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    out.truncate(63);
    out.trim_end_matches('-').to_string()
}

fn default_name() -> String {
    let h = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
    let h = hostname_of(h.lines().next().unwrap_or(""));
    if h.is_empty() || h == "localhost" { "namios".into() } else { h }
}

/// The new computer's system.nami: namiOS as it comes, with this computer's name, time zone,
/// language, keyboard and apps for everyone. namiOS's setup still asks who.
pub fn computer_file(name: &str, here: &Here, apps: &[String], unfree: bool, from: &str) -> String {
    let mut out = String::from("# This computer, written down. namiOS sets itself up from this file:\n# add a package below and it's installed.\n");
    out += &format!("# Made on {from} with Move to namiOS.\n");
    let name = hostname_of(name);
    out += &format!("hostname: {}\n", if name.is_empty() { "namios" } else { &name });
    for (key, value) in [("timezone", &here.timezone), ("language", &here.language), ("keyboard", &here.keyboard)] {
        if let Some(v) = value.as_deref().filter(|v| plain(v)) {
            out += &format!("{key}: {v}\n");
        }
    }
    if unfree {
        out += "unfree: true\n";
    }
    out += "packages:\n  - namios\n";
    for a in apps {
        out += &format!("  - {a}\n");
    }
    out
}

/// The apps a computer's file lists that come along by name: the catalog's (not a folder's or
/// a repo's, which aren't on the new computer), and not namiOS itself.
pub fn apps_that_come(packages: &[serde_json::Value]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in packages {
        let name = match p {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Object(m) => m.keys().next().cloned().unwrap_or_default(),
            _ => continue,
        };
        let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+@".contains(c)) && !name.starts_with(['.', '-']);
        if ok && !matches!(name.as_str(), "namios" | "namios-bare") && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

pub fn linux_name_of(os_release: &str) -> Option<String> {
    os_release.lines().find_map(|l| l.strip_prefix("NAME=")).map(|v| v.trim().trim_matches(['"', '\'']).to_string()).filter(|v| !v.is_empty())
}

/// None on namiOS itself (the preview): there's no other name to give.
pub fn linux_name() -> Option<String> {
    linux_name_of(&std::fs::read_to_string("/etc/os-release").unwrap_or_default()).filter(|n| !n.to_lowercase().starts_with("nami"))
}

fn seed(g: &Shell, cx: &gpui::App) -> Seed {
    let name = g.move_to.name.read(cx).content.to_string();
    let apps = apps_that_come(&super::packages(&g.system));
    let unfree = g.system.get("unfree").and_then(|u| u.as_bool()) == Some(true);
    let system = computer_file(&name, &here(), &apps, unfree, &linux_name().unwrap_or_else(|| "another distribution".into()));
    let user = g.role.as_ref().ok().and_then(|r| std::fs::read_to_string(&r.user).ok()).filter(|t| !t.trim().is_empty());
    Seed { system: Some(system), user, source: None }
}

fn here() -> Here {
    static HERE: std::sync::OnceLock<Here> = std::sync::OnceLock::new();
    HERE.get_or_init(Here::now).clone()
}

// --- What's left of namiOS in a window -------------------------------------------------

/// Where nami-gui 0.22.8 and before kept namiOS to try in a window (a disk image of up to
/// 32 GB, or an ISO): gone once, as Move to namiOS is opened. Only this app's own folder.
fn forget_trial() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".cache")));
        if let Some(dir) = cache.map(|c| c.join("nami").join("try-namios")).filter(|d| d.is_dir()) {
            // (Gigabytes, maybe: not in the window's way.)
            std::thread::spawn(move || std::fs::remove_dir_all(dir));
        }
    });
}

// --- The USB drive -----------------------------------------------------------------------

/// Erase was pressed: written, if it's still the drive asked about.
fn make_usb(g: &mut Shell, cx: &gpui::App) {
    let Some(asked) = g.move_to.confirming.take() else { return };
    let m = &g.move_to;
    if !(m.picked.as_deref() == Some(asked.path.as_str()) && m.disks.contains(&asked)) {
        return;
    }
    let Some(Ok(r)) = m.release.clone() else { return };
    let is_file = std::fs::metadata(&asked.path).is_ok_and(|m| m.is_file());
    // (The preview on namiOS: a real drive isn't touched. A file standing in for one is.)
    if crate::look::as_other_linux() && !is_file {
        g.move_to.previewed = Some(asked.named());
        return;
    }
    g.move_to.previewed = None;
    let progress = std::env::temp_dir().join(format!("nami-gui-usb-{}.json", std::process::id()));
    let _ = std::fs::remove_file(progress.with_extension("stop"));
    if std::fs::write(&progress, "{\"step\":\"start\"}\n").is_err() {
        g.move_to.usb = Work::Failed("The USB drive couldn't be made. Try again.".into());
        return;
    }
    let mut args = vec!["namios-write".to_string(), "--disk".into(), asked.path.clone(), "--url".into(), r.url.clone(), "--sha256".into(), r.sha256.clone(), "--progress".into(), progress.display().to_string()];
    let seed = seed(g, cx);
    if !seed.is_empty() {
        let dir = progress.with_extension("seed");
        if seed.save(&dir).is_err() {
            g.move_to.usb = Work::Failed("The USB drive couldn't be made. Try again.".into());
            return;
        }
        args.extend(["--seed".into(), dir.display().to_string()]);
    }
    match elevated(&args, is_file) {
        Ok(child) => g.move_to.usb = Work::Going { progress, step: "start".into(), done: 0, total: r.size, child: Some(child) },
        Err(e) => g.move_to.usb = Work::Failed(e),
    }
}

/// `nami-gui <args>`, as root: with an admin's password (pkexec). A file standing in for a
/// drive needs none.
fn elevated(args: &[String], is_file: bool) -> Result<std::process::Child, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = if is_file || unsafe { libc::geteuid() } == 0 {
        std::process::Command::new(&me)
    } else {
        let mut c = std::process::Command::new("pkexec");
        c.arg(&me);
        c
    };
    c.args(args).stdin(std::process::Stdio::null());
    c.spawn().map_err(|e| format!("Couldn't ask for an administrator's password (pkexec): {e}"))
}

/// `nami-gui namios-write --url .. --sha256 .. --disk .. --progress .. [--seed <folder>]`: the
/// namiOS Installer's writer (as root). Whether it was this; it exits.
pub fn command(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("namios-write") {
        return false;
    }
    let arg = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let need = |n: &str| arg(n).unwrap_or_else(|| {
        eprintln!("nami-gui namios-write: {n} <...>");
        std::process::exit(2)
    });
    let progress = PathBuf::from(need("--progress"));
    let seed = match arg("--seed") {
        None => None,
        Some(dir) => match Seed::load(Path::new(&dir)) {
            Ok(s) => Some(s),
            Err(e) => {
                crate::write::say(&progress, serde_json::json!({ "step": "error", "message": e }));
                std::process::exit(1)
            }
        },
    };
    let job = crate::write::Job { url: need("--url"), sha256: need("--sha256"), disk: need("--disk"), progress, then: adding(seed) };
    std::process::exit(crate::write::run(&job))
}

/// Their files, added once the image is written and checked (seed.rs's `add`).
fn adding(seed: Option<Seed>) -> Option<Box<dyn Fn(&str, &[u8], &Path) -> Result<(), String> + Send>> {
    let seed = seed?;
    Some(Box::new(move |raw: &str, first: &[u8], progress: &Path| crate::seed::add(raw, first, &seed, progress)))
}

// --- The page ----------------------------------------------------------------------------

fn gb(b: u64) -> String {
    let g = b as f64 / 1e9;
    if g < 10. { format!("{g:.1} GB") } else { format!("{g:.0} GB") }
}

fn muted(t: impl Into<String>) -> Div {
    div().text_size(px(text::CALLOUT)).line_height(gpui::relative(text::leading(text::CALLOUT))).text_color(rgb(color::muted())).child(t.into())
}

fn bad(t: impl Into<String>) -> Div {
    div().p(px(12.)).rounded(px(crate::look::shape::CONTROL)).bg(rgb(color::bad_soft())).text_color(rgb(color::bad())).text_size(px(text::CALLOUT)).child(t.into())
}

fn title(t: &str) -> Div {
    div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(t.to_string())
}

fn picture() -> Arc<gpui::Image> {
    static LIGHT: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let (cell, bytes): (_, &'static [u8]) = if dark {
        (&DARK, include_bytes!("../../assets/move-to/desktop-dark.webp"))
    } else {
        (&LIGHT, include_bytes!("../../assets/move-to/desktop.webp"))
    };
    cell.get_or_init(|| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Webp, bytes.to_vec()))).clone()
}

fn point(icon: &str, head: &str, body: String) -> Div {
    div()
        .flex()
        .gap(px(10.))
        .child(div().pt(px(2.)).child(glyph(icon, 16., color::muted())))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(head.to_string())).child(muted(body)))
}

fn progress_view(id: &'static str, w: &Work) -> Option<Div> {
    let Work::Going { step, done, total, .. } = w else { return None };
    let (what, part) = step_said(step, *done, *total);
    let of = (part.is_some() && *total > 0).then(|| format!("{} of {}", gb(*done), gb(*total)));
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().justify_between().child(div().text_size(px(text::BODY)).child(what)).children(of.map(muted)))
            .child(crate::motion::bar(id, part.map(|p| p.min(1.)), 6., color::fill())),
    )
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let linux = linux_name().unwrap_or_else(|| "your current system".into());
    let preview = crate::look::as_other_linux();
    let mine = super::packages(&g.user).len();
    let theirs = apps_that_come(&super::packages(&g.system)).len();
    let apps = match (mine, theirs) {
        (0, 0) => "Everything you install with nami comes along: your apps and settings are in your user.nami, which namiOS sets you up from.".to_string(),
        (n, 0) => format!("Your {n} app{} and your settings come along. namiOS sets you up from the same user.nami.", if n == 1 { "" } else { "s" }),
        (n, t) => format!("Your {n} app{}, this computer's {t}, and your settings come along. namiOS sets you up from the same files.", if n == 1 { "" } else { "s" }),
    };
    let mut page = div().flex().flex_col().gap(px(crate::look::shape::GAP)).child(crate::ui::intro("namiOS is the operating system built on nami, with a desktop of its own. It's set up from the same files nami uses here."));
    if preview {
        page = page.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(crate::look::shape::CONTROL))
                .bg(color::push())
                .child(glyph("computer", 14., color::muted()))
                .child(muted("Preview: this is how Move to namiOS looks on another distribution. A USB drive is not erased here.")),
        );
    }

    page = page.child(
        crate::look::module().flex().flex_row().gap(px(18.)).p(px(16.)).items_center().child(img(picture()).w(px(272.)).h(px(170.)).flex_none().rounded(px(crate::look::shape::CONTROL))).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(point("setup", "Set Up From Files", "This computer, your account and your projects are each described in a file. Change a line and it's done, and you can always go back to an earlier version.".into()))
                .child(point("apps", "Ready to Use", "A desktop, apps and settings that are chosen to work together, with updates you can undo.".into()))
                .child(point("check", "Your Apps Come Along", apps)),
        ),
    );

    page = page.child(usb_part(g, &linux, cx));

    page = page.child(
        crate::look::module().flex().flex_col().gap(px(10.)).p(px(16.)).child(title("Your Files"))
            .child(muted("Your documents, photos and other files aren't added to the USB drive. After namiOS is set up, open Settings > Transfer Your Files to copy them from your old disk or from a backup."))
            .child(muted("If namiOS will replace this system, back up your files to another disk first."))
            .children(crate::os::page_named("backups").map(|backups| div().flex().child(button("move-backups", "Back Up Now…", false, true).on_click(cx.listener(move |g, _, w, cx| g.go(backups, w, cx)))))),
    );
    page
}

fn usb_part(g: &mut Shell, linux: &str, cx: &mut Context<Shell>) -> Div {
    let preview_files = seed(g, cx);
    let m = &g.move_to;
    let mut part = crate::look::module().flex().flex_col().gap(px(12.)).p(px(16.)).child(title("Make a namiOS USB Drive")).child(muted(format!(
        "Start this computer or another one from the USB drive to install namiOS. namiOS replaces {linux} on the disk you install it on, or goes on a disk of its own. It can't be installed next to {linux}."
    )));
    if let Some(p) = progress_view("move-usb-bar", &m.usb) {
        return part.child(p).child(div().flex().child(button("move-usb-stop", "Stop", false, true).on_click(cx.listener(|g, _, _, cx| {
            if let Work::Going { progress, .. } = &g.move_to.usb {
                let _ = std::fs::write(progress.with_extension("stop"), "");
            }
            cx.notify();
        }))));
    }
    if matches!(m.usb, Work::Done) {
        return part
            .child(div().flex().items_center().gap(px(8.)).child(glyph("check", 16., color::good())).child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child("Your namiOS USB drive is ready.")))
            .child(muted("Restart the computer and choose the USB drive as it starts (often with F12, F10 or Esc), then click Install namiOS. Your apps and settings are set up when namiOS first starts from the disk."))
            .child(div().flex().child(button("move-usb-another", "Make Another", false, true).on_click(cx.listener(|g, _, _, cx| {
                g.move_to.usb = Work::Idle;
                cx.notify();
            }))));
    }

    part = part.child(
        div().flex().items_center().gap(px(12.)).child(div().w(px(140.)).flex_none().text_size(px(text::BODY)).child("Computer name")).child(div().w(px(240.)).child(m.name.clone())),
    );
    let files: Vec<(&str, String)> = [("system.nami", preview_files.system.clone()), ("user.nami", preview_files.user.clone())].into_iter().filter_map(|(n, t)| Some((n, t?))).collect();
    let tab = m.tab.min(files.len().saturating_sub(1));
    let mut tabs = div().flex().gap(px(6.)).items_center();
    for (i, (n, _)) in files.iter().enumerate() {
        tabs = tabs.child(crate::look::tab(("move-tab", i), *n, tab == i).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
            g.move_to.tab = i;
            cx.notify();
        })));
    }
    part = part
        .child(div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child("Added to the USB drive, for Install namiOS"))
        .child(tabs)
        .children(files.get(tab).map(|(_, t)| div().h(px(180.)).flex().flex_col().child(crate::file_view::file_view("move-file", t, None))));

    match &m.release {
        None => part = part.child(muted("Finding the latest namiOS…")),
        Some(Err(_)) => part = part.child(muted("namiOS isn't available to download right now. Check your internet connection, then try again.")),
        Some(Ok(r)) => part = part.child(muted(format!("Download size: {}. You need a USB drive of {} or more. All data on it will be erased.", gb(r.size), whole_gb(r.size)))),
    }
    if m.disks.is_empty() {
        part = part.child(div().p(px(16.)).rounded(px(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::line())).text_size(px(text::BODY)).text_color(rgb(color::muted())).child("Plug in a USB drive."));
    }
    let least = least(&m.release);
    for (i, d) in m.disks.iter().enumerate() {
        let fits = d.bytes >= least;
        let path = d.path.clone();
        let picked = m.picked.as_deref() == Some(&d.path);
        let card = crate::ui::choice(("move-disk", i), d.describe(), if fits { d.path.clone() } else { format!("{} (too small, needs {} or more)", d.path, whole_gb(least)) }, picked);
        part = part.child(if fits {
            card.on_click(cx.listener(move |g, _, _, cx| {
                g.move_to.picked = Some(path.clone());
                cx.notify();
            }))
        } else {
            card.opacity(0.5)
        });
    }
    if let Some(named) = &m.previewed {
        part = part.child(muted(format!("Preview: on another distribution, {named} would now be erased, and namiOS written to it with the files above. Nothing was written.")));
    }
    if let Work::Failed(e) = &m.usb {
        part = part.child(bad(e.clone()));
    }
    if let Some(asked) = m.confirming.clone() {
        return part.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(14.))
                .rounded(px(crate::look::shape::CONTROL))
                .border_1()
                .border_color(rgb(color::line()))
                .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(format!("Erase {}?", asked.named())))
                .child(muted(format!("All data on this USB drive ({}) will be permanently erased.", asked.path)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(button("move-cancel-erase", "Cancel", false, true).on_click(cx.listener(|g, _, _, cx| {
                            g.move_to.confirming = None;
                            cx.notify();
                        })))
                        .child(destructive_button("move-erase", "Erase").on_click(cx.listener(|g, _, _, cx| {
                            make_usb(g, cx);
                            follow(g, cx);
                            cx.notify();
                        }))),
                ),
        );
    }
    let named_ok = !hostname_of(&m.name.read(cx).content).is_empty();
    let ready = matches!(m.release, Some(Ok(_))) && m.picked.is_some() && named_ok;
    let label = if matches!(m.usb, Work::Failed(_)) { "Try Again" } else { "Make USB Drive" };
    part.child(div().flex().justify_end().child(button("move-make", label, true, ready).when(ready, |b| {
        b.on_click(cx.listener(|g, _, _, cx| {
            let m = &mut g.move_to;
            m.previewed = None;
            m.confirming = m.disks.iter().find(|d| Some(&d.path) == m.picked.as_ref()).cloned();
            cx.notify();
        }))
    })))
}

pub fn home_row(cx: &mut Context<Shell>) -> impl IntoElement {
    crate::look::group().child(
        crate::ui::link_row("home-move-to-namios", true)
            .justify_start()
            .child(glyph("computer", 16., color::muted()))
            .child(div().flex_1().text_size(px(text::BODY)).child("Move to namiOS"))
            .child(muted("Your apps and settings come along"))
            .child(crate::ui::chevron(""))
            .on_click(cx.listener(|g, _, w, cx| g.go(Page::MoveToNamios, w, cx))),
    )
}

/// Not on namiOS, or a computer nami made.
pub fn offered(g: &Shell) -> bool {
    // Not on a Mac: its nami leaves namiOS out (docs/macos.md).
    namios_public() && !crate::look::MAC && !crate::look::on_namios() && !g.nami_os
}

/// namiOS is an invite-only alpha, so the app doesn't point people at it yet.
/// `NAMI_SHOW_NAMIOS=1` shows it anyway; true at namiOS's launch.
fn namios_public() -> bool {
    const LAUNCHED: bool = false;
    LAUNCHED || std::env::var_os("NAMI_SHOW_NAMIOS").is_some_and(|v| v == "1")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_computers_name_as_namios_takes_it() {
        assert_eq!(hostname_of("Ada's Laptop"), "adas-laptop");
        assert_eq!(hostname_of("  ubuntu-desktop  "), "ubuntu-desktop");
        assert_eq!(hostname_of("my_pc.local"), "my-pc-local");
        assert_eq!(hostname_of("--x--"), "x");
        assert_eq!(hostname_of("Ærø"), "r");
        assert_eq!(hostname_of("!!!"), "");
        assert_eq!(hostname_of(&"a".repeat(80)).len(), 63);
    }

    #[test]
    fn where_and_how_this_computer_is_used() {
        assert_eq!(zone_of_link(Path::new("/usr/share/zoneinfo/Europe/Copenhagen")).as_deref(), Some("Europe/Copenhagen"));
        assert_eq!(zone_of_link(Path::new("../usr/share/zoneinfo/America/New_York")).as_deref(), Some("America/New_York"));
        assert_eq!(zone_of_link(Path::new("/usr/share/zoneinfo/UTC")).as_deref(), Some("UTC"));
        assert_eq!(zone_of_link(Path::new("/etc/elsewhere")), None);
        assert_eq!(language_of("da_DK.UTF-8").as_deref(), Some("da_DK.UTF-8"));
        assert_eq!(language_of("en_US").as_deref(), Some("en_US.UTF-8"));
        assert_eq!(language_of("C.UTF-8"), None);
        assert_eq!(language_of("POSIX"), None);
        assert_eq!(language_of(""), None);
        assert_eq!(keyboard_of("XKBMODEL=\"pc105\"\nXKBLAYOUT=\"dk,us\"\n").as_deref(), Some("dk"));
        assert_eq!(keyboard_of("Section \"InputClass\"\n        Option \"XkbLayout\" \"de\"\nEndSection\n").as_deref(), Some("de"));
        assert_eq!(keyboard_of("KEYMAP=us\n").as_deref(), Some("us"));
        assert_eq!(keyboard_of("FONT=x\n"), None);
    }

    #[test]
    fn the_new_computers_file() {
        let here = Here { timezone: Some("Europe/Copenhagen".into()), language: Some("da_DK.UTF-8".into()), keyboard: Some("dk".into()) };
        let text = computer_file("Ada Laptop", &here, &["htop".into(), "gimp".into()], true, "Ubuntu");
        let v: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        assert_eq!(v["hostname"].as_str(), Some("ada-laptop"));
        assert_eq!(v["timezone"].as_str(), Some("Europe/Copenhagen"));
        assert_eq!(v["language"].as_str(), Some("da_DK.UTF-8"));
        assert_eq!(v["keyboard"].as_str(), Some("dk"));
        assert_eq!(v["unfree"].as_bool(), Some(true));
        let packages: Vec<&str> = v["packages"].as_sequence().unwrap().iter().filter_map(|p| p.as_str()).collect();
        assert_eq!(packages, ["namios", "htop", "gimp"]);
        assert!(text.starts_with("# This computer, written down."), "{text}");
        assert!(text.contains("Made on Ubuntu"), "{text}");
        let bare: serde_yaml::Value = serde_yaml::from_str(&computer_file("", &Here::default(), &[], false, "Fedora")).unwrap();
        assert_eq!(bare["hostname"].as_str(), Some("namios"));
        assert!(bare.get("timezone").is_none() && bare.get("unfree").is_none() && bare.get("users").is_none());
        let odd = Here { timezone: Some("a: b".into()), ..Default::default() };
        assert!(!computer_file("x", &odd, &[], false, "Arch").contains("timezone"));
    }

    #[test]
    fn the_apps_that_come_along() {
        let listed = [json!("htop"), json!({"gimp": {"version": "3"}}), json!("namios"), json!("./mine"), json!("github:me/pkgs"), json!("htop"), json!("python3Packages.numpy")];
        assert_eq!(apps_that_come(&listed), ["htop", "gimp", "python3Packages.numpy"]);
    }

    #[test]
    fn this_linuxs_name() {
        assert_eq!(linux_name_of("PRETTY_NAME=\"Ubuntu 24.04 LTS\"\nNAME=\"Ubuntu\"\nID=ubuntu\n").as_deref(), Some("Ubuntu"));
        assert_eq!(linux_name_of("NAME=Fedora Linux\n").as_deref(), Some("Fedora Linux"));
        assert_eq!(linux_name_of("ID=arch\n"), None);
    }

    #[test]
    fn each_step_says_what_it_is() {
        assert_eq!(step_said("write", 1, 4), ("Downloading namiOS…", Some(0.25)));
        assert_eq!(step_said("check", 0, 1).0, "Verifying the USB drive…");
        assert_eq!(step_said("seed", 0, 0), ("Adding your apps and settings…", None));
        assert_eq!(step_said("start", 0, 0).0, "Waiting for permission…");
    }

    #[test]
    fn a_writers_word() {
        let dir = std::env::temp_dir().join(format!("nami-gui-move-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("p.json");
        let mut w = Work::Going { progress: p.clone(), step: "start".into(), done: 0, total: 10, child: None };
        std::fs::write(&p, "{\"step\":\"write\",\"done\":5,\"total\":20}\n").unwrap();
        read_progress(&mut w);
        assert!(matches!(&w, Work::Going { step, done: 5, total: 20, .. } if step == "write"));
        std::fs::write(&p, "{\"step\":\"error\",\"message\":\"stopped\"}\n").unwrap();
        read_progress(&mut w);
        assert!(matches!(&w, Work::Failed(m) if m == "Stopped."));
        let mut w = Work::Going { progress: p.clone(), step: "check".into(), done: 0, total: 10, child: None };
        std::fs::write(&p, "{\"step\":\"done\"}\n").unwrap();
        read_progress(&mut w);
        assert!(matches!(w, Work::Done) && !p.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
