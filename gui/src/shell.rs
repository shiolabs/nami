//! Settings' state: who this is, what the files say, the changes made to them and the runs
//! that put them in place. Its window (the sidebar, the toolbar, the page) is in shell/view.rs.

pub(crate) mod view;

pub(crate) use view::{Line, Side};

use std::path::{Path, PathBuf};

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{App, Context, Entity};
use serde_json::Value;

use crate::input::TextInput;
use crate::nami::{Examples, Found, Role, Said};
use crate::{asked_page, follow_look, niri, open_file_arg, open_window, own_file};
use crate::os::{Active, Os};
use crate::{file_lines, installs, jobs, launch, look, nami, pages};

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Discover,
    Installed,
    YourSetup,
    Projects,
    Apps,
    History,
    Report,
    Updates,
    Sync,
    MoveToNamios,
    /// An app in a download (a .deb, .rpm, AppImage, tarball), to install.
    InstallFile,
    File(usize),
    /// Changes to the computer apps asked for (`nami propose`), to apply or not.
    Requests,
    Storage,
    Os(<Active as Os>::Page),
}

/// The system's pages by their own names (`page=Settings` in nami-gui-status).
impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Page::Discover => f.write_str("Discover"),
            Page::Installed => f.write_str("Installed"),
            Page::YourSetup => f.write_str("YourSetup"),
            Page::Projects => f.write_str("Projects"),
            Page::Apps => f.write_str("Apps"),
            Page::History => f.write_str("History"),
            Page::Report => f.write_str("Report"),
            Page::Updates => f.write_str("Updates"),
            Page::Sync => f.write_str("Sync"),
            Page::MoveToNamios => f.write_str("MoveToNamios"),
            Page::InstallFile => f.write_str("InstallFile"),
            Page::File(n) => f.debug_tuple("File").field(n).finish(),
            Page::Requests => f.write_str("Requests"),
            Page::Storage => f.write_str("Storage"),
            Page::Os(p) => p.fmt(f),
        }
    }
}

pub struct Run {
    pub title: String,
    pub lines: Vec<String>,
    pub finished: Option<Result<(), String>>,
    pub cmds: Vec<(Vec<String>, Option<String>)>,
    pub since: std::time::Instant,
    /// The command going (of `cmds`), and where its lines start in `lines`.
    pub step: usize,
    pub step_at: usize,
}

/// A change that takes something away (`edit_with_undo`), what's said around it, and the
/// change that puts it back.
#[derive(Clone)]
pub struct Taking {
    pub about: String,
    pub doing: String,
    pub said: String,
    pub back: Value,
    pub back_about: String,
    pub back_doing: String,
}

pub struct Undo {
    pub said: String,
    pub how: Undoing,
    pub ready: bool,
}

pub enum Undoing {
    /// `about` is said asking for the password (for the computer's file), `doing` while it goes.
    Edit { system: bool, op: Value, about: String, doing: String },
    Reinstall { file: PathBuf, attr: String, entry: Value },
}

/// Changes to system.nami wait for an admin's password, asked by the desktop's box; then they
/// go on in order.
///
/// As on a Mac, a non-admin unlocks Settings with an admin's name and password until it's
/// locked, the window closes, or `UNLOCKED_FOR` passes without a change. Each change still goes
/// through nami's daemon, which asks polkit (`auth_admin_keep`: this process, a few minutes).
#[derive(Default)]
pub struct Unlock {
    /// polkit doesn't ask again for 5 minutes (4, here).
    given: Option<std::time::Instant>,
    pub asking: bool,
    waiting: Vec<Box<dyn FnOnce(&mut Shell, &mut Context<Shell>)>>,
    open: Option<std::time::Instant>,
    unlocking: bool,
    watching: bool,
    /// An admin's change went on: polkit may be keeping their password.
    kept: bool,
}

/// Whether an admin's kept password is to be let go now: once what they allowed has ended.
fn keep_admin_password(admin: bool, kept: &mut bool, changing: bool) -> bool {
    if !admin {
        return false;
    }
    if changing {
        *kept = true;
        return false;
    }
    std::mem::take(kept)
}

pub const UNLOCKED_FOR: std::time::Duration = std::time::Duration::from_secs(5 * 60);

impl Unlock {
    pub fn is_open(&self, now: std::time::Instant) -> bool {
        self.open.is_some_and(|t| now.saturating_duration_since(t) < UNLOCKED_FOR)
    }

    fn opened(&mut self, now: std::time::Instant) {
        self.open = Some(now);
        self.given = Some(now);
    }

    fn touched(&mut self, now: std::time::Instant) {
        if self.is_open(now) {
            self.open = Some(now);
        }
    }

    fn locked(&mut self) {
        self.open = None;
        self.given = None;
    }
}

impl Drop for Unlock {
    /// Closing the window locks it, and polkit's grant goes too.
    fn drop(&mut self) {
        if self.open.is_some() || self.kept {
            nami::forget_password();
        }
    }
}

/// A plain sentence for the status line, and the raw words behind Show Details.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub said: String,
    pub detail: String,
}

impl Problem {
    pub fn of(said: impl Into<String>, detail: impl std::fmt::Display) -> Problem {
        Problem { said: said.into(), detail: detail.to_string().trim().to_string() }
    }

    pub fn under<E: std::fmt::Display>(said: &'static str) -> impl Fn(E) -> Problem {
        move |e| Problem::of(said, e)
    }
}

impl From<&str> for Problem {
    fn from(said: &str) -> Problem {
        Problem { said: said.to_string(), detail: String::new() }
    }
}

impl From<String> for Problem {
    fn from(said: String) -> Problem {
        Problem { said, detail: String::new() }
    }
}

