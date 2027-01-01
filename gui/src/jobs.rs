//! Apps going on and off one at a time, as an app store does it. Each job applies the file as
//! last applied with only that app's line changed; other waiting changes are put back after.

use std::path::{Path, PathBuf};
use std::time::Instant;

use futures::StreamExt;
use gpui::Context;
use serde_json::{Value, json};

use crate::nami::{self, Said};
use crate::{Shell, installs};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Install,
    Remove,
    /// Another version of one that's there.
    Change,
}

impl Kind {
    pub fn verb(self) -> &'static str {
        match self {
            Kind::Install => "Installing",
            Kind::Remove => "Removing",
            Kind::Change => "Updating",
        }
    }

    pub fn plain(self) -> &'static str {
        match self {
            Kind::Install => "install",
            Kind::Remove => "remove",
            Kind::Change => "update",
        }
    }

    pub fn done(self) -> &'static str {
        match self {
            Kind::Install => "installed",
            Kind::Remove => "removed",
            Kind::Change => "updated",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Waiting,
    Going,
    Failed(String),
    Done,
}

pub struct Job {
    pub id: u64,
    pub attr: String,
    pub file: PathBuf,
    pub ops: Vec<Value>,
    pub kind: Kind,
    pub state: State,
    pub lines: Vec<String>,
    pub since: Instant,
    /// What nami left out, kept while a second, quiet apply puts the files back.
    settling: Option<String>,
    /// When it was asked for (ms since 1970), so the desktop can tell jobs apart.
    pub asked: u64,
    /// An AUR package said yes to (`aur:x#approved=...`): installed at exactly that.
    pub approved: Option<String>,
}

impl Job {
    #[cfg(test)]
    pub fn new_for_test() -> Job {
        Job { id: 1, attr: "geogebra6".into(), file: PathBuf::new(), ops: Vec::new(), kind: Kind::Install, state: State::Going, lines: Vec::new(), since: Instant::now(), settling: None, asked: 0, approved: None }
    }

    /// Why it didn't work, when that's plain: "no internet connection".
    pub fn reason(&self) -> Option<&'static str> {
        let State::Failed(log) = &self.state else { return None };
        // An AUR package: a yes first (Try Again asks).
        if log.contains(nami::AUR_NEEDS_OK) {
            return Some("it needs your OK first");
        }
        if log.contains(nami::AUR_MOVED) {
            return Some("it changed after you were asked");
        }
        // Checked first: the daemon's socket refusing isn't the internet.
        if log.contains("nami daemon") && (log.contains("isn't running") || log.contains("Connection refused") || log.contains("No such file")) {
            return Some("nami's background service isn't running");
        }
        // The last two are Flatpak's.
        ["no internet connection", "Dns Failed", "Network is unreachable", "failed to lookup address", "Connection refused", "timed out", "Could not resolve host", "Couldn't resolve host"].iter().any(|w| log.contains(w)).then_some("no internet connection")
    }

    /// Failed for want of a yes to what it builds now: Try Again shows it and asks.
    pub fn asks_again(&self) -> bool {
        nami::is_aur(&self.attr) && matches!(self.reason(), Some("it needs your OK first" | "it changed after you were asked"))
    }

    pub fn note(&self) -> Option<String> {
        if self.state != State::Going {
            return None;
        }
        let p = crate::progress::Progress::read(&self.lines);
        let mb = p.mib * 1.048576;
        (p.total > 0 && p.done < p.total && mb >= 5.).then(|| match mb {
            mb if mb >= 1000. => format!("Downloading {:.1} GB…", mb / 1000.),
            mb if mb >= 100. => format!("Downloading {} MB…", (mb / 10.).round() * 10.),
            mb => format!("Downloading {} MB…", mb.round()),
        })
    }
}

