//! Apps from Flathub, through Flatpak: `- flathub:org.gnome.Calculator` in a person's
//! packages. Each person's own (`flatpak --user`), so installing one asks no one for a
//! password. Each change is a step of the profile's history (an entry with no store
//! paths, its version in its name), so `nami undo` takes it back too. Also Flathub's
//! search API, cached in ~/.cache/nami/flathub.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::profile::Entry;

pub const PREFIX: &str = "flathub:";
pub const REMOTE: &str = "flathub";
const REPO: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";
const LOCAL_REPO: &str = "/etc/flatpak/remotes.d/flathub.flatpakrepo";
const API: &str = "https://flathub.org/api/v2";
/// GTK 3's look inside the sandbox, as namiOS sets it outside (adw-gtk3, adw-gtk3-dark).
pub const THEMES: &[&str] = &["org.gtk.Gtk3theme.adw-gtk3", "org.gtk.Gtk3theme.adw-gtk3-dark"];
/// How long a search's answer is kept, and an app's page.
const SEARCH_FOR: Duration = Duration::from_secs(24 * 3600);
const PAGE_FOR: Duration = Duration::from_secs(7 * 24 * 3600);

pub fn id(entry: &str) -> Option<&str> {
    entry.strip_prefix(PREFIX)
}

pub fn is_flathub(entry: &str) -> bool {
    entry.starts_with(PREFIX)
}

/// An app id as Flatpak takes one: three or more dot-separated parts of letters, digits,
/// _ and -, the first not starting with a digit, none starting with - (never an option).
pub fn valid_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    id.len() <= 255
        && parts.len() >= 3
        && parts.iter().all(|p| !p.is_empty() && !p.starts_with('-') && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        && !parts[0].starts_with(|c: char| c.is_ascii_digit())
}

/// The profile's entry for an app, its version in its name when known, so a step that
/// updated it says so.
pub fn entry(id: &str, version: Option<&str>) -> Entry {
    let attr = format!("{PREFIX}{id}");
    let name = match version.map(|v| v.split_whitespace().next().unwrap_or_default()).filter(|v| !v.is_empty()) {
        Some(v) => format!("{attr}-{v}"),
        None => attr.clone(),
    };
    Entry { attr, name, paths: Vec::new() }
}

pub fn ids_of(entries: &[Entry]) -> Vec<String> {
    entries.iter().filter_map(|e| id(&e.attr)).map(String::from).collect()
}

/// Flatpak's program: namiOS's flatpak package, else one on PATH. `NAMI_FLATPAK` for tests.
pub fn program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NAMI_FLATPAK").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let mut dirs = vec![PathBuf::from("/run/current-system/sw/bin"), crate::migrate::here().join("profiles/default/bin")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join(".local/state/nami/profile/bin"));
    }
    dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    dirs.into_iter().map(|d| d.join("flatpak")).find(|p| p.is_file())
}

fn needs_flatpak() -> anyhow::Error {
    anyhow::anyhow!("Flathub's apps need Flatpak, and it isn't on this computer: on namiOS it comes with the flatpak package (`flatpak` in system.nami); elsewhere, install the distribution's flatpak")
}

pub struct Flatpak {
    bin: PathBuf,
}

impl Flatpak {
    pub fn find() -> Result<Flatpak> {
        program().map(|bin| Flatpak { bin }).ok_or_else(needs_flatpak)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(&self.bin);
        c.args(args);
        // Its own messages, not the session's debugging.
        c.env_remove("G_MESSAGES_DEBUG");
        c
    }

