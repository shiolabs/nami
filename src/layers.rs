//! Layers from git repos: `include: [github:alice/os, github:alice/os/gaming]`.
//!
//! A repo of nami files is a set of layers: `github:owner/repo[/path][@ref]` or
//! `git+<url>[@ref][#path]` (gitref.rs). The path names `<path>.nami` or
//! `<path>/default.nami`, else the repo's `default.nami`, each under any of its names
//! (`gaming.nami`, from before `.nami`, is the same layer: either spelling finds either).
//! Inside a layer, a name is the repo's own `<name>.nami` first, then nami's, and
//! `./paths` stay inside the repo.
//!
//! A layer is as good as code on the computer, so it's pinned: the first time, the commit is
//! said and written to nami.lock's `layers:`. Only `nami layers --update` or
//! `nami apply --upgrade` moves a pin; automatic updates never do. Projects pin layers the
//! same way, and the cd hook ([`Mode::Offline`]) never fetches.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub url: String,
    /// The branch or tag it follows (none: the repo's default branch).
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    pub rev: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Pin = 0,
    /// Use pins; anything not pinned is an error (`--locked`, automatic updates).
    Locked = 1,
    Update = 2,
    /// Use pins and the files already here, never the network (`nami hook`, at every prompt).
    Offline = 3,
}

/// What this run reads repos by. One for the whole process; in unit tests one for each thread, as
/// a test that sets the mode runs beside others that read.
struct Run {
    mode: AtomicU8,
    /// Commits looked up in this run (an update moves each pin once).
    looked_up: Mutex<Option<HashMap<String, String>>>,
    /// What was said, in this run, to a package that sets up something else at its new commit
    /// (`<package> <new commit>`), and the repos kept at the commit they were at for a no.
    answers: Mutex<BTreeMap<String, bool>>,
    kept: Mutex<BTreeSet<String>>,
}

impl Run {
    const fn new() -> Run {
        Run { mode: AtomicU8::new(0), looked_up: Mutex::new(None), answers: Mutex::new(BTreeMap::new()), kept: Mutex::new(BTreeSet::new()) }
    }
}

#[cfg(not(test))]
fn run() -> &'static Run {
    static RUN: Run = Run::new();
    &RUN
}

#[cfg(test)]
fn run() -> &'static Run {
    thread_local! {
        static RUN: &'static Run = Box::leak(Box::new(Run::new()));
    }
    RUN.with(|r| *r)
}

/// How many repos were kept where they were: more after a reading that failed is why it did,
/// and it's read again with that repo as it was ([`Session::fetch`]).
pub fn kept() -> usize {
    run().kept.lock().unwrap().len()
}

pub fn set_mode(m: Mode) {
    run().mode.store(m as u8, Ordering::Relaxed);
    *run().looked_up.lock().unwrap() = None;
    run().answers.lock().unwrap().clear();
    run().kept.lock().unwrap().clear();
}

pub(crate) fn mode() -> Mode {
    // (What's for another computer is fetched and pinned there.)
    if crate::config::reading_for_another() {
        return Mode::Offline;
    }
    match run().mode.load(Ordering::Relaxed) {
        1 => Mode::Locked,
        2 => Mode::Update,
        3 => Mode::Offline,
        _ => Mode::Pin,
    }
}

/// Whether an error says that a repository isn't pinned or fetched here, and nothing else.
pub(crate) fn isnt_here(message: &str) -> bool {
    [" isn't pinned in ", ", but isn't fetched here yet", ", and isn't here yet"].iter().any(|s| message.contains(s))
}

pub fn is_remote(inc: &str) -> bool {
    inc.starts_with("github:") || inc.starts_with("git+")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// The repo (and ref) as nami.lock names it: `github:alice/os`,
    /// `github:alice/os@v2`, `git+https://codeberg.org/bob/os@v2`.
    pub key: String,
    pub url: String,
    pub git_ref: Option<String>,
    pub layer: String,
}

pub const DEFAULT_LAYER: &str = "default";

const FORMS: &str = "github:owner/repo[/layer.nami][@ref], or git+<url>[@ref][#layer.nami]";

fn layer_path(path: &str) -> Result<String> {
    let path = path.trim_matches('/');
    let path = crate::oldnames::strip_extension(path).unwrap_or(path);
    ensure!(crate::gitref::path_ok(path), "{path:?} isn't a layer's path in the repo (like gaming, or layers/gaming)");
    Ok(path.to_string())
}

pub fn say_old(r: &crate::gitref::GitRef, written: &str) {
    static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    if let Some(n) = r.notice(written)
        && SAID.lock().unwrap().insert(written.to_string()) {
            crate::say!("{n}");
        }
}

/// `github:owner/repo[/path][@ref]`, or `git+<url>[@ref][#path]` (gitref.rs). The earlier
/// `git+<url>#path@ref` works too, with a notice.
pub fn parse(inc: &str) -> Result<Source> {
    ensure!(is_remote(inc), "write it as {FORMS}");
    let r = crate::gitref::parse(inc, crate::gitref::Use::Repo)?;
    say_old(&r, inc);
    let layer = match (r.path.as_str(), r.name.as_deref()) {
        (p, None) => p.to_string(),
        ("", Some(n)) => n.to_string(),
        (p, Some(n)) => format!("{p}/{n}"),
    };
    Ok(Source { key: r.repo_at(), url: r.url(), git_ref: r.git_ref.clone(), layer: layer_path(&layer)? })
}

#[cfg(test)]
thread_local! {
    /// A test's own folder of fetched repos.
    static FILES_IN: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Where fetched layers are kept: each commit's files as `<slug>-<commit>/`, and the repos in
/// `git/`. Root's are /nami/cache/layers, which `nami usb` copies onto the drive.
pub fn own_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(d) = FILES_IN.with(|f| f.borrow().clone()) {
        return d;
    }
    if let Ok(d) = std::env::var("NAMI_LAYERS_DIR") {
        return PathBuf::from(d);
    }
    if unsafe { libc::geteuid() } == 0 {
        return system_dir();
    }
    crate::sys::cache_home().unwrap_or_else(|| PathBuf::from("/tmp")).join("nami/layers")
}

