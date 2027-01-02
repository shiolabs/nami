//! Browsing the catalog (Discover and its kinds), and an app's own page.

use crate::look::Type as _;
use gpui::prelude::*;
use crate::look::Press;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, ObjectFit, ParentElement, Stateful, Styled, div, img, rgb};
use crate::look::px;
use crate::look::text;
use serde_json::{Value, json};

use super::{entry_name, packages};
use crate::nami::{self, Found, Version};
use crate::ui::{app_icon, color, pill};
use crate::Shell;

pub const KINDS: &[(&str, &str)] = &[
    ("office", "Office"),
    ("graphics", "Graphics and Photos"),
    ("audio-video", "Music and Video"),
    ("games", "Games"),
    ("internet", "Internet"),
    ("coding", "Coding"),
    ("learning", "Learning"),
    ("tools", "Tools"),
];

const PAGE: usize = 12;

pub trait Explorer: Sized + 'static {
    fn explore(&mut self) -> &mut Explore;
    /// How `attr` is listed where adding goes: None, not; Some(None), the
    /// newest; Some(Some(v)), kept at v.
    fn listed(&self, attr: &str) -> Option<Option<String>>;
    fn action(&self, f: &Found) -> Result<String, String>;
    fn card_action(&self, f: &Found) -> Result<String, String> {
        self.action(f)
    }
    fn doing(&self, _f: &Found) -> Option<Doing> {
        None
    }
    fn retry(&mut self, _attr: &str, _cx: &mut Context<Self>) {}
    fn details(&mut self, _attr: &str, _cx: &mut Context<Self>) {}
    fn asking_remove(&self, _attr: &str) -> bool {
        false
    }
    /// None: stop asking. By default nothing's asked and it's taken off at once.
    fn ask_remove(&mut self, attr: Option<&str>, cx: &mut Context<Self>) {
        if let Some(a) = attr {
            self.take_off(a, cx)
        }
    }
    fn listed_text(&self, attr: &str) -> String;
    /// `version` None: the newest.
    fn put(&mut self, attr: &str, version: Option<String>, cx: &mut Context<Self>);
    fn take_off(&mut self, attr: &str, cx: &mut Context<Self>);
    fn entry_of(&self, _f: &Found) -> Option<std::path::PathBuf> {
        None
    }
    fn open(&mut self, _entry: &std::path::Path, _cx: &mut Context<Self>) {}
    fn back_to(&self) -> String;
}

#[derive(Clone, PartialEq, Debug)]
pub enum Doing {
    Pending { install: bool },
    Waiting,
    Going { label: String, note: Option<String> },
    /// `download`: trying again downloads (an install, not a removal).
    Failed { what: String, download: bool },
    Done { what: String },
}