    fn read(&self, args: &[&str]) -> Result<String> {
        let out = self.command(args).stdin(Stdio::null()).output().with_context(|| format!("running {}", self.bin.display()))?;
        if !out.status.success() {
            bail!("flatpak {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn change(&self, args: &[&str]) -> Result<()> {
        crate::say!("flatpak {}", args.join(" "));
        let status = self.command(args).stdin(Stdio::null()).stdout(Stdio::inherit()).stderr(Stdio::inherit()).status().with_context(|| format!("running {}", self.bin.display()))?;
        if !status.success() {
            bail!("flatpak {} didn't work (it says why above)", args.join(" "));
        }
        Ok(())
    }

    pub fn installed(&self, runtimes: bool) -> Result<BTreeMap<String, String>> {
        let kind = if runtimes { "--runtime" } else { "--app" };
        let text = self.read(&["list", "--user", kind, "--columns=application,version"])?;
        Ok(columns(&text).into_iter().map(|mut c| (c.remove(0), c.into_iter().next().unwrap_or_default())).collect())
    }

    fn ensure_remote(&self) -> Result<()> {
        let have = self.read(&["remotes", "--user", "--columns=name"]).unwrap_or_default();
        if have.lines().any(|l| l.trim() == REMOTE) {
            return Ok(());
        }
        let from = repo_file().unwrap_or_else(|| REPO.to_string());
        self.change(&["remote-add", "--user", "--if-not-exists", REMOTE, &from])
    }

    pub fn install(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.ensure_remote()?;
        let mut args = vec!["install", "--user", "--noninteractive", "-y", REMOTE, "--"];
        args.extend(ids.iter().map(String::as_str));
        self.change(&args)?;
        // namiOS's GTK 3 look for them; a failure here isn't the app's.
        if crate::nami_os::here() {
            let have = self.installed(true).unwrap_or_default();
            let themes: Vec<&str> = THEMES.iter().copied().filter(|t| !have.contains_key(*t)).collect();
            if !themes.is_empty() {
                let mut args = vec!["install", "--user", "--noninteractive", "-y", REMOTE, "--"];
                args.extend(themes);
                if let Err(e) = self.change(&args) {
                    crate::say!("warning: GTK's look for Flatpak's apps: {e:#}");
                }
            }
        }
        Ok(())
    }

    /// Take apps off, then the runtimes nothing uses now. Their data in ~/.var/app stays.
    pub fn uninstall(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut args = vec!["uninstall", "--user", "--noninteractive", "-y", "--"];
        args.extend(ids.iter().map(String::as_str));
        self.change(&args)?;
        if let Err(e) = self.change(&["uninstall", "--user", "--unused", "--noninteractive", "-y"]) {
            crate::say!("warning: {e:#}");
        }
        Ok(())
    }

    pub fn newer(&self) -> Result<BTreeMap<String, String>> {
        let text = self.read(&["remote-ls", "--user", "--updates", "--app", "--columns=application,version"])?;
        Ok(columns(&text).into_iter().map(|mut c| (c.remove(0), c.into_iter().next().unwrap_or_default())).collect())
    }

    pub fn update(&self) -> Result<()> {
        self.change(&["update", "--user", "--noninteractive", "-y"])
    }
}

/// Link the person's D-Bus-started apps' services where the session bus looks
/// (~/.local/share/dbus-1/services; Flatpak keeps them in its own folder), then tell the bus.
pub fn link_services() {
    let Some(data) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))) else { return };
    let (from, to) = (data.join("flatpak/exports/share/dbus-1/services"), data.join("dbus-1/services"));
    let mut changed = false;
    // Gone: links into Flatpak's folder with nothing there now.
    for e in std::fs::read_dir(&to).into_iter().flatten().flatten() {
        let p = e.path();
        if std::fs::read_link(&p).is_ok_and(|t| t.starts_with(&from)) && !p.exists() {
            changed |= std::fs::remove_file(&p).is_ok();
        }
    }
    for e in std::fs::read_dir(&from).into_iter().flatten().flatten() {
        let link = to.join(e.file_name());
        if link.symlink_metadata().is_err() && e.file_name().to_string_lossy().ends_with(".service") {
            let _ = std::fs::create_dir_all(&to);
            changed |= std::os::unix::fs::symlink(e.path(), &link).is_ok();
        }
    }
    if changed {
        let _ = Command::new("busctl").args(["--user", "call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ReloadConfig"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

fn columns(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split('\t').map(|c| c.trim().to_string()).collect::<Vec<_>>())
        .filter(|c| !c[0].is_empty() && !c[0].eq_ignore_ascii_case("application id") && !c[0].eq_ignore_ascii_case("application"))
        .collect()
}

/// Install the apps listed that are missing: the entries of those that are there, and why
/// the others aren't, so the rest of a setup still comes up.
pub fn install(ids: &[String]) -> (Vec<Entry>, Vec<(String, String)>) {
    if ids.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let fp = match Flatpak::find() {
        Ok(f) => f,
        Err(e) => return (Vec::new(), ids.iter().map(|i| (format!("{PREFIX}{i}"), format!("{e:#}"))).collect()),
    };
    let have = fp.installed(false).unwrap_or_default();
    let missing: Vec<String> = ids.iter().filter(|i| !have.contains_key(*i)).cloned().collect();
    let mut why: BTreeMap<String, String> = BTreeMap::new();
    if !missing.is_empty() {
        crate::say!("from Flathub: {}", missing.join(", "));
        // All in one go; if that doesn't work, each alone, to tell which.
        if fp.install(&missing).is_err() && missing.len() > 1 {
            for i in &missing {
                if let Err(e) = fp.install(std::slice::from_ref(i)) {
                    why.insert(i.clone(), format!("{e:#}"));
                }
            }
        }
    }
    let have = fp.installed(false).unwrap_or_default();
    let (mut entries, mut left) = (Vec::new(), Vec::new());
    for i in ids {
        match have.get(i) {
            Some(v) => entries.push(entry(i, Some(v))),
            None => left.push((format!("{PREFIX}{i}"), why.remove(i).unwrap_or_else(|| "Flatpak couldn't install it (no connection to Flathub, or no app of that id: `nami search <word> --flathub` finds them)".into()))),
        }
    }
    link_services();
    (entries, left)
}

pub fn entries(ids: &[String]) -> Vec<Entry> {
    let have = Flatpak::find().and_then(|f| f.installed(false)).unwrap_or_default();
    ids.iter().map(|i| entry(i, have.get(i).map(String::as_str))).collect()
}

/// A profile went from `before` to `after`: what nami installed that's gone comes off, and
/// what's listed but missing goes on. Going back to an earlier change (`nami undo`, `nami
/// rollback`), `pins` are that change's nami.lock's: those apps go back to its commits, there
/// or not, from the keep before Flathub. Errors are said, not failed.
pub fn follow(before: &[Entry], after: &[Entry], pins: Option<&BTreeMap<String, crate::lock::FlathubPin>>) {
    let (was, now) = (ids_of(before), ids_of(after));
    if was.is_empty() && now.is_empty() {
        return;
    }
    let Ok(fp) = Flatpak::find() else {
        if now.iter().any(|i| !was.contains(i)) {
            crate::say!("warning: {}", needs_flatpak());
        }
        return;
    };
    follow_with(&fp, &was, &now, pins);
    link_services();
}

fn follow_with(fp: &Flatpak, was: &[String], now: &[String], pins: Option<&BTreeMap<String, crate::lock::FlathubPin>>) {
    let have = fp.installed(false).unwrap_or_default();
    let gone: Vec<String> = was.iter().filter(|i| !now.contains(i) && have.contains_key(*i)).cloned().collect();
    if let Err(e) = fp.uninstall(&gone) {
        crate::say!("warning: taking off {}: {e:#}", gone.join(", "));
    }
    let pinned: Vec<(&String, &crate::lock::FlathubPin)> = now.iter().filter_map(|i| Some((i, pins?.get(i)?))).collect();
    let missing: Vec<String> = now.iter().filter(|i| !have.contains_key(*i) && !pinned.iter().any(|(p, _)| p == i)).cloned().collect();
    if let Err(e) = fp.install(&missing) {
        crate::say!("warning: putting back {}: {e:#}", missing.join(", "));
    }
    if !pinned.is_empty() {
        ensure_remote_kept(fp);
    }
    for (id, pin) in pinned {
        if let Err(e) = put_back(fp, pin) {
            crate::say!("warning: putting back {PREFIX}{id}: {e:#}");
        }
    }
}

pub fn updates(listed: &[Entry]) -> Vec<(String, String, String)> {
    let ids = ids_of(listed);
    if ids.is_empty() {
        return Vec::new();
    }
    let Ok(fp) = Flatpak::find() else { return Vec::new() };
    let (have, newer) = (fp.installed(false).unwrap_or_default(), fp.newer().unwrap_or_default());
    ids.iter()
        .filter_map(|i| {
            let to = newer.get(i)?;
            let from = have.get(i).cloned().unwrap_or_default();
            // A new build of the same version is still an update.
            let to = if to.is_empty() || *to == from { "newer build".to_string() } else { to.clone() };
            Some((format!("{PREFIX}{i}"), from, to))
        })
        .collect()
}

// ---------- Pinned: each app and its runtime at the commit nami.lock has ----------

/// The person's Flatpak installation: its OSTree repo is `<this>/repo`.
pub fn user_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("FLATPAK_USER_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(data.join("flatpak"))
}

/// A ref's parts: `app/org.gnome.Calculator/x86_64/stable`.
pub fn ref_parts(r: &str) -> Option<(&str, &str, &str, &str)> {
    let mut p = r.split('/');
    let (kind, name, arch, branch) = (p.next()?, p.next()?, p.next()?, p.next()?);
    (p.next().is_none() && matches!(kind, "app" | "runtime") && valid_id(name) && !arch.is_empty() && !branch.is_empty() && !branch.starts_with('-')).then_some((kind, name, arch, branch))
}

/// The extension refs `flatpak info --show-extensions` lists: each `Extension:` line's ref.
/// Read by the ref, not the label, which Flatpak translates.
fn extension_refs(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| l.contains(':'))
        .filter_map(|l| l.split_whitespace().last())
        .filter(|r| ref_parts(r).is_some_and(|p| p.0 == "runtime"))
        .map(String::from)
        .collect()
}

pub fn valid_commit(c: &str) -> bool {
    c.len() == 64 && c.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Flatpak {
    /// `flatpak info --user --show-<what>` of an app id or a ref.
    fn info(&self, of: &str, what: &str) -> Option<String> {
        let flag = format!("--show-{what}");
        self.read(&["info", "--user", &flag, "--", of]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// The commit an app or runtime is at here.
    pub fn commit_of(&self, reference: &str) -> Option<String> {
        self.info(reference, "commit").filter(|c| valid_commit(c))
    }

    /// What nami.lock keeps of an installed app: its ref, commit and remote, its runtime's, and
    /// the extensions of both that are installed (for you, from the same remote).
    pub fn pin_of(&self, id: &str) -> Option<crate::lock::FlathubPin> {
        let reference = self.info(id, "ref")?;
        let commit = self.commit_of(&reference)?;
        let origin = self.info(id, "origin")?;
        let runtime = self.info(id, "runtime").map(|r| format!("runtime/{r}")).and_then(|r| Some(crate::lock::RefPin { commit: self.commit_of(&r)?, reference: r }));
        let mut extensions: Vec<crate::lock::RefPin> = Vec::new();
        let parts = runtime.iter().map(|r| r.reference.clone()).chain([reference.clone()]).collect::<Vec<_>>();
        for of in &parts {
            // (Read whatever it printed: Flatpak 1.14 lists an app's extensions, then aborts on
            // an assertion of its own.)
            let listed = self.command(&["info", "--user", "--show-extensions", "--", of]).stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            for r in extension_refs(&listed) {
                if parts.contains(&r) || extensions.iter().any(|e| e.reference == r) || self.info(&r, "origin").as_deref() != Some(origin.as_str()) {
                    continue;
                }
                if let Some(c) = self.commit_of(&r) {
                    extensions.push(crate::lock::RefPin { reference: r, commit: c });
                }
            }
        }
        Some(crate::lock::FlathubPin { origin, reference, commit, runtime, extensions })
    }

    fn remote_url(&self, name: &str) -> Option<String> {
        let text = self.read(&["remotes", "--user", "--columns=name,url"]).ok()?;
        columns(&text).into_iter().find(|c| c[0] == name).and_then(|c| c.get(1).cloned()).filter(|u| !u.is_empty())
    }

    /// Whether the remote has this commit of a ref (asked over the network).
    pub fn remote_has(&self, origin: &str, reference: &str, commit: &str) -> bool {
        let at = format!("--commit={commit}");
        self.read(&["remote-info", "--user", &at, "--", origin, reference]).is_ok()
    }

    /// Flathub as a remote, without the network when the keep has its file.
    fn ensure_remote_from(&self, kept: Option<&Path>) -> Result<()> {
        let have = self.read(&["remotes", "--user", "--columns=name"]).unwrap_or_default();
        if have.lines().any(|l| l.trim() == REMOTE) {
            return Ok(());
        }
        let from = match (repo_file(), kept) {
            (Some(local), _) => local,
            (None, Some(k)) => k.display().to_string(),
            (None, None) => REPO.to_string(),
        };
        self.change(&["remote-add", "--user", "--if-not-exists", REMOTE, &from])
    }

    /// One ref at one commit, from the network: installed (`--no-deps`: its runtime is pinned on
    /// its own), then moved to the commit.
    fn put_at_from_remote(&self, origin: &str, reference: &str, commit: &str) -> Result<()> {
        if self.commit_of(reference).as_deref() == Some(commit) {
            return Ok(());
        }
        if self.commit_of(reference).is_none() {
            self.change(&["install", "--user", "--noninteractive", "-y", "--no-deps", origin, reference])?;
        }
        if self.commit_of(reference).as_deref() != Some(commit) {
            let at = format!("--commit={commit}");
            self.change(&["update", "--user", "--noninteractive", "-y", "--no-deps", &at, reference])?;
        }
        Ok(())
    }

    /// One ref at one commit, from a kept bundle of it: imported into the installation's repo as
    /// the remote's ref, then deployed from there (`--no-pull`), so it stays the remote's (updates
    /// come from it as before) and nothing is fetched. The commit is checked against the lock's:
    /// an OSTree commit's checksum covers every file in it.
    fn put_at_from_bundle(&self, origin: &str, reference: &str, commit: &str, bundle: &Path) -> Result<()> {
        let repo = user_dir().context("no home folder for Flatpak")?.join("repo");
        anyhow::ensure!(repo.join("config").is_file(), "Flatpak's repo isn't at {}", repo.display());
        let local = repo.join("refs/heads").join(reference);
        let _ = std::fs::remove_file(&local);
        self.read(&["build-import-bundle", "--no-update-summary", &repo.display().to_string(), &bundle.display().to_string()])?;
        let got = std::fs::read_to_string(&local).map(|s| s.trim().to_string()).unwrap_or_default();
        // Only nami's own import made it: it goes again.
        let _ = std::fs::remove_file(&local);
        let mut d = local.parent();
        while let Some(p) = d.filter(|p| *p != repo.join("refs/heads")) {
            if std::fs::remove_dir(p).is_err() {
                break;
            }
            d = p.parent();
        }
        anyhow::ensure!(got == commit, "the kept copy of {reference} is commit {}, and nami.lock has {}", &got[..got.len().min(12)], &commit[..12]);
        let remote_ref = repo.join("refs/remotes").join(origin).join(reference);
        std::fs::create_dir_all(remote_ref.parent().unwrap())?;
        crate::store::write_atomic(&remote_ref, format!("{commit}\n").as_bytes())?;
        if self.commit_of(reference).is_some() {
            let at = format!("--commit={commit}");
            self.change(&["update", "--user", "--noninteractive", "-y", "--no-pull", "--no-deps", "--no-related", &at, reference])
        } else {
            self.change(&["install", "--user", "--noninteractive", "-y", "--no-pull", "--no-deps", "--no-related", origin, reference])
        }
    }

    /// A bundle of one ref at the commit installed here, written to `out`. The remote's ref in the
    /// installation's repo is what's deployed (Flatpak moves it as it deploys); checked first.
    fn bundle(&self, origin: &str, reference: &str, commit: &str, out: &Path) -> Result<()> {
        let (kind, name, arch, branch) = ref_parts(reference).with_context(|| format!("{reference} isn't a Flatpak ref"))?;
        let repo = user_dir().context("no home folder for Flatpak")?.join("repo");
        let at = std::fs::read_to_string(repo.join("refs/remotes").join(origin).join(reference)).unwrap_or_default();
        anyhow::ensure!(at.trim() == commit, "{reference} here isn't at {} now", &commit[..12]);
        let arch = format!("--arch={arch}");
        let repo = repo.display().to_string();
        let out = out.display().to_string();
        let mut args = vec!["build-bundle", &arch];
        let url = self.remote_url(origin).map(|u| format!("--repo-url={u}"));
        if let Some(u) = &url {
            args.push(u);
        }
        if kind == "runtime" {
            args.push("--runtime");
        }
        args.extend([repo.as_str(), out.as_str(), name, branch]);
        self.read(&args).map(|_| ())
    }
}

/// The Flathub remote's file on this computer: namiOS's, or a test's (`NAMI_FLATHUB_REPO`).
fn repo_file() -> Option<String> {
    if let Some(p) = std::env::var_os("NAMI_FLATHUB_REPO").filter(|p| !p.is_empty()) {
        return Some(p.to_string_lossy().into_owned());
    }
    Path::new(LOCAL_REPO).is_file().then(|| LOCAL_REPO.to_string())
}

/// Puts one ref at its pinned commit: from the keep when it has it, else from the remote.
fn put_at(fp: &Flatpak, origin: &str, r: &crate::lock::RefPin) -> Result<()> {
    if fp.commit_of(&r.reference).as_deref() == Some(r.commit.as_str()) {
        return Ok(());
    }
    let of = crate::keep::flatpak_of(&r.reference, &r.commit);
    let dir = tempdir("restore")?;
    let bundle = dir.join("kept.flatpak");
    let kept = crate::keep::with_current(|k| k.find(&of)).flatten().and_then(|sha| crate::keep::take_kept(&sha, &bundle));
    let done = match kept {
        Some(()) => {
            crate::say!("{} at {}, from your keep", r.reference, &r.commit[..12]);
            fp.put_at_from_bundle(origin, &r.reference, &r.commit, &bundle)
        }
        None => fp.put_at_from_remote(origin, &r.reference, &r.commit),
    };
    let _ = std::fs::remove_dir_all(&dir);
    done
}

fn tempdir(what: &str) -> Result<PathBuf> {
    let base = crate::sys::cache_home().context("no home folder")?;
    let d = base.join(format!("nami/flathub/{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).with_context(|| format!("making {}", d.display()))?;
    Ok(d)
}

/// Copies into this run's keep, when it's a folder that's there: each ref of `pin` not kept
/// yet, as a bundle of its commit, and Flathub's remote file once. Said, never failed.
pub fn keep_pin(fp: &Flatpak, pin: &crate::lock::FlathubPin) {
    if crate::keep::with_current(|k| k.writable()) != Some(true) {
        return;
    }
    let Ok(dir) = tempdir("keep") else { return };
    if crate::keep::with_current(|k| k.find(crate::keep::FLATHUB_REMOTE)).flatten().is_none() {
        let file = dir.join("flathub.flatpakrepo");
        let got = match repo_file() {
            Some(local) => std::fs::copy(&local, &file).map(|_| ()).map_err(anyhow::Error::from),
            None => fetch(|| http().get(REPO).call(), 1 << 20).and_then(|d| Ok(std::fs::write(&file, d)?)),
        };
        if got.is_ok()
            && let Ok(sha) = crate::keep::sha256_file(&file) {
                crate::keep::keep_file(&file, &sha, crate::keep::FLATHUB_REMOTE, "flathub-remote", "flathub.flatpakrepo");
            }
    }
    for r in pin.refs() {
        let of = crate::keep::flatpak_of(&r.reference, &r.commit);
        if crate::keep::with_current(|k| k.find(&of)).flatten().is_some() {
            continue;
        }
        let out = dir.join("bundle.flatpak");
        let _ = std::fs::remove_file(&out);
        let name = ref_parts(&r.reference).map_or(r.reference.as_str(), |p| p.1);
        let made = fp.bundle(&pin.origin, &r.reference, &r.commit, &out).and_then(|_| crate::keep::sha256_file(&out));
        match made {
            Ok(sha) => {
                crate::say!("keeping {name} ({})", &r.commit[..12]);
                crate::keep::keep_file(&out, &sha, &of, "flatpak", name);
            }
            Err(e) => crate::say!("warning: keeping a copy of {name}: {e:#}"),
        }
        let _ = std::fs::remove_file(&out);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Flathub as a remote, from the keep's copy of its file when there's no network.
fn ensure_remote_kept(fp: &Flatpak) {
    let dir = tempdir("remote").ok();
    if let Err(e) = fp.ensure_remote_from(dir.as_deref().and_then(kept_remote).as_deref()) {
        crate::say!("warning: {e:#}");
    }
    if let Some(d) = dir {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// An app as nami.lock has it: each of its parts at its commit, from the keep before the
/// remote. A runtime or app that can't be put there stops it; an extension that can't stays
/// as it is, said (the app runs with another build of a driver or a translation).
fn put_back(fp: &Flatpak, pin: &crate::lock::FlathubPin) -> Result<()> {
    for r in pin.refs() {
        let done = put_at(fp, &pin.origin, &r).with_context(|| format!("{} at {}", r.reference, &r.commit[..r.commit.len().min(12)]));
        match done {
            Err(e) if pin.extensions.contains(&r) => crate::say!("warning: {e:#}; it stays unchanged"),
            other => other?,
        }
    }
    Ok(())
}

/// The kept Flathub remote file, for adding Flathub offline.
fn kept_remote(dir: &Path) -> Option<PathBuf> {
    let sha = crate::keep::with_current(|k| k.find(crate::keep::FLATHUB_REMOTE)).flatten()?;
    let file = dir.join("flathub.flatpakrepo");
    crate::keep::take_kept(&sha, &file).map(|_| file)
}

/// `apply`'s Flathub apps, pinned: each at nami.lock's commit (and its runtime at its), from the
/// keep before the network; a new one (or each, with `upgrade`) at the newest, then pinned.
/// Returns the entries of those that are there, why the others aren't, and the pins now.
pub fn install_pinned(ids: &[String], pins: &BTreeMap<String, crate::lock::FlathubPin>, upgrade: bool) -> (Vec<Entry>, Vec<(String, String)>, BTreeMap<String, crate::lock::FlathubPin>) {
    let mut now = BTreeMap::new();
    if ids.is_empty() {
        return (Vec::new(), Vec::new(), now);
    }
    let fp = match Flatpak::find() {
        Ok(f) => f,
        Err(e) => return (Vec::new(), ids.iter().map(|i| (format!("{PREFIX}{i}"), format!("{e:#}"))).collect(), pins.iter().filter(|(i, _)| ids.contains(i)).map(|(i, p)| (i.clone(), p.clone())).collect()),
    };
    let mut why: BTreeMap<String, String> = BTreeMap::new();
    let pinned: Vec<&String> = ids.iter().filter(|i| !upgrade && pins.contains_key(*i)).collect();
    if !pinned.is_empty() {
        ensure_remote_kept(&fp);
    }
    for id in &pinned {
        if let Err(e) = put_back(&fp, &pins[*id]) {
            why.insert((*id).clone(), format!("{e:#}"));
        }
    }
    // New ones, as before: the newest. With `upgrade`, the listed ones move to their newest too.
    let rest: Vec<String> = ids.iter().filter(|i| !pinned.contains(i)).cloned().collect();
    let (_, left) = install(&rest);
    for (p, w) in left {
        why.insert(p.trim_start_matches(PREFIX).to_string(), w);
    }
    if upgrade {
        let have = fp.installed(false).unwrap_or_default();
        let listed: Vec<&str> = rest.iter().filter(|i| have.contains_key(*i)).map(String::as_str).collect();
        if !listed.is_empty() {
            let mut args = vec!["update", "--user", "--noninteractive", "-y", "--"];
            args.extend(listed);
            if let Err(e) = fp.change(&args) {
                crate::say!("warning: {e:#}");
            }
        }
    }
    let have = fp.installed(false).unwrap_or_default();
    let (mut entries, mut left) = (Vec::new(), Vec::new());
    for i in ids {
        match (have.get(i), why.remove(i)) {
            (Some(v), None) => {
                entries.push(entry(i, Some(v)));
                if let Some(p) = fp.pin_of(i) {
                    keep_pin(&fp, &p);
                    now.insert(i.clone(), p);
                }
            }
            // There, but not at nami.lock's commit: it stays as it is (taking it off would lose
            // more), and the lock keeps the commit it couldn't be put at.
            (Some(v), Some(w)) => {
                crate::say!("warning: {PREFIX}{i} stays unchanged here: {w}");
                entries.push(entry(i, Some(v)));
                if let Some(p) = pins.get(i) {
                    now.insert(i.clone(), p.clone());
                }
            }
            (None, w) => {
                if let Some(p) = pins.get(i) {
                    now.insert(i.clone(), p.clone());
                }
                left.push((format!("{PREFIX}{i}"), w.unwrap_or_else(|| "Flatpak couldn't install it".into())));
            }
        }
    }
    link_services();
    (entries, left, now)
}

/// The pins of the apps installed now (after `nami upgrade --flathub`), copied into the keep.
pub fn pins_now(ids: &[String]) -> BTreeMap<String, crate::lock::FlathubPin> {
    let Ok(fp) = Flatpak::find() else { return BTreeMap::new() };
    let mut out = BTreeMap::new();
    for i in ids {
        if let Some(p) = fp.pin_of(i) {
            keep_pin(&fp, &p);
            out.insert(i.clone(), p);
        }
    }
    out
}

/// Whether Flatpak's remote has this commit (for `nami apply --locked`'s check first).
pub fn remote_has(origin: &str, reference: &str, commit: &str) -> bool {
    Flatpak::find().is_ok_and(|fp| fp.remote_has(origin, reference, commit))
}

/// Whether this ref is at this commit here.
pub fn is_at(reference: &str, commit: &str) -> bool {
    Flatpak::find().ok().and_then(|fp| fp.commit_of(reference)).as_deref() == Some(commit)
}

#[cfg(test)]
mod pinned_tests {
    use super::*;

    #[test]
    fn refs_and_commits_are_checked() {
        assert_eq!(ref_parts("app/org.gnome.Calculator/x86_64/stable"), Some(("app", "org.gnome.Calculator", "x86_64", "stable")));
        assert_eq!(ref_parts("runtime/org.gnome.Platform/aarch64/47"), Some(("runtime", "org.gnome.Platform", "aarch64", "47")));
        for bad in ["org.gnome.Calculator", "app/org.gnome.Calculator/x86_64", "app/org.gnome.Calculator/x86_64/stable/x", "foo/org.gnome.Calculator/x86_64/stable", "app/--help/x86_64/stable", "app/org.gnome.Calculator/x86_64/--x"] {
            assert_eq!(ref_parts(bad), None, "{bad}");
        }
        assert!(valid_commit(&"0a".repeat(32)));
        assert!(!valid_commit(&"0A".repeat(32)) && !valid_commit("abc") && !valid_commit(&"g".repeat(64)));
    }

    /// A fake flatpak that answers `info` from a table and records the rest.
    #[test]
    fn an_apps_pin_is_read_from_flatpak_info() {
        let d = std::env::temp_dir().join(format!("nami-flatpak-pin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (a, r, gl, nv, lc) = ("a".repeat(64), "b".repeat(64), "c".repeat(64), "d".repeat(64), "e".repeat(64));
        // (Its extensions as `flatpak info --show-extensions` lists them, in another language:
        // the mesa driver, NVIDIA's, one from another remote, one that isn't installed, and
        // the app's translations.)
        let ext = |r: &str, id: &str, origin: &str| format!("\\n     Erweiterung: {r}\\n              ID: {id}\\n       Herkunft: {origin}\\n          Commit: 0123456789ab\\n");
        let runtime_ext = [
            ext("runtime/org.test.Platform.GL.default/x86_64/1", "org.test.Platform.GL.default", "flathub"),
            ext("runtime/org.test.Platform.GL.nvidia-550-54-14/x86_64/1", "org.test.Platform.GL.nvidia-550-54-14", "flathub"),
            ext("runtime/org.test.Platform.Other/x86_64/1", "org.test.Platform.Other", "fedora"),
            ext("runtime/org.test.Platform.Gone/x86_64/1", "org.test.Platform.Gone", "flathub"),
        ]
        .concat();
        let app_ext = ext("runtime/org.test.App.Locale/x86_64/stable", "org.test.App.Locale", "flathub");
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n\
             'info --user --show-ref -- org.test.App') echo app/org.test.App/x86_64/stable ;;\n\
             'info --user --show-commit -- app/org.test.App/x86_64/stable') echo {a} ;;\n\
             'info --user --show-origin -- org.test.App') echo flathub ;;\n\
             'info --user --show-runtime -- org.test.App') echo org.test.Platform/x86_64/1 ;;\n\
             'info --user --show-commit -- runtime/org.test.Platform/x86_64/1') echo {r} ;;\n\
             'info --user --show-extensions -- runtime/org.test.Platform/x86_64/1') printf '{runtime_ext}' ;;\n\
             'info --user --show-extensions -- app/org.test.App/x86_64/stable') printf '{app_ext}' ;;\n\
             'info --user --show-origin -- runtime/org.test.Platform.Other/x86_64/1') echo fedora ;;\n\
             'info --user --show-origin -- runtime/org.test.Platform.Gone/x86_64/1') exit 1 ;;\n\
             'info --user --show-origin -- runtime/'*) echo flathub ;;\n\
             'info --user --show-commit -- runtime/org.test.Platform.GL.default/x86_64/1') echo {gl} ;;\n\
             'info --user --show-commit -- runtime/org.test.Platform.GL.nvidia-550-54-14/x86_64/1') echo {nv} ;;\n\
             'info --user --show-commit -- runtime/org.test.App.Locale/x86_64/stable') echo {lc} ;;\n\
             *) exit 1 ;;\nesac\n"
        );
        let bin = d.join("flatpak");
        // Written by another process: a file this one had open for writing can't be run for as long as
        // a program started meanwhile by another test holds it too ("Text file busy").
        std::fs::write(d.join("script"), script).unwrap();
        assert!(std::process::Command::new("cp").args([d.join("script"), bin.clone()]).status().unwrap().success());
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let fp = Flatpak { bin };
        let pin = fp.pin_of("org.test.App").unwrap();
        assert_eq!(
            pin,
            crate::lock::FlathubPin {
                origin: "flathub".into(),
                reference: "app/org.test.App/x86_64/stable".into(),
                commit: a.clone(),
                runtime: Some(crate::lock::RefPin { reference: "runtime/org.test.Platform/x86_64/1".into(), commit: r.clone() }),
                extensions: vec![
                    crate::lock::RefPin { reference: "runtime/org.test.Platform.GL.default/x86_64/1".into(), commit: gl.clone() },
                    crate::lock::RefPin { reference: "runtime/org.test.Platform.GL.nvidia-550-54-14/x86_64/1".into(), commit: nv },
                    crate::lock::RefPin { reference: "runtime/org.test.App.Locale/x86_64/stable".into(), commit: lc.clone() },
                ],
            }
        );
        // Put back and kept: all but NVIDIA's, which follows the driver; the app before its
        // extensions, as installing it brings them at the newest.
        let order: Vec<(String, String)> = pin.refs().into_iter().map(|r| (r.reference, r.commit)).collect();
        assert_eq!(
            order,
            [
                ("runtime/org.test.Platform/x86_64/1".to_string(), r),
                ("app/org.test.App/x86_64/stable".to_string(), a),
                ("runtime/org.test.Platform.GL.default/x86_64/1".to_string(), gl),
                ("runtime/org.test.App.Locale/x86_64/stable".to_string(), lc),
            ]
        );
        assert!(fp.pin_of("org.other.App").is_none(), "not installed: no pin");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Back to an earlier change: its pinned apps go to its commits (there or not, the newest
    /// never installed first), the others as before.
    #[test]
    fn going_back_puts_apps_at_that_changes_commits() {
        let d = std::env::temp_dir().join(format!("nami-flatpak-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let log = d.join("log");
        let (old, newer, missing) = ("a".repeat(64), "f".repeat(64), "c".repeat(64));
        // org.x.Moved is here at a newer commit; org.x.Gone isn't here; org.x.Plain has no pin.
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> {log}\ncase \"$*\" in\n\
             'list --user --app '*) printf 'org.x.Moved\\t2.0\\n' ;;\n\
             'remotes --user --columns=name') echo flathub ;;\n\
             'info --user --show-commit -- app/org.x.Moved/x86_64/stable') echo {newer} ;;\n\
             *) exit 0 ;;\nesac\n",
            log = log.display()
        );
        let bin = d.join("flatpak");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let fp = Flatpak { bin };
        let pin = |id: &str, commit: &str| crate::lock::FlathubPin { origin: "flathub".into(), reference: format!("app/{id}/x86_64/stable"), commit: commit.into(), runtime: None, extensions: Vec::new() };
        let pins: BTreeMap<String, crate::lock::FlathubPin> = [("org.x.Moved".to_string(), pin("org.x.Moved", &old)), ("org.x.Gone".to_string(), pin("org.x.Gone", &missing))].into();
        let now: Vec<String> = ["org.x.Moved", "org.x.Gone", "org.x.Plain"].map(String::from).into();
        follow_with(&fp, &now, &now, Some(&pins));
        let asked = std::fs::read_to_string(&log).unwrap();
        assert!(asked.contains(&format!("update --user --noninteractive -y --no-deps --commit={old} app/org.x.Moved/x86_64/stable\n")), "{asked}");
        assert!(asked.contains("install --user --noninteractive -y --no-deps flathub app/org.x.Gone/x86_64/stable\n"), "{asked}");
        assert!(asked.contains(&format!("--commit={missing} app/org.x.Gone/x86_64/stable\n")), "{asked}");
        assert!(asked.contains("install --user --noninteractive -y flathub -- org.x.Plain\n"), "{asked}");
        assert!(!asked.contains("-- org.x.Gone") && !asked.contains("-- org.x.Moved"), "the pinned ones aren't installed at the newest: {asked}");
        // Without pins (a change being made, which put its own in place), as before.
        std::fs::remove_file(&log).unwrap();
        follow_with(&fp, &now, &now, None);
        let asked = std::fs::read_to_string(&log).unwrap();
        assert!(!asked.contains("--commit="), "{asked}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}

// ---------- Flathub's catalog: searching it, and an app's page ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Hit {
    pub app_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub project_license: Option<String>,
    #[serde(default)]
    pub is_free_license: Option<bool>,
    #[serde(default)]
    pub developer_name: Option<String>,
    #[serde(default)]
    pub main_categories: Option<serde_json::Value>,
    #[serde(default)]
    pub installs_last_month: Option<u64>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arches: Vec<String>,
    // An app's page only:
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub screenshots: Vec<String>,
}

fn cache_dir() -> Option<PathBuf> {
    let base = crate::sys::cache_home()?;
    Some(base.join("nami/flathub"))
}

/// A file of the cache, if it's younger than `fresh` (any age: `None`).
fn cached(file: &Path, fresh: Option<Duration>) -> Option<String> {
    let age = std::fs::metadata(file).ok()?.modified().ok()?.elapsed().unwrap_or_default();
    if fresh.is_some_and(|f| age > f) {
        return None;
    }
    std::fs::read_to_string(file).ok()
}

fn keep(file: &Path, text: &str) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let part = file.with_extension("part");
    if std::fs::write(&part, text).is_ok() {
        let _ = std::fs::rename(&part, file);
    }
}

fn http() -> crate::net::Agent {
    crate::net::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(20))
        .user_agent(concat!("nami/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// What Flathub answers, at most `limit` bytes. Asked once more if the network failed on
/// the way, so a moment's trouble doesn't cost a search its answer; an error answer
/// (404, 500) isn't asked again.
fn fetch(go: impl Fn() -> Result<crate::net::Response, crate::net::Error>, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let once = || -> std::result::Result<Vec<u8>, (bool, String)> {
        let answer = go().map_err(|e| match e {
            crate::net::Error::Status(code, r) => (false, format!("Flathub answered {code} for {}", r.get_url())),
            crate::net::Error::Transport(t) => (true, format!("couldn't reach Flathub ({t})")),
        })?;
        let mut data = Vec::new();
        answer.into_reader().take(limit).read_to_end(&mut data).map_err(|e| (true, format!("couldn't reach Flathub (its answer broke off: {e})")))?;
        Ok(data)
    };
    match once() {
        Ok(data) => Ok(data),
        Err((true, _)) => {
            std::thread::sleep(Duration::from_secs(1));
            once().map_err(|(_, e)| anyhow::anyhow!(e))
        }
        Err((false, e)) => Err(anyhow::anyhow!(e)),
    }
}

/// Flathub's apps for `q`: cached for a day; with no answer, the last one however old.
pub fn search(q: &str) -> Result<Vec<Hit>> {
    let q = q.trim().to_lowercase();
    if q.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let file = cache_dir().map(|d| d.join("search").join(format!("{}.json", &crate::catalog::sha256_hex(q.as_bytes())[..24])));
    if let Some(text) = file.as_deref().and_then(|f| cached(f, Some(SEARCH_FOR)))
        && let Ok(hits) = serde_json::from_str(&text) {
            return Ok(hits);
        }
    let body = serde_json::json!({ "query": q, "hits_per_page": 30 }).to_string();
    let asked = fetch(|| http().post(&format!("{API}/search")).set("Content-Type", "application/json").send_string(&body), 16 << 20)
        .and_then(|data| Ok(serde_json::from_slice::<serde_json::Value>(&data)?));
    let answer = match asked {
        Ok(v) => v,
        Err(e) => match file.as_deref().and_then(|f| cached(f, None)).and_then(|t| serde_json::from_str(&t).ok()) {
            Some(old) => return Ok(old),
            None => return Err(e).context("asking Flathub"),
        },
    };
    let hits = read_hits(&answer);
    if let Some(f) = &file {
        keep(f, &serde_json::to_string(&hits)?);
    }
    Ok(hits)
}

/// The apps of a search's answer: not runtimes, nor end-of-life ones, nor x86_64-only ones on ARM.
fn read_hits(answer: &serde_json::Value) -> Vec<Hit> {
    let list = answer.get("hits").and_then(|h| h.as_array()).cloned().unwrap_or_default();
    list.into_iter()
        .filter_map(|h| serde_json::from_value::<Hit>(h).ok())
        .filter(|h| valid_id(&h.app_id) && h.kind.as_deref().is_none_or(|k| k == "desktop-application" || k == "desktop"))
        .filter(|h| runs_here(h, crate::arch::ARM))
        .collect()
}

/// On ARM, whether Flathub has the app for aarch64; an app that doesn't say is kept.
fn runs_here(h: &Hit, arm: bool) -> bool {
    !arm || h.arches.is_empty() || h.arches.iter().any(|a| a == "aarch64")
}

/// One app's page on Flathub, kept a week.
pub fn page(id: &str) -> Result<Hit> {
    anyhow::ensure!(valid_id(id), "{id} isn't an app id");
    let file = cache_dir().map(|d| d.join("apps").join(format!("{id}.json")));
    if let Some(text) = file.as_deref().and_then(|f| cached(f, Some(PAGE_FOR)))
        && let Ok(hit) = serde_json::from_str(&text) {
            return Ok(hit);
        }
    let asked = fetch(|| http().get(&format!("{API}/appstream/{id}")).call(), 16 << 20).and_then(|data| Ok(serde_json::from_slice::<serde_json::Value>(&data)?));
    let v = match asked {
        Ok(v) => v,
        Err(e) => match file.as_deref().and_then(|f| cached(f, None)).and_then(|t| serde_json::from_str(&t).ok()) {
            Some(old) => return Ok(old),
            None => return Err(e).context("asking Flathub"),
        },
    };
    let hit = read_page(id, &v);
    if let Some(f) = &file {
        keep(f, &serde_json::to_string(&hit)?);
    }
    Ok(hit)
}

fn read_page(id: &str, v: &serde_json::Value) -> Hit {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    let screenshots = v.get("screenshots").and_then(|x| x.as_array()).into_iter().flatten().filter_map(|shot| {
        let sizes = shot.get("sizes")?.as_array()?;
        let width = |s: &serde_json::Value| s.get("width").and_then(|w| w.as_str().and_then(|w| w.parse::<u32>().ok()).or_else(|| w.as_u64().map(|w| w as u32))).unwrap_or(0);
        sizes.iter().filter(|s| width(s) <= 1600).max_by_key(|s| width(s)).and_then(|s| s.get("src")?.as_str()).map(String::from)
    }).take(4).collect();
    Hit {
        app_id: id.to_string(),
        name: s("name").unwrap_or_else(|| id.to_string()),
        summary: s("summary"),
        description: s("description").map(|d| plain(&d)),
        icon: s("icon"),
        project_license: s("project_license"),
        is_free_license: v.get("is_free_license").and_then(|x| x.as_bool()),
        developer_name: s("developer_name"),
        main_categories: v.get("categories").cloned(),
        installs_last_month: None,
        kind: s("type"),
        arches: Vec::new(),
        homepage: v.get("urls").and_then(|u| u.get("homepage")).and_then(|h| h.as_str()).map(String::from),
        version: v.get("releases").and_then(|r| r.as_array()).and_then(|r| r.first()).and_then(|r| r.get("version")).and_then(|x| x.as_str()).map(String::from),
        screenshots,
    }
}

fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let t = tag.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_lowercase();
                if matches!(t.as_str(), "p" | "br" | "ul" | "ol") && !out.ends_with("\n\n") && !out.is_empty() {
                    out.push_str("\n\n");
                } else if t == "li" && !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                if t == "li" && !tag.starts_with('/') {
                    out.push_str("• ");
                }
            }
            _ if in_tag => tag.push(c),
            _ => out.push(c),
        }
    }
    let text = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    // Each paragraph's lines joined, as the source wrapped them.
    text.split("\n\n").map(|p| p.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")).filter(|p| !p.is_empty()).map(|p| {
        p.lines().fold(String::new(), |mut acc, l| {
            if !acc.is_empty() {
                acc.push(if l.starts_with('•') { '\n' } else { ' ' });
            }
            acc.push_str(l);
            acc
        })
    }).collect::<Vec<_>>().join("\n\n")
}