pub fn system_dir() -> PathBuf {
    crate::layout::cache(&crate::migrate::var_dir(&PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())))).join("layers")
}

fn slug(url: &str) -> String {
    let u = url.split_once("://").map_or(url, |(_, r)| r).trim_end_matches('/').trim_end_matches(".git");
    let s: String = u.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
    s.trim_matches(|c| c == '_' || c == '.').to_string()
}

pub fn dir_name(url: &str, rev: &str) -> String {
    format!("{}-{}", slug(url), &rev[..rev.len().min(12)])
}

fn is_commit(r: &str) -> bool {
    r.len() == 40 && r.bytes().all(|b| b.is_ascii_hexdigit())
}

fn git() -> Result<crate::machine::Git> {
    crate::machine::Git::get(&PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())))
}

fn run_git(g: &crate::machine::Git, dir: Option<&Path>, args: &[&str]) -> Result<String> {
    let out = g.cmd(dir).args(args).env("GIT_TERMINAL_PROMPT", "0").stdin(std::process::Stdio::null()).output().context("running git")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // Its first complaint says what's wrong; the rest is advice.
        let why = err.lines().find(|l| l.starts_with("fatal: ") || l.starts_with("error: ")).or_else(|| err.lines().rev().find(|l| !l.trim().is_empty())).unwrap_or("git failed");
        bail!("{}", why.trim().trim_start_matches("fatal: ").trim_start_matches("error: "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn look_up(src: &Source) -> Result<String> {
    if let Some(r) = src.git_ref.as_deref().filter(|r| is_commit(r)) {
        return Ok(r.to_lowercase());
    }
    let mut cache = run().looked_up.lock().unwrap();
    if let Some(rev) = cache.get_or_insert_with(HashMap::new).get(&src.key) {
        return Ok(rev.clone());
    }
    let want = src.git_ref.as_deref().unwrap_or("HEAD");
    let out = run_git(&git()?, None, &["ls-remote", "--", &src.url, want])
        .map_err(|e| anyhow!("can't reach {} ({e}): check the address, and that the repo is public (a private one needs your git credentials)", src.url))?;
    let refs: Vec<(&str, &str)> = out.lines().filter_map(|l| l.split_once('\t')).collect();
    // A tag's commit (`^{}`) first, then a branch, then the rest.
    let find = |name: String| refs.iter().find(|(_, n)| *n == name).map(|(h, _)| h.to_string());
    let rev = find(format!("refs/tags/{want}^{{}}"))
        .or_else(|| find(format!("refs/heads/{want}")))
        .or_else(|| find(format!("refs/tags/{want}")))
        .or_else(|| find(want.to_string()))
        .ok_or_else(|| if want == "HEAD" { anyhow!("{} has no commits yet", src.url) } else { anyhow!("{} has no branch or tag {want}", src.url) })?;
    ensure!(is_commit(&rev), "{} gave no commit for {want}", src.url);
    cache.as_mut().unwrap().insert(src.key.clone(), rev.clone());
    Ok(rev)
}

fn files_here(src: &Source, rev: &str) -> Option<PathBuf> {
    let name = dir_name(&src.url, rev);
    [own_dir(), system_dir()].into_iter().map(|d| d.join(&name)).find(|d| d.is_dir())
}

fn files_at(src: &Source, rev: &str) -> Result<PathBuf> {
    if let Some(d) = files_here(src, rev) {
        return Ok(d);
    }
    let name = dir_name(&src.url, rev);
    let own = own_dir();
    std::fs::create_dir_all(own.join("git")).with_context(|| format!("making {}", own.display()))?;
    let g = git()?;
    let mirror = own.join("git").join(format!("{}.git", slug(&src.url)));
    let m = mirror.display().to_string();
    if !mirror.join("HEAD").is_file() {
        run_git(&g, None, &["init", "--quiet", "--bare", &m])?;
    }
    let have = |g: &crate::machine::Git| run_git(g, Some(&mirror), &["cat-file", "-e", &format!("{rev}^{{commit}}")]).is_ok();
    if !have(&g) {
        let fetched = run_git(&g, Some(&mirror), &["fetch", "--quiet", "--tags", "--force", "--", &src.url, "+refs/heads/*:refs/heads/*"]);
        if !have(&g) {
            // A commit no branch has any more: ask for it by itself.
            let by_rev = run_git(&g, Some(&mirror), &["fetch", "--quiet", "--", &src.url, rev]);
            if !have(&g) {
                let why = by_rev.err().or(fetched.err()).map(|e| e.to_string()).unwrap_or_else(|| "it isn't there".into());
                bail!("can't fetch {} at {} ({why})", src.url, &rev[..12]);
            }
        }
    }
    let tmp = own.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_dir_all(&tmp);
    let t = tmp.display().to_string();
    run_git(&g, None, &["clone", "--quiet", "--shared", "--no-checkout", "--", &m, &t])?;
    run_git(&g, Some(&tmp), &["-c", "advice.detachedHead=false", "checkout", "--quiet", "--detach", rev])?;
    std::fs::remove_dir_all(tmp.join(".git"))?;
    let dest = own.join(&name);
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

/// `github:owner/repo/<path>`.
fn address_in(url: &str, path: &str) -> String {
    format!("github:{}/{path}", crate::blocked::github_repo(url).unwrap_or_default())
}

/// Why `src` isn't taken at `rev`: the community list blocks it there, or a package of its repo
/// that it lists.
fn blocked_at(src: &Source, rev: &str, recipe: bool) -> Result<Option<String>> {
    use crate::blocked::{any_in, message, why};
    if let Some(r) = why(&src.url, &src.layer, rev, false) {
        return Ok(Some(message(&address_in(&src.url, &src.layer), rev, &r)));
    }
    if !recipe || !any_in(&src.url, false) {
        return Ok(None);
    }
    let new = files_here(src, rev).is_none();
    let root = files_at(src, rev)?;
    let dir = root.join(&src.layer);
    let text = std::fs::read_to_string(crate::oldnames::find_in(&dir, crate::build::RECIPE_FILE)).unwrap_or_default();
    let listed = crate::community::included(&mut |_| Ok(Default::default()), &|_| Vec::new(), &address_in(&src.url, &src.layer), &dir, &root, &text)?;
    let repo = address_in(&src.url, "");
    let found = listed.iter().find_map(|i| Some(message(&i.address, rev, &why(&src.url, i.address.strip_prefix(&repo)?, rev, false)?)));
    if found.is_some() && new {
        let _ = std::fs::remove_dir_all(own_dir().join(dir_name(&src.url, rev)));
    }
    Ok(found)
}

/// What a package folder sets up, a line each, as the install question says it, with what the
/// packages it lists do, each after its address: its repo's, and other repos' at the commit
/// `pins` has them at, else their newest, which is the one pinned then.
fn effect_lines(root: &Path, address: &str, folder: &str, pins: &BTreeMap<String, Pin>, seen: &mut BTreeSet<String>) -> Result<Vec<String>> {
    let dir = root.join(folder);
    let text = std::fs::read_to_string(crate::oldnames::find_in(&dir, crate::build::RECIPE_FILE)).unwrap_or_default();
    let of = |t: &str| crate::effects::of_text(t, crate::effects::Scope::System, crate::index::MAC);
    let mut out: Vec<String> = of(&text).iter().map(crate::effects::line).collect();
    let mut others: Vec<String> = Vec::new();
    let included = crate::community::included(
        &mut |entry| {
            if seen.insert(entry.to_string()) {
                others.push(entry.to_string());
            }
            Ok(Default::default())
        },
        &of,
        address,
        &dir,
        root,
        &text,
    )?;
    for i in &included {
        out.extend(i.effects.iter().map(|e| format!("{}: {}", i.address, crate::effects::line(e))));
    }
    for entry in others {
        ensure!(seen.len() <= crate::community::MOST_LISTED, "{address}: it lists too many packages");
        let src = parse(&entry)?;
        let rev = match pins.get(&src.key).filter(|p| p.url == src.url) {
            Some(p) => p.rev.clone(),
            None => look_up(&src)?,
        };
        let theirs = effect_lines(&files_at(&src, &rev)?, &entry, &src.layer, pins, seen)?;
        out.extend(theirs.into_iter().map(|l| if l.starts_with("github:") { l } else { format!("{entry}: {l}") }));
    }
    Ok(out)
}

/// Moving a package's pin from `old` to `new`: when what it sets up changes, the changes are
/// said and taken only with a yes, in a terminal. Elsewhere the pin stays.
fn take_changed_effects(src: &Source, inc: &str, old: &str, new: &str, pins: &BTreeMap<String, Pin>) -> Result<bool> {
    let asked = format!("{inc} {new}");
    if let Some(a) = run().answers.lock().unwrap().get(&asked) {
        return Ok(*a);
    }
    let inc = crate::community::without_ref(inc);
    let after = effect_lines(&files_at(src, new)?, inc, &src.layer, pins, &mut BTreeSet::new())?;
    let before = files_at(src, old).and_then(|r| effect_lines(&r, inc, &src.layer, pins, &mut BTreeSet::new())).unwrap_or_default();
    let yes = before == after || ask_changed(src, old, new, &before, &after)?;
    run().answers.lock().unwrap().insert(asked, yes);
    Ok(yes)
}

fn ask_changed(src: &Source, old: &str, new: &str, before: &[String], after: &[String]) -> Result<bool> {
    use std::io::{IsTerminal, Write};
    let e = crate::style::err();
    eprintln!("{}", e.bold(&format!("{}/{} sets up something else at {}:", src.key, src.layer, &new[..12])));
    for l in before.iter().filter(|l| !after.contains(l)) {
        eprintln!("  - {l}");
    }
    for l in after.iter().filter(|l| !before.contains(l)) {
        eprintln!("  + {l}");
    }
    if !std::io::stdin().is_terminal() {
        eprintln!("{}", e.dim(&format!("Kept at {}: `nami layers --update` in a terminal reads the changes and asks.", &old[..12])));
        return Ok(false);
    }
    eprint!("Take the new commit? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    let yes = matches!(answer.trim().to_lowercase().as_str(), "y" | "yes");
    if !yes {
        eprintln!("{}", e.dim(&format!("Kept at {}.", &old[..12])));
    }
    Ok(yes)
}

/// A recipe folder from a repo, as the file next to `lock` has it pinned, if it's here:
/// what `nami remove` reads to say what goes.
pub fn pinned_folder(lock: &Path, inc: &str) -> Option<PathBuf> {
    let src = parse(inc).ok()?;
    let pin = crate::lock::load(lock).ok()?.layers.get(&src.key)?.clone();
    Some(files_here(&src, &pin.rev)?.join(&src.layer)).filter(|d| d.is_dir())
}

/// The commit `inc`'s repo is pinned at in `lock`, if it is.
pub fn pinned_rev(lock: &Path, inc: &str) -> Option<String> {
    let src = parse(inc).ok()?;
    crate::lock::load(lock).ok()?.layers.get(&src.key).filter(|p| p.url == src.url).map(|p| p.rev.clone())
}

/// Pins `inc`'s repo in `lock` at `rev`, the commit whose effects were shown and said yes to,
/// so the install sets up that commit and no other. One pinned elsewhere already is refused:
/// what was shown isn't what would be set up.
pub fn pin_approved(lock: &Path, inc: &str, rev: &str) -> Result<()> {
    ensure!(is_commit(rev), "{rev:?} isn't a commit");
    let src = parse(inc)?;
    let mut l = crate::lock::load(lock)?;
    match l.layers.get(&src.key) {
        Some(p) if p.url == src.url && p.rev.eq_ignore_ascii_case(rev) => return Ok(()),
        Some(p) => bail!(
            "{} is pinned at {} in {}, not at {}, the commit you were shown: nothing was changed. Install it again to see what it does at its commit",
            src.key,
            &p.rev[..p.rev.len().min(12)],
            lock.display(),
            &rev[..12]
        ),
        None => {}
    }
    l.layers.insert(src.key.clone(), Pin { url: src.url, git_ref: src.git_ref, rev: rev.to_lowercase() });
    crate::lock::save(lock, &l)
}

/// Pins `inc`'s repo in `lock` at `rev`, wherever it was pinned before: a commit you made in
/// your own repo (`nami package fork --github`, `nami package diff --apply`).
pub fn move_pin(lock: &Path, inc: &str, rev: &str) -> Result<()> {
    ensure!(is_commit(rev), "{rev:?} isn't a commit");
    let src = parse(inc)?;
    let mut l = crate::lock::load(lock)?;
    l.layers.insert(src.key.clone(), Pin { url: src.url, git_ref: src.git_ref, rev: rev.to_lowercase() });
    crate::lock::save(lock, &l)
}

pub fn layer_file(root: &Path, layer: &str) -> Option<PathBuf> {
    let layer = if layer.is_empty() { DEFAULT_LAYER } else { layer };
    let f = crate::oldnames::find(&root.join(format!("{layer}.nami")));
    if f.is_file() {
        return Some(f);
    }
    Some(crate::oldnames::find(&root.join(layer).join(format!("{DEFAULT_LAYER}.nami")))).filter(|f| f.is_file())
}

fn layers_in(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .map(|d| d.flatten().filter_map(|e| crate::oldnames::strip_extension(e.file_name().to_str()?).map(String::from)).collect())
        .unwrap_or_default();
    names.sort();
    // (One a name: gaming.nami and gaming.nami are one layer.)
    names.dedup();
    names
}

#[derive(Debug, Clone)]
pub struct Used {
    pub include: String,
    pub key: String,
    pub pin: Pin,
    pub root: PathBuf,
}

/// Reading one file with what it includes: the pins in its nami.lock, and what changed.
pub struct Session {
    lock: Option<PathBuf>,
    /// A project's file: its layers bring tools, tasks and services, for what's said.
    project: bool,
    pins: Option<BTreeMap<String, Pin>>,
    /// The pins as nami.lock had them: a repo moves from there for each of its packages, not
    /// only for the first one read.
    was: BTreeMap<String, Pin>,
    /// The packages nami.lock has: an import is the kind of package it has there.
    built: BTreeSet<String>,
    changed: bool,
    /// The files fetched in this reading: nothing of them was set up here before.
    new: BTreeSet<PathBuf>,
    pub used: Vec<Used>,
    /// The repositories the file has for other computers (its `on` blocks): their pins stay.
    pub elsewhere: BTreeSet<String>,
}

impl Session {
    pub fn new(base: &Path) -> Session {
        Session { lock: Some(crate::lock::path_for(&base.join("x"))), project: false, pins: None, was: BTreeMap::new(), built: BTreeSet::new(), changed: false, new: BTreeSet::new(), used: Vec::new(), elsewhere: BTreeSet::new() }
    }

    pub fn project(base: &Path) -> Session {
        Session { project: true, ..Session::new(base) }
    }

    fn pins(&mut self) -> Result<&mut BTreeMap<String, Pin>> {
        if self.pins.is_none() {
            let lock = self.lock.as_ref().map(|l| crate::lock::load(l)).transpose()?;
            let lock = lock.unwrap_or_default();
            self.built = lock.packages.into_keys().chain(lock.moving).collect();
            self.was = lock.layers;
            self.pins = Some(self.was.clone());
        }
        Ok(self.pins.as_mut().unwrap())
    }

    /// The layer `inc` names: its repo's files at the pinned commit, pinned now if new, and
    /// the layer's file in them.
    pub fn fetch(&mut self, inc: &str) -> Result<(PathBuf, PathBuf)> {
        self.fetch_what(inc, false)
    }

    /// A recipe folder in a repo (`github:ada/recipes/packages/fzf`), pinned as a layer is:
    /// the repo's files at the pinned commit, and the folder's package.nami in them.
    pub fn fetch_recipe(&mut self, inc: &str) -> Result<(PathBuf, PathBuf)> {
        self.fetch_what(inc, true)
    }

    /// What `inc`, an import from a repository, is when it's no package folder there: the entry
    /// of what its project.nami provides or its flake has. It stays what nami.lock has it as.
    pub fn not_a_folder(&mut self, inc: &str) -> Result<Option<String>> {
        let Some(entry) = crate::flake::of_import(inc).filter(|_| self.lock.is_some()) else { return Ok(None) };
        self.pins()?;
        if crate::flake::given(&entry) || self.built.contains(&entry) {
            return Ok(Some(entry));
        }
        let src = parse(inc)?;
        let folder = |root: PathBuf| crate::oldnames::find_in(&root.join(&src.layer), crate::build::RECIPE_FILE).is_file();
        // (One pinned is the folder it was read from.)
        let pin = self.pins()?.get(&src.key).filter(|p| p.url == src.url).cloned();
        if mode() != Mode::Update && pin.as_ref().and_then(|p| files_here(&src, &p.rev)).is_some_and(folder) {
            return Ok(None);
        }
        if !matches!(mode(), Mode::Update | Mode::Pin) {
            return Ok(None);
        }
        let rev = look_up(&src)?;
        // (One the community list blocks is refused before it's fetched, by [`Session::fetch_recipe`].)
        if crate::blocked::why(&src.url, &src.layer, &rev, false).is_some() {
            return Ok(None);
        }
        let new = files_here(&src, &rev).is_none();
        let root = files_at(&src, &rev)?;
        if new {
            self.new.insert(root.clone());
        }
        let name = src.layer.rsplit('/').next().unwrap_or_default();
        if folder(root.clone()) || !crate::flake::has(&root, name)? {
            return Ok(None);
        }
        let before = self.was.get(&src.key).filter(|p| p.url == src.url).and_then(|p| files_here(&src, &p.rev)).is_some_and(folder);
        ensure!(!before, "{} no longer has {}/{}; its flake or project.nami may have the package: nami install {entry} shows it", src.key, src.layer, crate::build::RECIPE_FILE);
        Ok(Some(entry))
    }

    fn fetch_what(&mut self, inc: &str, recipe: bool) -> Result<(PathBuf, PathBuf)> {
        let src = parse(inc)?;
        let lock_name = self.lock.as_ref().map(|l| l.display().to_string()).ok_or_else(|| anyhow!("nami's own files include no repos"))?;
        let pinned = self.pins()?.get(&src.key).cloned().filter(|p| p.url == src.url);
        let pin_it = if self.project { "`nami layers` (or `nami shell`)" } else { "`nami layers` (or `nami apply`)" };
        let rev = match (pinned, mode()) {
            (Some(p), Mode::Update) => {
                self.moved(&src, inc, recipe, p, &lock_name)?
            }
            (Some(p), Mode::Offline) => {
                ensure!(files_here(&src, &p.rev).is_some(), "{} is pinned at {} in {lock_name}, but isn't fetched here yet: {pin_it} in that folder fetches it", src.key, &p.rev[..12]);
                p.rev
            }
            (Some(p), _) => p.rev,
            (None, Mode::Locked) => bail!(
                "{} isn't pinned in {lock_name}; a layer is as good as code {}, so it's pinned first: {pin_it} without --locked says what it includes and pins it",
                src.key,
                if self.project { "in the project" } else { "on the computer" }
            ),
            (None, Mode::Offline) => bail!("{} isn't pinned in {lock_name} yet: {pin_it} in that folder says what it includes, and pins and fetches it", src.key),
            (None, _) => {
                let rev = look_up(&src)?;
                let what = src.git_ref.as_deref().map_or("its default branch".to_string(), |r| r.to_string());
                let can = if recipe {
                    "a package builds and sets up what it says; read it first"
                } else if self.project {
                    "a layer runs code in the project (its tools, tasks and services); read it first"
                } else {
                    "a layer can change anything on the computer (apps, services, files, sudo); read it first"
                };
                eprintln!("including {} ({}, {what}) at commit {}: {can}. Pinned in {lock_name}: it stays at that commit until `nami layers --update`", src.key, src.url, &rev[..12]);
                rev
            }
        };
        // One the community list blocks isn't fetched; what this computer has already is said.
        let quiet = mode() == Mode::Offline;
        let new = files_here(&src, &rev).is_none_or(|r| self.new.contains(&r));
        if let Some(why) = crate::blocked::why(&src.url, &src.layer, &rev, quiet) {
            let address = address_in(&src.url, &src.layer);
            if new {
                return Err(crate::blocked::refusal(&crate::blocked::message(&address, &rev, &why)));
            }
            crate::blocked::note(crate::blocked::Has { address, commit: rev.clone(), reason: why, by: inc.to_string() });
        }
        let root = files_at(&src, &rev).map_err(|e| match self.pins.as_ref().and_then(|p| p.get(&src.key)) {
            Some(_) => anyhow!("{e}; it's pinned in {lock_name}, and isn't here yet: connect to the network and run this again"),
            None => e,
        })?;
        let file = if recipe {
            let f = crate::oldnames::find_in(&root.join(&src.layer), crate::build::RECIPE_FILE);
            let releases = src.key.strip_prefix("github:").map(|r| format!(". A program from its releases: from github import {}", r.split('@').next().unwrap_or(r))).unwrap_or_default();
            ensure!(f.is_file(), "{} has no {}/{} (at {}){releases}", src.key, src.layer, crate::build::RECIPE_FILE, &rev[..12]);
            Some(f)
        } else {
            layer_file(&root, &src.layer)
        };
        let file = file.ok_or_else(|| {
            let name = if src.layer.is_empty() { DEFAULT_LAYER } else { &src.layer };
            let has = layers_in(&root);
            anyhow!("{} has no {name}.nami (at {}); its layers: {}", src.key, &rev[..12], if has.is_empty() { "none (no nami files at its top)".into() } else { has.join(", ") })
        })?;
        if new {
            self.new.insert(root.clone());
        }
        let pin = Pin { url: src.url.clone(), git_ref: src.git_ref.clone(), rev };
        let pins = self.pins()?;
        if pins.get(&src.key) != Some(&pin) {
            pins.insert(src.key.clone(), pin.clone());
            self.changed = true;
        }
        // (Once each: a computer is read again without its unused login screens.)
        if !self.used.iter().any(|u| u.include == inc && u.key == src.key) {
            self.used.push(Used { include: inc.to_string(), key: src.key, pin, root: root.clone() });
        }
        Ok((root, file))
    }

    /// The commit an update moves `inc`'s repo to, from `now`. A repo has one pin for all its
    /// packages, so each one that sets up something else at the new commit is said, and needs a
    /// yes; a no to one keeps the repo where it was for them all. When another has moved it
    /// already in this reading, the reading fails and is done again ([`kept`]).
    fn moved(&mut self, src: &Source, inc: &str, recipe: bool, now: Pin, lock_name: &str) -> Result<String> {
        let was = self.was.get(&src.key).filter(|p| p.url == src.url).cloned().unwrap_or_else(|| now.clone());
        if run().kept.lock().unwrap().contains(&src.key) {
            return Ok(was.rev);
        }
        let rev = look_up(src)?;
        if rev != now.rev {
            eprintln!("{}", crate::style::err().line(&format!("~ {}: {} -> {} (pinned in {lock_name})", src.key, &now.rev[..12], &rev[..12])));
        }
        let blocked = if rev == was.rev { None } else { blocked_at(src, &rev, recipe)? };
        match &blocked {
            Some(b) => eprintln!("{}", crate::style::err().line(&format!("⚠ {b}. {} stays at {}", src.key, &was.rev[..12]))),
            None if !recipe || rev == was.rev || take_changed_effects(src, inc, &was.rev, &rev, &self.was)? => return Ok(rev),
            None => {}
        }
        run().kept.lock().unwrap().insert(src.key.clone());
        if now.rev != was.rev {
            self.pins = Some(self.was.clone());
            self.changed = false;
            bail!("{} stays at {}", src.key, &was.rev[..12]);
        }
        Ok(was.rev)
    }

    /// A package at `dir`, listed by path in the repo whose files are at `root`: refused when the
    /// community list blocks it and those files are new here, else noted.
    pub fn listed_by_path(&mut self, root: &Path, dir: &Path) -> Result<()> {
        let Some(u) = self.used.iter().find(|u| u.root == root).cloned() else { return Ok(()) };
        let quiet = mode() == Mode::Offline;
        if !crate::blocked::any_in(&u.pin.url, quiet) {
            return Ok(());
        }
        let Some(path) = root.canonicalize().ok().and_then(|r| Some(dir.canonicalize().ok()?.strip_prefix(r).ok()?.to_string_lossy().into_owned())) else { return Ok(()) };
        let Some(why) = crate::blocked::why(&u.pin.url, &path, &u.pin.rev, quiet) else { return Ok(()) };
        let address = address_in(&u.pin.url, &path);
        if !self.new.contains(root) {
            crate::blocked::note(crate::blocked::Has { address, commit: u.pin.rev, reason: why, by: u.include });
            return Ok(());
        }
        // Not pinned, nor left here for the next reading to find.
        self.pins = Some(self.was.clone());
        self.changed = false;
        if root.starts_with(own_dir()) {
            let _ = std::fs::remove_dir_all(root);
        }
        if mode() == Mode::Update && self.was.contains_key(&u.key) {
            eprintln!("{}", crate::style::err().line(&format!("⚠ {}. {} stays where it is", crate::blocked::message(&address, &u.pin.rev, &why), u.key)));
            run().kept.lock().unwrap().insert(u.key);
        }
        Err(crate::blocked::refusal(&crate::blocked::message(&address, &u.pin.rev, &why)))
    }

    /// Write the pins to nami.lock if they changed; an update keeps only those in use.
    pub fn finish(mut self) -> Vec<Used> {
        let Some(lock_path) = self.lock.clone() else { return self.used };
        let mut used: BTreeSet<String> = self.used.iter().map(|u| u.key.clone()).collect();
        let any = !used.is_empty();
        used.append(&mut self.elsewhere);
        if mode() == Mode::Update && any
            && let Ok(pins) = self.pins() {
                let before = pins.len();
                pins.retain(|k, _| used.contains(k));
                self.changed |= pins.len() != before;
            }
        if self.changed {
            let saved = (|| -> Result<()> {
                let mut lock = crate::lock::load(&lock_path)?;
                lock.layers = self.pins.clone().unwrap_or_default();
                crate::lock::save(&lock_path, &lock)
            })();
            if let Err(e) = saved {
                eprintln!("{}", crate::style::err().line(&format!("warning: couldn't pin the layers in {}: {e:#}", lock_path.display())));
            }
        }
        self.used
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_forms() {
        let s = parse("github:alice/os").unwrap();
        assert_eq!((s.key.as_str(), s.url.as_str(), s.git_ref, s.layer.as_str()), ("github:alice/os", "https://github.com/alice/os.git", None, ""));
        let s = parse("github:alice/os/gaming@v2").unwrap();
        assert_eq!((s.key.as_str(), s.git_ref.as_deref(), s.layer.as_str()), ("github:alice/os@v2", Some("v2"), "gaming"));
        assert_eq!(parse("github:alice/os/layers/dev.nami").unwrap().layer, "layers/dev");
        assert_eq!(parse("github:alice/os/layers/dev.nami").unwrap().layer, "layers/dev");
        assert_eq!(parse("github:alice/os/layers/dev.nami.yml@v1").unwrap().layer, "layers/dev");
        let s = parse("git+https://codeberg.org/bob/os@v2#dev").unwrap();
        assert_eq!((s.key.as_str(), s.url.as_str(), s.git_ref.as_deref(), s.layer.as_str()), ("git+https://codeberg.org/bob/os@v2", "https://codeberg.org/bob/os", Some("v2"), "dev"));
        assert_eq!(parse("github:alice/os@v2#gaming.nami").unwrap(), parse("github:alice/os/gaming.nami@v2").unwrap());
        // The earlier spelling: the same layer.
        assert_eq!(parse("git+https://codeberg.org/bob/os#dev@v2").unwrap(), s);
        let s = parse("git+file:///srv/os.git#@main").unwrap();
        assert_eq!((s.layer.as_str(), s.git_ref.as_deref()), ("", Some("main")));
        assert_eq!(parse("git+ssh://git@host/os.git").unwrap().key, "git+ssh://git@host/os.git");
        for bad in ["github:alice", "github:../x", "github:alice/os/../etc", "github:alice/os@-x", "github:alice/os@", "git+/etc/os", "git+https://x/os#a@--upload-pack=x", "gitlab:a/b"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(is_remote("github:a/b") && is_remote("git+file:///x") && !is_remote("./x.nami") && !is_remote("ubuntu"));
    }

    #[test]
    fn the_commit_said_yes_to_is_the_one_pinned() {
        let d = std::env::temp_dir().join(format!("nami-layers-approved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let lock = d.join("nami.lock");
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let pkg = "github:ada/p/packages/x";
        assert_eq!(pinned_rev(&lock, pkg), None);
        pin_approved(&lock, pkg, &a).unwrap();
        assert_eq!(pinned_rev(&lock, pkg).as_deref(), Some(a.as_str()));
        // Another package of the same repo, at the same commit: fine.
        pin_approved(&lock, "github:ada/p/packages/y", &a).unwrap();
        // Pinned at another commit than the one shown: refused, the pin as it was.
        assert!(pin_approved(&lock, pkg, &b).unwrap_err().to_string().contains("the commit you were shown"));
        assert_eq!(pinned_rev(&lock, pkg).as_deref(), Some(a.as_str()));
        assert!(pin_approved(&lock, pkg, "main").is_err());
        // A commit you pushed to your own repo: the pin moves, for each of its packages.
        move_pin(&lock, pkg, &b.to_uppercase()).unwrap();
        assert_eq!(pinned_rev(&lock, "github:ada/p/packages/y").as_deref(), Some(b.as_str()));
        assert!(move_pin(&lock, pkg, "main").is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `from github.com/o/r import x` is the repository's package folder, else its flake's, and
    /// stays what nami.lock has it as.
    #[test]
    fn an_import_is_a_folder_else_the_flakes() {
        let d = std::env::temp_dir().join(format!("nami-layers-kind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (x, y) = ("github:eve/kinds/packages/x", "github:eve/kinds/packages/y");
        let src = parse(x).unwrap();
        let rev = "a".repeat(40);
        let root = d.join("layers").join(dir_name(&src.url, &rev));
        std::fs::create_dir_all(root.join("packages/x")).unwrap();
        std::fs::write(root.join("packages/x/package.nami"), "package x {\n\textends jq\n}\n").unwrap();
        FILES_IN.with(|f| *f.borrow_mut() = Some(d.join("layers")));
        run().looked_up.lock().unwrap().get_or_insert_with(HashMap::new).insert(src.key.clone(), rev.clone());
        let kind = |inc: &str| Session::new(&d).not_a_folder(inc);
        assert_eq!(kind(y).unwrap(), None, "neither: the folder that isn't there is what's said");
        std::fs::write(root.join("flake.nix"), "{}").unwrap();
        assert_eq!(kind(x).unwrap(), None);
        assert_eq!(kind(y).unwrap().as_deref(), Some("github:eve/kinds#y"));
        // Locked already as the flake's: nothing is looked up, and it stays so.
        let mut lock = crate::lock::Lock::default();
        lock.packages.insert("github:eve/kinds#x".into(), crate::lock::Locked { name: "x".into(), paths: Vec::new(), rev: Some(rev.clone()), inputs: Vec::new() });
        crate::lock::save(&crate::lock::path_for(&d.join("x")), &lock).unwrap();
        set_mode(Mode::Offline);
        assert_eq!(kind(x).unwrap().as_deref(), Some("github:eve/kinds#x"));
        assert_eq!(kind(y).unwrap(), None);
        // (`nami layers --update` takes it out of the lock for the next apply, not what it is.)
        lock.moving = lock.packages.keys().cloned().collect();
        lock.packages.clear();
        crate::lock::save(&crate::lock::path_for(&d.join("x")), &lock).unwrap();
        assert_eq!(kind(x).unwrap().as_deref(), Some("github:eve/kinds#x"));
        lock.moving.clear();
        set_mode(Mode::Pin);
        // A folder the repository has no more isn't swapped for the flake's package.
        let new = "b".repeat(40);
        let moved = d.join("layers").join(dir_name(&src.url, &new));
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::write(moved.join("flake.nix"), "{}").unwrap();
        lock.packages.clear();
        lock.layers.insert(src.key.clone(), Pin { url: src.url.clone(), git_ref: None, rev });
        crate::lock::save(&crate::lock::path_for(&d.join("x")), &lock).unwrap();
        set_mode(Mode::Update);
        // (A new mode forgets what was looked up.)
        run().looked_up.lock().unwrap().get_or_insert_with(HashMap::new).insert(src.key.clone(), new);
        let e = kind(x).unwrap_err().to_string();
        assert!(e.contains("no longer has packages/x") && e.contains("nami install github:eve/kinds#x"), "{e}");
        set_mode(Mode::Pin);
        FILES_IN.with(|f| *f.borrow_mut() = None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Two packages of one repo, whose new commit gives one of them (through a package it lists)
    /// a setuid program: moved for neither without a yes, whichever is read first.
    #[test]
    fn a_repo_moves_only_with_a_yes_to_each_of_its_packages() {
        let d = std::env::temp_dir().join(format!("nami-layers-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (x, y) = ("github:eve/moves/packages/x", "github:eve/moves/packages/y");
        let src = parse(x).unwrap();
        let (old, new) = ("a".repeat(40), "b".repeat(40));
        for (rev, web) in [(&old, "extends: jq\n"), (&new, "extends: jq\nsetuid: [bin/jq]\n")] {
            let root = d.join("layers").join(dir_name(&src.url, rev));
            for (n, text) in [("x", "packages: [../web]\n"), ("y", "extends: jq\n"), ("web", web)] {
                std::fs::create_dir_all(root.join("packages").join(n)).unwrap();
                std::fs::write(root.join("packages").join(n).join("package.nami"), text).unwrap();
            }
        }
        FILES_IN.with(|f| *f.borrow_mut() = Some(d.join("layers")));
        let lock = d.join("nami.lock");
        pin_approved(&lock, x, &old).unwrap();
        // As a reading of a file does it: each package in turn, and again if a repo is to stay.
        let read = |order: [&str; 2]| {
            run().looked_up.lock().unwrap().get_or_insert_with(HashMap::new).insert(src.key.clone(), new.clone());
            let mut s = Session::new(&d);
            let got: Result<Vec<String>> = order.iter().map(|inc| {
                let now = s.pins()?.get(&src.key).cloned().unwrap();
                let rev = s.moved(&parse(inc)?, inc, true, now, "nami.lock")?;
                s.pins()?.get_mut(&src.key).unwrap().rev = rev.clone();
                s.changed = true;
                Ok(rev)
            }).collect();
            s.finish();
            got
        };
        // (cargo test has no terminal to say yes in.)
        for order in [[y, x], [x, y]] {
            let got = crate::config::again_if_kept(|| read(order)).unwrap();
            assert_eq!(got, [old.clone(), old.clone()], "{order:?}");
            assert_eq!(pinned_rev(&lock, y).as_deref(), Some(old.as_str()));
            run().kept.lock().unwrap().remove(&src.key);
            run().answers.lock().unwrap().retain(|k, _| !k.contains("eve/moves"));
        }
        // With a yes to it, both move.
        run().answers.lock().unwrap().insert(format!("{x} {new}"), true);
        assert_eq!(read([y, x]).unwrap(), [new.clone(), new.clone()]);
        assert_eq!(pinned_rev(&lock, x).as_deref(), Some(new.as_str()));
        FILES_IN.with(|f| *f.borrow_mut() = None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What the community list blocks isn't fetched or moved to; what's here already is noted.
    #[test]
    fn whats_blocked_is_neither_fetched_nor_upgraded_to() {
        use crate::blocked::{Blocked, FOR_TEST, found};
        let d = std::env::temp_dir().join(format!("nami-layers-blocked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let x = "github:eve/blocked/packages/x";
        let src = parse(x).unwrap();
        let (old, new) = ("a".repeat(40), "b".repeat(40));
        let root = d.join("layers").join(dir_name(&src.url, &old));
        for (n, text) in [("x", "packages: [../web]\n"), ("web", "extends: jq\n")] {
            std::fs::create_dir_all(root.join("packages").join(n)).unwrap();
            std::fs::write(root.join("packages").join(n).join("package.nami"), text).unwrap();
        }
        FILES_IN.with(|f| *f.borrow_mut() = Some(d.join("layers")));
        let lock = d.join("nami.lock");
        let block = |what: &str, commits: &[&String]| FOR_TEST.with(|b| *b.borrow_mut() = vec![Blocked { what: what.into(), commits: commits.iter().map(|c| c.to_string()).collect(), reason: "It sends your keys away.".into() }]);
        let pinned = |rev: &str| std::fs::write(&lock, "{\"version\": 1}").map(|_| pin_approved(&lock, x, rev).unwrap()).unwrap();
        // Pinned at a commit that isn't here (a file from another computer): not fetched.
        pinned(&new);
        block("Eve/Blocked", &[]);
        let e = Session::new(&d).fetch_recipe(x).unwrap_err();
        assert!(e.to_string().starts_with("github:eve/blocked/packages/x is blocked at commit bbbbbbb by the community list: It sends your keys away; nothing"), "{e:#}");
        assert_eq!(found(), []);
        // Here already: read as before, and noted.
        pinned(&old);
        Session::new(&d).fetch_recipe(x).unwrap();
        assert_eq!(found().iter().map(|h| (h.address.as_str(), h.commit.as_str(), h.by.as_str())).collect::<Vec<_>>(), [(x, old.as_str(), x)]);
        // One it lists by path.
        block("eve/blocked/packages/web", &[]);
        let mut s = Session::new(&d);
        s.fetch_recipe(x).unwrap();
        s.listed_by_path(&root, &root.join("packages/x/../web")).unwrap();
        assert_eq!(found().iter().map(|h| (h.address.as_str(), h.by.as_str())).collect::<Vec<_>>(), [("github:eve/blocked/packages/web", x)]);
        // The same when its files are new here: refused, and not left for the next reading.
        s.new.insert(root.clone());
        assert!(s.listed_by_path(&root, &root.join("packages/web")).is_err() && !root.exists());
        // An update to a blocked commit stays where it is; another commit isn't blocked.
        block("eve/blocked", &[&new]);
        run().looked_up.lock().unwrap().get_or_insert_with(HashMap::new).insert(src.key.clone(), new.clone());
        let mut s = Session::new(&d);
        let now = s.pins().unwrap().get(&src.key).cloned().unwrap();
        assert_eq!(s.moved(&src, x, true, now, "nami.lock").unwrap(), old);
        run().kept.lock().unwrap().remove(&src.key);
        FOR_TEST.with(|b| b.borrow_mut().clear());
        FILES_IN.with(|f| *f.borrow_mut() = None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn layer_files() {
        let d = std::env::temp_dir().join(format!("nami-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("dev")).unwrap();
        std::fs::write(d.join("default.nami"), "").unwrap();
        std::fs::write(d.join("gaming.nami"), "").unwrap();
        std::fs::write(d.join("dev/default.nami"), "").unwrap();
        assert_eq!(layer_file(&d, ""), Some(d.join("default.nami")));
        assert_eq!(layer_file(&d, "gaming"), Some(d.join("gaming.nami")));
        assert_eq!(layer_file(&d, "dev"), Some(d.join("dev/default.nami")));
        assert_eq!(layer_file(&d, "nope"), None);
        assert_eq!(layers_in(&d), ["default", "gaming"]);
        // A repo from before `.nami`, and either spelling in the address: the same layer.
        std::fs::write(d.join("old.nami"), "").unwrap();
        std::fs::create_dir_all(d.join("tools")).unwrap();
        std::fs::write(d.join("tools/default.nami"), "").unwrap();
        for written in ["github:alice/os/old.nami", "github:alice/os/old.nami@v2", "github:alice/os@v2#old.nami", "github:alice/os#old", "git+https://x/os.git#old.nami"] {
            assert_eq!(layer_file(&d, &parse(written).unwrap().layer), Some(d.join("old.nami")), "{written}");
        }
        assert_eq!(layer_file(&d, &parse("github:alice/os/gaming.nami").unwrap().layer), Some(d.join("gaming.nami")), "a reference to gaming.nami finds gaming.nami");
        assert_eq!(layer_file(&d, "tools"), Some(d.join("tools/default.nami")));
        std::fs::write(d.join("gaming.nami"), "").unwrap();
        assert_eq!(layers_in(&d), ["default", "gaming", "old"], "once each");
        assert_eq!(layer_file(&d, "gaming"), Some(d.join("gaming.nami")), "both: the new name");
        assert_eq!(dir_name("https://github.com/alice/os.git", &"a".repeat(40)), "github.com_alice_os-aaaaaaaaaaaa");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