#[derive(Default)]
pub struct Explore {
    /// The kind looked at (None: all apps, the most used first).
    pub kind: Option<&'static str>,
    pub list: Option<(Option<&'static str>, Result<Vec<Found>, String>)>,
    pub loading: bool,
    pub shown: usize,
    pub app: Option<AppView>,
    pub featured: Option<Found>,
    pub featuring: bool,
    pub all: bool,
    /// An app's page: its Install for everyone, not only for you (an admin's choice).
    pub for_system: bool,
    /// An app's page: the release line its Install keeps it at (None: the newest).
    pub pick: Option<String>,
    pub kinds_scroll: gpui::ScrollHandle,
    /// Install of a package that does more than install its program, asked first, and Remove,
    /// asked with what goes (pages/community.rs).
    pub asking: Option<super::community::Asking>,
    pub removing: Option<super::community::Removing>,
    /// A community package's copy to change, being made or made.
    pub copying: Option<super::community::Copying>,
    /// Every listed community package, for Discover (asked once).
    pub community: Option<Result<Vec<Found>, String>>,
    pub community_loading: bool,
    /// What `nami package show` says of the package whose page is open (None: asked).
    pub package_shown: Option<(String, Option<Result<nami::Shown, String>>)>,
    /// A package page's files shown whole, not only their first lines.
    pub file_all: bool,
    /// A search's source: None, all of them.
    pub source: Option<nami::Origin>,
    /// An app's page: Switch asked, to the source the page is of (its attr), or on an
    /// installed one's page, to the source picked.
    pub switching: Option<String>,
    /// An app's page: what Copy copied a moment ago (its entry, version, source or command),
    /// said Copied until it's gone.
    pub copied: Option<String>,
}

#[derive(Clone)]
pub struct AppView {
    pub attr: String,
    /// What the search knew, until `nami info` answers.
    pub first: Option<Found>,
    pub info: Option<Result<Found, String>>,
    pub versions: Option<Result<Vec<Version>, String>>,
    pub all: bool,
    pub shot: usize,
    pub similar: Vec<Found>,
}

pub fn load<V: Explorer>(g: &mut V, cx: &mut Context<V>) {
    let e = g.explore();
    let kind = e.kind;
    if e.loading || e.list.as_ref().is_some_and(|(k, _)| *k == kind) {
        return;
    }
    e.loading = true;
    cx.spawn(async move |this, cx| {
        // Not what's only for another system (an installer, another store, GNOME Shell's tools).
        let list = cx.background_executor().spawn(async move { nami::popular(kind).map(|l| l.into_iter().filter(|f| !for_another_system(f)).collect()) }).await;
        let _ = this.update(cx, |g, cx| {
            let e = g.explore();
            e.loading = false;
            e.list = Some((kind, list));
            e.shown = PAGE;
            if e.kind != kind {
                load(g, cx);
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn open<V: Explorer>(g: &mut V, found: Option<Found>, attr: String, cx: &mut Context<V>) {
    g.explore().for_system = false;
    g.explore().pick = None;
    // A switch asked on the last page isn't this one's.
    if g.explore().switching.as_deref() != Some(attr.as_str()) {
        g.explore().switching = None;
    }
    // A community package isn't in the catalog: what the search found is all there is.
    let community = found.as_ref().is_some_and(Found::community) || attr.starts_with("github:");
    g.explore().app = Some(AppView { attr: attr.clone(), first: found, info: None, versions: None, all: false, shot: 0, similar: Vec::new() });
    if community {
        // Opened by its address alone (`--page app:github:...`): what the search says of it.
        if g.explore().app.as_ref().is_some_and(|v| v.first.is_none()) {
            let words = attr.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string();
            cx.spawn(async move |this, cx| {
                let found = cx.background_executor().spawn(async move { nami::search(&words) }).await;
                let it = found.and_then(|all| all.into_iter().find(|f| f.attr == attr).ok_or_else(|| "Not found".to_string()));
                let _ = this.update(cx, |g, cx| {
                    if let Some(v) = g.explore().app.as_mut().filter(|v| v.attr == attr) {
                        v.first = it.ok();
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
        return;
    }
    let a = attr.clone();
    cx.spawn(async move |this, cx| {
        let info = cx.background_executor().spawn(async move { nami::info(&a) }).await;
        let kind = info.as_ref().ok().and_then(|f| f.categories.first().cloned());
        let _ = this.update(cx, |g, cx| {
            if let Some(v) = g.explore().app.as_mut().filter(|v| v.attr == attr) {
                v.info = Some(info);
                cx.notify();
            }
        });
        // The AUR's: the AUR's word on it alone (no kinds, no versions of nixpkgs').
        if nami::is_aur(&attr) {
            return;
        }
        if let Some(kind) = kind {
            let similar = cx.background_executor().spawn(async move { nami::popular(Some(&kind)) }).await.unwrap_or_default();
            let _ = this.update(cx, |g, cx| {
                if let Some(v) = g.explore().app.as_mut().filter(|v| v.attr == attr) {
                    v.similar = similar.into_iter().filter(|f| f.attr != attr).take(4).collect();
                    cx.notify();
                }
            });
        }
        let a = attr.clone();
        let versions = cx.background_executor().spawn(async move { nami::versions(&a) }).await;
        let _ = this.update(cx, |g, cx| {
            if let Some(v) = g.explore().app.as_mut().filter(|v| v.attr == attr) {
                v.versions = Some(versions);
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

/// Where adding an app goes on My apps and Apps, and what's there: the
/// page's file, or the own pick the search adds to (Apps).
#[derive(Clone)]
pub struct Target {
    pub file: Option<std::path::PathBuf>,
    pub pick: Option<String>,
    pub listed: Vec<Value>,
    /// system.nami from Your Apps: the app's everyone's already, or sets up the computer.
    pub for_system: bool,
    /// A package folder's file your file lists, as said (`dev/go/package.nami`), when it's
    /// the one that lists the app.
    pub folder: Option<String>,
}

impl Target {
    pub fn of(g: &Shell, system: bool) -> Target {
        let dir = g.file(system).and_then(|f| f.parent().map(|p| p.to_path_buf()));
        if let Some(pick) = g.own_target.clone().filter(|_| system) {
            let file = dir.map(|d| nami::existing(d.join("../packages").join(&pick).join("package.nami")));
            let listed = file.as_ref().and_then(|f| nami::get(f).ok()).map(|v| packages(&v)).unwrap_or_default();
            return Target { file, pick: Some(pick), listed, for_system: false, folder: None };
        }
        Target::file(g, system)
    }

    pub fn file(g: &Shell, system: bool) -> Target {
        let file_v = if system { &g.system } else { &g.user };
        Target { file: g.file(system), pick: None, listed: packages(file_v), for_system: false, folder: None }
    }

    /// The package folder of yours that lists `attr` (folders.rs), the first that does.
    pub fn in_folder(g: &Shell, attr: &str) -> Option<Target> {
        Target::in_folders(&g.folders, attr)
    }

    pub fn in_folders(folders: &[crate::folders::Folder], attr: &str) -> Option<Target> {
        folders.iter().filter(|f| crate::folders::lists_apps(f)).find_map(|f| {
            let t = Target { file: Some(f.file.clone()), pick: None, listed: packages(&f.value), for_system: false, folder: Some(f.shown.clone()) };
            t.entry(attr).filter(|e| !crate::folders::is_path(e)).map(|_| t)
        })
    }

    /// The file it's in, as said: `user.nami`, `system.nami`, `dev/go/package.nami`.
    pub fn said(&self, g: &Shell) -> String {
        match &self.folder {
            Some(f) => f.clone(),
            None if self.file.is_some() && self.file == g.file(true) => "system.nami".into(),
            None => "user.nami".into(),
        }
    }

    /// On Apps, system.nami. On Your Apps, yours, unless it's everyone's already or sets up
    /// the computer.
    pub fn for_app(g: &Shell, attr: &str) -> Target {
        if g.computer_page() {
            return Target::of(g, true);
        }
        let mine = Target::file(g, false);
        if mine.entry(attr).is_some() {
            return mine;
        }
        // Listed in one of your package folders: that file's.
        if let Some(t) = Target::in_folder(g, attr) {
            return t;
        }
        if attr.starts_with("flathub:") {
            return mine;
        }
        let for_system = Target::file(g, true);
        if for_system.entry(attr).is_some() || g.sets_up_system(attr) {
            return Target { for_system: true, ..for_system };
        }
        mine
    }

    /// On a Mac a cask matches by either name, `cask:iterm2` or `iterm2`.
    pub fn entry(&self, attr: &str) -> Option<Value> {
        // A community package is itself alone, by its address: its folder's name is a program's.
        if attr.starts_with("github:") {
            return self.listed.iter().find(|e| super::community::address(super::entry_key(e)) == super::community::address(attr)).cloned();
        }
        let other = attr.strip_prefix("cask:").map(String::from).filter(|_| crate::look::MAC);
        // (`nixpkgs:iterm2` is nixpkgs' iterm2, never the cask.)
        let bare = |e: &Value| !matches!(e, Value::String(s) if s.starts_with(super::NIXPKGS)) && !e.as_object().is_some_and(|m| m.keys().any(|k| k.starts_with(super::NIXPKGS)));
        self.listed.iter().find(|e| entry_name(e) == attr).or_else(|| other.and_then(|o| self.listed.iter().find(|e| bare(e) && entry_name(e) == o))).cloned()
    }

    pub fn action(&self, f: &Found) -> Result<String, String> {
        match (&self.pick, self.entry(&f.attr).is_some(), f.installed) {
            (Some(p), true, _) => Err(format!("In {p}")),
            (Some(p), false, _) => Ok(format!("Add to {p}")),
            (None, true, _) => Err("Installed".into()),
            (None, false, true) => Err("On this computer".into()),
            (None, false, false) => Ok("Install".into()),
        }
    }
}

/// Installed now, on its own; an own pick's apps wait for Apply with the rest of it.
pub fn put(g: &mut Shell, t: Target, attr: &str, value: Value, cx: &mut Context<Shell>) {
    let Some(file) = t.file.clone() else { return };
    let old = t.entry(attr);
    if old.as_ref().is_some_and(|o| super::same_entry(o, &value)) {
        return;
    }
    let value = g.written(&value);
    if t.pick.is_none() {
        // What sets up the computer comes with its setup: a non-admin unlocks first to copy it in.
        if g.file(true).as_ref() == Some(&file) && g.sets_up_system(attr) {
            let (again, a, v) = (t.clone(), attr.to_string(), value.clone());
            if g.unlock_first(&format!("{} is being installed on the system, for everyone on this computer.", g.app_name(attr)), move |g, cx| put(g, again, &a, v, cx), cx) {
                return;
            }
        }
        if g.file(true).as_ref() == Some(&file) && !copy_setup(g, attr, cx) {
            return;
        }
        return g.install(file, attr, value, old, cx);
    }
    if let Some(old) = old {
        let op = super::remove_op(&g.value_of(&file), &old);
        g.edit_file(file.clone(), op, cx);
    }
    g.edit_file(file, json!({ "add": { "path": ["packages"], "value": value } }), cx);
    g.apply_now(cx);
}

/// An AUR package at the yes its question showed (`aur:x#approved=...`, community::approved_of):
/// listed in `t`'s file (kept as it is when it's there: an update), then installed at that.
pub fn put_approved(g: &mut Shell, t: Target, attr: &str, approved: String, cx: &mut Context<Shell>) {
    let Some(file) = t.file.clone() else { return };
    let old = t.entry(attr);
    let value = g.written(&json!(attr));
    g.install_approved(file, attr, value, old, approved, cx);
}

/// Copy nami's package that sets `attr` up (docker's service, steam's drivers) next to the
/// computer's folder before it's listed. Whether it's there.
pub fn copy_setup(g: &mut Shell, attr: &str, cx: &mut Context<Shell>) -> bool {
    let Some(dir) = g.file(true).and_then(|f| f.parent().map(|p| p.to_path_buf())) else { return false };
    if !g.sets_up_system(attr) || crate::nami::existing(dir.join("../packages").join(attr).join("package.nami")).exists() {
        return true;
    }
    let out = std::process::Command::new(std::env::var_os("NAMI").unwrap_or_else(|| "nami".into())).arg("new").arg(&dir).args(["--from", attr]).output();
    let why = match out {
        Ok(o) if o.status.success() => return true,
        Ok(o) => String::from_utf8_lossy(&o.stderr).to_string(),
        Err(e) => format!("nami: {e}"),
    };
    g.problem = Some(crate::Problem::of(format!("Couldn't install {}.", g.app_name(attr)), why));
    cx.notify();
    false
}

/// Why a package folder's line can't be changed here, and where to change it.
pub fn unwritable(shown: &str, file: &std::path::Path) -> String {
    format!("It's listed in {shown}, which you can't change. Edit {} to change it.", file.display())
}

pub fn take_off(g: &mut Shell, t: Target, attr: &str, cx: &mut Context<Shell>) {
    let (Some(old), Some(file)) = (t.entry(attr), t.file.clone()) else { return };
    // A package folder's file this person can't write: said, with the file to change.
    if let Some(shown) = t.folder.as_ref().filter(|_| !nami::writable(&file)) {
        g.problem = Some(crate::Problem::of(format!("Couldn't remove {}.", g.app_name(attr)), unwritable(shown, &file)));
        cx.notify();
        return;
    }
    if t.pick.is_none() {
        return g.uninstall(file, attr, old, cx);
    }
    let op = super::remove_op(&g.value_of(&file), &old);
    g.edit_file(file, op, cx);
    g.apply_now(cx);
}

/// An entry from another source: `to` in place of its name, its setup kept; a version kept
/// doesn't carry over (each source has its own).
pub fn switched(old: &Value, to: &str) -> Value {
    match old {
        Value::Object(m) if m.len() == 1 => match m.values().next() {
            Some(Value::Object(setup)) => {
                let mut setup = setup.clone();
                setup.remove("version");
                if setup.is_empty() { json!(to) } else { json!({ to: setup }) }
            }
            _ => json!(to),
        },
        _ => json!(to),
    }
}

/// The app from source `to` in place of `from`, in the file that lists it, where it's listed:
/// one change, which `nami undo` takes back.
pub fn switch_source(g: &mut Shell, from: &str, to: &str, cx: &mut Context<Shell>) {
    let t = Target::for_app(g, from);
    let (Some(old), Some(file)) = (t.entry(from), t.file.clone()) else { return };
    if let Some(shown) = t.folder.as_ref().filter(|_| !nami::writable(&file)) {
        g.problem = Some(crate::Problem::of(format!("Couldn't switch {}.", g.app_name(from)), unwritable(shown, &file)));
        cx.notify();
        return;
    }
    let with = g.written(&switched(&old, to));
    let ops = super::replace_ops(&g.value_of(&file), &old, &with);
    if t.pick.is_some() {
        for op in ops {
            g.edit_file(file.clone(), op, cx);
        }
        return g.apply_now(cx);
    }
    g.change_alone(file, to, crate::jobs::Kind::Install, ops, cx);
}

/// A small Copy button: `text` to the clipboard, then Copied for a moment.
pub fn copy_button(g: &Shell, id: impl Into<ElementId>, what: &str, text: String, cx: &mut Context<Shell>) -> Stateful<Div> {
    use crate::tip::Tip as _;
    let done = g.explore.copied.as_deref() == Some(text.as_str());
    let button = div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(22.))
        .px(px(6.))
        .rounded(crate::look::round(crate::look::shape::SMALL))
        .cursor_pointer()
        .hover(|s| s.bg(color::hover_pill()))
        .role(gpui::Role::Button)
        .aria_label(format!("Copy {what}"))
        .child(crate::icons::glyph(if done { "check" } else { "copy" }, 14., color::muted()))
        .when(done, |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("Copied")))
        .on_click(cx.listener(move |g, _, _, cx| {
            cx.stop_propagation();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
            g.explore.copied = Some(text.clone());
            cx.notify();
            let was = text.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let _ = this.update(cx, |g, cx| {
                    if g.explore.copied.as_deref() == Some(was.as_str()) {
                        g.explore.copied = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }));
    if done { button } else { button.tip("Copy") }
}

impl Explorer for Shell {
    fn explore(&mut self) -> &mut Explore {
        &mut self.explore
    }

    fn listed(&self, attr: &str) -> Option<Option<String>> {
        Some(match Target::for_app(self, attr).entry(attr)? {
            Value::Object(m) => m.values().next().and_then(|v| v.as_str().map(String::from).or_else(|| v.get("version").and_then(Value::as_str).map(String::from))),
            _ => None,
        })
    }

    fn action(&self, f: &Found) -> Result<String, String> {
        // A child's apps are the computer's, an admin's to choose.
        if self.role.as_ref().is_ok_and(|r| r.child) && !self.computer_page() && !f.installed {
            return Err("Only an administrator can install this app".into());
        }
        // What sets up the computer is always everyone's: anyone may install it with an admin's password.
        let t = Target::for_app(self, &f.attr);
        // Just removed: the search's "on this computer" is from before.
        if self.job(&f.attr).is_some_and(|j| j.kind == crate::jobs::Kind::Remove && j.state == crate::jobs::State::Done) && t.entry(&f.attr).is_none() {
            return Ok("Install".into());
        }
        t.action(f)
    }

    /// On a card, as a store has it: Get, and Installed for what's on the computer already.
    fn card_action(&self, f: &Found) -> Result<String, String> {
        match self.action(f) {
            // Yours already, from another of its sources: its page switches to this one.
            Ok(l) if l == "Install" && !f.community() && sources_of(f).iter().any(|s| *s != f.attr && source_listed(self, s)) => Err("Installed".into()),
            Ok(l) if l == "Install" && super::community::have(self, f).is_some_and(|h| h.same) => Ok("Add Setup".into()),
            Ok(l) if l == "Install" => Ok("Get".into()),
            Err(why) if why == "On this computer" => Err("Installed".into()),
            other => other,
        }
    }

    fn doing(&self, f: &Found) -> Option<Doing> {
        if let Some(j) = self.job(&f.attr) {
            let name = f.name();
            return Some(match &j.state {
                crate::jobs::State::Waiting => Doing::Waiting,
                crate::jobs::State::Going => Doing::Going { label: format!("{}…", j.kind.verb()), note: j.note() },
                crate::jobs::State::Failed(_) => Doing::Failed {
                    what: match j.reason() {
                        Some(why) => format!("Couldn't {} {name}: {why}", j.kind.plain()),
                        None => format!("Couldn't {} {name}", j.kind.plain()),
                    },
                    download: crate::jobs::needs_download(j.kind),
                },
                crate::jobs::State::Done => Doing::Done { what: format!("{name} is {}.", j.kind.done()) },
            });
        }
        let t = Target::for_app(self, &f.attr);
        let file = t.file.as_ref().filter(|_| t.pick.is_none())?;
        let install = self.will_change(file, &f.attr, t.entry(&f.attr).is_some())?;
        Some(Doing::Pending { install })
    }

    fn retry(&mut self, attr: &str, cx: &mut Context<Self>) {
        Shell::retry(self, attr, cx)
    }

    fn details(&mut self, attr: &str, cx: &mut Context<Self>) {
        self.details = Some(attr.to_string());
        cx.notify();
    }

    fn asking_remove(&self, attr: &str) -> bool {
        self.asking_remove.as_deref() == Some(attr)
    }

    /// Remove asks with exactly what goes (pages/community.rs).
    fn ask_remove(&mut self, attr: Option<&str>, cx: &mut Context<Self>) {
        self.asking_remove = None;
        match attr {
            Some(a) => super::community::ask_remove(self, Target::for_app(self, a), a, cx),
            None => {
                self.explore.removing = None;
                cx.notify();
            }
        }
    }

    fn listed_text(&self, attr: &str) -> String {
        let t = Target::for_app(self, attr);
        match t.pick {
            Some(p) => format!("In {p}"),
            None if t.for_system => "System app".into(),
            None if t.folder.is_some() => format!("Installed for you, from {}", t.folder.unwrap_or_default()),
            None if !self.computer_page() => "Installed for you".into(),
            None => "Installed".into(),
        }
    }

    fn put(&mut self, attr: &str, version: Option<String>, cx: &mut Context<Self>) {
        let value = match version {
            Some(v) => json!({ attr: v }),
            None => json!(attr),
        };
        let t = Target::for_app(self, attr);
        // A community package, or one that does more than install its program, asks first.
        if t.pick.is_none() && t.entry(attr).is_none() && super::community::asks(self, attr) {
            return super::community::ask(self, t, attr, cx);
        }
        put(self, t, attr, value, cx)
    }

    fn take_off(&mut self, attr: &str, cx: &mut Context<Self>) {
        let t = Target::for_app(self, attr);
        take_off(self, t, attr, cx)
    }

    fn back_to(&self) -> String {
        match self.page {
            crate::Page::Apps => "Apps for Everyone",
            crate::Page::Installed => "Installed",
            crate::Page::Storage => "Storage",
            _ => "Get Apps",
        }
        .into()
    }

    fn entry_of(&self, f: &Found) -> Option<std::path::PathBuf> {
        self.launchers.get(&f.attr).cloned().or_else(|| crate::launch::app_entry(&f.attr, &f.desktop))
    }

    fn open(&mut self, entry: &std::path::Path, cx: &mut Context<Self>) {
        self.problem = crate::launch::open_app(entry).err().map(crate::Problem::under("Couldn't open the app."));
        cx.notify();
    }
}

pub fn small_action(id: ElementId, text: String) -> Stateful<Div> {
    div().id(id).px(px(12.)).h(px(28.)).flex().flex_none().items_center().rounded_full().bg(color::push()).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).cursor_pointer().press_row().hover(|s| s.bg(color::round_off())).child(text)
}

/// Greyed, as a button that can't be pressed now (offline): there, not hidden, and a press on
/// it doesn't open the app's page under it either.
pub fn small_action_off(id: ElementId, text: String) -> Stateful<Div> {
    div().id(id).px(px(12.)).h(px(28.)).flex().flex_none().items_center().rounded_full().bg(color::push()).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::faint())).opacity(0.6).on_click(|_, _, cx| cx.stop_propagation()).child(text)
}

/// Offline (crate::online): why what downloads is greyed, and what to do. None online.
pub fn offline_why() -> Option<String> {
    crate::online::now().why("install apps")
}

/// An app's page's Install: "on", "off" (there, greyed: offline), or "none" (not there: it's
/// installed, on its way, or can't be).
pub fn install_shown(listed: bool, may: bool, busy: bool, unavailable: bool, offline: bool) -> &'static str {
    match () {
        _ if listed || !may || busy || unavailable => "none",
        _ if offline => "off",
        _ => "on",
    }
}

/// Under a greyed Install on an app's page: why, with the network's icon.
fn offline_line(why: String) -> Div {
    div().flex().items_start().gap(px(8.)).text_size(px(text::META)).line_height(px(18.)).text_color(rgb(color::muted()))
        .child(div().pt(px(1.)).child(crate::icons::glyph("wifi-off", 14., color::muted())))
        .child(div().flex_1().min_w_0().child(why))
}

/// Over Discover and a search's apps, offline: a line that says why Install is greyed.
pub fn offline_note() -> Option<Div> {
    let why = offline_why()?;
    Some(
        crate::ui::sheet().flex().items_center().gap(px(12.)).px(px(16.)).py(px(12.))
            .child(crate::icons::glyph("wifi-off", 18., color::muted()))
            .child(div().flex_1().min_w_0().text_size(px(text::CALLOUT)).text_color(rgb(color::text())).child(why)),
    )
}

pub fn card<V: Explorer>(g: &V, n: usize, f: &Found, cx: &mut Context<V>) -> Stateful<Div> {
    let action = action_of(g, ElementId::NamedInteger("card-add".into(), n as u64), f, cx);
    let (found, attr) = (f.clone(), f.attr.clone());
    div()
        .id(ElementId::NamedInteger("card".into(), n as u64))
        .flex()
        .items_center()
        .gap(px(12.))
        .p(px(12.))
        .min_w_0()
        .rounded(crate::look::round(13.))
        .border_1()
        .border_color(crate::ui::ink(0x14))
        .bg(rgb(color::panel()))
        .cursor_pointer()
        .press_row()
        .child(app_icon(f, 44.))
        .child(
            div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().flex().items_center().gap(px(6.)).min_w_0().child(div().flex_none().max_w_full().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(f.name()))).child(crate::ui::marks(&format!("card-{n}"), f)))
                .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).truncate().child(line_of_app(g, ElementId::NamedInteger("card-line".into(), n as u64), f, false, cx))),
        )
        .child(action)
        .on_click(cx.listener(move |this, _, _, cx| open(this, Some(found.clone()), attr.clone(), cx)))
}

/// Today's app: one of the most used with screenshots, a different one each day.
/// Not for Today's App: what only makes sense on another system. Another distribution's
/// installer or USB writer (Fedora Media Writer writes Fedora), or another distribution's (or
/// Flathub's) own way to install apps, where nami installs them.
pub fn for_another_system(f: &Found) -> bool {
    // Installers for other systems, other app stores, and GNOME Shell's own extension and tweak tools.
    const PROGRAMS: [&str; 21] = ["mediawriter", "fedora-media-writer", "rpi-imager", "usb-creator", "mintstick", "mintinstall", "pamac", "octopi", "synaptic", "gnome-software", "discover", "bazaar", "warehouse", "ventoy", "extensionmanager", "extension-manager", "gnome-extensions-app", "extensions", "gnome-tweaks", "tweaks", "refine"];
    const SYSTEMS: [&str; 13] = ["fedora", "ubuntu", "debian", "arch linux", "manjaro", "linux mint", "raspberry pi os", "opensuse", "pop!_os", "elementary os", "gnome shell", "gnome extensions", "shell extension"];
    let last = |s: &str| s.rsplit(['.', ':', '/']).next().unwrap_or(s).to_lowercase();
    let (attr, name) = (last(&f.attr), f.name().to_lowercase());
    let ids: Vec<String> = f.desktop.iter().map(|d| last(d.trim_end_matches(".desktop"))).collect();
    if PROGRAMS.iter().any(|p| attr == *p || name == *p || name.replace(' ', "-") == *p || ids.iter().any(|i| i == p)) {
        return true;
    }
    let said = format!("{} {}", f.name(), f.line()).to_lowercase();
    SYSTEMS.iter().any(|s| said.contains(s))
}

pub fn feature<V: Explorer>(g: &mut V, list: &[Found], cx: &mut Context<V>) {
    let e = g.explore();
    if e.featured.is_some() || e.featuring {
        return;
    }
    // A cask has no about text; its screenshots are enough. (Not what's only for another system.)
    let picks: Vec<&Found> = list.iter().take(40).filter(|f| !f.screenshots.is_empty() && (f.about.is_some() || f.cask()) && !for_another_system(f)).collect();
    let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as usize;
    let Some(pick) = picks.get(day % picks.len().max(1)).map(|f| f.attr.clone()) else { return };
    e.featuring = true;
    cx.spawn(async move |this, cx| {
        let info = cx.background_executor().spawn(async move { nami::info(&pick) }).await;
        let _ = this.update(cx, |g, cx| {
            g.explore().featured = info.ok();
            cx.notify();
        });
    })
    .detach();
}

pub fn changing_pill(label: String) -> Div {
    div().px(px(12.)).h(px(28.)).flex().flex_none().items_center().gap(px(8.)).rounded_full().bg(color::push()).text_color(rgb(color::text())).text_size(px(text::META)).font_weight(FontWeight::MEDIUM)
        .child(div().size(px(6.)).rounded_full().bg(rgb(color::accent())))
        .child(label)
}

pub fn busy_pill(id: ElementId, label: &str, turning: bool) -> Div {
    div().px(px(12.)).h(px(28.)).flex().flex_none().items_center().gap(px(8.)).rounded_full().bg(color::push()).text_color(rgb(color::muted())).text_size(px(text::META)).font_weight(FontWeight::MEDIUM)
        .child(crate::motion::spinner(id, 13., color::text(), turning))
        .child(label.to_string())
}

/// None when nothing's happening, or it's done and the usual button says so.
pub fn doing_button<V: Explorer>(id: ElementId, doing: &Doing, attr: &str, cx: &mut Context<V>) -> Option<AnyElement> {
    let spin = ElementId::Name(format!("{id}-spin").into());
    Some(match doing {
        Doing::Pending { install } => changing_pill(if *install { "Will install" } else { "Will remove" }.into()).into_any_element(),
        Doing::Waiting => busy_pill(spin, "Waiting", false).into_any_element(),
        Doing::Going { label, .. } => busy_pill(spin, label, true).into_any_element(),
        Doing::Failed { download: true, .. } if crate::online::offline() => small_action_off(id, "Try Again".into()).into_any_element(),
        Doing::Failed { .. } => {
            let a = attr.to_string();
            small_action(id, "Try Again".into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.retry(&a, cx)
                }))
                .into_any_element()
        }
        Doing::Done { .. } => return None,
    })
}

/// What it is; while something's happening, how that goes ("Downloading 120 MB…").
pub fn line_of_app<V: Explorer>(g: &V, id: ElementId, f: &Found, stacked: bool, cx: &mut Context<V>) -> AnyElement {
    match g.doing(f) {
        Some(Doing::Going { note: Some(note), .. }) => div().child(crate::tip::cut(note)).into_any_element(),
        Some(Doing::Failed { what, .. }) => {
            let a = f.attr.clone();
            div().flex().when(stacked, |d| d.flex_col()).when(!stacked, |d| d.items_center().gap(px(6.))).min_w_0()
                // Cut short so Details always shows.
                .child(div().min_w_0().text_color(rgb(color::bad())).child(crate::tip::cut(what)))
                .when(!stacked, |d| d.child(div().text_color(rgb(color::faint())).child("·")))
                .child(div().id(id).flex_none().text_color(rgb(color::text())).cursor_pointer().press().hover(|s| s.underline()).child("Details").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.details(&a, cx)
                })))
                .into_any_element()
        }
        Some(Doing::Done { what }) => div().text_color(rgb(color::good())).child(crate::tip::cut(what)).into_any_element(),
        _ => div().child(crate::tip::cut(f.line())).into_any_element(),
    }
}

pub fn action_of<V: Explorer>(g: &V, id: ElementId, f: &Found, cx: &mut Context<V>) -> AnyElement {
    if let Some(b) = g.doing(f).and_then(|d| doing_button(id.clone(), &d, &f.attr, cx)) {
        return b;
    }
    if let Some(entry) = g.listed(&f.attr).and_then(|_| g.entry_of(f)) {
        return small_action(id, "Open".into())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open(&entry, cx)
            }))
            .into_any_element();
    }
    match g.card_action(f) {
        Ok(label) if crate::online::offline() => small_action_off(id, label).into_any_element(),
        Ok(label) => {
            let attr = f.attr.clone();
            small_action(id, label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.put(&attr, None, cx)
                }))
                .into_any_element()
        }
        Err(why) => div().h(px(28.)).flex().items_center().text_size(px(text::META)).text_color(rgb(color::muted())).child(why).into_any_element(),
    }
}

fn hero<V: Explorer>(g: &V, f: &Found, cx: &mut Context<V>) -> Stateful<Div> {
    let (found, attr) = (f.clone(), f.attr.clone());
    let shot = f.screenshots.first().map(|s| img(std::path::PathBuf::from(s)).size_full().object_fit(ObjectFit::Cover));
    let stacked = crate::fit::narrower(600.);
    let words = div().when(!stacked, |d| d.w(px(300.)).flex_none()).p(px(22.)).flex().flex_col().gap(px(8.))
        .child(div().text_size(px(text::CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child("Today's App"))
        .child(app_icon(f, 48.))
        .child(div().type_size(text::DIALOG).font_weight(FontWeight::SEMIBOLD).line_clamp(2).text_ellipsis().child(f.name()))
        .child(match g.doing(f) {
            Some(Doing::Going { note: Some(_), .. } | Doing::Failed { .. } | Doing::Done { .. }) => div().h(px(38.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(line_of_app(g, "hero-line".into(), f, true, cx)),
            _ => div().h(px(38.)).text_size(px(text::CALLOUT)).line_height(px(19.)).text_color(rgb(color::muted())).line_clamp(2).text_ellipsis().child(f.line()),
        })
        .when(!stacked, |d| d.child(div().flex_1()))
        .child(div().flex().child(action_of(g, "hero-add".into(), f, cx)));
    let picture = div().when(!stacked, |d| d.flex_1().min_w_0().h_full()).when(stacked, |d| d.w_full().h(px(180.))).overflow_hidden().children(shot);
    div()
        .id("hero")
        .flex()
        .when(stacked, |d| d.flex_col())
        .when(!stacked, |d| d.h(px(256.)))
        .rounded(crate::look::round(crate::look::shape::CARD))
        .overflow_hidden()
        .border_1()
        .border_color(color::hairline())
        .bg(color::push())
        .cursor_pointer()
        .press()
        .children(if stacked { [picture, words] } else { [words, picture] })
        .on_click(cx.listener(move |this, _, _, cx| open(this, Some(found.clone()), attr.clone(), cx)))
}

fn tile<V: Explorer>(g: &V, id: &str, n: usize, f: &Found, cx: &mut Context<V>) -> Stateful<Div> {
    let (found, attr) = (f.clone(), f.attr.clone());
    div()
        .id(ElementId::NamedInteger(id.to_string().into(), n as u64))
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(14.))
        .min_w_0()
        .rounded(crate::look::round(crate::look::shape::CARD))
        .border_1()
        .border_color(color::hairline())
        .bg(rgb(color::panel()))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.bg(color::hover_pill()))
        .child(app_icon(f, 48.))
        .child(
            div().flex().flex_col().gap(px(2.)).min_w_0()
                .child(div().flex().items_center().gap(px(6.)).min_w_0().child(div().flex_none().max_w_full().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(f.name()))).child(crate::ui::marks(&format!("{id}-{n}"), f)))
                .child(match g.doing(f) {
                    Some(Doing::Going { note: Some(_), .. } | Doing::Failed { .. } | Doing::Done { .. }) => div().h(px(36.)).text_size(px(text::META)).line_height(px(18.)).text_color(rgb(color::muted())).child(line_of_app(g, ElementId::NamedInteger(format!("{id}-line").into(), n as u64), f, true, cx)),
                    _ => div().h(px(36.)).text_size(px(text::META)).line_height(px(18.)).text_color(rgb(color::muted())).line_clamp(2).text_ellipsis().child(f.line()),
                }),
        )
        .child(div().flex().child(action_of(g, ElementId::NamedInteger(format!("{id}-add").into(), n as u64), f, cx)))
        .on_click(cx.listener(move |this, _, _, cx| open(this, Some(found.clone()), attr.clone(), cx)))
}

fn row_head<V: Explorer>(title: &str, kind: Option<&'static str>, n: usize, cx: &mut Context<V>) -> Div {
    div().flex().items_center().justify_between().pt(px(6.))
        .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
        .child(
            div().id(ElementId::NamedInteger("see-all".into(), n as u64)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).cursor_pointer().press().hover(|s| s.text_color(rgb(color::text()))).child("See All ›").on_click(cx.listener(move |this, _, _, cx| {
                this.explore().kind = kind;
                this.explore().shown = PAGE;
                load(this, cx);
                cx.notify();
            })),
        )
}

pub fn browse<V: Explorer>(g: &mut V, cx: &mut Context<V>) -> Div {
    load(g, cx);
    let kind = g.explore().kind;
    let kinds = std::iter::once((None, "Featured")).chain(KINDS.iter().map(|(k, n)| (Some(*k), *n))).enumerate().map(|(i, (k, name))| {
        pill(ElementId::NamedInteger("kind".into(), i as u64), name, kind == k).h(px(28.)).text_size(px(text::META)).on_click(cx.listener(move |this, _, _, cx| {
            this.explore().kind = k;
            this.explore().shown = PAGE;
            load(this, cx);
            cx.notify();
        }))
    });
    let mut out = div().flex().flex_col().gap(px(12.)).child(div().flex().flex_wrap().gap(px(6.)).children(kinds));
    let (shown, list) = {
        let e = g.explore();
        (e.shown, e.list.as_ref().filter(|(k, _)| *k == kind).map(|(_, l)| l.clone()))
    };
    match list {
        Some(Ok(list)) if kind.is_none() => {
            feature(g, &list, cx);
            if let Some(f) = g.explore().featured.clone() {
                out = out.child(hero(g, &f, cx));
            }
            out = out.child(row_head("Most Used", None, 0, cx));
            let top: Vec<_> = list.iter().take(4).enumerate().map(|(n, f)| tile(g, "top", n, f, cx)).collect();
            out = out.child(crate::fit::grid(crate::fit::APP_CARD, 10., 4).children(top));
            // Each app once on the page: in the first row it's of.
            let mut shown: Vec<String> = list.iter().take(4).map(|f| f.attr.clone()).collect();
            for (r, (key, name)) in KINDS.iter().enumerate() {
                let apps: Vec<Found> = list.iter().filter(|f| !shown.contains(&f.attr) && f.categories.iter().any(|c| c == key)).take(4).cloned().collect();
                if apps.len() < 4 {
                    continue;
                }
                shown.extend(apps.iter().map(|f| f.attr.clone()));
                out = out.child(row_head(name, Some(*key), r + 1, cx));
                let tiles: Vec<_> = apps.iter().enumerate().map(|(n, f)| tile(g, key, n, f, cx)).collect();
                out = out.child(crate::fit::grid(crate::fit::APP_CARD, 10., 4).children(tiles));
            }
        }
        Some(Ok(list)) => {
            let shown = shown.min(list.len());
            let cards: Vec<_> = list[..shown].iter().enumerate().map(|(n, f)| card(g, n, f, cx)).collect();
            out = out.child(crate::fit::grid(crate::fit::APP_TILE, 8., 2).children(cards));
            if list.len() > shown {
                out = out.child(div().flex().child(pill("more-apps".into(), "Show More", false).on_click(cx.listener(|this, _, _, cx| {
                    this.explore().shown += PAGE * 2;
                    cx.notify();
                }))));
            }
        }
        Some(Err(why)) => out = out.child(super::failed("explore-again", "Couldn't load apps.", why, |this: &mut V, cx| {
            this.explore().list = None;
            load(this, cx);
        }, cx)),
        None => out = out.child(super::looking("explore-looking")),
    }
    out
}

/// `3.2.6` -> `3.2`: the release line a version is of.
fn line_of(v: &str) -> String {
    let mut parts = v.split(['.', '-']);
    match (parts.next(), parts.next()) {
        (Some(a), Some(b)) => format!("{a}.{b}"),
        _ => v.to_string(),
    }
}

/// `3.10.2` > `3.9`: numbers part by part.
fn newer(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |v: &str| v.split(['.', '-']).map(|p| (p.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u64>().unwrap_or(0), p.to_string())).collect::<Vec<_>>();
    key(a).cmp(&key(b))
}

/// Who an app's Install is for, and what's said of it under the switch: (for everyone, whether
/// the person may pick, the line).
pub fn install_for(g: &Shell, f: &Found) -> (bool, bool, String) {
    let (for_system, may_pick, said) = install_line(g, f);
    let more = if for_system { super::apps::everyone_here().map(|s| format!(" {s}")).unwrap_or_default() } else { String::new() };
    (for_system, may_pick, format!("{said}{more}"))
}

fn install_line(g: &Shell, f: &Found) -> (bool, bool, &'static str) {
    if f.flathub() {
        return (false, false, "Only for you.");
    }
    // A Mac's nami installs for everyone with sudo alone, in Terminal.
    if crate::look::MAC {
        return (false, false, "Only for you.");
    }
    if g.sets_up_system(&f.attr) {
        return (true, false, "It sets up the computer, so it's for everyone. Needs an administrator's password.");
    }
    if g.explore.for_system {
        (true, true, "For everyone on this computer. Needs an administrator's password.")
    } else {
        (false, true, "Only for you.")
    }
}

/// The lines an install adds to `file`: the import, and the name in `packages`; or its line in a
/// file that's in YAML.
pub fn file_lines(file: &str, attr: &str, version: Option<&str>) -> String {
    if file.ends_with(".yaml") || file.ends_with(".yml") {
        return format!("{file}\npackages:\n  - {attr}{}", version.map(|v| format!(": \"{v}\"")).unwrap_or_default());
    }
    let entry = match version {
        Some(v) => json!({ attr: v }),
        None => json!(attr),
    };
    let whole = crate::nami::in_language("user", "me", "", &serde_yaml::to_value(json!({ "packages": [entry] })).unwrap_or_default());
    let mut out = format!("{file}\n");
    for l in whole.lines().filter(|l| !l.starts_with("user ") && *l != "}") {
        out += l.strip_prefix('\t').unwrap_or(l);
        out.push('\n');
    }
    out.trim_end().to_string()
}

pub fn command_for(attr: &str, version: Option<&str>, for_system: bool) -> String {
    let what = match version {
        Some(v) => format!("{attr}@{v}"),
        None => attr.to_string(),
    };
    if for_system { format!("nami install --system {what}") } else { format!("nami install {what}") }
}

/// An app's Get, Install or Open, as an App Store's: a compact pill in the accent, tinted, its
/// words in the accent.
pub fn get_button(id: &'static str, label: impl Into<gpui::SharedString>, enabled: bool) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex_none()
        .h(px(30.))
        .min_w(px(84.))
        .px(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        // (The accent as a tint: deeper in light, where its soft mix is too faint to see.)
        .bg(if color::DARK.load(std::sync::atomic::Ordering::Relaxed) { rgb(color::accent_soft()) } else { gpui::rgba((color::accent_fill() << 8) | 0x2e) })
        .text_color(rgb(color::accent()))
        .text_size(px(text::CALLOUT))
        .font_weight(FontWeight::SEMIBOLD)
        .role(gpui::Role::Button)
        .child(label.into());
    if enabled { b.cursor_pointer().hover(|s| s.opacity(0.85)).press() } else { b.opacity(0.45) }
}

/// The grey pill beside it (Remove, Cancel).
fn grey_pill(id: &'static str, label: &'static str) -> Stateful<Div> {
    crate::look::push_button(id, label, false, true).h(px(30.)).px(px(16.)).font_weight(FontWeight::SEMIBOLD)
}

/// A quiet pop-up button for one of `choices` (value, words), its menu under it, the picked one
/// ticked; what's chosen goes to `chose`.
fn quiet_popup(id: &'static str, label: &str, choices: Vec<(String, String)>, current: &str, chose: impl Fn(&mut Shell, String, &mut Context<Shell>) + 'static, cx: &mut Context<Shell>) -> Stateful<Div> {
    use crate::menu::{Entry, Place};
    let picked = choices.iter().find(|(v, _)| v == current).map_or_else(|| current.to_string(), |(_, l)| l.clone());
    let entries: Vec<Entry> = choices.iter().enumerate().map(|(i, (v, l))| Entry::new(i as i32, l.clone()).ticked(v == current)).collect();
    let values: Vec<String> = choices.into_iter().map(|(v, _)| v).collect();
    let chose: std::rc::Rc<dyn Fn(&mut Shell, String, &mut Context<Shell>)> = std::rc::Rc::new(chose);
    let open = std::rc::Rc::new(move |at: gpui::Point<gpui::Pixels>, keys: bool, window: &mut gpui::Window, cx: &mut Context<Shell>| {
        let (me, values, chose) = (cx.entity().downgrade(), values.clone(), chose.clone());
        let chosen = std::rc::Rc::new(move |i: i32, cx: &mut gpui::App| {
            let Some(value) = values.get(i as usize).cloned() else { return };
            let chose = chose.clone();
            let _ = me.update(cx, move |this, cx| chose(this, value, cx));
        });
        let anchor = crate::ui::popup_at(id, at);
        if keys {
            crate::menu::open_by_keys(window.window_handle(), anchor, Place::Below, entries.clone(), chosen, cx);
        } else {
            crate::menu::open(window.window_handle(), anchor, Place::Below, entries.clone(), chosen, cx);
        }
    });
    let by_keys = open.clone();
    crate::ui::popup(id, picked.clone())
        .h(px(24.))
        .text_size(px(text::META))
        .role(gpui::Role::ComboBox)
        .aria_label(label.to_string())
        .aria_value(picked)
        .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |_, e: &gpui::MouseDownEvent, window, cx| {
            cx.stop_propagation();
            open(e.position, false, window, cx)
        }))
        .on_click(cx.listener(move |_, e: &gpui::ClickEvent, window, cx| {
            if e.is_keyboard() {
                by_keys(e.position(), true, window, cx);
            }
        }))
}

/// The sources an app's page offers, nixpkgs' first, then Flathub's, Homebrew's and the
/// AUR's: its own attr, `same`'s and `also`'s.
pub fn sources_of(f: &Found) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for s in std::iter::once(&f.attr).chain(&f.same).chain(&f.also) {
        if !all.contains(s) {
            all.push(s.clone());
        }
    }
    all.sort_by_key(|s| match s {
        s if s.starts_with("flathub:") => 1,
        s if s.starts_with("cask:") || s.starts_with("formula:") => 2,
        s if nami::is_aur(s) => 3,
        s if s.starts_with("appstore:") => 4,
        _ => 0,
    });
    all
}

/// A source's name on its segment.
pub fn source_name(attr: &str) -> &'static str {
    if attr.starts_with("flathub:") {
        nami::Origin::Flathub.name()
    } else if attr.starts_with("cask:") || attr.starts_with("formula:") {
        nami::Origin::Homebrew.name()
    } else if attr.starts_with("appstore:") {
        nami::Origin::AppStore.name()
    } else if nami::is_aur(attr) {
        nami::Origin::Aur.name()
    } else {
        nami::Origin::Nixpkgs.name()
    }
}