/// nami's kinds of app (query::CATEGORIES' keys) for Flathub's.
fn groups(cats: Option<&serde_json::Value>) -> Vec<String> {
    let names: Vec<String> = match cats {
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|c| c.as_str().map(String::from)).collect(),
        _ => Vec::new(),
    };
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let g = match n.to_lowercase().as_str() {
            "office" => "office",
            "graphics" | "photography" => "graphics",
            "audiovideo" | "audio" | "video" => "audio-video",
            "game" => "games",
            "network" => "internet",
            "development" => "coding",
            "education" | "science" => "learning",
            "utility" | "system" | "settings" => "tools",
            _ => continue,
        };
        if !out.iter().any(|o| o == g) {
            out.push(g.to_string());
        }
    }
    out
}

pub fn exports() -> Vec<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    data.map(|d| d.join("flatpak/exports/share")).into_iter().chain([PathBuf::from("/var/lib/flatpak/exports/share")]).collect()
}

fn exported_icon(id: &str) -> Option<PathBuf> {
    for share in exports() {
        let hicolor = share.join("icons/hicolor");
        let mut candidates = vec![hicolor.join(format!("scalable/apps/{id}.svg"))];
        for size in ["512x512", "256x256", "128x128", "96x96", "64x64", "48x48"] {
            candidates.push(hicolor.join(format!("{size}/apps/{id}.png")));
        }
        if let Some(c) = candidates.into_iter().find(|c| c.is_file()) {
            return Some(c);
        }
    }
    None
}