/// What nami runs for a job: an apply of its side's files (`yours`, else the computer's), or for
/// an AUR or community package or a tap's cask file said yes to, `nami install --yes` of exactly that yes. Its file lists the
/// package already (set aside, as for an apply), so the install adds nothing to it: it puts the
/// commit said yes to into nami.lock, then applies. A failure puts nami.lock back.
pub fn job_args(yours: bool, approved: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = match approved.filter(|t| crate::nami::is_aur(t) || crate::nami::is_file_yes(t) || crate::nami::is_community_yes(t)) {
        Some(t) => vec!["install".into(), "--yes".into(), t.into()],
        None => vec!["apply".into()],
    };
    if !yours {
        args.push("--system".into());
    }
    args
}

/// What a job says that wasn't started for want of the internet (`Job::reason` reads it).
pub const OFFLINE: &str = "no internet connection";

/// Whether a job's kind downloads: an install, or another version. (Removing an app doesn't.)
pub fn needs_download(kind: Kind) -> bool {
    kind != Kind::Remove
}

pub use crate::installs::Held;

impl Shell {
    pub fn busy(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.finished.is_none()) || self.jobs.iter().any(|j| j.state == State::Going) || self.storage.cleaning()
    }

    pub fn job(&self, attr: &str) -> Option<&Job> {
        self.jobs.iter().rev().find(|j| j.attr == attr)
    }

    /// Install `value` (`gimp`, `{gimp: "3.0"}`) in `file`, in place of `old`.
    pub fn install(&mut self, file: PathBuf, attr: &str, value: Value, old: Option<Value>, cx: &mut Context<Self>) {
        let kind = if old.is_some() { Kind::Change } else { Kind::Install };
        let listed = self.value_of(&file);
        let mut ops: Vec<Value> = old.into_iter().map(|o| crate::pages::remove_op(&listed, &o)).collect();
        ops.push(json!({ "add": { "path": ["packages"], "value": value } }));
        self.queue(file, attr, kind, ops, cx);
    }

    /// Install an AUR package at the yes its question showed (`aur:x#approved=...`): `file`
    /// lists it as `value` (as it is, when it's there already: an update to that commit),
    /// and nami installs exactly that, its commit in nami.lock before it's built.
    pub fn install_approved(&mut self, file: PathBuf, attr: &str, value: Value, old: Option<Value>, approved: String, cx: &mut Context<Self>) {
        let kind = if old.is_some() { Kind::Change } else { Kind::Install };
        let ops = if old.is_some() { Vec::new() } else { vec![json!({ "add": { "path": ["packages"], "value": value } })] };
        self.queue_with(file, attr, kind, ops, Some(approved), cx);
    }

    /// Remove an app `file` lists as `entry` (asked first, on its row).
    pub fn uninstall(&mut self, file: PathBuf, attr: &str, entry: Value, cx: &mut Context<Self>) {
        let op = crate::pages::remove_op(&self.value_of(&file), &entry);
        self.queue(file, attr, Kind::Remove, vec![op], cx);
    }

    /// Any other change to an app's line (`without:` on the computer's file).
    pub fn change_alone(&mut self, file: PathBuf, attr: &str, kind: Kind, ops: Vec<Value>, cx: &mut Context<Self>) {
        self.queue(file, attr, kind, ops, cx);
    }

    fn queue(&mut self, file: PathBuf, attr: &str, kind: Kind, ops: Vec<Value>, cx: &mut Context<Self>) {
        self.queue_with(file, attr, kind, ops, None, cx);
    }

    fn queue_with(&mut self, file: PathBuf, attr: &str, kind: Kind, ops: Vec<Value>, approved: Option<String>, cx: &mut Context<Self>) {
        if self.jobs.iter().any(|j| j.attr == attr && matches!(j.state, State::Waiting | State::Going)) {
            return;
        }
        self.jobs.retain(|j| j.attr != attr);
        // A new change drops the last one's Undo.
        self.undo = None;
        // Offline, what needs a download isn't started, to fail part way: it's said at once.
        // (Its button is greyed then; this is for the launcher's, asked as the network went.)
        if needs_download(kind) && crate::online::offline() {
            self.next_id += 1;
            self.jobs.push(Job { id: self.next_id, attr: attr.to_string(), file, ops, kind, state: State::Failed(OFFLINE.into()), lines: Vec::new(), since: Instant::now(), settling: None, asked: crate::installs::now_ms(), approved: None });
            self.tell_desktop();
            cx.notify();
            return;
        }
        // Known from the page it was picked on, so its name and icon show at once.
        if !self.catalog.contains_key(attr) {
            if let Some(f) = self.seen(attr) {
                if let Some(t) = &f.title {
                    self.names.insert(attr.to_string(), t.clone());
                }
                self.catalog.insert(attr.to_string(), f);
            }
        }
        self.next_id += 1;
        self.jobs.push(Job { id: self.next_id, attr: attr.to_string(), file, ops, kind, state: State::Waiting, lines: Vec::new(), since: Instant::now(), settling: None, asked: crate::installs::now_ms(), approved });
        self.asking_remove = None;
        self.next_job(cx);
        cx.notify();
    }

    fn seen(&self, attr: &str) -> Option<crate::nami::Found> {
        let e = &self.explore;
        let found = self.found.as_ref().and_then(|(_, r)| r.as_ref().ok()).into_iter().flatten().chain(self.found_flathub.iter().flat_map(|(_, f)| f)).chain(self.found_aur.iter().flat_map(|(_, f)| f));
        let listed = e.list.as_ref().and_then(|(_, r)| r.as_ref().ok()).into_iter().flatten();
        let page = e.app.iter().flat_map(|v| v.info.as_ref().and_then(|r| r.as_ref().ok()).into_iter().chain(v.first.as_ref()).chain(&v.similar));
        found.chain(listed).chain(e.featured.as_ref()).chain(page).find(|f| f.attr == attr).cloned()
    }

    pub fn retry(&mut self, attr: &str, cx: &mut Context<Self>) {
        // An AUR package that needs a yes (again): its question, not the same refusal.
        if self.jobs.iter().any(|j| j.attr == attr && j.asks_again()) {
            self.jobs.retain(|j| j.attr != attr);
            if self.details.as_deref() == Some(attr) {
                self.details = None;
            }
            self.tell_desktop();
            return crate::pages::community::ask_again(self, attr, cx);
        }
        if let Some(j) = self.jobs.iter_mut().find(|j| j.attr == attr && matches!(j.state, State::Failed(_))) {
            if needs_download(j.kind) && crate::online::offline() {
                j.state = State::Failed(OFFLINE.into());
                cx.notify();
                return;
            }
            j.state = State::Waiting;
            j.lines.clear();
            j.settling = None;
        }
        if self.details.as_deref() == Some(attr) {
            self.details = None;
        }
        self.next_job(cx);
        cx.notify();
    }

    pub fn dismiss(&mut self, attr: &str, cx: &mut Context<Self>) {
        self.jobs.retain(|j| !(j.attr == attr && matches!(j.state, State::Failed(_))));
        if self.details.as_deref() == Some(attr) {
            self.details = None;
        }
        self.tell_desktop();
        cx.notify();
    }

    /// How the apps go, for the desktop: the launcher's rows and what it tells.
    pub fn tell_desktop(&self) {
        let all: Vec<installs::Told> = self
            .jobs
            .iter()
            .map(|j| installs::Told {
                attr: j.attr.clone(),
                kind: j.kind.plain().to_string(),
                state: match &j.state {
                    State::Waiting => "waiting",
                    State::Going => "going",
                    State::Failed(_) => "failed",
                    State::Done => "done",
                }
                .to_string(),
                said: match &j.state {
                    State::Failed(log) => j.reason().map_or_else(|| log.clone(), str::to_string),
                    _ => String::new(),
                },
                asked: j.asked,
                file: j.file.clone(),
                ops: j.ops.clone(),
                pid: std::process::id(),
            })
            .collect();
        installs::write(&all);
    }

    /// Jobs that failed in a Settings that has closed since (started for the launcher), or that it
    /// didn't finish (it ended, or the person logged out), to retry.
    pub fn failed_before(&mut self) {
        let day_ago = installs::now_ms().saturating_sub(24 * 60 * 60 * 1000);
        for t in installs::read() {
            let kind = match t.kind.as_str() {
                "install" => Kind::Install,
                "remove" => Kind::Remove,
                _ => Kind::Change,
            };
            if t.state != "failed" || t.asked < day_ago || t.ops.is_empty() || self.jobs.iter().any(|j| j.attr == t.attr) {
                continue;
            }
            self.next_id += 1;
            self.jobs.push(Job { id: self.next_id, attr: t.attr, file: t.file, ops: t.ops, kind, state: State::Failed(t.said), lines: Vec::new(), since: Instant::now(), settling: None, asked: t.asked, approved: None });
        }
    }

    /// Install `attr` asked for from the launcher. For everyone when `for_system` (the screen
    /// reader) or when it sets up the computer (docker, steam); Flathub's are always yours.
    pub fn install_asked(&mut self, attr: &str, for_system: bool, cx: &mut Context<Self>) {
        // From the launcher, Settings may not have nami's packages yet.
        if self.examples.is_err() {
            if let Ok(e) = nami::examples() {
                self.examples = Ok(e);
            }
        }
        let Ok(role) = &self.role else { return };
        let system = !attr.starts_with("flathub:") && (for_system || self.sets_up_system(attr));
        let Some(file) = self.file(system) else { return };
        if role.child && !system {
            self.next_id += 1;
            let why = "Only an administrator can install this app".to_string();
            self.jobs.retain(|j| j.attr != attr);
            self.jobs.push(Job { id: self.next_id, attr: attr.to_string(), file, ops: Vec::new(), kind: Kind::Install, state: State::Failed(why), lines: Vec::new(), since: Instant::now(), settling: None, asked: installs::now_ms(), approved: None });
            self.tell_desktop();
            return;
        }
        // The password first, for what's copied in to set it up.
        if system && self.sets_up_system(attr) {
            let a = attr.to_string();
            if self.unlock_first(&format!("{} is being installed on the system, for everyone on this computer.", self.app_name(attr)), move |g, cx| g.install_asked(&a, for_system, cx), cx) {
                return;
            }
        }
        let listed = crate::pages::packages(if system { &self.system } else { &self.user });
        let old = listed.into_iter().find(|e| crate::pages::entry_name(e) == attr);
        self.learn_names(vec![attr.to_string()], cx);
        if system && !crate::pages::explore::copy_setup(self, attr, cx) {
            return;
        }
        let value = self.written(&json!(attr));
        self.install(file, attr, value, old, cx);
    }

    pub fn next_job(&mut self, cx: &mut Context<Self>) {
        self.tell_desktop();
        if self.busy() {
            return;
        }
        let Ok(role) = &self.role else { return };
        let user = role.user.clone();
        let Some(i) = self.jobs.iter().position(|j| j.state == State::Waiting) else {
            // Asked for while apps went on: a run, then the files' Apply.
            if let Some((title, cmds)) = self.later.take() {
                self.start(&title, cmds, cx);
                return;
            }
            if std::mem::take(&mut self.then_apply) && !self.before.is_empty() {
                self.apply(cx);
            }
            return;
        };
        let (id, file, ops) = (self.jobs[i].id, self.jobs[i].file.clone(), self.jobs[i].ops.clone());
        // system.nami is root's: an admin's password first.
        if self.needs_password(&file) {
            let name = self.app_name(&self.jobs[i].attr);
            let about = match self.jobs[i].kind {
                Kind::Install => format!("{name} is being installed on the system, for everyone on this computer."),
                Kind::Remove => format!("{name} is being removed from the system, for everyone on this computer."),
                Kind::Change => format!("{name} is being updated on the system, for everyone on this computer."),
            };
            return self.as_admin(&file, &about, |g, cx| g.next_job(cx), cx);
        }
        let yours = file == user || self.yours(&file);
        let held = match self.set_aside(&file, &ops, yours) {
            Ok(h) => h,
            Err(e) => {
                self.jobs[i].state = State::Failed(e);
                self.next_job(cx);
                return;
            }
        };
        self.held = held;
        let _ = self.keep_job(id);
        let job = &mut self.jobs[i];
        job.state = State::Going;
        job.since = Instant::now();
        self.tell_desktop();
        self.run_job(id, cx);
        cx.notify();
    }

    /// nami applying a job's file: yours alone, or the computer's (through nami's daemon).
    fn run_job(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((file, approved)) = self.jobs.iter().find(|j| j.id == id).map(|j| (j.file.clone(), j.approved.clone())) else { return };
        // Your file, or a package folder it lists: applied with your file.
        let args = job_args(self.yours(&file), approved.as_deref());
        // In a process of its own, for it to end whatever becomes of this window.
        match self.keep_job(id) {
            Some(kept) => self.hear_job(id, move || nami::run_kept(kept, Some(args)), cx),
            None => self.hear_job(id, move || nami::run(args, None), cx),
        }
    }

    /// Job `id` on disk, as the next Settings needs it.
    fn keep_job(&self, id: u64) -> Option<installs::Kept> {
        let j = self.jobs.iter().find(|j| j.id == id)?;
        let kept = installs::Kept {
            attr: j.attr.clone(),
            kind: j.kind.plain().to_string(),
            file: j.file.clone(),
            ops: j.ops.clone(),
            asked: j.asked,
            approved: j.approved.clone(),
            held: self.held.clone(),
            pid: std::process::id(),
            at: installs::job_folder()?,
        };
        kept.write().is_ok().then_some(kept)
    }

    /// An install that a Settings before this one started and didn't see end: heard from its first
    /// line, or, when it was cut off itself (the computer went off), done again. Yours alone: one
    /// for everyone may ask for a password, which Try Again does.
    pub fn go_on(&mut self, cx: &mut Context<Self>) {
        let Some(mut kept) = installs::kept().filter(|k| !k.owned()) else { return };
        let gone = kept.now() == installs::Now::Gone;
        kept.pid = std::process::id();
        let _ = kept.write();
        let kind = match kept.kind.as_str() {
            "install" => Kind::Install,
            "remove" => Kind::Remove,
            _ => Kind::Change,
        };
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.retain(|j| j.attr != kept.attr);
        self.jobs.push(Job { id, attr: kept.attr.clone(), file: kept.file.clone(), ops: kept.ops.clone(), kind, state: State::Going, lines: Vec::new(), since: Instant::now(), settling: None, asked: kept.asked, approved: kept.approved.clone() });
        self.held = kept.held.clone();
        self.tell_desktop();
        if !gone {
            return self.hear_job(id, move || nami::run_kept(kept, None), cx);
        }
        let offline = needs_download(kind) && crate::online::offline();
        if self.yours(&kept.file) && !offline {
            return self.run_job(id, cx);
        }
        self.job_done(id, Err(if offline { OFFLINE } else { installs::ENDED }.into()), cx);
    }

    fn hear_job(&mut self, id: u64, run: impl FnOnce() -> futures::channel::mpsc::UnboundedReceiver<Said> + 'static, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut rx = run();
            let mut end = Err("nami stopped".to_string());
            while let Some(said) = rx.next().await {
                match said {
                    Said::Line(l) => {
                        let gone = this
                            .update(cx, |s, cx| {
                                if let Some(j) = s.jobs.iter_mut().find(|j| j.id == id && j.settling.is_none()) {
                                    j.lines.push(l);
                                }
                                cx.notify();
                            })
                            .is_err();
                        if gone {
                            return;
                        }
                    }
                    Said::Finished(r) => {
                        end = r;
                        break;
                    }
                }
            }
            let _ = this.update(cx, |s, cx| s.job_done(id, end, cx));
        })
        .detach();
    }

    /// The files as nami will apply them: `file` as last applied with
    /// `ops` made, and (the computer's) its other files as last applied.
    fn set_aside(&mut self, file: &Path, ops: &[Value], yours: bool) -> Result<Vec<Held>, String> {
        let now = match nami::read_text(file) {
            // Yours may not exist yet: made as `nami install` makes it.
            Err(e) if yours && e.kind() == std::io::ErrorKind::NotFound => nami::new_user_text(),
            other => other.map_err(|e| format!("reading {}: {e}", file.display()))?,
        };
        let applied = self.before.iter().find(|(f, _)| f == file).and_then(|(_, t)| t.clone()).unwrap_or_else(|| now.clone());
        let ok = nami::edit_text(&now, ops)?;
        let written = if applied == now { ok.clone() } else { nami::edit_text(&applied, ops)? };
        let mut held = vec![Held { file: file.to_path_buf(), written, applied, ok, failed: now }];
        // An apply reads all of its side's files (the computer's; yours and your folders'):
        // those waiting go as they were too.
        for (f, was) in &self.before {
            let (Some(was), false, true) = (was, f == file, self.yours(f) == yours) else { continue };
            let now = nami::read_text(f).unwrap_or_default();
            if now != *was {
                held.push(Held { file: f.clone(), written: was.clone(), applied: was.clone(), ok: now.clone(), failed: now });
            }
        }
        for h in &held {
            if let Err(e) = nami::write(&h.file, &h.written) {
                for h in &held {
                    let _ = nami::write(&h.file, &h.failed);
                }
                return Err(e);
            }
        }
        Ok(held)
    }

    /// A job ended: the files back with their other changes, then the next job.
    fn job_done(&mut self, id: u64, end: Result<(), String>, cx: &mut Context<Self>) {
        // nami leaves out what it can't get ("leaving out krita: no binary cache has it"): for this app, a failure.
        let settled = self.jobs.iter().find(|j| j.id == id).and_then(|j| j.settling.clone());
        let end = match settled {
            Some(e) => Err(e),
            None => end,
        };
        let end = end.and_then(|()| match self.jobs.iter().find(|j| j.id == id) {
            Some(j) if j.kind != Kind::Remove => {
                let left = format!("leaving out {}:", j.attr);
                match j.lines.iter().find(|l| l.contains(&left)) {
                    Some(l) => Err(l.clone()),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        });
        let worked = end.is_ok();
        // Left out: apply again as it was, so nami and the window agree on what's waiting for Apply.
        if let (Err(e), Some(j)) = (&end, self.jobs.iter_mut().find(|j| j.id == id)) {
            if j.settling.is_none() && e.contains(&format!("leaving out {}:", j.attr)) {
                j.settling = Some(e.clone());
                for h in &mut self.held {
                    h.written = h.applied.clone();
                    let _ = nami::write(&h.file, &h.written);
                }
                self.run_job(id, cx);
                return;
            }
        }
        for h in std::mem::take(&mut self.held) {
            let mut after = if worked { h.ok } else { h.failed };
            let applied = if worked { h.written.clone() } else { h.applied };
            // Changed while it ran (the desktop's own settings, as you pick them).
            if let Some(disk) = nami::read_text(&h.file).ok().filter(|d| *d != h.written) {
                after = match crate::desktop_part(&disk, &h.written) {
                    Some(namios) => {
                        // Setting by setting, so the comments in `namios:` stay.
                        let had = crate::nami::yaml(&after).ok().and_then(|v| serde_json::to_value(&v["namios"]).ok()).unwrap_or_default();
                        let ops = changes(&had, &namios.unwrap_or_default(), &mut vec!["namios".into()]);
                        nami::edit_text(&after, &ops).unwrap_or(disk)
                    }
                    None => {
                        self.problem = Some(crate::Problem::of("Your file was changed elsewhere. Your version was kept.", h.file.display()));
                        disk
                    }
                };
            }
            let _ = nami::write(&h.file, &after);
            self.before.retain(|(f, _)| *f != h.file);
            self.was.retain(|(f, _)| *f != h.file);
            if after != applied {
                self.note_was(&h.file, Some(&applied));
                self.before.push((h.file, Some(applied)));
            }
        }
        // (Its files are back: nothing of it is left to go on with.)
        if let Some(kept) = installs::kept().filter(|k| !k.owned()) {
            kept.forget();
        }
        let mut attr = None;
        // An app removed: Undo puts it back, as it was listed.
        let removed = self.jobs.iter().find(|j| j.id == id && j.kind == Kind::Remove && worked).and_then(|j| {
            let entry = j.ops.iter().find_map(|o| o.get("remove").filter(|r| r["path"] == json!(["packages"])).map(|r| r["value"].clone()))?;
            Some((j.file.clone(), j.attr.clone(), entry))
        });
        if let Some((file, attr, entry)) = removed {
            let said = format!("{} was removed.", self.app_name(&attr));
            self.undo = Some(crate::Undo { said, how: crate::Undoing::Reinstall { file, attr, entry }, ready: true });
        }
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
            attr = Some(j.attr.clone());
            j.state = match end {
                Ok(()) => State::Done,
                Err(e) => {
                    // nami's output without the landed store paths, then the error.
                    let mut said: Vec<&str> = j.lines.iter().map(String::as_str).filter(|l| !l.trim().is_empty() && crate::progress::landed(l).is_none()).collect();
                    for l in e.lines() {
                        if !said.contains(&l) {
                            said.push(l);
                        }
                    }
                    State::Failed(said.join("\n"))
                }
            };
        }
        if worked {
            self.history = Some(nami::history());
            <crate::os::Active as crate::os::Os>::after_job(self);
            self.updates = Default::default();
            crate::pages::updates::look(cx);
        }
        // Its menu entry, there now (or gone): Open follows.
        if let Some(a) = attr {
            self.asked_names.remove(&a);
            self.launchers.remove(&a);
            self.learn_names(vec![a], cx);
        }
        self.reload(cx);
        self.next_job(cx);
        cx.notify();
    }

    /// A held file's text for the window: as it will be if the job works.
    pub fn held_text(&self, file: &Path) -> Option<&str> {
        self.held.iter().find(|h| h.file == file).map(|h| h.ok.as_str())
    }

    pub fn edit_held(&mut self, file: &Path, op: &Value) -> Option<Result<(), String>> {
        let h = self.held.iter_mut().find(|h| h.file == file)?;
        let edit = |t: &str| nami::edit_text(t, std::slice::from_ref(op));
        let done = edit(&h.ok).and_then(|ok| Ok((ok, edit(&h.failed)?))).map(|(ok, failed)| {
            h.ok = ok;
            h.failed = failed;
        });
        if let Some(id) = self.jobs.iter().find(|j| j.state == State::Going).map(|j| j.id) {
            self.keep_job(id);
        }
        Some(done)
    }
}