/// Whether a file lists the app from exactly this source: a catalog name bare or as
/// `nixpkgs:`, a cask only as `cask:`.
fn source_listed(g: &Shell, source: &str) -> bool {
    let t = Target::for_app(g, source);
    t.listed.iter().any(|e| {
        super::without_nixpkgs(super::entry_key(e)) == source
    })
}

/// The page of the same app from source `attr`, until `nami info` answers: what's known, its
/// source's own name and marks.
pub fn other_source(f: &Found, attr: &str) -> Found {
    let mut o = f.clone();
    o.also = sources_of(f).into_iter().filter(|s| s != attr).collect();
    o.attr = attr.to_string();
    o.source = match nami::origin_of(attr) {
        nami::Origin::Flathub => Some("flathub".into()),
        nami::Origin::Homebrew if attr.starts_with("formula:") => Some("formula".into()),
        nami::Origin::Homebrew => Some("cask".into()),
        nami::Origin::AppStore => Some("appstore".into()),
        nami::Origin::Aur => Some("aur".into()),
        _ => None,
    };
    o.same = Vec::new();
    (o.version, o.publisher, o.license, o.installed, o.builds_here, o.unavailable) = (String::new(), None, None, false, false, None);
    (o.effects, o.effect_tags, o.screenshots) = (Vec::new(), Vec::new(), Vec::new());
    o
}