/// An app's icon from Flathub, downloaded once into the cache. When it can't be had, says why.
fn icon_file(id: &str, url: &str) -> Option<PathBuf> {
    let file = cache_dir()?.join("icons").join(format!("{id}.png"));
    if file.is_file() {
        return Some(file);
    }
    if !url.starts_with("https://") {
        return None;
    }
    let data = match fetch(|| http().get(url).call(), 4 << 20) {
        Ok(data) => data,
        Err(e) => {
            eprintln!("Flathub: no picture of {id}: {e:#}");
            return None;
        }
    };
    let _ = std::fs::create_dir_all(file.parent()?);
    let part = file.with_extension("part");
    std::fs::write(&part, &data).ok()?;
    std::fs::rename(&part, &file).ok()?;
    Some(file)
}

/// Icons for these apps, downloaded in parallel.
fn icons(hits: &[Hit]) -> Vec<Option<PathBuf>> {
    let threads: Vec<_> = hits
        .iter()
        .map(|h| {
            let (id, url) = (h.app_id.clone(), h.icon.clone().unwrap_or_default());
            std::thread::spawn(move || exported_icon(&id).or_else(|| icon_file(&id, &url)))
        })
        .collect();
    threads.into_iter().map(|t| t.join().ok().flatten()).collect()
}