/// The edits that make `from` (a part of a file, at `path`) say what `to` says: each setting
/// that changed set, each that's gone taken out; nothing for those the same.
fn changes(from: &Value, to: &Value, path: &mut Vec<String>) -> Vec<Value> {
    match (from.as_object(), to.as_object()) {
        (Some(a), Some(b)) if !b.is_empty() => {
            let mut out: Vec<Value> = a.keys().filter(|k| !b.contains_key(*k)).map(|k| json!({ "unset": { "path": ([&path[..], &[k.clone()]].concat()) } })).collect();
            for (k, v) in b {
                path.push(k.clone());
                out.extend(changes(a.get(k).unwrap_or(&Value::Null), v, path));
                path.pop();
            }
            out
        }
        _ if from == to => Vec::new(),
        _ if to.is_null() => vec![json!({ "unset": { "path": path } })],
        _ => vec![json!({ "set": { "path": path, "value": to } })],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktops_settings_changed_setting_by_setting() {
        let from = json!({ "dock": { "on": true, "size": "small" }, "night": { "when": "off" }, "components": ["a"] });
        let to = json!({ "dock": { "on": false, "size": "small" }, "components": ["a", "b"], "weather": { "on": true } });
        assert_eq!(changes(&from, &to, &mut vec!["namios".into()]), [
            json!({ "unset": { "path": ["namios", "night"] } }),
            json!({ "set": { "path": ["namios", "dock", "on"], "value": false } }),
            json!({ "set": { "path": ["namios", "components"], "value": ["a", "b"] } }),
            json!({ "set": { "path": ["namios", "weather"], "value": { "on": true } } }),
        ]);
        assert_eq!(changes(&from, &from, &mut vec!["namios".into()]), Vec::<Value>::new());
        assert_eq!(changes(&from, &Value::Null, &mut vec!["namios".into()]), [json!({ "unset": { "path": ["namios"] } })]);
    }

    fn failed(log: &str) -> Job {
        Job { state: State::Failed(log.into()), ..Job::new_for_test() }
    }

    #[test]
    fn an_aur_package_said_yes_to_installs_at_that_yes() {
        let token = format!("aur:yay#approved={}-{}", "a".repeat(40), "b".repeat(16));
        assert_eq!(job_args(true, None), ["apply"]);
        assert_eq!(job_args(false, None), ["apply", "--system"]);
        assert_eq!(job_args(true, Some(&token)), ["install", "--yes", token.as_str()]);
        assert_eq!(job_args(false, Some(&token)), ["install", "--yes", token.as_str(), "--system"]);
        // A community package's: at the commit its question showed.
        let github = format!("github:ada/p/packages/x#approved={}", "a".repeat(40));
        assert_eq!(job_args(true, Some(&github)), ["install", "--yes", github.as_str()]);
        // A tap's without a file's digest is applied as before.
        let tap = format!("cask:ada/tools/agy#approved={}", "a".repeat(40));
        assert_eq!(job_args(true, Some(&tap)), ["apply"]);
        // A tap's cask whose file runs: installed at the yes to that file, as the AUR's are.
        let file = format!("cask:nikitabobko/tap/aerospace#approved={}-{}", "a".repeat(40), "b".repeat(16));
        assert_eq!(job_args(true, Some(&file)), ["install", "--yes", file.as_str()]);
    }

    #[test]
    fn an_aur_package_without_a_yes_says_so_and_asks_again() {
        let said = |lines: &[&str]| crate::nami::aur_unsaid(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>());
        let refused = said(&["yay 12.4.0-1 · AUR package, maintained by jguer · 2000 votes", "error: aur:yay needs a yes to what's above before it's built; nothing was changed", "hint: Read what it does above, then: nami install --yes aur:yay#approved=abc"]).unwrap();
        assert_eq!(refused, "aur:yay needs your OK before it's built. Find it in Get Apps and click Install to read what it does first. Nothing was changed.");
        let moved = said(&["error: aur:yay at commit a856562dc26b needs other AUR packages or git commits than those said yes to (one moved on since); nothing was changed. `nami install aur:yay` shows it again"]).unwrap();
        assert!(moved.starts_with("aur:yay changed after you were asked."), "{moved}");
        assert_eq!(said(&["error: gimp isn't in the catalog"]), None);
        let job = |log: &str, attr: &str| Job { attr: attr.into(), ..failed(log) };
        assert_eq!(job(&refused, "aur:yay").reason(), Some("it needs your OK first"));
        assert!(job(&refused, "aur:yay").asks_again() && job(&moved, "aur:yay").asks_again());
        assert!(!job("no internet connection", "aur:yay").asks_again());
        assert!(!job(&refused, "gimp").asks_again(), "only an AUR package's");
    }

    #[test]
    fn nami_s_own_service_isnt_the_internet() {
        let daemon = "error: cask:maccy wasn't installed: connecting to the nami daemon at /nix/var/nami/daemon.sock: Connection refused";
        assert_eq!(failed(daemon).reason(), Some("nami's background service isn't running"));
        assert_eq!(failed("error: the nami daemon isn't running").reason(), Some("nami's background service isn't running"));
        assert_eq!(failed("fetching https://x/y: Dns Failed: resolve dns name 'x:443'").reason(), Some("no internet connection"));
        assert_eq!(failed("x doesn't exist").reason(), None);
    }

    #[test]
    fn offline_an_install_isnt_started_and_says_why_but_a_removal_is() {
        assert_eq!(failed(OFFLINE).reason(), Some("no internet connection"));
        assert!(needs_download(Kind::Install));
        assert!(needs_download(Kind::Change));
        assert!(!needs_download(Kind::Remove));
    }
}