/// Newest first: (the line to keep it at, that line's newest version).
pub fn release_lines(list: &[Version], newest: &str) -> Vec<(String, String)> {
    let mut lines: Vec<(String, String)> = Vec::new();
    for v in list {
        let l = line_of(&v.version);
        match lines.iter_mut().find(|(k, _)| *k == l) {
            Some((_, best)) if newer(&v.version, best).is_gt() => *best = v.version.clone(),
            Some(_) => {}
            None => lines.push((l, v.version.clone())),
        }
    }
    if !newest.is_empty() && !lines.iter().any(|(l, _)| *l == line_of(newest)) {
        lines.push((line_of(newest), newest.to_string()));
    }
    lines.sort_by(|a, b| newer(&b.1, &a.1));
    lines
}

pub fn app_page(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    use crate::ui::{quiet, sheet};
    let Some(view) = g.explore.app.clone() else { return div() };
    let attr = view.attr.clone();
    let f = match (&view.info, &view.first) {
        (Some(Ok(f)), _) => f.clone(),
        (_, Some(f)) => f.clone(),
        _ => serde_json::from_value(json!({ "attr": attr })).expect("a Found needs only its attr"),
    };
    // `nami info` doesn't say what a package does besides; the search did.
    let mut f = f;
    if !f.has_effects() {
        if let Some(first) = view.first.as_ref() {
            (f.effects, f.effect_tags) = (first.effects.clone(), first.effect_tags.clone());
        }
    }
    if f.also.is_empty() {
        f.also = view.first.as_ref().map(|first| first.also.clone()).unwrap_or_default();
    }
    if f.same.is_empty() {
        f.same = view.first.as_ref().map(|first| first.same.clone()).unwrap_or_default();
    }
    let listed = g.listed(&attr);
    let pinned: Option<String> = listed.clone().flatten();
    let back_to = g.back_to();
    let page = div().flex().flex_col().gap(px(22.)).pt(px(14.)).child(
        div().flex().child(crate::ui::link("app-back", format!("‹ {back_to}")).text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).on_click(cx.listener(|this, _, _, cx| {
            this.explore.app = None;
            cx.notify();
        }))),
    );

    let doing = g.doing(&f);
    let busy = matches!(doing, Some(Doing::Waiting | Doing::Going { .. }));
    let asking = listed.is_some() && g.asking_remove(&attr);
    let open = g.entry_of(&f).filter(|_| listed.is_some() && !busy && !asking);
    let (for_system, may_pick, said) = install_for(g, &f);
    let narrow = crate::fit::narrower(640.);
    // Beside the app's name, as an App Store's: a Get pill in the accent, the choices quiet under it.
    let mut install = div().flex().flex_col().gap(px(8.)).when(!narrow, |d| d.w(px(250.)).flex_none().items_end().pt(px(8.))).when(narrow, |d| d.w_full().items_start());
    let offline = offline_why();
    g.note_install(install_shown(listed.is_some(), g.action(&f).is_ok(), busy || matches!(doing, Some(Doing::Pending { .. })) || asking, f.unavailable.is_some(), offline.is_some()));
    let small = |t: String| div().text_size(px(text::META)).line_height(px(16.)).text_color(rgb(color::muted())).when(!narrow, |d| d.text_right()).child(t);
    let pair = |a: gpui::Stateful<Div>, b: gpui::Stateful<Div>| div().flex().gap(px(8.)).child(a).child(b);
    // The same app from more than one source; each is its own page, nixpkgs' first.
    let sources = sources_of(&f);
    let installed_from = sources.iter().find(|s| source_listed(g, s)).cloned();
    let elsewhere = installed_from.clone().filter(|s| *s != attr && listed.is_none());
    // Installed from this page's source: picking another asks to switch to it, in place.
    let installed_here = listed.is_some() && installed_from.as_deref() == Some(attr.as_str());
    let switching_to = g.explore.switching.clone().filter(|s| installed_here && *s != attr && sources.contains(s));
    let mut choices = Vec::new();
    if sources.len() > 1 && !busy && !asking && switching_to.is_none() {
        let names: Vec<(String, String)> = sources.iter().map(|s| (s.clone(), source_name(s).to_string())).collect();
        let found = f.clone();
        let label = if installed_here { "Source" } else { "From" };
        choices.push(
            div().relative().flex().items_center().gap(px(6.)).child(small(label.into())).child(quiet_popup("app-from-pick", label, names, &attr, move |this, s, cx| {
                if installed_here {
                    this.explore.switching = Some(s).filter(|s| *s != found.attr);
                    return cx.notify();
                }
                this.explore.switching = None;
                let other = other_source(&found, &s);
                crate::pages::explore::open(this, Some(other), s, cx);
            }, cx)).child(crate::look::placed("app-from")),
        );
    }
    match (&listed, g.action(&f)) {
        _ if busy => {
            let (label, turning) = match &doing {
                Some(Doing::Going { label, .. }) => (label.as_str(), true),
                _ => ("Waiting", false),
            };
            install = install.child(busy_pill("app-spin".into(), label, turning).h(px(30.)).justify_center().text_size(px(text::CALLOUT)));
        }
        _ if matches!(doing, Some(Doing::Failed { download: true, .. })) && offline.is_some() => {
            install = install.child(get_button("app-retry", "Try Again", false));
            install = install.child(offline_line(offline.clone().unwrap_or_default()));
        }
        _ if matches!(doing, Some(Doing::Failed { .. })) => {
            let a = attr.clone();
            install = install.child(get_button("app-retry", "Try Again", true).on_click(cx.listener(move |this, _, _, cx| this.retry(&a, cx))));
            install = install.child(div().text_size(px(text::META)).child(line_of_app(g, "app-failed".into(), &f, true, cx)));
        }
        _ if matches!(doing, Some(Doing::Pending { .. })) => {
            let adding = matches!(doing, Some(Doing::Pending { install: true }));
            let a = attr.clone();
            install = install.child(div().flex().gap(px(8.)).items_center().child(changing_pill(if adding { "Will install" } else { "Will remove" }.into()).h(px(30.)).justify_center()).child(grey_pill("app-undo", "Cancel").on_click(cx.listener(move |this, _, _, cx| {
                if adding {
                    this.take_off(&a, cx)
                } else {
                    this.put(&a, None, cx)
                }
            }))));
        }
        _ if asking => {
            let a = attr.clone();
            install = install
                .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(format!("Remove {}?", f.name())))
                .child(small("You can undo this in History.".into()))
                .child(pair(
                    grey_pill("app-keep", "Cancel").on_click(cx.listener(|this, _, _, cx| this.ask_remove(None, cx))),
                    crate::look::destructive_button("app-off", "Remove").h(px(30.)).px(px(18.)).rounded_full().justify_center().text_size(px(text::CALLOUT)).on_click(cx.listener(move |this, _, _, cx| {
                        this.ask_remove(None, cx);
                        this.take_off(&a, cx)
                    })),
                ));
        }
        (Some(_), _) if switching_to.is_some() => {
            let to = switching_to.clone().unwrap_or_default();
            let (from_name, to_name) = (source_name(&attr), source_name(&to));
            let file = Target::for_app(g, &attr).said(g);
            let (a, t, found) = (attr.clone(), to.clone(), f.clone());
            install = install
                .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(format!("Switch to {to_name}?")))
                .child(small(format!("The {from_name} one is replaced in {file}. You can undo this in History.")))
                .child(pair(
                    grey_pill("app-switch-keep", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.explore.switching = None;
                        cx.notify();
                    })),
                    get_button("app-switch", "Switch", offline.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                        this.explore.switching = None;
                        switch_source(this, &a, &t, cx);
                        let other = other_source(&found, &t);
                        self::open(this, Some(other), t.clone(), cx);
                    })),
                ));
        }
        (Some(_), _) => {
            let a = attr.clone();
            let text = match &pinned {
                Some(v) => format!("{}, kept at {v}", g.listed_text(&attr)),
                None => g.listed_text(&attr),
            };
            let remove = grey_pill("app-ask-off", "Remove").on_click(cx.listener(move |this, _, _, cx| this.ask_remove(Some(&a), cx)));
            install = match open.clone() {
                Some(entry) => install.child(pair(get_button("app-open", "Open", true).on_click(cx.listener(move |this, _, _, cx| this.open(&entry, cx))), remove)),
                None => install.child(remove),
            };
            install = install.child(small(text));
        }
        (None, Ok(_)) if f.unavailable.is_some() => install = install.child(small(f.unavailable.clone().unwrap_or_default())),
        // Installed from another source: switching takes that one out and puts this one in, asked first.
        (None, Ok(_)) if elsewhere.is_some() => {
            let old = elsewhere.clone().unwrap_or_default();
            let (from, to) = (source_name(&old), source_name(&attr));
            if g.explore.switching.as_deref() == Some(attr.as_str()) {
                let a = attr.clone();
                install = install
                    .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(format!("Switch to {to}?")))
                    .child(small(format!("The {from} one is replaced in {}. You can undo this in History.", Target::for_app(g, &old).said(g))))
                    .child(pair(
                        grey_pill("app-switch-keep", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                            this.explore.switching = None;
                            cx.notify();
                        })),
                        get_button("app-switch", "Switch", offline.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                            this.explore.switching = None;
                            switch_source(this, &old, &a, cx);
                        })),
                    ));
            } else {
                let a = attr.clone();
                install = install.child(div().flex().flex_wrap().gap(px(4.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(format!("Installed from {from} ·")).child(crate::ui::link("app-switch-ask", format!("Switch to {to}")).on_click(cx.listener(move |this, _, _, cx| {
                    this.explore.switching = Some(a.clone());
                    cx.notify();
                }))));
            }
        }
        // Offline: Install greyed, and why, in place of who it's for.
        (None, Ok(label)) if offline.is_some() => {
            install = install.child(get_button("app-add", label, false)).child(offline_line(offline.clone().unwrap_or_default()));
        }
        (None, Ok(label)) => {
            let label = if super::community::have(g, &f).is_some_and(|h| h.same) { "Add Setup".to_string() } else { label };
            let a = attr.clone();
            let version = g.explore.pick.clone();
            install = install.child(get_button("app-add", label, true).relative().child(crate::look::placed("app-add")).on_click(cx.listener(move |this, _, _, cx| {
                let for_system = install_for(this, &this.explore.app.as_ref().and_then(|v| v.info.clone().and_then(Result::ok).or(v.first.clone())).unwrap_or_else(|| serde_json::from_value(json!({ "attr": a })).expect("a Found needs only its attr"))).0;
                let value = match &version {
                    Some(v) => json!({ a.clone(): v }),
                    None => json!(a),
                };
                if for_system && !this.sets_up_system(&a) {
                    let t = Target { for_system: true, ..Target::file(this, true) };
                    if super::community::asks(this, &a) {
                        return super::community::ask(this, t, &a, cx);
                    }
                    put(this, t, &a, value, cx)
                } else {
                    this.put(&a, version.clone(), cx)
                }
            })));
            // Who it's for: you, or everyone (an admin's password), where there's a choice.
            if may_pick && !f.flathub() && !crate::look::MAC {
                let whom = vec![("me".to_string(), "Just Me".to_string()), ("all".to_string(), "Everyone".to_string())];
                choices.push(div().flex().items_center().gap(px(6.)).child(small("For".into())).child(quiet_popup("app-for", "For", whom, if for_system { "all" } else { "me" }, |this, w, cx| {
                    this.explore.for_system = w == "all";
                    cx.notify();
                }, cx)));
            }
            if for_system {
                install = install.child(small(said));
            }
        }
        (None, Err(why)) => install = install.child(small(why)),
    }
    if !choices.is_empty() {
        install = install.child(div().flex().flex_wrap().items_center().gap_x(px(12.)).gap_y(px(6.)).when(!narrow, |d| d.justify_end()).children(choices));
    }

    let licence = if f.unfree { "Not free software" } else { "Free software" };
    // Where it's from, first, with its source's mark; then what it does besides, as tags.
    let by = f.publisher.as_ref().filter(|_| f.flathub()).map(|p| format!("by {p}")).or_else(|| f.publisher.as_ref().filter(|_| f.aur()).map(|p| format!("maintained by {p}")));
    // Casks don't say their licence; the AUR's say theirs in their own words.
    let rest = [by, (!f.version.is_empty()).then(|| format!("Version {}", f.version)), (!f.cask() && !f.aur()).then(|| licence.to_string())].into_iter().flatten().collect::<Vec<_>>();
    let origin = f.origin();
    let meta = div().flex().flex_wrap().items_center().gap(px(6.))
        .child(crate::icons::source_mark("app-src", origin.mark(), origin.said(), 14., color::muted()))
        .child(div().child(f.from_said()))
        .children(rest.into_iter().map(|r| div().child(format!("· {r}"))))
        .children(f.effect_tags.iter().map(|t| crate::ui::effect_tag(t.clone())));
    let head = div().flex().items_start().gap(px(if narrow { 16. } else { 24. }))
        .child(app_icon(&f, if narrow { 72. } else { 104. }))
        .child(
            div().flex_1().min_w_0().pt(px(if narrow { 2. } else { 6. })).flex().flex_col().gap(px(6.))
                .child(div().text_size(px(text::TITLE)).line_height(px(32.)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(f.name()))
                .child(div().text_size(px(text::SECTION)).text_color(rgb(color::text())).opacity(0.8).child(line_of_app(g, "app-line".into(), &f, false, cx)))
                .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(meta)),
        );
    // A community package's page is laid out its own way (community::page), with this Install.
    let (mut page, community_install) = if f.community() { (page, Some(install)) } else { (if narrow { page.child(head).child(install) } else { page.child(head.child(install)) }, None) };

    // Installed from another source: the file a switch changes.
    let target = Target::for_app(g, elsewhere.as_deref().unwrap_or(&attr));
    // Listed in one of your package folders: that file.
    let file = match (&target.folder, &target.file) {
        (Some(_), Some(f)) if listed.is_some() || elsewhere.is_some() => crate::nami::shown_path(f),
        _ => if for_system { g.file(true) } else { g.file(false) }.map(|p| crate::nami::shown_path(&p)).unwrap_or_else(|| crate::nami::shown_path(&crate::nami::user_file())),
    };
    let kept = if listed.is_some() { pinned.clone() } else { g.explore.pick.clone() };
    // Its line as the file has it, else as Install writes it (`nixpkgs:gimp`).
    let line = match target.entry(&attr) {
        Some(Value::String(s)) => s,
        Some(Value::Object(m)) => m.keys().next().cloned().unwrap_or_else(|| attr.clone()),
        _ => g.written(&json!(attr)).as_str().map(String::from).unwrap_or_else(|| attr.clone()),
    };
    let mut versions = sheet().when(!narrow, |d| d.flex_1()).min_w_0().p(px(18.)).flex().flex_col().gap(px(10.)).child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Version"));
    // A Mac's catalog has only each package's newest version, so far.
    let mac_newest_only = crate::look::MAC && match &view.versions {
        Some(Err(_)) => true,
        Some(Ok(list)) => release_lines(list, &f.version).len() <= 1,
        None => false,
    };
    match &view.versions {
        _ if f.aur() => {
            let now = if f.version.is_empty() { String::new() } else { format!("Version {}. ", f.version) };
            versions = versions.child(quiet(format!("{now}The AUR has only the newest version of a package.")));
        }
        _ if f.cask() => {
            let now = if f.version.is_empty() { String::new() } else { format!("Version {}. ", f.version) };
            versions = versions.child(quiet(format!("{now}Homebrew's casks have only the newest version of an app.")));
        }
        _ if f.formula() => {
            let now = if f.version.is_empty() { String::new() } else { format!("Version {}. ", f.version) };
            versions = versions.child(quiet(format!("{now}Homebrew's formulae have only the newest version of a tool.")));
        }
        _ if f.appstore() => {
            let now = if f.version.is_empty() { String::new() } else { format!("Version {}. ", f.version) };
            versions = versions.child(quiet(format!("{now}The App Store installs only an app's current version, and updates it.")));
        }
        Some(_) if mac_newest_only => {
            let now = if f.version.is_empty() { String::new() } else { format!("Version {}. ", f.version) };
            versions = versions.child(quiet(format!("{now}Earlier versions aren't available on a Mac yet.")));
        }
        None => versions = versions.child(quiet("Loading versions…")),
        Some(Err(_)) => versions = versions.child(quiet("Couldn't load the versions. Try again later.")),
        Some(Ok(list)) => {
            let newest = list.iter().find(|v| v.date.is_empty()).map(|v| v.version.clone()).unwrap_or_else(|| f.version.clone());
            let lines = release_lines(list, &newest);
            let shown = if view.all { lines.len() } else { lines.len().min(6) };
            let chips = lines.iter().take(shown).enumerate().map(|(i, (line, best))| {
                let is_newest = i == 0;
                let on = match &kept {
                    Some(k) => *k == *line || *k == *best,
                    None => is_newest,
                };
                let label = if is_newest { format!("{best} · newest") } else { best.clone() };
                let (a, pick) = (attr.clone(), (!is_newest).then(|| line.clone()));
                let installed = listed.is_some();
                div()
                    .id(ElementId::NamedInteger("version".into(), i as u64))
                    .px(px(12.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .rounded(crate::look::round(crate::look::shape::ROW))
                    .font_family("Geist Mono")
                    .text_size(px(text::CALLOUT))
                    .cursor_pointer()
                    .when(on, |d| d.bg(crate::ui::ink(0x17)).font_weight(FontWeight::SEMIBOLD))
                    .when(!on, |d| d.border_1().border_color(crate::ui::ink(0x24)).text_color(rgb(color::muted())).hover(|s| s.bg(color::hover_pill())))
                    .press_row()
                    .child(label)
                    .when(!on, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            if installed {
                                this.put(&a, pick.clone(), cx)
                            } else {
                                this.explore.pick = pick.clone();
                                cx.notify();
                            }
                        }))
                    })
            });
            versions = versions.child(div().flex().flex_wrap().gap(px(6.)).children(chips));
            versions = versions.child(quiet("Pick an older version to keep it. It won't be updated past that version."));
            if lines.len() > 6 {
                let all = view.all;
                versions = versions.child(crate::ui::link("all-versions", if all { "Show Fewer".to_string() } else { format!("Show All {} Versions", lines.len()) }).text_size(px(text::CALLOUT)).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(v) = this.explore.app.as_mut() {
                        v.all = !all;
                    }
                    cx.notify();
                })));
            }
        }
    }
    let mono = |t: String| div().max_w_full().min_w_0().font_family("Geist Mono").text_size(px(text::META)).child(crate::tip::cut(t));
    let command = command_for(&line, kept.as_deref(), for_system && !f.flathub());
    let in_file = sheet().when(!narrow, |d| d.flex_1()).min_w_0().p(px(18.)).flex().flex_col().gap(px(10.))
        .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("In Your File"))
        .child(crate::ui::code_block(file_lines(&file, &line, kept.as_deref())))
        .child(div().flex().flex_wrap().items_center().gap(px(6.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("The same as").child(mono(command.clone())).child(copy_button(g, "copy-command", "command", command.clone(), cx)).child("in a terminal."));
    if let Some(install) = community_install {
        super::community::look(g, &attr, cx);
        return super::community::page(g, &f, page, install, in_file, narrow, cx);
    }
    // What it does besides installing its program, exactly, when it does anything.
    if f.has_effects() {
        super::community::look(g, &attr, cx);
        page = page.children(super::community::effects_box(g, &f, true));
    }
    page = page.child(div().flex().when(narrow, |d| d.flex_col()).gap(px(16.)).child(versions).child(in_file));

    let fact = |label: &str, value: AnyElement| div().flex().items_center().gap(px(6.)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::text())).child(label.to_string())).child(value);
    let text_el = |t: String| div().child(crate::tip::cut(t)).into_any_element();
    let mut facts = Vec::new();
    if !f.cask() && !f.appstore() {
        facts.push(fact("Licence", text_el(f.license.clone().unwrap_or_else(|| licence.to_string()))));
    }
    // (A web page only: an address of another kind isn't opened.)
    if let Some(url) = f.homepage.clone().filter(|u| web_address(u)) {
        let shown = url.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").trim_end_matches('/').to_string();
        facts.push(fact("Website", crate::ui::link("app-site", shown).on_click(move |_, _, cx| cx.open_url(&url)).into_any_element()));
    }
    if f.builds_here {
        facts.push(fact("Built", text_el("On this computer, during installation".into())));
    }
    // Exactly as a nami file has it, its version and its source, each to copy.
    let copyable = |g: &Shell, id: &'static str, what: &str, shown: String, mono: bool, cx: &mut Context<Shell>| {
        div().flex().items_center().gap(px(2.)).child(div().when(mono, |d| d.font_family("Geist Mono")).child(shown.clone())).child(copy_button(g, id, what, shown, cx)).into_any_element()
    };
    facts.push(fact("Package", copyable(g, "copy-entry", "entry", line.clone(), true, cx)));
    if !f.version.is_empty() {
        facts.push(fact("Version", copyable(g, "copy-version", "version", f.version.clone(), true, cx)));
    }
    facts.push(fact("Source", copyable(g, "copy-source", "source", source_name(&attr).to_string(), false, cx)));
    page = page.child(div().flex().flex_wrap().gap_x(px(28.)).gap_y(px(8.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).children(facts));
    if crate::look::MAC {
        page = page.child(crate::look::footnote(if f.cask() { super::discover::MAC_CASKS } else { super::MAC_APPS }));
    }

    let shots: Vec<String> = match &view.info {
        Some(Ok(f)) => f.screenshots.clone(),
        _ => Vec::new(),
    };
    let shot = view.shot.min(shots.len().saturating_sub(1));
    if !shots.is_empty() {
        let big = img(std::path::PathBuf::from(&shots[shot])).size_full().object_fit(ObjectFit::Contain);
        let n = shots.len();
        let shot_h = (crate::fit::page() * 0.62).clamp(220., 380.);
        let arrow = |id: &'static str, glyph: &'static str, to: usize| {
            div().id(id).absolute().top(px(shot_h / 2. - 18.)).size(px(36.)).rounded_full().bg(rgb(color::panel())).border_1().border_color(color::hairline()).flex().items_center().justify_center().text_size(px(18.)).cursor_pointer().press_row().hover(|s| s.bg(color::hover_pill())).child(glyph).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(v) = this.explore.app.as_mut() {
                    v.shot = to;
                }
                cx.notify();
            }))
        };
        let mut frame = div().relative().h(px(shot_h)).w_full().overflow_hidden().rounded(crate::look::round(crate::look::shape::CARD)).bg(color::push()).p(px(10.)).child(big);
        if n > 1 {
            frame = frame.child(arrow("shot-back", "‹", (shot + n - 1) % n).left(px(12.))).child(arrow("shot-next", "›", (shot + 1) % n).right(px(12.)));
        }
        let mut gallery = div().flex().flex_col().gap(px(8.)).child(frame);
        if shots.len() > 1 {
            gallery = gallery.child(div().flex().flex_wrap().gap(px(8.)).children(shots.iter().enumerate().map(|(i, s)| {
                div().id(ElementId::NamedInteger("shot".into(), i as u64)).w(px(120.)).h(px(72.)).overflow_hidden().rounded(crate::look::round(6.)).bg(color::push()).p(px(3.)).border_2()
                    .border_color(if i == shot { crate::ui::ink(0x60) } else { crate::ui::ink(0x00) })
                    .cursor_pointer()
                    .press()
                    .child(img(std::path::PathBuf::from(s)).size_full().object_fit(ObjectFit::Contain))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(v) = this.explore.app.as_mut() {
                            v.shot = i;
                        }
                        cx.notify();
                    }))
            })));
        }
        page = page.child(gallery);
    }
    if let Some(about) = f.about.clone().or(f.description.clone().filter(|d| Some(d) != f.summary.as_ref())) {
        page = page.child(div().text_size(px(text::BODY)).line_height(px(22.)).max_w(px(680.)).child(about));
    }

    if !view.similar.is_empty() {
        let tiles: Vec<_> = view.similar.iter().enumerate().map(|(n, f)| card(g, n, f, cx)).collect();
        page = page.child(div().flex().flex_col().gap(px(12.)).child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child("More Like This")).child(crate::fit::grid(crate::fit::APP_TILE, 12., 4).children(tiles)));
    }
    page
}