pub fn item(hit: &Hit, installed: Option<&str>, icon: Option<PathBuf>) -> crate::query::Item {
    crate::query::Item {
        attr: format!("{PREFIX}{}", hit.app_id),
        name: entry(&hit.app_id, installed.or(hit.version.as_deref())).name,
        version: installed.or(hit.version.as_deref()).unwrap_or_default().to_string(),
        description: hit.summary.clone(),
        homepage: hit.homepage.clone(),
        license: hit.project_license.clone(),
        app: true,
        installed: installed.is_some(),
        program: None,
        icon: icon.or_else(|| exported_icon(&hit.app_id)).map(|p| p.display().to_string()),
        unfree: hit.is_free_license == Some(false),
        builds_here: false,
        publisher: hit.developer_name.clone(),
        title: Some(hit.name.clone()).filter(|n| !n.is_empty()),
        summary: hit.summary.clone(),
        about: hit.description.as_deref().map(plain).filter(|d| !d.is_empty()),
        categories: groups(hit.main_categories.as_ref()),
        screenshots: hit.screenshots.clone(),
        popularity: None,
        desktop: vec![format!("{}.desktop", hit.app_id)],
        source: Some(REMOTE.to_string()),
        unavailable: None,
        community: None,
        effects: Vec::new(),
        effect_tags: Vec::new(), also: Vec::new(), same: Vec::new(),
    }
}