pub struct Shell {
    /// `role` and the files are known: looked up as Settings starts, before its window.
    known: bool,
    first: Option<(Whose, Option<String>)>,
    /// A background read that's been overtaken is dropped.
    reloads: u64,
    showing: (Page, usize),
    pub page: Page,
    pub role: Result<Role, String>,
    pub user: Value,
    pub(crate) page_scroll: gpui::ScrollHandle,
    pub nav_scroll: gpui::ScrollHandle,
    side_shown: bool,
    /// Keys only reach the focused element and its ancestors: the window holds focus otherwise.
    pub(crate) root_focus: gpui::FocusHandle,
    glass: bool,
    pub system: Value,
    /// Files changed since applied, as they were before (Discard puts them back; None: no file).
    pub before: Vec<(PathBuf, Option<String>)>,
    /// Files changed while a run was going, not part of it.
    edited_in_run: Vec<PathBuf>,
    /// Apply once the run that's going ends (an app's Install clicked during it).
    pub(crate) then_apply: bool,
    /// Applied once the click's handler is done, so one click's changes go together.
    apply_queued: bool,
    /// Edits still being written (off the UI thread, in order); an apply asked meanwhile waits.
    editing: usize,
    apply_after_edits: bool,
    next_title: Option<String>,
    pub undo: Option<Undo>,
    told_status: String,
    /// An app's page's Install, for nami-gui-status: on, off (offline), none.
    install_note: &'static str,
    pub unlock: Unlock,
    /// The apps each of those files listed then: what's installed.
    pub was: Vec<(PathBuf, Vec<String>)>,
    pub problem: Option<Problem>,
    /// The problem the status line said last: another starts with its details hidden.
    said_problem: Option<Problem>,
    unreadable: Option<String>,
    pub said_file: Option<file_lines::Said>,
    pub mistake: Option<file_lines::Mistake>,
    pub history_view: pages::history::View,
    pub examples: Result<Examples, String>,
    pub search: Entity<TextInput>,
    pub found: Option<(String, Result<Vec<Found>, String>)>,
    pub searching: Option<String>,
    /// Flathub's apps for the same words, when they come (after the catalog's).
    pub found_flathub: Option<(String, Vec<Found>)>,
    /// The AUR's for the same words, when they come (asked of the AUR, after the catalog's).
    pub found_aur: Option<(String, Vec<Found>)>,
    /// New people's passwords, given to `nami apply`.
    pub passwords: Vec<(String, String)>,
    pub run: Option<Run>,
    pub report: pages::report::Report,
    pub updates: pages::updates::Updates,
    pub move_to: pages::move_to::MoveTo,
    pub sync: pages::sync::Sync,
    pub sync_name: Entity<TextInput>,
    pub sync_path: Entity<TextInput>,
    pub sync_id: Entity<TextInput>,
    pub setup_repo: Entity<TextInput>,
    pub install_file: pages::install_file::InstallFile,
    pub app_updates: pages::app_updates::AppUpdates,
    pub from_stick: bool,
    /// A computer nami made: its kernel can be picked (Apps).
    pub nami_os: bool,
    pub history: Option<Result<Vec<nami::Step>, String>>,
    pub dev: pages::dev::Dev,
    pub own_target: Option<String>,
    pub own_name: Entity<TextInput>,
    pub explore: pages::explore::Explore,
    pub gpu: Option<nami::Hardware>,
    pub projects: pages::projects::Projects,
    pub names: std::collections::HashMap<String, String>,
    pub catalog: std::collections::HashMap<String, Found>,
    pub launchers: std::collections::HashMap<String, PathBuf>,
    pub(crate) asked_names: std::collections::HashSet<String>,
    pub jobs: Vec<jobs::Job>,
    pub(crate) next_id: u64,
    pub(crate) held: Vec<jobs::Held>,
    pub asking_remove: Option<String>,
    pub uninstall: pages::uninstall_nami::Uninstall,
    pub nami_update: pages::installed::NamiUpdate,
    pub storage: pages::storage::Storage,
    pub details: Option<String>,
    /// A failed run's log only shows when asked for.
    run_details: bool,
    pub(crate) later: Option<(String, Vec<(Vec<String>, Option<String>)>)>,
    /// What's changed and not applied is known: an app can go on alone.
    pub ready: bool,
    /// What was asked as the program started is taken (`take_early`).
    took_early: bool,
    pub your_setup: pages::your_setup::YourSetup,
    pub installed: pages::installed::Installed,
    /// The package folders your file lists, and theirs (folders.rs): their apps are yours too.
    pub folders: Vec<crate::folders::Folder>,
    pub requests: pages::requests::Requests,
    /// For the next apply: the agent that prepared its change, and what it was asked.
    pub prepared_by: Option<(String, String)>,
    pub os: <Active as Os>::State,
}