/// An address that opens in the browser: http or https, nothing else (file:, a program's own).
pub fn web_address(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && lower.len() > "https://".len()
}

#[cfg(test)]
mod web_tests {
    #[test]
    fn a_website_is_a_web_address() {
        assert!(super::web_address("https://www.gimp.org/"));
        assert!(super::web_address("http://example.com"));
        assert!(!super::web_address("file:///etc/passwd"));
        assert!(!super::web_address("javascript:alert(1)"));
        assert!(!super::web_address("steam://run/1"));
        assert!(!super::web_address("https://"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(attr: &str, also: &[&str]) -> Found {
        serde_json::from_value(json!({ "attr": attr, "also": also })).unwrap()
    }

    /// Switching an app a package folder lists changes that folder's file, its line where it
    /// is, the comments kept; a kept version doesn't carry over, its setup does.
    #[test]
    fn a_switch_changes_the_line_in_the_file_that_lists_it() {
        let dir = std::env::temp_dir().join(format!("nami-gui-switch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dev/go")).unwrap();
        let user = "packages:\n  - ./dev  # coding\n  - nixpkgs:gimp\n";
        let dev = "packages:\n  - ./go\n";
        let go = "# Go\npackages:\n  - nixpkgs:air\n  - nixpkgs:go  # the compiler\n  - nixpkgs:gopls:\n      version: \"0.20\"\n      ~/.config/gopls.json: {}\n\nenv:\n  GOPATH: x  # mine\n";
        std::fs::write(dir.join("user.nami"), user).unwrap();
        std::fs::write(dir.join("dev/package.nami"), dev).unwrap();
        std::fs::write(dir.join("dev/go/package.nami"), go).unwrap();
        let value = crate::folders::read(&dir.join("user.nami")).unwrap();
        let folders = crate::folders::walk(&dir.join("user.nami"), &value, &dir, &crate::folders::read);
        let switch = |attr: &str, to: &str| {
            let t = Target::in_folders(&folders, attr).expect("listed in a folder");
            assert_eq!(t.folder.as_deref(), Some("dev/go/package.nami"));
            let old = t.entry(attr).unwrap();
            let with = crate::pages::written_value(&switched(&old, to), false);
            let op = json!({ "replace": { "path": ["packages"], "value": old, "with": with } });
            let file = t.file.unwrap();
            crate::config_edit::apply(&std::fs::read_to_string(&file).unwrap(), &crate::config_edit::Op::from_json(&op.to_string()).unwrap()).unwrap()
        };
        assert_eq!(switch("go", "aur:go"), go.replace("  - nixpkgs:go  # the compiler", "  - aur:go  # the compiler"));
        let gopls = switch("gopls", "flathub:org.gopls.Gopls");
        let parsed: Value = serde_json::to_value(crate::nami::yaml(&gopls).unwrap()).unwrap();
        assert_eq!(parsed["packages"][2], json!({ "flathub:org.gopls.Gopls": { "~/.config/gopls.json": {} } }), "{gopls}");
        assert!(gopls.ends_with("\n\nenv:\n  GOPATH: x  # mine\n"), "{gopls}");
        assert!(gopls.starts_with("# Go\npackages:\n  - nixpkgs:air\n  - nixpkgs:go  # the compiler\n"), "{gopls}");
        // In your own file: not a folder's.
        assert!(Target::in_folders(&folders, "gimp").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_version_doesnt_carry_over_to_another_source() {
        assert_eq!(switched(&json!("firefox"), "flathub:org.mozilla.firefox"), json!("flathub:org.mozilla.firefox"));
        assert_eq!(switched(&json!({ "firefox": "150" }), "cask:firefox"), json!("cask:firefox"));
        assert_eq!(switched(&json!({ "nixpkgs:fish": { "login-shell": true, "version": "4" } }), "aur:fish"), json!({ "aur:fish": { "login-shell": true } }));
    }

    #[test]
    fn todays_app_is_never_for_another_system() {
        let app = |attr: &str, summary: &str| -> Found { serde_json::from_value(json!({ "attr": attr, "summary": summary })).unwrap() };
        assert!(for_another_system(&app("mediawriter", "Create a Fedora live USB drive")));
        assert!(for_another_system(&app("flathub:org.fedoraproject.MediaWriter", "A tool to write images")));
        assert!(for_another_system(&app("flathub:io.github.kolunmi.Bazaar", "Discover and install apps")));
        assert!(for_another_system(&app("rpi-imager", "Raspberry Pi imaging utility")));
        assert!(for_another_system(&app("flathub:com.mattjakeman.ExtensionManager", "Browse, install and manage GNOME Shell Extensions")));
        assert!(for_another_system(&app("flathub:page.tesk.Refine", "Tweak various aspects of GNOME")));
        assert!(for_another_system(&app("gnome-tweaks", "Tweak advanced GNOME settings")));
        assert!(!for_another_system(&app("firefox", "Fast, Private & Safe Web Browser")));
        assert!(!for_another_system(&app("flathub:org.kicad.KiCad", "An EDA suite for schematic and circuit board design")));
    }

    #[test]
    fn an_app_from_more_than_one_source_offers_each_nixpkgs_first() {
        assert_eq!(sources_of(&found("gimp", &["flathub:org.gimp.GIMP"])), ["gimp", "flathub:org.gimp.GIMP"]);
        assert_eq!(sources_of(&found("cask:gimp", &["gimp"])), ["gimp", "cask:gimp"]);
        assert_eq!(sources_of(&found("ripgrep", &[])), ["ripgrep"]);
        assert_eq!(sources_of(&found("gimp", &["cask:gimp", "flathub:org.gimp.GIMP"])), ["gimp", "flathub:org.gimp.GIMP", "cask:gimp"]);
        assert_eq!([source_name("gimp"), source_name("flathub:org.gimp.GIMP"), source_name("cask:gimp")], ["nixpkgs", "Flathub", "Homebrew"]);
        assert_eq!([source_name("formula:blueutil"), source_name("appstore:497799835")], ["Homebrew", "App Store"]);
        assert_eq!(sources_of(&found("xcodes", &["appstore:497799835", "formula:xcodes"])), ["xcodes", "formula:xcodes", "appstore:497799835"]);
        assert_eq!(other_source(&found("xcodes", &["appstore:497799835"]), "appstore:497799835").source.as_deref(), Some("appstore"));
        // The other source's page: its own attr and marks, the rest offered from there.
        let o = other_source(&found("gimp", &["flathub:org.gimp.GIMP"]), "flathub:org.gimp.GIMP");
        assert_eq!((o.attr.as_str(), o.flathub(), o.also.clone()), ("flathub:org.gimp.GIMP", true, vec!["gimp".to_string()]));
        let o = other_source(&found("cask:gimp", &["gimp"]), "gimp");
        assert_eq!((o.attr.as_str(), o.cask(), o.flathub(), o.also.clone()), ("gimp", false, false, vec!["cask:gimp".to_string()]));
    }

    #[test]
    fn install_writes_the_source_and_the_terminal_says_the_same() {
        let shell_line = |attr: &str| crate::pages::written(attr, false);
        assert_eq!(file_lines("~/user.nami", &shell_line("gimp"), Some("3.0")), "~/user.nami\nfrom nixpkgs import gimp\n\npackages {\n\tgimp 3.0\n}");
        assert_eq!(command_for(&shell_line("gimp"), None, false), "nami install nixpkgs:gimp");
        assert_eq!(command_for(&shell_line("flathub:org.gimp.GIMP"), None, false), "nami install flathub:org.gimp.GIMP");
    }

    #[test]
    fn offline_install_is_there_greyed_not_hidden_and_back_when_online() {
        assert_eq!(install_shown(false, true, false, false, true), "off");
        assert_eq!(install_shown(false, true, false, false, false), "on");
        // Installed (Remove works offline), on its way, or not for this computer: no Install.
        assert_eq!(install_shown(true, true, false, false, true), "none");
        assert_eq!(install_shown(false, true, true, false, true), "none");
        assert_eq!(install_shown(false, true, false, true, true), "none");
        assert_eq!(install_shown(false, false, false, false, true), "none");
    }

    #[test]
    fn offline_it_says_why_and_comes_back() {
        crate::online::set_for_test(crate::online::Net::None);
        assert_eq!(offline_why().as_deref(), Some("No internet connection. Connect to the internet to install apps."));
        assert!(offline_note().is_some());
        crate::online::set_for_test(crate::online::Net::Portal);
        assert_eq!(offline_why().as_deref(), Some("This network needs you to sign in. Sign in to the network in your browser to install apps."));
        crate::online::set_for_test(crate::online::Net::Limited);
        assert_eq!(offline_why(), None);
        crate::online::set_for_test(crate::online::Net::Full);
        assert_eq!(offline_why(), None);
        assert!(offline_note().is_none());
    }

    fn v(version: &str, date: &str) -> Version {
        serde_json::from_value(json!({ "version": version, "date": date })).unwrap()
    }

    #[test]
    fn release_lines_newest_first_each_its_newest() {
        let list = [v("3.0.6", ""), v("3.0.4", "2026-08-01"), v("2.10.38", "2025-01-01"), v("2.10.36", "2024-06-01"), v("3.0.2", "2026-05-01")];
        let lines = release_lines(&list, "3.0.6");
        assert_eq!(lines, vec![("3.0".to_string(), "3.0.6".to_string()), ("2.10".to_string(), "2.10.38".to_string())]);
    }

    #[test]
    fn release_lines_have_the_newest_even_when_unlisted() {
        let lines = release_lines(&[v("1.2.0", "2025-01-01")], "1.3.1");
        assert_eq!(lines[0], ("1.3".to_string(), "1.3.1".to_string()));
    }

    #[test]
    fn the_file_and_the_command_say_the_same() {
        assert_eq!(file_lines("~/user.nami", "gimp", None), "~/user.nami\nfrom nixpkgs import gimp\n\npackages {\n\tgimp\n}");
        assert_eq!(file_lines("~/user.nami.yaml", "gimp", Some("2.10")), "~/user.nami.yaml\npackages:\n  - gimp: \"2.10\"");
        assert_eq!(file_lines("/etc/nami/system.nami", "gimp", Some("2.10")), "/etc/nami/system.nami\nfrom nixpkgs import gimp\n\npackages {\n\tgimp 2.10\n}");
        assert_eq!(command_for("gimp", None, false), "nami install gimp");
        assert_eq!(command_for("gimp", Some("2.10"), true), "nami install --system gimp@2.10");
    }
}