/// Whether a catalog app and a Flathub one are the same app: the same menu entry, or the
/// same name with one's id in the other's (spotify, com.spotify.Client).
pub fn same_app(catalog: &crate::query::Item, hit: &Hit) -> bool {
    let entry = format!("{}.desktop", hit.app_id).to_lowercase();
    if catalog.desktop.iter().any(|d| d.to_lowercase() == entry) {
        return true;
    }
    let (attr, id) = (catalog.attr.to_lowercase(), hit.app_id.to_lowercase());
    let last = id.rsplit('.').next().unwrap_or(&id).to_string();
    let named_alike = catalog.title.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(hit.name.trim()));
    named_alike && (id.split('.').any(|p| p == attr) || attr.split(['-', '_']).any(|p| p == last))
}

/// Flathub's same app as a catalog one, in its `also` (a search by its name, kept a day).
/// Without Flatpak, or offline, nothing.
pub fn add_also(item: &mut crate::query::Item) {
    if program().is_none() && std::env::var_os("NAMI_FLATHUB_SEARCH").is_none() {
        return;
    }
    let q = item.title.clone().unwrap_or_else(|| item.attr.clone());
    let ids: Vec<String> = search(&q).unwrap_or_default().iter().filter(|h| same_app(item, h)).map(|h| format!("{PREFIX}{}", h.app_id)).collect();
    for id in ids {
        if !item.also.contains(&id) {
            item.also.push(id);
        }
    }
}