impl Shell {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        // What changes by itself, checked every second. (The system's own, like Wi-Fi: `Os::state`.)
        cx.spawn(async move |this, cx| {
            let file_time = || std::fs::metadata(crate::nami::user_file()).ok()?.modified().ok();
            let mut seen = file_time();
            let mut downloads_seen = pages::app_updates::changed_at();
            let mut requests_seen = pages::requests::changed_at();
            loop {
                let now = file_time();
                if now != seen {
                    seen = now;
                    let _ = this.update(cx, |this, cx| this.reload_later(cx));
                }
                let now = pages::requests::changed_at();
                if now != requests_seen {
                    requests_seen = now;
                    let _ = this.update(cx, |_, cx| pages::requests::look(cx));
                }
                let now = pages::app_updates::changed_at();
                if now != downloads_seen {
                    downloads_seen = now;
                    let _ = this.update(cx, |this, cx| {
                        pages::install_file::reload(this);
                        cx.notify();
                    });
                }
                // Whether its window floats (Super+G): its buttons follow. On a thread of its own,
                // so `nami` waiting for the store on the background threads doesn't hold this up.
                // (Only while it's the window in use: Super+G is pressed in it.)
                if cx.update(in_use) {
                    let windows = crate::bounded::apart(|| niri(serde_json::json!("Windows"))).await.flatten();
                    if windows.is_some_and(|w| crate::look::follow_floating(&w["Ok"]["Windows"], "nami-gui")) {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }
                }
                // At the end, so the first look is at once.
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
        // The internet gone or back: Install greyed or not, at once (crate::online).
        let mut net = crate::online::changes();
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while net.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        // Pages asked for from the desktop; started from the launcher, there's no window yet.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                // Only once `known`: before that, the first look opens it. (Not read till then:
                // reading it takes it, and the first look would find nothing.)
                let gone = this.update(cx, |this, cx| {
                    let asked = if this.known { asked_page() } else { None };
                    if let Some(page) = asked.as_deref() {
                        this.go_asked(page, cx);
                        if cx.windows().is_empty() {
                            let me = cx.entity();
                            cx.defer(move |cx| open_window(me, cx));
                            return;
                        }
                    }
                    // Asked for from outside (the launcher): the app's page, with its Install for
                    // the person to click. Nothing's installed only because it was asked.
                    if this.ready {
                        if let Some(attr) = installs::take_asked().pop() {
                            this.go_asked(&format!("app:{attr}"), cx);
                            if cx.windows().is_empty() {
                                let me = cx.entity();
                                cx.defer(move |cx| open_window(me, cx));
                                return;
                            }
                        }
                    }
                    // An admin's password is kept by polkit for a few minutes: once a change is
                    // done, it's let go, so nothing asked of Settings later rides on it.
                    let changing = this.busy() || this.unlock.asking || this.jobs.iter().any(|j| j.state == jobs::State::Waiting);
                    if keep_admin_password(this.admin(), &mut this.unlock.kept, changing) {
                        this.lock_settings(cx);
                    }
                    // Unlocking was for that window alone; with nothing left to do, quit.
                    if cx.windows().is_empty() && !this.admin() && !this.busy() && !this.unlock.asking {
                        this.lock_settings(cx);
                    }
                    let idle = this.ready && !this.busy() && !this.install_file.busy() && !this.jobs.iter().any(|j| j.state == jobs::State::Waiting);
                    if idle && cx.windows().is_empty() {
                        cx.quit();
                    }
                });
                if gone.is_err() {
                    return;
                }
            }
        })
        .detach();
        let search = cx.new(|cx| TextInput::new(cx, &nami::search_said(), "", false));
        cx.observe(&search, |this, _, cx| pages::apps::search_changed(this, cx)).detach();
        // The look is read here, so the first frame is already theirs.
        let user = own_file();
        follow_look(&user, cx);
        let page = Active::first_page().unwrap_or(Page::Discover);
        let os = Active::state(cx);
        let asked = asked_page();
        // Waited for briefly, so the first frame has its sidebar and page; if nami's slow, after.
        let early = FIRST_LOOK.lock().ok().and_then(|mut f| f.take());
        let now = early.as_ref().and_then(|rx| rx.recv_timeout(std::time::Duration::from_millis(1500)).ok());
        let first = now.map(|found| (found, asked.clone()));
        let early = early.filter(|_| first.is_none());
        cx.spawn(async move |this, cx| {
            // Unless it was in place before the window opened (main's take_first_look).
            if !this.update(cx, |this, _| this.known).unwrap_or(true) {
                let found = cx.background_executor().spawn(async move { early.and_then(|rx| rx.recv().ok()).unwrap_or_else(look_up) }).await;
                let _ = this.update(cx, |this, cx| this.first_look(found, asked, cx));
            }
            let Ok(Ok(role)) = this.update(cx, |this, _| this.role.clone()) else {
                let _ = this.update(cx, |this, _| this.ready = true);
                return;
            };
            let pending = cx.background_executor().spawn(async move { pending_now(&role) }).await;
            let _ = this.update(cx, |this, cx| {
                // Only in Developer mode, where edits wait for Apply, and unless something's been
                // applied since; elsewhere each change is applied as it's made.
                if this.dev.on && this.run.is_none() && this.jobs.iter().all(|j| j.state != jobs::State::Going) {
                    this.note_pending_from(pending);
                    cx.notify();
                }
                this.ready = true;
            });
        })
        .detach();
        Self::later(cx, nami::examples, |this, examples, _| {
            this.examples = examples;
        });
        Self::later(cx, nami::stick_and_nami_os, |this, (from_stick, nami_os), _| (this.from_stick, this.nami_os) = (from_stick, nami_os && !look::as_other_linux()));
        Self::later(cx, nami::nvidia, |this, gpu, _| {
            this.gpu = gpu;
        });
        Shell {
            known: false,
            first,
            reloads: 0,
            showing: (page, Active::subpage(&os)),
            page,
            role: Err(String::new()),
            user,
            page_scroll: {
                let page = gpui::ScrollHandle::new();
                crate::look::set_scroller(page.clone());
                page
            },
            nav_scroll: gpui::ScrollHandle::new(),
            side_shown: false,
            root_focus: cx.focus_handle(),
            glass: false,
            system: Value::Null,
            before: Vec::new(),
            edited_in_run: Vec::new(),
            then_apply: false,
            apply_queued: false,
            editing: 0,
            apply_after_edits: false,
            next_title: None,
            undo: None,
            told_status: String::new(),
            install_note: "none",
            unlock: Unlock::default(),
            was: Vec::new(),
            problem: None,
            said_problem: None,
            unreadable: None,
            said_file: None,
            mistake: None,
            history_view: Default::default(),
            examples: Err(String::new()),
            search,
            found: None,
            searching: None,
            found_flathub: None,
            found_aur: None,
            passwords: Vec::new(),
            run: None,
            report: pages::report::Report::new(cx),
            updates: Default::default(),
            install_file: pages::install_file::InstallFile { apps: pages::install_file::installed(), ..Default::default() },
            app_updates: pages::app_updates::AppUpdates { known: pages::app_updates::read(), ..Default::default() },
            from_stick: false,
            nami_os: false,
            dev: pages::dev::Dev::new(cx),
            own_target: None,
            own_name: cx.new(|cx| TextInput::new(cx, "music", "", false)),
            move_to: pages::move_to::MoveTo::new(cx),
            sync: Default::default(),
            sync_name: cx.new(|cx| TextInput::new(cx, "Name", "", false)),
            sync_path: cx.new(|cx| TextInput::new(cx, "~/Pictures", "", false)),
            sync_id: cx.new(|cx| TextInput::new(cx, "Device ID: XXXXXXX-XXXXXXX-...", "", false)),
            setup_repo: cx.new(|cx| TextInput::new(cx, "git@example.com:you/setup.git", "", false)),
            explore: Default::default(),
            gpu: None,
            projects: pages::projects::Projects::new(cx),
            names: Default::default(),
            catalog: Default::default(),
            launchers: Default::default(),
            asked_names: Default::default(),
            jobs: Vec::new(),
            next_id: 0,
            held: Vec::new(),
            asking_remove: None,
            uninstall: Default::default(),
            nami_update: Default::default(),
            storage: Default::default(),
            details: None,
            run_details: false,
            later: None,
            ready: false,
            took_early: false,
            history: None,
            your_setup: pages::your_setup::YourSetup::new(cx),
            installed: pages::installed::Installed::new(cx),
            folders: Vec::new(),
            requests: Default::default(),
            prepared_by: None,
            os,
        }
    }

    pub(crate) fn later<T: Send + 'static>(cx: &mut Context<Self>, find: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static) {
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { find() }).await;
            let _ = this.update(cx, |this, cx| {
                then(this, found, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Before the window opens, so its first frame is the whole window.
    pub(super) fn take_first_look(&mut self, cx: &mut Context<Self>) {
        if let Some((found, asked)) = self.first.take() {
            self.first_look(found, asked, cx);
        }
    }

    fn first_look(&mut self, (role, files): Whose, asked: Option<String>, cx: &mut Context<Self>) {
        self.page = match &role {
            // `--apps` from the welcome, `--install-app` from the launcher.
            Ok(_) if std::env::args().any(|a| a == "--apps" || a == "--install-app") => Page::Discover,
            Ok(_) if std::env::args().any(|a| a == "--sync") => {
                pages::sync::look(cx);
                Page::Sync
            }
            _ => self.page,
        };
        self.role = role;
        self.known = true;
        // Before anything's said to the desktop, so what it last heard is kept.
        self.failed_before();
        if let Some(files) = files {
            self.reload_from(files, cx);
        }
        self.go_on(cx);
        let failed: Vec<String> = self.jobs.iter().map(|j| j.attr.clone()).collect();
        self.learn_names(failed, cx);
        // Started for a page (or `--page <name>`): straight there.
        let asked = asked.or_else(|| std::env::args().skip_while(|a| a != "--page").nth(1)).filter(|_| self.role.is_ok());
        let asked = match asked.as_deref() {
            Some("show") => None,
            Some("updates") => {
                self.page = if pages::store_mode() { Page::Installed } else { Page::Updates };
                None
            }
            Some("history") => {
                self.page = Page::History;
                None
            }
            // The power menu's Restart to an Earlier Version….
            Some("start-earlier") => {
                self.go_asked("start-earlier", cx);
                None
            }
            Some("move-to-namios") => {
                self.go_asked("move-to-namios", cx);
                None
            }
            // (On namiOS, "apps" is Apps: User, as `app_page` has it.)
            Some("apps") if !pages::store_mode() => {
                self.page = Page::Installed;
                None
            }
            Some("system-apps") | Some("everyone") | Some("for-everyone") | Some("system") if !pages::store_mode() => {
                self.page = Page::Apps;
                None
            }
            Some("apps") | Some("discover") | Some("get-apps") | Some("store") => {
                self.page = Page::Discover;
                None
            }
            // For the review's pictures: Storage asking "Clean Up 2.3 GB?".
            Some("storage-clean-up") => {
                self.go_asked("storage", cx);
                self.storage.cleaning = pages::storage::Cleaning::Asking;
                None
            }
            // For the docs' pictures: Installed asking "Uninstall nami?".
            Some("uninstall-nami") => {
                self.go_asked("installed", cx);
                pages::uninstall_nami::ask(self, cx);
                None
            }
            // (Storage is nami's own page, but where Settings has a Storage of its own, that one:
            // `first_part` opens it, rather than the first category after nami's.)
            Some("storage") if !pages::store_mode() && Active::page_named("storage").is_some() => asked,
            Some("installed") | Some("setup") | Some("projects") | Some("sync") | Some("everyones-apps") | Some("requests") | Some("storage") => {
                self.go_asked(asked.as_deref().unwrap_or_default(), cx);
                None
            }
            Some(a) if a.starts_with("app:") || a.starts_with("ask-install:") || a.starts_with("ask-remove:") || a.starts_with("find:") || a.starts_with("search:") || a.starts_with("file:") || a.starts_with("install-file:") || a.starts_with("remove:") => {
                self.go_asked(a, cx);
                None
            }
            Some(a) if Active::first_route(self, a, cx) => None,
            _ => asked,
        };
        if let (Some(f), true) = (open_file_arg(), self.role.is_ok()) {
            pages::install_file::open(self, f, cx);
        }
        Active::first_part(self, asked, cx);
        // (Otherwise what was found as the program started: `take_early`, at the first frame.)
        if self.page == Page::Updates {
            pages::updates::check(self, false, cx);
        }
        pages::projects::look(cx);
        pages::your_setup::look(cx);
        pages::requests::look(cx);
        if matches!(self.page, Page::Installed | Page::Storage) && pages::store_mode() {
            pages::storage::look(self, cx);
        }
        if self.dev.on {
            self.set_dev(true, cx);
        }
        file_lines::watch(cx);
        cx.notify();
    }

    /// At the window's first frame: what was asked as the program started (`start_early`), in
    /// that frame where it's there by then (gpui's start and the window's take a third of a
    /// second, so it usually is); the rest as it comes. Once.
    pub(super) fn take_early(&mut self, cx: &mut Context<Self>) {
        if self.took_early {
            return;
        }
        self.took_early = true;
        match HISTORY.ready() {
            Some(history) => self.history_found(history.ok().map(Ok), cx),
            None => Self::later(cx, || HISTORY.take_or(|| crate::page_times::took("nami history", nami::history)), |this, history, cx| {
                if let Some(history) = history {
                    this.history_found(history.ok().map(Ok), cx);
                }
            }),
        }
        Active::first_look(self, cx);
        // (Updates looks for itself as it opens.)
        if self.page != Page::Updates {
            pages::updates::look_first(self, cx);
        }
    }

    fn history_found(&mut self, history: Option<Result<Vec<nami::Step>, String>>, cx: &mut Context<Self>) {
        // Unless looked at again since: that's newer.
        if self.history.is_none() {
            self.history = history;
            let attrs = history_attrs(&self.history);
            self.learn_names(attrs, cx);
        }
    }

    /// Developer mode's view follows only if it has nothing unsaved.
    pub(crate) fn files_changed(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.known || self.busy() {
            return false;
        }
        if let Some(path) = self.dev.path().cloned() {
            let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
            if on_disk != self.dev.saved && self.dev.editor.read(cx).content == self.dev.saved && !self.dev.drafts.contains_key(&path) {
                let line = self.dev.editor.read(cx).highlight;
                self.dev.saved = on_disk.clone();
                self.dev.editor.update(cx, |e, cx| {
                    e.set(cx, &on_disk);
                    e.highlight = line;
                });
            }
        }
        self.reload_later(cx);
        true
    }

    pub(crate) fn set_dev(&mut self, on: bool, cx: &mut Context<Self>) {
        self.dev.on = on;
        self.dev.remember();
        if on {
            if !self.busy() {
                self.note_pending();
            }
            let at = if self.page == Page::Apps || matches!(self.page, Page::Os(p) if Active::on_system_file(p)) { 1 } else { 0 };
            pages::dev::open(self, at, cx);
            if self.page != Page::History && self.role.is_ok() {
                self.page = Page::File(self.dev.at);
            }
        } else {
            if matches!(self.page, Page::File(_)) {
                self.page = Page::Discover;
            }
            // Out of Developer mode, nothing waits for Apply: what was edited and not applied
            // stays in the file, and goes in place with the next change (or Developer mode's Apply).
            if !self.busy() {
                self.before.clear();
                self.was.clear();
            }
            self.reload(cx);
        }
        cx.notify();
    }

    /// "find:<words>" is the launcher's More in Settings; "app:<attr>", after a failed install.
    pub(crate) fn go_asked(&mut self, page: &str, cx: &mut Context<Self>) {
        match page {
            // Only brings the window up: Settings (its own entry, the Dock's Settings). On
            // namiOS, where Apps is an app of its own, the window showing Apps goes back to
            // Settings' own pages.
            "show" => {
                if !pages::store_mode() && !crate::look::MAC && pages::apps_page(self.page) {
                    Active::route(self, "settings", cx);
                }
            }
            "undo" => self.undo_last(cx),
            // The power menu's Restart to an Earlier Version…: History, its Start an Earlier
            // Version… sheet open (where it's offered; else History alone).
            "start-earlier" => {
                self.page = Page::History;
                if pages::history::earlier_offered(self) {
                    self.history_view.pick = Some(pages::history::Pick::Choosing(None));
                }
            }
            "move-to-namios" if pages::move_to::offered(self) => {
                self.page = Page::MoveToNamios;
                pages::move_to::look(self, cx);
            }
            _ if page.starts_with("find:") => {
                self.page = Page::Discover;
                self.explore.app = None;
                let words = page["find:".len()..].to_string();
                self.search.update(cx, |s, cx| s.set(cx, &words));
            }
            _ if only_asks(page).is_some() => {
                let asked = only_asks(page).unwrap_or_default();
                self.go_asked(&asked, cx);
            }
            _ if page.starts_with("file:") => {
                self.explore.app = None;
                pages::install_file::open(self, PathBuf::from(&page["file:".len()..]), cx);
            }
            // For the docs' pictures: a package's page asking "Install syncthing?", or "Remove…?".
            _ if page.starts_with("ask-remove:") => {
                let attr = page["ask-remove:".len()..].to_string();
                self.go_asked(&format!("app:{attr}"), cx);
                pages::explore::Explorer::ask_remove(self, Some(&attr), cx);
            }
            _ if page.starts_with("ask-install:") => {
                let attr = page["ask-install:".len()..].to_string();
                self.go_asked(&format!("app:{attr}"), cx);
                pages::explore::Explorer::put(self, &attr, None, cx);
            }
            // A notification's Add It (namios-desktop's): an app a namiOS update offers, and
            // only one it offers now, installed for everyone (an admin's password asked for).
            _ if page.starts_with("add-default:") => {
                let attr = page["add-default:".len()..].to_string();
                self.page = Page::Updates;
                self.asked_for(Page::Updates, cx);
                if pages::updates::is_offered(&attr) {
                    pages::updates::add_offered(self, &attr, cx);
                }
            }
            _ if page.starts_with("app:") => {
                self.page = Page::Discover;
                let attr = page["app:".len()..].to_string();
                let failed = self.job(&attr).is_some_and(|j| matches!(j.state, jobs::State::Failed(_)));
                self.details = failed.then(|| attr.clone());
                let found = self.catalog.get(&attr).cloned();
                pages::explore::open(self, found, attr, cx);
            }
            _ => match app_page(page, pages::store_mode()) {
                Some(to) => {
                    self.page = to;
                    self.asked_for(to, cx);
                }
                None => {
                    if !Active::route(self, page, cx) {
                        self.page = Page::Discover;
                    }
                }
            },
        }
        cx.notify();
    }

    fn asked_for(&mut self, page: Page, cx: &mut Context<Self>) {
        match page {
            Page::Discover => pages::install_file::reload(self),
            Page::Updates => pages::updates::check(self, false, cx),
            Page::Installed => {
                pages::install_file::reload(self);
                let attrs = self.installed_attrs();
                self.learn_names(attrs, cx);
            }
            Page::YourSetup => pages::your_setup::look(cx),
            Page::Projects => pages::projects::look(cx),
            Page::Sync => {
                self.sync = Default::default();
                pages::sync::look(cx);
            }
            // From the notification "Claude wants to change your computer".
            Page::Requests => pages::requests::look(cx),
            Page::Storage => pages::storage::look(self, cx),
            Page::Apps => self.explore.app = None,
            _ => {}
        }
    }

    /// For `--smoke-test`: the first page, and whether nami answered.
    pub fn first_looked(&self) -> Option<(Page, bool)> {
        self.known.then(|| (self.page, self.role.is_ok()))
    }

    pub fn mac_keys(&self) -> bool {
        self.user["namios"]["keyboard"]["keys"].as_str() == Some("mac")
    }

    pub fn admin(&self) -> bool {
        self.role.as_ref().is_ok_and(|r| r.admin)
    }

    pub fn unlocked(&self) -> bool {
        self.role.is_ok() && !self.admin() && self.unlock.is_open(std::time::Instant::now())
    }

    /// An admin, or anyone once unlocked. Each change still asks nami's daemon.
    pub fn may_change(&self) -> bool {
        self.admin() || self.unlocked()
    }

    pub fn unlock_settings(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file(true).filter(|_| !self.may_change()) else { return };
        self.unlock.unlocking = true;
        self.as_admin(&file, "Settings is being unlocked to change settings for everyone on this computer.", |g, cx| {
            g.reload(cx);
            cx.notify();
        }, cx);
    }

    pub fn lock_settings(&mut self, cx: &mut Context<Self>) {
        // An admin's: what polkit kept of their password goes, and the next change asks again.
        if self.admin() {
            self.unlock.given = None;
            cx.background_executor().spawn(async { nami::forget_password() }).detach();
            return;
        }
        if self.unlock.open.is_none() {
            return;
        }
        self.unlock.locked();
        self.system = Value::Null;
        Active::locked(self);
        cx.background_executor().spawn(async { nami::forget_password() }).detach();
        cx.notify();
    }

    fn watch_lock(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.unlock.watching, true) {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
            let open = this.update(cx, |g, cx| {
                if g.unlock.open.is_some() && !g.unlock.is_open(std::time::Instant::now()) && !g.busy() && !g.unlock.asking {
                    g.lock_settings(cx);
                }
                g.unlock.watching = g.unlock.open.is_some();
                g.unlock.watching
            });
            if !open.unwrap_or(false) {
                return;
            }
        })
        .detach();
    }

    pub fn installed_attrs(&self) -> Vec<String> {
        pages::packages(&self.user).iter().chain(pages::packages(&self.system).iter()).map(pages::entry_name).collect()
    }

    /// Docker, Steam: a service, files in /etc, so they're only for everyone on the computer.
    /// An app's line as written into a nami file, its source first (`nixpkgs:gimp`); nami's
    /// own packages by their bare names.
    pub fn written(&self, value: &serde_json::Value) -> serde_json::Value {
        let name = crate::pages::entry_name(value);
        crate::pages::written_value(value, self.examples.as_ref().is_ok_and(|e| e.has(&name)))
    }

    pub fn sets_up_system(&self, attr: &str) -> bool {
        // A Mac's nami doesn't set up the computer yet: installs are each person's.
        !look::MAC && self.examples.as_ref().is_ok_and(|e| e.sets_up_system(attr))
    }

    pub fn text(&self, field: &Entity<TextInput>, cx: &App) -> String {
        field.read(cx).content.trim().to_string()
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let unlocked = self.unlocked();
        let Ok(role) = &self.role else { return };
        let mut files = read_files(role, unlocked);
        if let Some(t) = self.held_text(&role.user) {
            files.0 = nami::get_text(t);
        }
        if let Some(t) = self.held_text(&role.system).filter(|_| role.admin || unlocked) {
            files.1 = nami::get_text(t).or(Ok(Value::Null));
        }
        self.reloads += 1;
        self.reload_from(files, cx);
    }

    fn reload_later(&mut self, cx: &mut Context<Self>) {
        let Ok(role) = self.role.clone() else { return };
        let (at, unlocked) = (self.reloads, self.unlocked());
        Self::later(cx, move || read_files(&role, unlocked), move |this, files, cx| {
            // Not over a newer read, nor while applying, nor before what's set is written.
            if this.reloads == at && !this.busy() && !Active::writing() {
                this.reload_from(files, cx);
            }
        });
    }

    fn reload_from(&mut self, (user, system): Files, cx: &mut Context<Self>) {
        // A file with a mistake: a calm banner says where, and what showed stays.
        let mut mistake = None;
        match user {
            Ok(user) => {
                self.user = user;
                if let Ok(role) = &self.role {
                    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
                    self.folders = crate::folders::walk(&role.user, &self.user, &home, &crate::folders::read);
                }
                if self.problem.is_some() && self.problem.as_ref().map(|p| p.detail.as_str()) == self.unreadable.take().as_deref().map(str::trim) {
                    self.problem = None;
                }
            }
            Err(e) => {
                self.unreadable = Some(e.clone());
                if let Some(file) = self.file(false) {
                    mistake = Some(file_lines::mistake_in(file_lines::name_of(self, &file), &file, &e));
                }
            }
        }
        follow_look(&self.user, cx);
        match system {
            // A non-admin sees it only while unlocked; a failed read (polkit's grant gone) keeps it.
            _ if !self.may_change() => self.system = Value::Null,
            Ok(system) => self.system = system,
            Err(_) if !self.admin() => {}
            Err(e) => {
                if let Some(file) = self.file(true).filter(|_| mistake.is_none()) {
                    mistake = Some(file_lines::mistake_in(file_lines::name_of(self, &file), &file, &e));
                }
            }
        }
        self.mistake = mistake;
        if let Some(path) = self.said_file.as_ref().filter(|s| s.asked).map(|s| s.path.clone()) {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            self.said_file = file_lines::for_setting(self, &path);
        }
        Active::reloaded(self, cx);
        let mut attrs: Vec<String> = pages::packages(&self.user).iter().chain(&pages::packages(&self.system)).map(pages::entry_name).collect();
        attrs.extend(self.folders.iter().flat_map(|f| pages::packages(&f.value)).filter(|e| !crate::folders::is_path(e)).map(|e| pages::entry_name(&e)));
        attrs.extend(history_attrs(&self.history));
        self.learn_names(attrs, cx);
    }

    /// Back at the window, in the background: what changed outside it (`nami install`, an update).
    pub(super) fn look_again(&mut self, cx: &mut Context<Self>) {
        if !self.known || self.busy() {
            return;
        }
        pages::install_file::reload(self);
        let Ok(role) = self.role.clone() else { return };
        let (at, unlocked) = (self.reloads, self.unlocked());
        Self::later(cx, move || (nami::history(), nami::os_versions(), read_files(&role, unlocked)), move |this, (history, versions, files), cx| {
            if this.reloads != at || this.busy() {
                return;
            }
            this.history = Some(history);
            (this.updates.running, this.updates.waiting) = versions;
            this.asked_names.clear();
            this.reload_from(files, cx);
        });
    }

    pub fn services_of(&self, dir: &str) -> Vec<nami::Service> {
        self.projects.services.get(dir).cloned().unwrap_or_default()
    }

    pub fn open_app(&mut self, attr: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.launchers.get(attr) {
            self.problem = launch::open_app(entry).err().map(Problem::under("The app didn't open."));
            cx.notify();
        }
    }

    pub fn app_name(&self, attr: &str) -> String {
        self.names.get(attr).cloned().unwrap_or_else(|| plain_name(attr))
    }

    pub fn learn_names(&mut self, attrs: Vec<String>, cx: &mut Context<Self>) {
        let new: Vec<String> = attrs.into_iter().filter(|a| self.asked_names.insert(a.clone())).collect();
        if new.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    nami::names(&new).into_iter().map(|f| {
                        let entry = launch::app_entry(&f.attr, &f.desktop);
                        (f.attr.clone(), f.title.clone(), entry, f)
                    }).collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |g, cx| {
                for (attr, title, entry, f) in found {
                    g.catalog.insert(attr.clone(), f);
                    if let Some(t) = title {
                        g.names.insert(attr.clone(), t);
                    }
                    match entry {
                        Some(e) => g.launchers.insert(attr, e),
                        None => g.launchers.remove(&attr),
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Changes made before this window opened, noted as if made here for Apply and Discard.
    fn note_pending(&mut self) {
        let Ok(role) = &self.role else { return };
        let pending = pending_now(role);
        self.note_pending_from(pending);
    }

    fn note_pending_from(&mut self, pending: Vec<Pending>) {
        for (file, applied, listed) in pending {
            // Changed here since nami was asked: what was applied is still the "before".
            self.was.retain(|(f, _)| *f != file);
            self.before.retain(|(f, _)| *f != file);
            self.was.push((file.clone(), listed));
            self.before.push((file, Some(applied)));
        }
    }

    pub fn computer_page(&self) -> bool {
        self.page == Page::Apps
    }

    /// What a file says now: yours, the computer's, a package folder's of yours, else as read.
    pub fn value_of(&self, file: &Path) -> Value {
        match &self.role {
            Ok(r) if r.user == file => self.user.clone(),
            Ok(r) if r.system == file => self.system.clone(),
            _ => self.folders.iter().find(|f| f.file == file).map(|f| f.value.clone()).or_else(|| nami::get(file).ok()).unwrap_or_default(),
        }
    }

    /// Your file, or a package folder's it lists: `nami apply` without `--system` applies it.
    pub fn yours(&self, file: &Path) -> bool {
        self.role.as_ref().is_ok_and(|r| r.user == file) || self.folders.iter().any(|f| f.file == file)
    }

    pub fn file(&self, system: bool) -> Option<PathBuf> {
        let role = self.role.as_ref().ok()?;
        Some(if system { role.system.clone() } else { role.user.clone() })
    }

    pub fn edit(&mut self, system: bool, op: Value, cx: &mut Context<Self>) {
        self.edit_saying(system, op, CHANGING, cx)
    }

    /// `about` is said when asking for an admin's password ("Turning the firewall off.").
    pub fn edit_saying(&mut self, system: bool, op: Value, about: &str, cx: &mut Context<Self>) {
        let Some(file) = self.file(system) else { return };
        self.undo = None;
        self.as_admin(&file.clone(), about, move |g, cx| g.edit_file(file, op, cx), cx)
    }

    pub fn edit_with_undo(&mut self, system: bool, op: Value, taking: Taking, cx: &mut Context<Self>) {
        self.edit_saying(system, op, &taking.about, cx);
        self.next_title = Some(taking.doing);
        self.undo = Some(Undo { said: taking.said, how: Undoing::Edit { system, op: taking.back, about: taking.back_about, doing: taking.back_doing }, ready: false });
    }

    pub fn undo_last(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.undo.take() else { return };
        if self.busy() {
            self.undo = Some(undo);
            return;
        }
        match undo.how {
            Undoing::Edit { system, op, about, doing } => {
                self.edit_saying(system, op, &about, cx);
                self.next_title = Some(doing);
            }
            // An AUR package is built from what it is now: asked first, as installing it is.
            Undoing::Reinstall { file, attr, .. } if nami::is_aur(&attr) => {
                let listed = pages::packages(&self.value_of(&file));
                let t = pages::explore::Target { file: Some(file), pick: None, listed, for_system: false, folder: None };
                pages::community::ask(self, t, &attr, cx);
            }
            Undoing::Reinstall { file, attr, entry } => self.install(file, &attr, entry, None, cx),
        }
        cx.notify();
    }

    /// After the click's handler, so its changes go in one step. Developer mode waits for Apply.
    fn apply_soon(&mut self, cx: &mut Context<Self>) {
        if self.dev.on || self.apply_queued {
            return;
        }
        self.apply_queued = true;
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |g, cx| {
                if std::mem::take(&mut g.apply_queued) {
                    g.apply_now(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The computer's file (root's to write) needs one, unless given a moment ago.
    pub fn needs_password(&self, file: &Path) -> bool {
        let theirs = self.role.as_ref().is_ok_and(|r| r.system != file) || nami::writable(file);
        let given = self.unlock.given.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(240));
        !theirs && (self.unlock.asking || !given)
    }

    /// The computer's `file` waits for an admin's password; without it nothing changes.
    pub fn as_admin(&mut self, file: &Path, about: &str, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.unlock.touched(std::time::Instant::now());
        if !self.needs_password(file) {
            return then(self, cx);
        }
        self.unlock.waiting.push(Box::new(then));
        if self.unlock.asking {
            return;
        }
        self.unlock.asking = true;
        let (about, file) = (about.to_string(), file.to_path_buf());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = cx.background_executor().spawn(async move { nami::unlock(&file, &about) }).await;
            let _ = this.update(cx, |g, cx| {
                g.unlock.asking = false;
                let unlocking = std::mem::take(&mut g.unlock.unlocking);
                let waiting = std::mem::take(&mut g.unlock.waiting);
                match answer {
                    Ok(()) => {
                        g.unlock.given = Some(std::time::Instant::now());
                        // As on a Mac, the password a change asked for unlocks Settings too.
                        if !g.admin() {
                            g.unlock.opened(std::time::Instant::now());
                            g.watch_lock(cx);
                        }
                        for then in waiting {
                            then(g, cx);
                        }
                    }
                    // Unlock cancelled or refused: it stays locked, and says so on its own row.
                    Err(_) if unlocking && waiting.len() == 1 => {}
                    Err(e) => {
                        g.problem = Some(Problem::of("Nothing was changed. An administrator password is required.", &e));
                        g.then_apply = false;
                        g.undo = None;
                        g.next_title = None;
                        // Apps waiting to install for everyone fail too.
                        let system = g.role.as_ref().map(|r| r.system.clone()).ok();
                        for j in g.jobs.iter_mut().filter(|j| j.state == jobs::State::Waiting && Some(&j.file) == system.as_ref()) {
                            j.state = jobs::State::Failed(e.clone());
                        }
                        g.tell_desktop();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A non-admin changing the computer's folder goes through nami's daemon, which can't wait
    /// for a password there: ask first, then `again`. Returns whether it waits.
    pub fn unlock_first(&mut self, about: &str, again: impl FnOnce(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> bool {
        let Some(file) = self.file(true) else { return false };
        if self.admin() || !self.needs_password(&file) {
            return false;
        }
        self.as_admin(&file, about, again, cx);
        true
    }

    pub fn edit_file(&mut self, file: PathBuf, op: Value, cx: &mut Context<Self>) {
        // Set aside while an app goes on: changed as it'll be after.
        if let Some(r) = self.edit_held(&file, &op) {
            self.problem = r.err().map(Problem::under("Couldn't change the setting."));
            self.reload(cx);
            self.apply_soon(cx);
            cx.notify();
            return;
        }
        if !self.before.iter().any(|(f, _)| *f == file) {
            let text = nami::read_text(&file).ok();
            self.note_was(&file, text.as_deref());
            self.before.push((file.clone(), text));
        }
        if self.run.as_ref().is_some_and(|r| r.finished.is_none()) {
            self.edited_in_run.push(file.clone());
        }
        // Shown at once; `nami config json` writes it in the background (a password can take long).
        let role = self.role.as_ref().ok();
        if role.is_some_and(|r| r.user == file) {
            nami::apply_op(&mut self.user, &op);
        } else if role.is_some_and(|r| r.system == file) {
            nami::apply_op(&mut self.system, &op);
        }
        self.problem = None;
        self.editing += 1;
        let written = nami::edit_in_turn(file, op);
        Self::later(cx, move || written.recv().unwrap_or_else(|_| Err("nami didn't respond.".into())), |g, done, cx| {
            g.editing -= 1;
            if let Err(e) = done {
                g.problem = Some(Problem::under("Couldn't change the setting.")(e));
                g.apply_after_edits = false;
                g.prepared_by = None;
            }
            if g.editing == 0 {
                g.reload_later(cx);
                // Applied at once (Developer mode waits for Apply), or as asked meanwhile.
                if g.problem.is_none() {
                    if std::mem::take(&mut g.apply_after_edits) {
                        g.apply_now(cx);
                    } else {
                        g.apply_soon(cx);
                    }
                }
            }
        });
        cx.notify();
    }

    pub(crate) fn note_was(&mut self, file: &Path, text: Option<&str>) {
        self.was.push((file.to_path_buf(), listed(text)));
    }

    /// Some(true): installed when the files are applied; Some(false): uninstalled.
    pub fn will_change(&self, file: &Path, attr: &str, listed: bool) -> Option<bool> {
        // Only Developer mode's changes wait.
        if !self.dev.on {
            return None;
        }
        let (_, was) = self.was.iter().find(|(f, _)| f == file)?;
        (was.iter().any(|a| a == attr) != listed).then_some(listed)
    }

    /// What applying does to apps: "GIMP will be installed; VLC uninstalled".
    fn changes_said(&self) -> Option<String> {
        let role = self.role.as_ref().ok()?;
        let (mut on, mut off) = (Vec::new(), Vec::new());
        for (file, was) in &self.was {
            let now = if *file == role.user { &self.user } else if *file == role.system { &self.system } else { continue };
            let now: Vec<String> = pages::packages(now).iter().map(pages::entry_name).collect();
            on.extend(now.iter().filter(|a| !was.contains(a)).map(|a| self.app_name(a)));
            off.extend(was.iter().filter(|a| !now.contains(a)).map(|a| self.app_name(a)));
        }
        let list = |v: &[String]| match v {
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
            [] => String::new(),
        };
        let said = match (on.is_empty(), off.is_empty()) {
            (true, true) => None,
            (false, true) => Some(format!("{} will be installed when you apply.", list(&on))),
            (true, false) => Some(format!("{} will be removed when you apply.", list(&off))),
            (false, false) => Some(format!("{} will be installed and {} removed when you apply.", list(&on), list(&off))),
        };
        said.map(|s| s[..1].to_uppercase() + &s[1..])
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(system) = self.role.as_ref().ok().map(|r| r.system.clone()).filter(|c| self.before.iter().any(|(f, _)| f == c)) {
            return self.as_admin(&system, "This computer's settings will be reverted.", |g, cx| g.discard_now(cx), cx);
        }
        self.discard_now(cx)
    }

    fn discard_now(&mut self, cx: &mut Context<Self>) {
        self.was.clear();
        for (file, text) in std::mem::take(&mut self.before) {
            let _ = match text {
                Some(t) => nami::write(&file, &t).map_err(drop),
                None => std::fs::remove_file(&file).map_err(drop),
            };
        }
        self.passwords.clear();
        self.problem = None;
        self.reload(cx);
        cx.notify();
    }

    pub fn start(&mut self, title: &str, cmds: Vec<(Vec<String>, Option<String>)>, cx: &mut Context<Self>) {
        if self.jobs.iter().any(|j| j.state == jobs::State::Going) {
            self.later = Some((title.to_string(), cmds));
            cx.notify();
            return;
        }
        self.run = Some(Run { title: title.to_string(), lines: Vec::new(), finished: None, cmds: cmds.clone(), since: std::time::Instant::now(), step: 0, step_at: 0 });
        self.run_details = false;
        cx.spawn(async move |this, cx| {
            for (step, (args, input)) in cmds.into_iter().enumerate() {
                let _ = this.update(cx, |s, _| {
                    if let Some(run) = &mut s.run {
                        (run.step, run.step_at) = (step, run.lines.len());
                    }
                });
                let mut rx = nami::run(args, input);
                let mut ok = false;
                while let Some(said) = rx.next().await {
                    let done = matches!(said, Said::Finished(_));
                    let failed = matches!(said, Said::Finished(Err(_)));
                    let gone = this
                        .update(cx, |s, cx| {
                            if let Some(run) = &mut s.run {
                                match said {
                                    Said::Line(l) => run.lines.push(l),
                                    Said::Finished(Err(e)) => run.finished = Some(Err(e)),
                                    Said::Finished(Ok(())) => {}
                                }
                            }
                            cx.notify();
                        })
                        .is_err();
                    if gone {
                        return;
                    }
                    if done {
                        ok = !failed;
                        break;
                    }
                }
                if !ok {
                    let _ = this.update(cx, |s, cx| {
                        s.then_apply = false;
                        s.undo = None;
                        s.next_job(cx);
                    });
                    return;
                }
            }
            let _ = this.update(cx, |s, cx| {
                if let Some(run) = &mut s.run {
                    run.finished = Some(Ok(()));
                }
                if let Some(u) = &mut s.undo {
                    u.ready = true;
                }
                s.before.clear();
                s.was.clear();
                s.passwords.clear();
                // Changed while it ran: still to apply.
                let later = std::mem::take(&mut s.edited_in_run);
                if !later.is_empty() {
                    s.note_pending();
                }
                for file in later {
                    if !s.before.iter().any(|(f, _)| *f == file) {
                        let text = nami::read_text(&file).ok();
                        s.before.push((file, text));
                    }
                }
                s.history = Some(nami::history());
                s.asked_names.clear();
                Active::after_run(s, cx);
                s.updates = Default::default();
                pages::updates::look(cx);
                pages::projects::look(cx);
                pages::your_setup::look(cx);
                if matches!(s.page, Page::Installed | Page::Storage) && pages::store_mode() {
                    pages::storage::look(s, cx);
                }
                s.reload(cx);
                // Apps that waited for it, then a second Apply asked for meanwhile.
                s.next_job(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_now(&mut self, cx: &mut Context<Self>) {
        // After the edits it follows are written.
        if self.editing > 0 {
            self.apply_after_edits = true;
            return;
        }
        // After the change it follows, once its password's given.
        if self.unlock.asking {
            self.unlock.waiting.push(Box::new(|g, cx| g.apply_now(cx)));
            return;
        }
        if self.problem.is_some() {
            return;
        }
        if self.busy() {
            self.then_apply = true;
        } else {
            self.apply(cx);
        }
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if self.role.is_err() {
            return;
        }
        let mut cmds = Vec::new();
        // Anything but your own file and your package folders' is the computer's (a person's file, its package folders).
        if self.before.iter().any(|(f, _)| !self.yours(f)) {
            // Named: for a non-admin, plain `apply` means their own file.
            let mut args = vec!["apply".to_string(), "--system".to_string()];
            let input = (!self.passwords.is_empty()).then(|| self.passwords.iter().map(|(l, p)| format!("{l}:{p}\n")).collect::<String>());
            if input.is_some() {
                args.push("--password-stdin".into());
            }
            cmds.push((args, input));
        }
        if self.before.iter().any(|(f, _)| self.yours(f)) {
            cmds.push((vec!["apply".to_string()], None));
        }
        // Everything changed so far goes in this one.
        self.apply_queued = false;
        let title = self.next_title.take().filter(|_| !self.dev.on).unwrap_or_else(|| MAKING.to_string());
        if cmds.is_empty() {
            return;
        }
        // (For the record: the agent that prepared it, and what it was asked.)
        if let Some((agent, why)) = self.prepared_by.take() {
            for (args, _) in &mut cmds {
                args.extend(["--prepared-by".to_string(), agent.clone(), "--why".into(), why.clone()]);
            }
        }
        self.start(&title, cmds, cx);
    }
}

/// As a package manager, updates are Installed's and there's no System Apps.
/// Whether one of its windows is the one in use (focused). What only shows while it's looked at
/// is asked for then: in the background, or with the screen locked or off, it waits.
pub fn in_use(cx: &mut App) -> bool {
    cx.windows().into_iter().any(|w| w.update(cx, |_, window, _| window.is_window_active()).unwrap_or(false))
}

pub(crate) fn app_page(name: &str, store: bool) -> Option<Page> {
    Some(match name {
        // (On namiOS, Apps: User; System by its own names.)
        "apps" if !store => Page::Installed,
        "system-apps" | "everyone" | "for-everyone" | "system" if !store => Page::Apps,
        // (Apps' Get Apps: the Dock's and the launcher's Apps, `nami-gui --apps`.)
        "apps" | "discover" | "get-apps" | "store" => Page::Discover,
        "updates" if store => Page::Installed,
        "updates" => Page::Updates,
        "history" => Page::History,
        "installed" => Page::Installed,
        "setup" => Page::YourSetup,
        "projects" => Page::Projects,
        "sync" => Page::Sync,
        "requests" => Page::Requests,
        "storage" if store => Page::Storage,
        "everyones-apps" if !store => Page::Apps,
        _ => return None,
    })
}

/// The person's file, and the computer's (an admin's; else nothing).
type Files = (Result<Value, String>, Result<Value, String>);

type Whose = (Result<Role, String>, Option<Files>);

pub(super) fn look_up() -> Whose {
    let role = nami::role();
    let files = role.as_ref().ok().map(|r| read_files(r, false));
    (role, files)
}

/// The history, asked as the program starts (main): the Overview's Last Change has it as it opens.
pub(super) static HISTORY: crate::early::Early<Result<Vec<nami::Step>, String>> = crate::early::Early::new();

/// What the window's first pages show, asked beside gpui's start: nami's own (the history,
/// updates), then the system's.
pub(super) fn start_early() {
    HISTORY.start(|| crate::page_times::took("nami history", nami::history));
    pages::updates::EARLY.start(pages::updates::found);
    Active::early();
}

/// `look_up`, started beside gpui's start, for the window's first frame.
pub(super) static FIRST_LOOK: std::sync::Mutex<Option<std::sync::mpsc::Receiver<Whose>>> = std::sync::Mutex::new(None);

fn read_files(role: &Role, unlocked: bool) -> Files {
    // Both at once: the window waits for them as it opens.
    std::thread::scope(|s| {
        let system = s.spawn(|| if role.admin || unlocked { nami::get(&role.system) } else { Ok(Value::Null) });
        (nami::get(&role.user), system.join().unwrap_or_else(|_| Err("nami stopped".into())))
    })
}

/// A file changed and not applied: it, its text as applied, and the apps it listed then.
type Pending = (PathBuf, String, Vec<String>);

fn pending_now(role: &Role) -> Vec<Pending> {
    let ours = [role.user.clone(), role.system.clone()];
    nami::pending()
        .into_iter()
        .filter_map(|(path, applied)| {
            let file = ours.iter().find(|f| f.canonicalize().ok().as_ref() == Some(&path)).cloned().unwrap_or(path);
            if only_desktop_differs(&file, &applied) {
                return None;
            }
            let listed = listed(Some(&applied));
            Some((file, applied, listed))
        })
        .collect()
}

fn listed(text: Option<&str>) -> Vec<String> {
    text.and_then(|t| nami::get_text(t).ok()).map(|v| pages::packages(&v).iter().map(pages::entry_name).collect()).unwrap_or_default()
}

fn history_attrs(history: &Option<Result<Vec<nami::Step>, String>>) -> Vec<String> {
    let Some(Ok(steps)) = history else { return Vec::new() };
    steps.iter().flat_map(|s| s.added.iter().chain(&s.removed).chain(&s.changed)).map(|e| e.attr.clone()).collect()
}

const MAKING: &str = "Applying your changes";
/// For the admin password box, when nothing says more.
pub const CHANGING: &str = "This changes a setting for everyone on this computer.";

/// Without the catalog's name: a recipe by its folder's name, nami's own window as it's
/// called here.
fn plain_name(attr: &str) -> String {
    // An AUR package by its own name.
    let attr = attr.strip_prefix("aur:").unwrap_or(attr);
    let name = if attr.contains('/') { attr.trim_end_matches('/').rsplit('/').next().unwrap_or(attr) } else { attr };
    match name {
        "nami-gui" if look::own_frame() || look::MAC => "nami".into(),
        "nami-gui" => "Settings".into(),
        _ => name.to_string(),
    }
}

/// If only `namios:` (the desktop's own settings) differs between `now` and `then`: `now`'s
/// `namios:`.
pub(crate) fn desktop_part(now: &str, then: &str) -> Option<Option<Value>> {
    let split = |text: &str| -> Option<(serde_yaml::Value, Option<serde_yaml::Value>)> {
        let mut value: serde_yaml::Value = crate::nami::yaml(text).ok()?;
        let desk = value.as_mapping_mut()?.remove("namios");
        Some((value, desk))
    };
    let ((rest, desk), (rest2, _)) = (split(now)?, split(then)?);
    (rest == rest2).then(|| desk.and_then(|d| serde_json::to_value(d).ok()))
}

/// Only `namios:` changed: the desktop follows that by itself, so there's nothing to apply.
fn only_desktop_differs(file: &Path, applied: &str) -> bool {
    let without = |text: &str| {
        let mut value: serde_yaml::Value = crate::nami::yaml(text).ok()?;
        value.as_mapping_mut()?.remove("namios");
        Some(value)
    };
    let now = std::fs::read_to_string(file).ok().and_then(|t| without(&t));
    now.is_some() && now == without(applied)
}

/// A request from outside (`--page`, nami-gui-settings) to remove or install: only the question,
/// with Remove or Install for the person to click. Nothing changes only because it was asked.
fn only_asks(page: &str) -> Option<String> {
    if let Some(attr) = page.strip_prefix("remove:") {
        return Some(format!("ask-remove:{attr}"));
    }
    page.strip_prefix("install-file:").map(|path| format!("file:{path}"))
}

#[cfg(test)]
#[test]
fn a_remove_or_install_asked_from_outside_only_asks() {
    assert_eq!(only_asks("remove:cowsay").as_deref(), Some("ask-remove:cowsay"));
    assert_eq!(only_asks("install-file:/home/ada/Downloads/x.deb").as_deref(), Some("file:/home/ada/Downloads/x.deb"));
    for page in ["ask-remove:cowsay", "file:/x.deb", "app:cowsay", "find:remove:x"] {
        assert_eq!(only_asks(page), None, "{page}");
    }
}

#[cfg(test)]
#[test]
fn an_admins_kept_password_goes_after_each_change() {
    let mut kept = false;
    // Nothing done: nothing to let go.
    assert!(!keep_admin_password(true, &mut kept, false));
    // A change going on (a proposal approved, an app for everyone): kept till it ends.
    assert!(!keep_admin_password(true, &mut kept, true));
    assert!(!keep_admin_password(true, &mut kept, true));
    assert!(keep_admin_password(true, &mut kept, false), "let go once it's done");
    assert!(!keep_admin_password(true, &mut kept, false), "once");
    // Not an admin: Settings' own lock does it (Unlock).
    assert!(!keep_admin_password(false, &mut kept, true));
    assert!(!keep_admin_password(false, &mut kept, false));
}

#[cfg(test)]
#[test]
fn unlocked_until_locked_or_five_minutes_without_a_change() {
    use std::time::{Duration, Instant};
    let t = Instant::now();
    let min = |m: u64| t + Duration::from_secs(m * 60);
    let mut u = Unlock::default();
    // Locked to begin with; a change made then doesn't unlock it.
    assert!(!u.is_open(t));
    u.touched(t);
    assert!(!u.is_open(t) && u.open.is_none());
    u.opened(t);
    assert!(u.is_open(t) && u.is_open(min(4)) && u.given == Some(t));
    assert!(!u.is_open(min(5)), "five minutes without a change lock it");
    // A change keeps it so: five minutes from that one.
    u.touched(min(4));
    assert!(u.is_open(min(8)) && !u.is_open(min(9)));
    // Once it's locked itself, a change doesn't open it again.
    u.touched(min(10));
    assert!(!u.is_open(min(10)));
    u.opened(min(11));
    u.locked();
    assert!(!u.is_open(min(11)) && u.given.is_none() && u.open.is_none());
}

#[cfg(test)]
#[test]
fn a_recipe_is_named_by_its_folder() {
    assert_eq!(plain_name("/etc/nami/packages/hello"), "hello");
    assert_eq!(plain_name("/etc/nami/packages/hello/"), "hello");
    assert_eq!(plain_name("gimp"), "gimp");
    assert!(["nami", "Settings"].contains(&plain_name("/etc/nami-config/pc/packages/nami-gui").as_str()));
}

#[cfg(test)]
#[test]
fn the_desktops_part_alone() {
    let then = "packages:\n  - gimp\nnamios:\n  appearance:\n    theme: light\n";
    let now = "packages:\n  - gimp\nnamios:\n  appearance:\n    theme: dark\n";
    assert_eq!(desktop_part(now, then), Some(Some(serde_json::json!({ "appearance": { "theme": "dark" } }))));
    assert_eq!(desktop_part("packages:\n  - gimp\n", then), Some(None));
    assert_eq!(desktop_part("packages:\n  - vlc\n", then), None);
}

#[cfg(test)]
#[test]
fn a_problem_is_a_sentence_and_what_was_said_of_it() {
    let told: Result<(), String> = Err("  couldn't parse user.nami: line 3\n".into());
    let p = told.map_err(Problem::under("Couldn't change the setting.")).unwrap_err();
    assert_eq!(p, Problem { said: "Couldn't change the setting.".into(), detail: "couldn't parse user.nami: line 3".into() });
    // A sentence that says it all has nothing behind it.
    assert_eq!(Problem::from("The two passwords aren't the same.").detail, "");
    assert_eq!(Problem::of("The disk couldn't be opened.", std::path::Path::new("/dev/sdb1").display()).detail, "/dev/sdb1");
}