/// Flathub's apps for a search, after the catalog's. Ones the catalog has too are left out,
/// unless the catalog's would be built here, which takes a while. Without Flatpak, none.
pub fn add_to_search(items: &mut Vec<crate::query::Item>, q: &str, limit: usize) {
    if program().is_none() && std::env::var_os("NAMI_FLATHUB_SEARCH").is_none() {
        return;
    }
    let hits = match search(q) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("Flathub: {e:#}");
            return;
        }
    };
    // The catalog's app says Flathub has it too: an app's page offers either.
    for h in &hits {
        if let Some(i) = items.iter_mut().find(|i| i.source.is_none() && same_app(i, h)) {
            let id = format!("{PREFIX}{}", h.app_id);
            if !i.also.contains(&id) {
                i.also.push(id);
            }
        }
    }
    let mut keep: Vec<Hit> = hits.into_iter().filter(|h| !items.iter().any(|i| same_app(i, h) && !i.builds_here)).collect();
    // Most used first, among those that match as well (Flathub's order, by tens).
    let ranked: Vec<(usize, Hit)> = {
        let mut r: Vec<(usize, Hit)> = keep.drain(..).enumerate().collect();
        r.sort_by_key(|(i, h)| (i / 10, std::cmp::Reverse(h.installs_last_month.unwrap_or(0))));
        r
    };
    let hits: Vec<Hit> = ranked.into_iter().map(|(_, h)| h).take(limit).collect();
    let installed = Flatpak::find().and_then(|f| f.installed(false)).unwrap_or_default();
    let pictures = icons(&hits);
    items.extend(hits.iter().zip(pictures).map(|(h, icon)| item(h, installed.get(&h.app_id).map(String::as_str), icon)));
}

/// `nami info flathub:<id>`: its page, or offline and never seen, its installed menu entry.
pub fn info(id: &str) -> Option<crate::query::Item> {
    let installed = Flatpak::find().and_then(|f| f.installed(false)).unwrap_or_default();
    let hit = match page(id) {
        Ok(h) => h,
        Err(e) => {
            let (name, summary) = entry_text(id)?;
            eprintln!("Flathub: {e:#}");
            Hit { app_id: id.to_string(), name, summary, ..Default::default() }
        }
    };
    let icon = exported_icon(id).or_else(|| hit.icon.as_deref().and_then(|u| icon_file(id, u)));
    Some(item(&hit, installed.get(id).map(String::as_str), icon))
}

fn entry_text(id: &str) -> Option<(String, Option<String>)> {
    let text = exports().into_iter().find_map(|d| std::fs::read_to_string(d.join(format!("applications/{id}.desktop"))).ok())?;
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.trim().to_string());
    Some((field("Name")?, field("Comment")))
}

pub fn list_item(e: &Entry) -> Option<crate::query::Item> {
    let id = id(&e.attr)?;
    let version = crate::query::version_of(&e.name);
    let hit = page_cached(id).unwrap_or_else(|| {
        let (name, summary) = entry_text(id).unwrap_or((id.to_string(), None));
        Hit { app_id: id.to_string(), name, summary, ..Default::default() }
    });
    Some(item(&hit, Some(&version), None))
}

fn page_cached(id: &str) -> Option<Hit> {
    let file = cache_dir()?.join("apps").join(format!("{id}.json"));
    serde_json::from_str(&cached(&file, None)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_flatpaks() {
        assert!(valid_id("org.gnome.Calculator"));
        assert!(valid_id("com.spotify.Client"));
        assert!(valid_id("io.github.some_one.App-2"));
        assert!(!valid_id("spotify"));
        assert!(!valid_id("org.gnome"));
        assert!(!valid_id("org..Calculator"));
        assert!(!valid_id("1org.gnome.Calculator"));
        assert!(!valid_id("org.gnome.-Calculator"));
        assert!(!valid_id("--x.y.z"));
        assert!(!valid_id("org.gnome.Calc ulator"));
        assert_eq!(id("flathub:org.gnome.Calculator"), Some("org.gnome.Calculator"));
        assert_eq!(id("gnome-calculator"), None);
    }

    #[test]
    fn entries_carry_the_version() {
        let e = entry("org.gnome.Calculator", Some("49.1"));
        assert_eq!((e.attr.as_str(), e.name.as_str()), ("flathub:org.gnome.Calculator", "flathub:org.gnome.Calculator-49.1"));
        assert_eq!(crate::query::version_of(&e.name), "49.1");
        assert_eq!(entry("com.spotify.Client", Some("")).name, "flathub:com.spotify.Client");
        assert_eq!(entry("org.x.Y", Some("2.0 (beta)")).name, "flathub:org.x.Y-2.0");
        assert!(entry("org.x.Y", None).paths.is_empty());
        let listed = vec![entry("org.x.Y", None), Entry { attr: "gimp".into(), name: "gimp-3.0".into(), paths: vec!["/nix/store/x-gimp".into()] }];
        assert_eq!(ids_of(&listed), vec!["org.x.Y".to_string()]);
    }

    #[test]
    fn reads_flatpaks_columns() {
        let rows = columns("org.gnome.Calculator\t49.1\nApplication ID\tVersion\ncom.spotify.Client\t\n\n");
        assert_eq!(rows, vec![vec!["org.gnome.Calculator".to_string(), "49.1".into()], vec!["com.spotify.Client".into(), "".into()]]);
    }

    #[test]
    fn reads_a_search_and_a_page() {
        let answer = serde_json::json!({ "hits": [
            { "app_id": "org.gnome.Calculator", "name": "Calculator", "summary": "Perform calculations", "type": "desktop-application", "main_categories": "utility", "is_free_license": true, "icon": "https://dl.flathub.org/x.png" },
            { "app_id": "org.gnome.Platform", "name": "GNOME", "type": "runtime" },
            { "app_id": "com.spotify.Client", "name": "Spotify", "type": "desktop-application", "is_free_license": false, "main_categories": "audiovideo", "developer_name": "Spotify" },
        ]});
        let hits = read_hits(&answer);
        assert_eq!(hits.iter().map(|h| h.app_id.as_str()).collect::<Vec<_>>(), vec!["org.gnome.Calculator", "com.spotify.Client"]);
        let spotify = item(&hits[1], None, None);
        assert_eq!(spotify.attr, "flathub:com.spotify.Client");
        assert!(spotify.unfree && spotify.app && !spotify.installed);
        assert_eq!(spotify.categories, vec!["audio-video".to_string()]);
        assert_eq!(spotify.source.as_deref(), Some("flathub"));
        assert_eq!(spotify.desktop, vec!["com.spotify.Client.desktop".to_string()]);
        let calc = item(&hits[0], Some("49.1"), None);
        assert!(calc.installed && calc.version == "49.1" && calc.categories == vec!["tools".to_string()]);

        let page = read_page("org.gnome.Calculator", &serde_json::json!({
            "name": "Calculator", "summary": "Sums", "description": "<p>\n  Calculator solves\n  equations.\n</p><ul><li>Basic</li><li>Advanced</li></ul>",
            "urls": { "homepage": "https://apps.gnome.org/Calculator" }, "releases": [{ "version": "49.1" }, { "version": "49.0" }],
            "screenshots": [{ "sizes": [{ "width": "224", "src": "https://s/small.png" }, { "width": "1200", "src": "https://s/big.png" }] }],
        }));
        assert_eq!(page.version.as_deref(), Some("49.1"));
        assert_eq!(page.homepage.as_deref(), Some("https://apps.gnome.org/Calculator"));
        assert_eq!(page.screenshots, vec!["https://s/big.png".to_string()]);
        assert_eq!(page.description.as_deref(), Some("Calculator solves equations.\n\n• Basic\n• Advanced"));
    }

    #[test]
    fn an_arm_computer_finds_what_flathub_has_for_it() {
        let hit = |arches: &[&str]| Hit { app_id: "org.x.Y".into(), arches: arches.iter().map(|a| a.to_string()).collect(), ..Default::default() };
        assert!(runs_here(&hit(&["aarch64", "x86_64"]), true) && runs_here(&hit(&[]), true));
        assert!(!runs_here(&hit(&["x86_64"]), true));
        assert!(runs_here(&hit(&["x86_64"]), false) && runs_here(&hit(&["aarch64"]), false));
    }

    fn catalog(attr: &str, title: &str, desktop: &[&str]) -> crate::query::Item {
        crate::query::Item {
            attr: attr.into(), name: attr.into(), version: String::new(), description: None, homepage: None, license: None, app: true, installed: false,
            program: None, icon: None, unfree: false, builds_here: false, publisher: None, title: Some(title.into()), summary: None, about: None,
            categories: Vec::new(), screenshots: Vec::new(), popularity: None, desktop: desktop.iter().map(|d| d.to_string()).collect(), source: None, unavailable: None, community: None, effects: Vec::new(), effect_tags: Vec::new(), also: Vec::new(), same: Vec::new(),
        }
    }

    #[test]
    fn the_same_app_in_both() {
        let hit = |id: &str, name: &str| Hit { app_id: id.into(), name: name.into(), ..Default::default() };
        assert!(same_app(&catalog("gnome-calculator", "Calculator", &["org.gnome.Calculator.desktop"]), &hit("org.gnome.Calculator", "Calculator")));
        assert!(same_app(&catalog("spotify", "Spotify", &["spotify.desktop"]), &hit("com.spotify.Client", "Spotify")));
        assert!(same_app(&catalog("gnome-boxes", "Boxes", &[]), &hit("org.gnome.Boxes", "Boxes")));
        assert!(!same_app(&catalog("kcalc", "Calculator", &["org.kde.kcalc.desktop"]), &hit("io.github.someone.Calculator2", "Calculator")));
        assert!(!same_app(&catalog("gimp", "GIMP", &["gimp.desktop"]), &hit("org.inkscape.Inkscape", "Inkscape")));
    }

    #[test]
    fn a_step_takes_off_and_puts_back() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nami-flathub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (log, fake) = (dir.join("log"), dir.join("flatpak"));
        // Flatpak as far as this goes: what's installed, and what it was asked.
        std::fs::write(&fake, format!("#!/bin/sh\necho \"$*\" >> {log}\ncase \"$1\" in list) printf 'org.x.Gone\\t1.0\\norg.x.Kept\\t2.0\\norg.x.Mine\\t3.0\\n' ;; esac\n", log = log.display())).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: the tests beside this one read the environment through std, which locks it.
        unsafe {
            std::env::set_var("NAMI_FLATPAK", &fake);
            std::env::set_var("XDG_DATA_HOME", dir.join("data"));
        }
        let before = vec![entry("org.x.Gone", Some("1.0")), entry("org.x.Kept", Some("2.0"))];
        let after = vec![entry("org.x.Kept", Some("2.0")), entry("org.x.New", None)];
        // An app that starts by D-Bus: its service, where the session bus looks.
        let exported = dir.join("data/flatpak/exports/share/dbus-1/services");
        std::fs::create_dir_all(&exported).unwrap();
        std::fs::write(exported.join("org.x.Kept.service"), "[D-BUS Service]\n").unwrap();
        std::os::unix::fs::symlink(exported.join("org.x.Gone.service"), dir.join("stale")).unwrap();
        std::fs::create_dir_all(dir.join("data/dbus-1/services")).unwrap();
        std::fs::rename(dir.join("stale"), dir.join("data/dbus-1/services/org.x.Gone.service")).unwrap();
        follow(&before, &after, None);
        let services = dir.join("data/dbus-1/services");
        assert_eq!(std::fs::read_link(services.join("org.x.Kept.service")).unwrap(), exported.join("org.x.Kept.service"));
        assert!(services.join("org.x.Gone.service").symlink_metadata().is_err());
        let asked = std::fs::read_to_string(&log).unwrap();
        assert!(asked.contains("uninstall --user --noninteractive -y -- org.x.Gone\n"), "{asked}");
        assert!(asked.contains("remote-add --user --if-not-exists flathub "), "{asked}");
        assert!(asked.contains("install --user --noninteractive -y flathub -- org.x.New\n"), "{asked}");
        // Only what nami put there: not what's kept, nor what the person installed themselves.
        assert!(!asked.contains("org.x.Kept\n") && !asked.contains("org.x.Mine"), "{asked}");
        // No step that had any: Flatpak isn't asked.
        std::fs::remove_file(&log).unwrap();
        follow(&[], &[Entry { attr: "htop".into(), name: "htop-3".into(), paths: vec![] }], None);
        assert!(!log.exists());
        assert_eq!(entries(&["org.x.Kept".into(), "org.x.New".into()]).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["flathub:org.x.Kept-2.0", "flathub:org.x.New"]);
        // SAFETY: as above.
        unsafe {
            std::env::remove_var("NAMI_FLATPAK");
            std::env::remove_var("XDG_DATA_HOME");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kinds_of_app() {
        assert_eq!(groups(Some(&serde_json::json!(["Utility", "Calculator", "System"]))), vec!["tools".to_string()]);
        assert_eq!(groups(Some(&serde_json::json!("game"))), vec!["games".to_string()]);
        assert!(groups(None).is_empty());
    }
}
