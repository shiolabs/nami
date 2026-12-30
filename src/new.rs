//! `nami new <folder> --from <example>`: a copy of one of nami's built-in examples as files of
//! yours. nami has no packages of its own: a computer lists the package folders it uses by
//! path, so what an example brings is copied next to it and is yours to change from then on.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde_yaml::Value;

include!(concat!(env!("OUT_DIR"), "/examples.rs"));

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Package,
    Project,
    Service,
}

fn main_file(kind: Kind, name: &str) -> String {
    match kind {
        Kind::Package => format!("packages/{name}/package.nami"),
        Kind::Project => format!("projects/{name}/project.nami"),
        Kind::Service => format!("services/{name}.nami"),
    }
}

fn text(rel: &str) -> Option<&'static str> {
    EXAMPLES.iter().find(|(r, _)| *r == rel).and_then(|(_, b)| std::str::from_utf8(b).ok())
}

pub fn example_packages() -> Vec<(String, &'static str)> {
    names(Kind::Package).into_iter().filter_map(|n| Some((n.clone(), text(&main_file(Kind::Package, &n))?))).collect()
}

fn kinds_of(name: &str) -> Vec<Kind> {
    [Kind::Package, Kind::Project, Kind::Service].into_iter().filter(|k| text(&main_file(*k, name)).is_some()).collect()
}

fn names(kind: Kind) -> Vec<String> {
    let mut out: Vec<String> = EXAMPLES
        .iter()
        .filter_map(|(r, _)| match kind {
            Kind::Package => r.strip_prefix("packages/")?.strip_suffix("/package.nami").filter(|n| !n.contains('/')),
            Kind::Project => r.strip_prefix("projects/")?.strip_suffix("/project.nami").filter(|n| !n.contains('/')),
            Kind::Service => r.strip_prefix("services/")?.strip_suffix(crate::oldnames::EXT).filter(|n| !n.contains('/')),
        })
        .map(String::from)
        .collect();
    out.sort();
    out
}

/// The first sentence of its first comment, without a leading `name: `.
fn about(kind: Kind, name: &str) -> String {
    let comment: Vec<&str> = text(&main_file(kind, name)).unwrap_or("").lines().map_while(|l| l.strip_prefix("//").map(str::trim)).collect();
    let all = comment.join(" ");
    let all = all.strip_prefix(&format!("{name}: ")).unwrap_or(&all);
    let end = [all.find(". "), all.find(": ")].into_iter().flatten().min().unwrap_or(all.len());
    all[..end].trim_end_matches(['.', ',', ':']).to_string()
}

fn listed(name: &str) -> Vec<String> {
    let Some(t) = text(&main_file(Kind::Package, name)) else { return Vec::new() };
    let v: Value = crate::lang::read(t).unwrap_or(Value::Null);
    let entry = |e: &Value| match e {
        Value::String(s) => Some(s.clone()),
        Value::Mapping(m) => m.keys().next().and_then(Value::as_str).map(String::from),
        _ => None,
    };
    // By path (../gdm) or as nami's (nami:gdm); any other name is the catalog's program.
    v.get("packages")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(entry)
        .filter_map(|p| p.strip_prefix("../").or(p.strip_prefix(crate::config::OWN_PREFIX)).map(String::from))
        .collect()
}

fn closure(name: &str) -> Vec<String> {
    crate::lang::ours_are(is_package, sets_up, in_nixpkgs);
    let mut seen = BTreeSet::new();
    let mut todo = vec![name.to_string()];
    while let Some(n) = todo.pop() {
        if seen.insert(n.clone()) {
            todo.extend(listed(&n));
        }
    }
    seen.into_iter().collect()
}

/// Whether nami's own `name` brings what every namiOS computer has.
pub fn has_base(name: &str) -> bool {
    is_package(name) && closure(name).iter().any(|n| n == "base")
}

/// Has what every computer has (base) and a login screen.
fn is_whole(name: &str) -> bool {
    let all = closure(name);
    let has = |p: &str| all.iter().any(|n| n == p);
    has("base") && ["gdm", "namios-greeter"].iter().any(|p| has(p))
}

/// A whole computer that no other example builds on. (With namiOS's own packages here, its: the
/// small niri-desktop is there to pick by name.)
fn is_computer(name: &str) -> bool {
    if is_package("namios") && !name.starts_with("namios") {
        return false;
    }
    is_whole(name) && !names(Kind::Package).iter().any(|o| listed(o).iter().any(|l| l == name))
}

pub fn list() {
    let packages = names(Kind::Package);
    let pick = |f: &dyn Fn(&str) -> bool| packages.iter().filter(|n| f(n)).cloned().collect::<Vec<_>>();
    let p = crate::style::out();
    let width = crate::show::Term::out().width;
    let show = |kind: Kind, list: &[String]| {
        for n in list {
            let lead = format!("  {}{}  ", p.bold(n), " ".repeat(14usize.saturating_sub(n.chars().count())));
            let about = about(kind, n);
            let about = match width {
                Some(w) => crate::show::trim(&about, w.saturating_sub(crate::show::cols(&lead) + 1)),
                None => about,
            };
            println!("{lead}{}", p.dim(&about));
        }
    };
    let title = |t: &str, how: &str| println!("{}{}{}", p.bold(t), p.dim(" · "), p.accent(how));
    title("namiOS computers", "nami new laptop --from <name>");
    show(Kind::Package, &pick(&is_computer));
    println!();
    title("Projects", "nami new <folder> --from <name>");
    show(Kind::Project, &names(Kind::Project));
    println!();
    title("Services for a project", "nami new <project folder> --from <name>");
    show(Kind::Service, &names(Kind::Service));
    let others = pick(&|n| !is_whole(n));
    println!();
    title("Packages to add to a computer", "nami new laptop --from <name>");
    println!("  {}", others.join(", "));
}

/// With its pictures when its folder has them (icon.svg, preview.svg).
fn shown(n: &str) -> serde_json::Value {
    let art = |f: &str| text(&format!("packages/{n}/{f}"));
    serde_json::json!({ "name": n, "about": about(Kind::Package, n), "icon": art("icon.svg"), "preview": art("preview.svg"), "system": sets_up_system(n) })
}

pub fn list_json() -> serde_json::Value {
    let all = |kind: Kind, keep: &dyn Fn(&str) -> bool| -> Vec<serde_json::Value> {
        names(kind).into_iter().filter(|n| keep(n)).map(|n| if kind == Kind::Package { shown(&n) } else { serde_json::json!({ "name": n, "about": about(kind, &n) }) }).collect()
    };
    serde_json::json!({
        "computers": names(Kind::Package).into_iter().filter(|n| is_computer(n)).map(|n| {
            let mut v = shown(&n);
            v["parts"] = serde_json::json!(listed(&n));
            v
        }).collect::<Vec<_>>(),
        "packages": all(Kind::Package, &|n| !is_whole(n)),
        "projects": all(Kind::Project, &|_| true),
        "services": all(Kind::Service, &|_| true),
    })
}

/// Every example by name, quickly, for tab completion of `nami new --from`.
pub fn starters() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (kind, what) in [(Kind::Project, "A project"), (Kind::Service, "A service"), (Kind::Package, "")] {
        for n in names(kind) {
            let about = about(kind, &n);
            out.push((n, if what.is_empty() { about } else if about.is_empty() { what.to_string() } else { format!("{what}: {about}") }));
        }
    }
    out
}

/// Keeps what's there unless `overwrite`. How many files it wrote.
fn copy(prefix: &str, to: &Path, overwrite: bool) -> Result<usize> {
    let mut n = 0;
    for (rel, bytes) in EXAMPLES.iter().filter(|(r, _)| r.starts_with(prefix)) {
        let dest = to.join(rel.strip_prefix(prefix).unwrap());
        if dest.exists() && !overwrite {
            continue;
        }
        std::fs::create_dir_all(dest.parent().unwrap())?;
        std::fs::write(&dest, bytes).with_context(|| format!("writing {}", dest.display()))?;
        n += 1;
    }
    Ok(n)
}

/// The packages/ folder a file in `folder` looks names up in, as reading it finds it
/// (`config::packages_dir`: from the folder its links lead to, the nearest going up); with none,
/// a new one beside that folder.
pub fn packages_next_to(folder: &Path) -> PathBuf {
    if let Some(found) = crate::config::packages_dir(folder) {
        return found;
    }
    let real = crate::config::absolute(folder);
    let parent = real.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    parent.join(crate::config::PACKAGES_DIR)
}

/// The text of nami's own package file of that name (its setup for the catalog's program).
pub fn package_text(name: &str) -> Option<&'static str> {
    text(&main_file(Kind::Package, name))
}

/// The service nami has by that name, for a project to import: `from nami import postgres`.
pub fn service_text(name: &str) -> Option<&'static str> {
    text(&main_file(Kind::Service, name))
}

pub fn services() -> Vec<String> {
    names(Kind::Service)
}

/// The checks.nami next to nami's own package file of that name.
pub fn checks_text(name: &str) -> Option<&'static str> {
    text(&format!("packages/{name}/checks.nami"))
}

pub fn is_package(name: &str) -> bool {
    text(&main_file(Kind::Package, name)).is_some()
}

/// nixpkgs' programs nami has the setup of, in a package of the program's name that builds nothing:
/// the services, files and drivers it needs. `from nixpkgs import docker` in someone's file is the
/// program with that; `docker { exclude setup }` the program alone. (nami's other packages are
/// nowhere else, or are a build of nami's own, and are imported from nami.)
const SET_UP: &[&str] = &[
    "accountsservice", "aerospace", "avahi", "bluez", "bolt", "brltty", "claude-code", "colord", "cryptsetup", "cups", "docker", "flatpak", "fprintd", "fuse3", "fwupd", "gamemode", "gdm",
    "geoclue2", "git", "gnome-keyring", "greetd", "helix", "hplip", "ibus", "linux-pam", "modemmanager", "networkmanager", "nssmdns", "openssh", "pipewire", "plymouth", "podman", "polkit",
    "power-profiles-daemon", "sane-airscan", "sane-backends", "shadow", "shadow.su", "steam", "sudo", "switcheroo-control", "tailscale", "thermald", "upower", "util-linux.bin", "wireplumber",
    "zed-editor", "zsh",
];

/// nami's builds of what nixpkgs has as well. Asked for by name it's nixpkgs' (`nami install vscode`);
/// nami's is imported from nami.
const IN_NIXPKGS_TOO: &[&str] = &["hello", "niri", "vscode"];

/// Whether `name`, said without where it's from, is nixpkgs'.
pub fn in_nixpkgs(name: &str) -> bool {
    SET_UP.contains(&name) || IN_NIXPKGS_TOO.contains(&name) || !is_package(name)
}

/// [`crate::lang::from_nixpkgs`], knowing which packages are nami's.
pub fn from_nixpkgs(given: &str) -> String {
    crate::lang::ours_are(is_package, sets_up, in_nixpkgs);
    crate::lang::from_nixpkgs(given)
}

pub fn sets_up(program: &str) -> bool {
    SET_UP.contains(&program) && is_package(program)
}

/// What in a package.nami is the whole computer's, not one person's.
const COMPUTER_KEYS: &[&str] = &["services", "files", "groups", "users", "boot", "drivers", "provides", "login", "setuid", "hardware", "name-lookup", "libraries", "secure-boot", "without", "env", "settings"];

/// Whether installing `name` sets up the computer (a service, files in /etc, groups,
/// drivers...), so an administrator installs it in system.nami.
pub fn sets_up_system(name: &str) -> bool {
    is_package(name)
        && closure(name).iter().any(|p| {
            let v: Value = text(&main_file(Kind::Package, p)).and_then(|t| crate::lang::read(t).ok()).unwrap_or(Value::Null);
            v.as_mapping().is_some_and(|m| m.keys().filter_map(Value::as_str).any(|k| COMPUTER_KEYS.contains(&k)))
        })
}

/// nami's own apps, which no catalog has: `nami install nami-gui` brings this nami's recipe.
const OWN_APPS: &[&str] = &["nami-gui"];

pub fn is_own_app(name: &str) -> bool {
    OWN_APPS.contains(&name) && is_package(name)
}

/// nami's own packages a bare name finds in any nami file, when no packages/ folder beside
/// the file has one of that name: no catalog program has the name.
const BUILT_IN: &[&str] = &["sync", "graphical-base", "command-line-tools", "niri-desktop"];

pub fn is_built_in(name: &str) -> bool {
    BUILT_IN.contains(&name) && is_package(name)
}

/// The folder of nami's own package `name` (one of [`BUILT_IN`]): its files as this nami has
/// them, in `cache`/nami/packages/<name>, with those of nami's it lists beside it, as it finds
/// them by name there. Written again when they differ.
pub fn built_in_package(name: &str, cache: &Path) -> Option<PathBuf> {
    if !is_built_in(name) {
        return None;
    }
    any_own_package(name, cache)
}

/// [`built_in_package`] of any of nami's own, asked for as nami's: `nami:docker`.
pub fn any_own_package(name: &str, cache: &Path) -> Option<PathBuf> {
    let all = cache.join("nami/packages");
    for p in closure(name) {
        as_this_nami_has_it(&p, &all)?;
    }
    let dir = all.join(name);
    dir.join("package.nami").is_file().then_some(dir)
}

fn as_this_nami_has_it(name: &str, all: &Path) -> Option<()> {
    let prefix = format!("packages/{name}/");
    let dir = all.join(name);
    let ours: Vec<(&str, &[u8])> = EXAMPLES.iter().filter_map(|(r, b)| Some((r.strip_prefix(prefix.as_str())?, *b))).collect();
    let there = || ours.iter().all(|(rel, b)| std::fs::read(dir.join(rel)).is_ok_and(|have| have == *b));
    if there() {
        return Some(());
    }
    // Whole or not at all: a new copy beside it, then in its place.
    let new = all.join(format!(".{name}.{}.{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&new);
    copy(&prefix, &new, true).ok()?;
    // (Another nami, or thread, may have just made it, and be reading it: only an older one is
    // taken away.)
    if std::fs::rename(&new, &dir).is_err() {
        if !there() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        if std::fs::rename(&new, &dir).is_err() {
            let _ = std::fs::remove_dir_all(&new);
        }
    }
    Some(())
}

/// Replaces what was there.
pub fn write_package(shared: &Path, name: &str) -> Result<()> {
    ensure!(is_package(name) && !name.contains('/'), "nami has no package {name}");
    let dir = shared.join(name);
    let new = shared.join(format!(".{name}.new"));
    let _ = std::fs::remove_dir_all(&new);
    copy(&format!("packages/{name}/"), &new, true)?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&new, &dir).with_context(|| format!("writing {}", dir.display()))?;
    Ok(())
}

/// Copies each with what it lists; what's there is kept.
pub fn copy_packages(folder: &Path, names: &[String]) -> Result<()> {
    let shared = packages_next_to(folder);
    for p in names.iter().filter(|n| is_package(n)).flat_map(|n| closure(n)).collect::<BTreeSet<_>>() {
        if !shared.join(&p).exists() {
            copy(&format!("packages/{p}/"), &shared.join(&p), false)?;
        }
    }
    Ok(())
}

/// Each file nami last wrote into a packages/ folder, with its sha256: anything else in there
/// is someone's own change.
const WRITTEN_NOTE: &str = ".nami-examples";

/// Whether `file` is one of nami's own packages as nami wrote it (in a packages/ folder with its
/// note): nami's to update, so nobody else changes it.
pub fn is_as_nami_wrote(file: &Path) -> bool {
    file.ancestors().skip(1).find_map(|d| Some((d, std::fs::read_to_string(d.join(WRITTEN_NOTE)).ok()?))).is_some_and(|(top, note)| {
        let rel = file.strip_prefix(top).unwrap_or(file).display().to_string();
        let of = |r: &str| r.rsplit_once('/').map_or_else(|| r.to_string(), |(d, f)| format!("{d}/{}", crate::oldnames::current(f)));
        std::fs::read(file).is_ok_and(|b| {
            let hash = crate::catalog::sha256_hex(&b);
            note.lines().filter_map(|l| l.split_once("  ")).any(|(h, f)| h == hash && of(f) == of(&rel))
        })
    })
}

/// Whether `folder`, in a packages/ folder, is nami's own package `name` as nami copied it there,
/// changed since or not: noted as written by nami, or its file still opens with the comment
/// nami's does. Anyone else's folder of that name isn't.
pub fn is_own_copy(folder: &Path, name: &str) -> bool {
    let Some(ours) = package_text(name) else { return false };
    let Ok(text) = std::fs::read_to_string(crate::oldnames::find_in(folder, "package.nami")) else { return false };
    let opening = |t: &str| t.lines().next().filter(|l| l.starts_with("//") || l.starts_with('#')).map(|l| l.trim_start_matches(['/', '#']).trim().to_string()).filter(|l| !l.is_empty());
    if text == ours || opening(&text).is_some_and(|l| opening(ours) == Some(l)) {
        return true;
    }
    let (Some(top), Some(called)) = (folder.parent(), folder.file_name()) else { return false };
    let prefix = format!("{}/", called.to_string_lossy());
    std::fs::read_to_string(top.join(WRITTEN_NOTE)).is_ok_and(|note| note.lines().filter_map(|l| l.split_once("  ")).any(|(_, f)| f.starts_with(&prefix)))
}

/// Where files replaced at the first refresh are kept, when there's no note to tell whether
/// they were someone's own.
const BEFORE_DIR: &str = ".before-update";

#[derive(Debug, Default)]
pub struct Refreshed {
    pub changed: Vec<String>,
    pub kept: Vec<String>,
    before: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl Refreshed {
    pub fn undo(&self) -> Result<()> {
        for (path, was) in self.before.iter().rev() {
            match was {
                Some(bytes) => write_unfollowed(path, bytes)?,
                None => std::fs::remove_file(path)?,
            }
        }
        Ok(())
    }
}

fn files_in(dir: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(out) };
    for e in entries.flatten() {
        let (path, kind) = (e.path(), e.file_type()?);
        anyhow::ensure!(!kind.is_symlink(), "{} is a link: nami leaves this folder alone", path.display());
        if kind.is_dir() {
            out.extend(files_in(&path)?);
        } else {
            out.push((path.clone(), std::fs::read(&path)?));
        }
    }
    Ok(out)
}

fn same_owner(shared: &Path, path: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let top = std::fs::metadata(shared)?;
    // Through what was opened, never a link.
    let f = crate::profile::open_unfollowed(path)?;
    std::os::unix::fs::fchown(&f, Some(top.uid()), Some(top.gid()))?;
    let dir = f.metadata()?.is_dir();
    let mode = match (dir, top.mode() & 0o020 != 0) {
        (true, _) => top.mode() & 0o7777,
        (false, true) => 0o664,
        (false, false) => 0o644,
    };
    f.set_permissions(std::fs::Permissions::from_mode(mode))?;
    Ok(())
}

/// Writes `bytes` into the plain file at `path` (made 0644 if new), never through a link or
/// into a file that has other names too.
fn write_unfollowed(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut f = std::fs::OpenOptions::new().write(true).create(true).mode(0o644).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path).with_context(|| format!("writing {}", path.display()))?;
    let m = f.metadata()?;
    ensure!(m.is_file() && m.nlink() == 1, "{} isn't a plain file of its own: nami leaves it alone", path.display());
    f.set_len(0)?;
    f.write_all(bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Makes the folders from `top` down to `dir`, each a real folder: a link among them would
/// have nami write somewhere else. New ones are `top`'s owner's if `owned`.
fn real_folders(top: &Path, dir: &Path, owned: bool) -> Result<()> {
    let rel = dir.strip_prefix(top).with_context(|| format!("{} isn't in {}", dir.display(), top.display()))?;
    let mut at = top.to_path_buf();
    for c in rel.components() {
        at.push(c);
        match std::fs::symlink_metadata(&at) {
            Ok(m) => ensure!(m.is_dir(), "{} is a link or a file: nami leaves its packages alone", at.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&at)?;
                if owned {
                    same_owner(top, &at)?;
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dst, kind) = (e.path(), to.join(e.file_name()), e.file_type()?);
        if kind.is_dir() {
            copy_tree(&src, &dst)?;
        } else if kind.is_file() {
            use std::os::unix::fs::OpenOptionsExt;
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&dst)?;
            std::io::copy(&mut std::fs::File::open(&src)?, &mut out)?;
        }
    }
    Ok(())
}

/// A new folder of our own in the temp folder, for us alone: nobody else can guess its name
/// beforehand or put anything in it.
pub(crate) fn private_scratch(prefix: &str) -> Result<PathBuf> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let template = std::env::temp_dir().join(format!("{prefix}-XXXXXX"));
    let mut bytes = std::ffi::CString::new(template.as_os_str().as_bytes())?.into_bytes_with_nul();
    // SAFETY: a NUL-terminated buffer that mkdtemp fills in where the X's are; it makes the folder 0700.
    if unsafe { libc::mkdtemp(bytes.as_mut_ptr().cast()) }.is_null() {
        bail!("can't make a scratch folder in {}: {}", std::env::temp_dir().display(), std::io::Error::last_os_error());
    }
    bytes.pop();
    Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

/// The example packages the computer uses now, found as making the computer finds them: read in
/// a scratch copy with all of them at hand, so what `without:` leaves out stays out.
fn needed_now(shared: &Path, computer: &Path) -> Result<BTreeSet<String>> {
    let scratch = private_scratch("nami-refresh")?;
    let packages = scratch.join(crate::config::PACKAGES_DIR);
    let found = (|| -> Result<BTreeSet<String>> {
        std::fs::create_dir(&packages)?;
        for e in std::fs::read_dir(shared)?.flatten() {
            if e.file_type()?.is_dir() && !e.file_name().to_string_lossy().starts_with('.') {
                copy_tree(&e.path(), &packages.join(e.file_name()))?;
            }
        }
        copy("packages/", &packages, true)?;
        let folder = scratch.join("computer");
        copy_tree(computer, &folder)?;
        let used = crate::config::used(&crate::oldnames::find_in(&folder, crate::config::SYSTEM_FILE))?;
        let packages = packages.canonicalize()?;
        Ok(used.folders.iter().filter_map(|f| f.strip_prefix(&packages).ok()?.components().next()?.as_os_str().to_str().map(String::from)).filter(|n| is_package(n)).collect())
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    found
}

/// A package someone changed since nami last wrote it stays as it is. With no note yet, a file
/// that's different is replaced and kept in .before-update.
pub fn refresh_packages(shared: &Path, computer: &Path) -> Result<Refreshed> {
    let sha = |b: &[u8]| crate::catalog::sha256_hex(b);
    let note = shared.join(WRITTEN_NOTE);
    // tray's note, until nami writes its own.
    let old_note = shared.join(".tray-examples");
    // A file by the name nami writes it under: package.nami.yaml, from before nami had
    // its own language, is still the one nami wrote.
    let named = |rel: &str| match rel.rsplit_once('/') {
        Some((dir, f)) => format!("{dir}/{}", crate::oldnames::current(f)),
        None => crate::oldnames::current(rel),
    };
    for n in [&note, &old_note] {
        ensure!(std::fs::symlink_metadata(n).map_or(true, |m| m.is_file()), "{} is a link or a folder: nami leaves its packages alone", n.display());
    }
    let seen: Option<std::collections::BTreeMap<String, String>> = std::fs::read_to_string(&note)
        .or_else(|_| std::fs::read_to_string(&old_note))
        .ok()
        .map(|t| t.lines().filter_map(|l| l.split_once("  ").map(|(h, f)| (named(f), h.to_string()))).collect());
    let rel_of = |path: &Path| named(&path.strip_prefix(shared).unwrap_or(path).display().to_string());
    let mut here = BTreeSet::new();
    for e in std::fs::read_dir(shared)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_package(&name) && e.file_type()?.is_dir() {
            here.insert(name);
        }
    }
    here.extend(needed_now(shared, computer)?);
    // Each package folder a real folder (or not there yet), never a link to somewhere else.
    for name in &here {
        let dir = shared.join(name);
        ensure!(std::fs::symlink_metadata(&dir).map_or(true, |m| m.is_dir()), "{} is a link or a file: nami leaves its packages alone", dir.display());
    }
    let mut done = Refreshed::default();
    let mut written = Vec::new();
    for name in here {
        let dir = shared.join(&name);
        let theirs = files_in(&dir)?;
        if let Some(seen) = &seen
            && theirs.iter().any(|(path, bytes)| seen.get(&rel_of(path)) != Some(&sha(bytes))) {
                written.extend(theirs.iter().filter_map(|(path, _)| seen.get(&rel_of(path)).map(|h| (rel_of(path), h.clone()))));
                done.kept.push(name);
                continue;
            }
        let prefix = format!("packages/{name}/");
        let ours: Vec<(PathBuf, &[u8])> = EXAMPLES.iter().filter_map(|(r, b)| Some((dir.join(r.strip_prefix(&prefix)?), *b))).collect();
        let mut changed = false;
        real_folders(shared, &dir, true)?;
        for (path, bytes) in &ours {
            let was = theirs.iter().find(|(p, _)| p == path).map(|(_, b)| b);
            written.push((rel_of(path), sha(bytes)));
            if was.is_some_and(|b| b.as_slice() == *bytes) {
                continue;
            }
            if let (None, Some(was)) = (&seen, was) {
                let keep = shared.join(BEFORE_DIR).join(path.strip_prefix(shared).unwrap_or(path));
                real_folders(shared, keep.parent().unwrap(), false)?;
                write_unfollowed(&keep, was)?;
            }
            if let Some(parent) = path.parent() {
                real_folders(shared, parent, true)?;
            }
            done.before.push((path.clone(), was.cloned()));
            write_unfollowed(path, bytes)?;
            if was.is_none() {
                same_owner(shared, path)?;
            }
            changed = true;
        }
        for (path, bytes) in theirs.iter().filter(|(p, _)| !ours.iter().any(|(o, _)| o == p)) {
            done.before.push((path.clone(), Some(bytes.clone())));
            std::fs::remove_file(path)?;
            changed = true;
        }
        if changed {
            done.changed.push(name);
        }
    }
    let text: String = written.iter().map(|(rel, hash)| format!("{hash}  {rel}\n")).collect();
    let had_note = note.exists();
    write_unfollowed(&note, text.as_bytes())?;
    if !had_note {
        same_owner(shared, &note)?;
    }
    let _ = std::fs::remove_file(&old_note);
    Ok(done)
}

pub fn new(folder: &Path, name: &str, force: bool) -> Result<()> {
    let kinds = kinds_of(name);
    let kind = match kinds.as_slice() {
        [] => {
            let all: Vec<String> = [Kind::Package, Kind::Project, Kind::Service].into_iter().flat_map(names).collect();
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            let close = crate::config::closest(name, &all).map(|c| format!("did you mean `{c}`? ")).unwrap_or_default();
            bail!("nami has no example called {name} ({close}`nami new` lists them)");
        }
        [k] => *k,
        _ => bail!("{name} is more than one example; this can't happen"),
    };
    match kind {
        Kind::Package => new_computer(folder, name),
        Kind::Project => {
            let file = crate::oldnames::find_in(folder, crate::project::FILE);
            ensure!(force || !file.exists(), "{} already exists (--force replaces it)", file.display());
            std::fs::create_dir_all(folder)?;
            // Replaced under an older name too: the example's has nami's.
            if file != folder.join(crate::project::FILE) && file.is_file() {
                std::fs::remove_file(&file)?;
            }
            let file = folder.join(crate::project::FILE);
            copy(&format!("projects/{name}/"), folder, true)?;
            // Called by its folder, not by the example.
            if let Some(called) = crate::config::absolute(folder).file_name().map(|f| f.to_string_lossy().into_owned()) {
                let text = std::fs::read_to_string(&file)?;
                std::fs::write(&file, text.replacen(&format!("project {name} {{"), &format!("project {} {{", crate::lang::name(&called)), 1))?;
            }
            let agents = folder.join("AGENTS.md");
            let wrote_agents = !agents.exists() && std::fs::write(&agents, agents_md(&file)).is_ok();
            println!("wrote {}{}: `nami shell` opens it, `nami run <task>` runs a task", file.display(), if wrote_agents { " and AGENTS.md" } else { "" });
            Ok(())
        }
        Kind::Service => {
            let file = crate::oldnames::find(&folder.join("services").join(format!("{name}.nami")));
            ensure!(force || !file.exists(), "{} already exists (--force replaces it)", file.display());
            ensure!(folder.is_dir(), "no folder {}", folder.display());
            std::fs::create_dir_all(file.parent().unwrap())?;
            std::fs::write(&file, text(&main_file(kind, name)).unwrap())?;
            let entry = format!("./services/{}", file.file_name().unwrap_or_default().to_string_lossy());
            let project = crate::oldnames::find_in(folder, crate::project::FILE);
            if project.is_file() {
                let before = std::fs::read_to_string(&project)?;
                // (Listed under any of its names: ./services/postgres.nami is this file too.)
                let same = |k: &str| crate::oldnames::strip_extension(k) == crate::oldnames::strip_extension(&entry);
                let listed = crate::project::read(&project).map(|p| p.services.keys().any(|k| k.as_str().is_some_and(same))).unwrap_or(false);
                if !listed {
                    let op = crate::config_edit::Op::Add { path: vec!["services".into()], value: serde_yaml::Value::from(entry.clone()) };
                    std::fs::write(&project, crate::config_edit::apply(&before, &op)?)?;
                }
                println!("wrote {} and listed it in {}: `nami up` starts it", file.display(), project.display());
            } else {
                println!("wrote {}: list it in project.nami, and `nami up` starts it\n\n  from ./services import {name}\n\n  services {{\n    {name}\n  }}\n", file.display());
            }
            Ok(())
        }
    }
}

fn agents_md(project_file: &Path) -> String {
    let template = text("projects/AGENTS.md").unwrap_or_default();
    let tasks = crate::project::read(project_file).map(|p| p.tasks).unwrap_or_default();
    let listed = if tasks.is_empty() {
        "No tasks yet: add them in `project.nami`, in its `tasks { }` (`test \"cargo test\"`).".to_string()
    } else {
        tasks.iter().map(|(name, t)| format!("- `nami run {name}`: {}", t.shown())).collect::<Vec<_>>().join("\n")
    };
    template.replace("{tasks}", &listed)
}

/// A new computer's `packages:` for `name`, as YAML to convert: its line.
fn listed_lines(name: &str) -> String {
    format!("  - {name}\n")
}

/// The package and what it lists into packages/ next to `folder`, and `folder`/system.nami
/// listing it, for a whole computer.
fn new_computer(folder: &Path, name: &str) -> Result<()> {
    let shared = packages_next_to(folder);
    let computer = crate::oldnames::find_in(folder, crate::config::SYSTEM_FILE);
    if !computer.exists() {
        ensure!(is_whole(name), "{name} isn't a whole computer: start from namios or namios-bare (`nami new` lists them), then `nami new {} --from {name}` copies it next to it", folder.display());
    }
    let mut kept = Vec::new();
    let mut wrote = 0;
    for p in closure(name) {
        let dest = shared.join(&p);
        if dest.exists() {
            kept.push(p);
            continue;
        }
        wrote += copy(&format!("packages/{p}/"), &dest, false)?;
    }
    if computer.exists() {
        println!("copied {name} into {}{}", shared.display(), if wrote == 0 { " (it was there)" } else { "" });
        println!("list it in {}:\n\n  from nami import {name}\n\n  packages {{\n    {name}\n  }}\n", computer.display());
    } else {
        let host = folder.canonicalize().ok().or_else(|| std::env::current_dir().ok().map(|d| d.join(folder))).and_then(|d| d.file_name().map(|f| f.to_string_lossy().into_owned())).unwrap_or_else(|| "computer".into());
        let user = std::env::var("USER").ok().filter(|u| !u.is_empty() && u != "root" && u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')).unwrap_or_else(|| "me".into());
        std::fs::create_dir_all(folder)?;
        let text = format!(
            "# {host}, from nami's {name} example: {}.\n# `nami usb {} --to /dev/sdX` makes a USB drive of it.\nhostname: {host}\npackages:\n{}users:\n  {user}:\n    admin: true\n",
            about(Kind::Package, name),
            folder.display(),
            listed_lines(name)
        );
        std::fs::write(&computer, crate::convert::text_of(&computer, &text)?)?;
        println!("wrote {}, and {name} with the packages it lists in {}", computer.display(), shared.display());
    }
    if !kept.is_empty() {
        println!("kept yours (already in {}): {}", shared.display(), kept.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings names every app with its source in front; a file in the language has it by its import.
    #[test]
    fn built_in_packages_made_at_once_stay_there() {
        let cache = std::env::temp_dir().join(format!("nami-built-in-at-once-{}", std::process::id()));
        for round in 0..50 {
            let _ = std::fs::remove_dir_all(&cache);
            let all = std::sync::Barrier::new(8);
            std::thread::scope(|s| {
                for _ in 0..8 {
                    s.spawn(|| {
                        all.wait();
                        let dir = super::built_in_package("sync", &cache).unwrap();
                        for _ in 0..200 {
                            assert!(dir.join("package.nami").is_file(), "round {round}: taken away while in use");
                        }
                    });
                }
            });
        }
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn an_apps_name_with_its_source_in_front() {
        use crate::config_edit::{apply, Op};
        crate::lang::ours_are(is_package, sets_up, in_nixpkgs);
        let file = |kind: &str, imports: &str, packages: &str| format!("{imports}\n{kind} ada {{\n\tpackages {{\n{packages}\t}}\n}}\n");
        let jq = file("user", "from nixpkgs import jq\n", "\t\tjq\n");
        let edit = |t: &str, op: serde_json::Value| apply(t, &Op::from_json(&op.to_string()).unwrap()).unwrap_or_else(|e| panic!("{op}: {e}"));
        let add = |t: &str, v: serde_json::Value| edit(t, serde_json::json!({ "add": { "path": ["packages"], "value": v } }));
        let two = file("user", "from nixpkgs import {\n\tjq\n\tgimp\n}\n", "\t\tjq\n\t\tgimp\n");
        assert_eq!(add(&jq, "nixpkgs:gimp".into()), two);
        assert_eq!(add(&jq, "gimp".into()), two);
        assert_eq!(add(&jq, serde_json::json!({ "nixpkgs:gimp": "2.10" })), two.replace("\t\tgimp\n", "\t\tgimp 2.10\n"));
        assert_eq!(add(&jq, "nixpkgs:jq".into()), jq, "there already");
        assert!(add(&jq, "nixpkgs:docker".into()).contains("\t\tdocker\n"), "one person's file has no setup to leave out");
        assert!(add(&jq.replace("user ada", "system ada"), "nixpkgs:docker".into()).contains("\t\tdocker {\n\t\t\texclude setup\n"));
        assert_eq!(edit(&two, serde_json::json!({ "remove": { "path": ["packages"], "value": "nixpkgs:gimp" } })), jq.replace("import jq", "import {\n\tjq\n}"));
        assert!(edit(&two, serde_json::json!({ "replace": { "path": ["packages"], "value": "nixpkgs:gimp", "with": "flathub:org.gimp.GIMP" } })).contains("from flathub import org.gimp.GIMP as gimp"));
        assert_eq!(edit(&jq, serde_json::json!({ "set": { "path": ["packages"], "value": ["nixpkgs:jq", "nixpkgs:gimp"] } })), two);
        let two = two.replace("\t\tgimp\n", "\t\tgimp {\n\t\t\tversion 2.10\n\t\t}\n");
        let dark = edit(&two, serde_json::json!({ "set": { "path": ["packages", "- nixpkgs:gimp", "login-shell"], "value": true } }));
        assert!(dark.contains("\t\tgimp {\n\t\t\tversion 2.10\n\t\t\tlogin-shell true\n\t\t}\n"), "{dark}");
        let code = file("user", "from nixpkgs import vscode\n", "\t\tvscode {\n\t\t\tversion 1\n\t\t}\n");
        assert!(edit(&code, serde_json::json!({ "set": { "path": ["packages", "- vscode", "version"], "value": "2" } })).contains("version 2"));
        assert!(add(&jq, "vscode".into()).contains("from nixpkgs import {\n\tjq\n\tvscode\n}"));
        assert!(add(&jq, "printing".into()).contains("from nami import printing"));
        let npm = add(&jq, "npm:@scope/tool@3".into());
        assert_eq!(add(&npm, "npm:@scope/tool@3".into()), npm, "once");
        let docker = file("system", "from nixpkgs import docker\n", "\t\tdocker\n");
        assert!(!edit(&docker, serde_json::json!({ "remove": { "path": ["packages"], "value": "nixpkgs:docker" } })).contains("docker"));
    }

    #[test]
    fn a_new_project_says_how_to_work_in_it() {
        let dir = std::env::temp_dir().join(format!("nami-new-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        new(&dir, "rust", false).unwrap();
        let agents = std::fs::read_to_string(dir.join("AGENTS.md")).unwrap();
        assert!(agents.contains("- `nami run build`: cargo build --release\n- `nami run test`: cargo test"), "{agents}");
        assert!(agents.contains("NAMI_NONINTERACTIVE=1") && !agents.contains("{tasks}"));
        std::fs::write(dir.join("AGENTS.md"), "mine\n").unwrap();
        new(&dir, "python", true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("AGENTS.md")).unwrap(), "mine\n");
        let empty = dir.join("empty");
        new(&empty, "empty", false).unwrap();
        assert!(std::fs::read_to_string(empty.join("AGENTS.md")).unwrap().contains("No tasks yet"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nami_s_own_app_is_written_as_this_nami_has_it() {
        assert!(is_own_app("nami-gui") && !is_own_app("docker") && !is_own_app("firefox"));
        let shared = std::env::temp_dir().join(format!("nami-own-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&shared);
        std::fs::create_dir_all(shared.join("nami-gui")).unwrap();
        std::fs::write(shared.join("nami-gui/package.nami"), "name: nami-gui\nversion: 0.0.1\n").unwrap();
        std::fs::write(shared.join("nami-gui/old"), "from an older nami\n").unwrap();
        write_package(&shared, "nami-gui").unwrap();
        assert_eq!(std::fs::read_to_string(shared.join("nami-gui/package.nami")).unwrap(), text("packages/nami-gui/package.nami").unwrap());
        assert!(!shared.join("nami-gui/old").exists() && !shared.join(".nami-gui.new").exists());
        assert!(write_package(&shared, "../x").is_err());
        let _ = std::fs::remove_dir_all(&shared);
    }

    #[test]
    fn refresh_updates_nami_s_packages_and_keeps_changed_ones() {
        let top = std::env::temp_dir().join(format!("nami-refresh-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let shared = top.join("packages");
        let computer = top.join("pc");
        std::fs::create_dir_all(&computer).unwrap();
        // It leaves out what niri lists: gdm is no reason to bring its folder.
        std::fs::write(computer.join("system.nami"), "packages:\n  - base\n  - niri\nwithout:\n  - gdm\n").unwrap();
        let file = shared.join("base/package.nami");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::create_dir_all(shared.join("mine")).unwrap();
        std::fs::write(shared.join("mine/package.nami"), "packages: []\n").unwrap();
        std::fs::write(&file, "old\n").unwrap();
        std::fs::write(shared.join("base/gone.nami"), "old\n").unwrap();
        let ours = text("packages/base/package.nami").unwrap();

        let first = refresh_packages(&shared, &computer).unwrap();
        assert!(first.changed.contains(&"base".to_string()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), ours);
        assert!(!shared.join("base/gone.nami").exists());
        assert_eq!(std::fs::read_to_string(shared.join(".before-update/base/package.nami")).unwrap(), "old\n");
        assert!(shared.join("niri/package.nami").is_file());
        assert!(!shared.join("gdm").exists());
        assert_eq!(std::fs::read_to_string(shared.join("mine/package.nami")).unwrap(), "packages: []\n");

        let again = refresh_packages(&shared, &computer).unwrap();
        assert!(again.changed.is_empty() && again.kept.is_empty() && again.before.is_empty());

        std::fs::write(&file, "mine\n").unwrap();
        for _ in 0..2 {
            let kept = refresh_packages(&shared, &computer).unwrap();
            assert_eq!(kept.kept, vec!["base".to_string()]);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        }

        std::fs::write(&file, ours).unwrap();
        refresh_packages(&shared, &computer).unwrap();
        let note = std::fs::read_to_string(shared.join(WRITTEN_NOTE)).unwrap();
        let old_hash = crate::catalog::sha256_hex(b"stale\n");
        std::fs::write(shared.join(WRITTEN_NOTE), note.replace(&crate::catalog::sha256_hex(ours.as_bytes()), &old_hash)).unwrap();
        std::fs::write(&file, "stale\n").unwrap();
        let moved = refresh_packages(&shared, &computer).unwrap();
        assert_eq!(moved.changed, vec!["base".to_string()]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), ours);
        moved.undo().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "stale\n");

        // A computer from before nami had its own language: nami's own package.nami.yaml,
        // unchanged, is still nami's, and becomes package.nami.
        std::fs::write(&file, ours).unwrap();
        refresh_packages(&shared, &computer).unwrap();
        let note = std::fs::read_to_string(shared.join(WRITTEN_NOTE)).unwrap();
        std::fs::write(shared.join(WRITTEN_NOTE), note.replace("base/package.nami", "base/package.nami.yaml")).unwrap();
        std::fs::rename(&file, shared.join("base/package.nami.yaml")).unwrap();
        assert!(is_as_nami_wrote(&shared.join("base/package.nami.yaml")) && !is_as_nami_wrote(&shared.join("mine/package.nami")));
        let renamed = refresh_packages(&shared, &computer).unwrap();
        assert!(renamed.kept.is_empty(), "nami's, as it wrote it");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), ours);
        assert!(!shared.join("base/package.nami.yaml").exists());
        let note = std::fs::read_to_string(shared.join(WRITTEN_NOTE)).unwrap();
        std::fs::write(shared.join(WRITTEN_NOTE), note.replace("base/package.nami", "base/package.nami.yaml")).unwrap();
        let again = refresh_packages(&shared, &computer).unwrap();
        assert!(again.kept.is_empty() && again.changed.is_empty(), "a note from before names it package.nami.yaml: the same file");
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn refreshing_never_writes_through_a_link() {
        let top = std::env::temp_dir().join(format!("nami-refresh-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let (shared, computer, elsewhere) = (top.join("packages"), top.join("pc"), top.join("elsewhere"));
        for d in [&shared, &computer, &elsewhere] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(computer.join("system.nami"), "packages:\n  - base\n").unwrap();
        std::fs::write(elsewhere.join("secret"), "keep\n").unwrap();
        // A package folder the computer needs, a link to somewhere else.
        std::os::unix::fs::symlink(&elsewhere, shared.join("base")).unwrap();
        assert!(refresh_packages(&shared, &computer).unwrap_err().to_string().contains("is a link"));
        assert_eq!(std::fs::read_to_string(elsewhere.join("secret")).unwrap(), "keep\n");
        std::fs::remove_file(shared.join("base")).unwrap();
        // The note, a link to a file elsewhere.
        std::os::unix::fs::symlink(elsewhere.join("secret"), shared.join(WRITTEN_NOTE)).unwrap();
        assert!(refresh_packages(&shared, &computer).is_err());
        assert_eq!(std::fs::read_to_string(elsewhere.join("secret")).unwrap(), "keep\n");
        std::fs::remove_file(shared.join(WRITTEN_NOTE)).unwrap();
        // Where replaced files are kept, a link.
        std::fs::create_dir_all(shared.join("base")).unwrap();
        std::fs::write(shared.join("base/package.nami"), "old\n").unwrap();
        std::os::unix::fs::symlink(&elsewhere, shared.join(BEFORE_DIR)).unwrap();
        assert!(refresh_packages(&shared, &computer).is_err());
        assert!(!elsewhere.join("base").exists());
        std::fs::remove_file(shared.join(BEFORE_DIR)).unwrap();
        refresh_packages(&shared, &computer).unwrap();
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn a_package_goes_where_its_file_looks_through_a_link() {
        // /etc/nami a link to nami-config/namios, with nami-config/packages beside it.
        let top = std::env::temp_dir().join(format!("nami-new-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("etc/nami-config/namios")).unwrap();
        std::fs::create_dir_all(top.join("etc/nami-config/packages")).unwrap();
        std::os::unix::fs::symlink("nami-config/namios", top.join("etc/nami")).unwrap();
        let real = top.join("etc/nami-config/packages").canonicalize().unwrap();
        assert_eq!(packages_next_to(&top.join("etc/nami")), real);
        assert_eq!(crate::config::packages_dir(&top.join("etc/nami")).unwrap(), real);
        // With none yet: beside the folder the link leads to.
        std::fs::remove_dir(top.join("etc/nami-config/packages")).unwrap();
        assert_eq!(packages_next_to(&top.join("etc/nami")), top.join("etc/nami-config").canonicalize().unwrap().join("packages"));
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn scratch_folders_are_new_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let (a, b) = (private_scratch("nami-test-scratch").unwrap(), private_scratch("nami-test-scratch").unwrap());
        assert_ne!(a, b);
        assert_eq!(std::fs::symlink_metadata(&a).unwrap().permissions().mode() & 0o777, 0o700);
        let _ = (std::fs::remove_dir(&a), std::fs::remove_dir(&b));
    }

    /// nami's own packages are imported from nami, and one of the same name from nixpkgs isn't it.
    #[test]
    fn nami_s_own_are_from_nami() {
        use crate::lang::{from_str, put};
        crate::lang::ours_are(is_package, sets_up, in_nixpkgs);
        let yaml = |s: &str| -> Value { crate::yaml_text::from_str(s).unwrap() };
        let wrong = |s: &str| {
            let m = from_str(s).unwrap_err();
            (m.line, m.message)
        };
        let text = "from nami import base\nfrom nixpkgs import {\n\tdocker\n\tfirefox\n}\n\nsystem x {\n\tpackages {\n\t\tbase\n\t\tdocker\n\t\tfirefox\n\t}\n}\n";
        let v = yaml("hostname: x\npackages:\n  - base\n  - docker\n  - firefox\n");
        assert_eq!(from_str(text).unwrap(), v);
        assert_eq!(put("system x {\n}\n", &v).unwrap(), text);
        // nixpkgs' program alone, without the setup nami has for it; and with it again.
        let bare = text.replace("\t\tdocker\n", "\t\tdocker {\n\t\t\texclude setup\n\t\t}\n");
        let v2 = yaml("hostname: x\npackages:\n  - base\n  - nixpkgs:docker\n  - firefox\n");
        assert_eq!(from_str(&bare).unwrap(), v2);
        assert_eq!(put("system x {\n}\n", &v2).unwrap(), bare);
        assert_eq!((put(text, &v2).unwrap(), put(&bare, &v).unwrap(), put(&bare, &v2).unwrap()), (bare.clone(), text.to_string(), bare.clone()));
        let more = bare.replace("exclude setup\n", "exclude setup\n\t\t\t/etc/docker/daemon.json {\n\t\t\t\tdebug true\n\t\t\t}\n");
        let v3 = yaml("hostname: x\npackages:\n  - base\n  - nixpkgs:docker:\n      /etc/docker/daemon.json:\n        debug: true\n  - firefox\n");
        assert_eq!(from_str(&more).unwrap(), v3);
        assert_eq!((put(&bare, &v3).unwrap(), put(&more, &v2).unwrap(), put(&more, &v3).unwrap()), (more.clone(), bare.clone(), more.clone()));
        let one = "from nixpkgs import docker\n\nsystem x {\n\tpackages {\n\t\tdocker {\n\t\t\texclude setup\n\t\t}\n\t}\n}\n";
        assert_eq!(put("system x {\n}\n", &yaml("hostname: x\npackages:\n  - nixpkgs:docker\n")).unwrap(), one);
        assert_eq!(wrong(&more.replace("exclude setup", "exclude cups")).1, "a package's exclude is for its setup");
        assert_eq!(wrong("from nixpkgs import firefox\nsystem x {\n\tpackages {\n\t\tfirefox {\n\t\t\texclude setup\n\t\t}\n\t}\n}\n").1, "nami has no setup for firefox");
        assert_eq!(from_str("from nami import docker\nsystem x {\n\tpackages {\n\t\tdocker\n\t}\n}\n").unwrap_err().hint.unwrap(), "Import it from there, and its setup comes with it: from nixpkgs import docker");
        // In someone's package too; but the one that is its setup, a project, and what a build needs have the program.
        let get = |t: &str, k: &str| from_str(t).unwrap()[k].clone();
        assert_eq!(get("from nixpkgs import docker\npackage dev {\n\tpackages {\n\t\tdocker\n\t}\n}\n", "packages"), yaml("- nami:docker"));
        assert_eq!(get("from nixpkgs import docker\npackage docker {\n\tpackages {\n\t\tdocker\n\t}\n}\n", "packages"), yaml("- nixpkgs:docker"));
        assert_eq!(get("from nixpkgs import docker\nproject x {\n\tpackages {\n\t\tdocker\n\t}\n}\n", "packages"), yaml("- docker"));
        assert_eq!(get("from nixpkgs import docker\npackage dev {\n\trequires {\n\t\tdocker\n\t}\n}\n", "deps"), yaml("- docker"));
        let own = "from nixpkgs import docker\n\npackage dev {\n\tpackages {\n\t\tdocker {\n\t\t\texclude setup\n\t\t}\n\t}\n}\n";
        assert_eq!(get(own, "packages"), yaml("- nixpkgs:docker"));
        assert_eq!(put("package dev {\n}\n", &yaml("packages:\n  - nixpkgs:docker\n")).unwrap(), own);
        // In a package, a name alone in YAML is always nixpkgs'.
        let text = "from nami import base\nfrom nixpkgs import {\n\tsway\n\tglib.dev\n}\n\npackage desk {\n\tpackages {\n\t\tbase\n\t\tsway\n\t}\n\tfiles {\n\t\t/etc/made {\n\t\t\tscript \"true\"\n\t\t\ttools {\n\t\t\t\tglib.dev\n\t\t\t}\n\t\t}\n\t}\n}\n";
        let v = yaml("packages:\n  - nami:base\n  - sway\nfiles:\n  /etc/made:\n    script: \"true\"\n    tools:\n      - glib.dev\n");
        assert_eq!(from_str(text).unwrap(), v);
        assert_eq!(put("package desk {\n}\n", &v).unwrap(), text);
        assert_eq!(wrong("system x {\n\tpackages {\n\t\tdocker\n\t}\n}\n").1, "docker: where is it from?");
        assert_eq!(from_str("system x {\n\tpackages {\n\t\tdocker\n\t}\n}\n").unwrap_err().hint.unwrap(), "Import it at the top: from nixpkgs import docker");
        assert!(from_str("system x {\n\texclude {\n\t\tcups.service\n\t}\n}\n").is_ok(), "a service isn't a package");
    }

    /// Setup of nixpkgs' program builds nothing of its own.
    #[test]
    fn what_is_set_up_is_the_program_of_its_name() {
        for n in SET_UP.iter().filter(|n| is_package(n)) {
            let v: Value = crate::lang::read(text(&main_file(Kind::Package, n)).unwrap()).unwrap();
            assert!(v.get("source").is_none() && v.get("extends").is_none_or(|e| e == *n), "{n} is a build of its own: from nami");
        }
        assert!(["niri", "vscode", "printing", "base", "firefox"].iter().all(|n| !sets_up(n)));
        for (given, is) in [("docker", "docker"), ("nixpkgs:docker@28", "docker@28"), ("vscode", "nixpkgs:vscode"), ("nixpkgs:vscode", "nixpkgs:vscode"), ("niri@25", "nixpkgs:niri@25"), ("printing", "printing"), ("firefox", "firefox"), ("nixpkgs:gimp", "nixpkgs:gimp"), ("flathub:a.b.C", "flathub:a.b.C")] {
            assert_eq!(from_nixpkgs(given), is, "{given}");
        }
    }

    #[test]
    fn what_sets_up_the_system_is_the_systems() {
        for n in ["docker", "steam", "tailscale", "cups", "kvm", "gamemode", "nvidia", "kernel-zen", "printing"] {
            assert!(sets_up_system(n), "{n} sets up the computer");
        }
        for n in ["hello", "bat-bin", "vscode", "claude-desktop", "bolt", "gimp", "firefox", "flathub:org.gimp.GIMP", "./packages/mine"] {
            assert!(!sets_up_system(n), "{n} can be one person's");
        }
        assert!(list_json()["packages"].as_array().unwrap().iter().any(|p| p["name"] == "docker" && p["system"] == true));
        assert!(list_json()["packages"].as_array().unwrap().iter().any(|p| p["name"] == "hello" && p["system"] == false));
    }

    #[test]
    fn examples_have_one_name_each() {
        for kind in [Kind::Package, Kind::Project, Kind::Service] {
            for n in names(kind) {
                assert_eq!(kinds_of(&n).len(), 1, "{n}");
                assert!(!about(kind, &n).is_empty(), "{n}: its first line says what it is");
            }
        }
        let pick = |f: &dyn Fn(&str) -> bool| names(Kind::Package).into_iter().filter(|n| f(n)).collect::<Vec<_>>();
        if is_package("namios") {
            // niri-desktop is whole too; niri is the compositor alone.
            assert_eq!(pick(&is_computer), ["namios", "namios-bare"]);
            assert!(is_whole("niri-desktop") && !is_whole("niri"));
            for n in pick(&is_computer) {
                assert!(text(&format!("packages/{n}/preview.svg")).is_some(), "{n}: preview.svg");
            }
        } else {
            // Without namiOS's own packages (nami's public repo): niri-desktop is.
            assert_eq!(pick(&is_computer), ["niri-desktop"]);
        }
        for n in names(Kind::Package) {
            for p in closure(&n) {
                assert!(text(&main_file(Kind::Package, &p)).is_some(), "{n} lists ../{p}, which isn't an example");
            }
        }
    }

    #[test]
    fn a_computer_from_an_example() {
        let d = std::env::temp_dir().join(format!("nami-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let laptop = d.join("laptop");
        let (from, copied): (&str, &[&str]) =
            if is_package("namios-bare") { ("namios-bare", &["namios-bare", "niri", "namios-greeter", "base", "graphical-base"]) } else { ("niri-desktop", &["niri-desktop", "niri", "gdm", "base", "graphical-base"]) };
        new(&laptop, from, false).unwrap();
        let text = std::fs::read_to_string(laptop.join("system.nami")).unwrap();
        assert!(text.contains("\nsystem laptop {\n") && text.contains(&format!("from nami import {from}\n")) && text.contains(&format!("\tpackages {{\n\t\t{from}\n\t}}\n")), "{text}");
        for p in copied {
            assert!(d.join(format!("packages/{p}/package.nami")).is_file(), "{p}");
        }
        let c = crate::config::load(&laptop.join("system.nami")).unwrap();
        assert!(c.os.unwrap().packages.iter().any(|p| p == "nautilus"));
        std::fs::write(d.join("packages/base/package.nami"), "# mine\npackages: [bash]\n").unwrap();
        new(&laptop, "tailscale", false).unwrap();
        assert!(d.join("packages/tailscale/package.nami").is_file());
        assert_eq!(std::fs::read_to_string(d.join("packages/base/package.nami")).unwrap(), "# mine\npackages: [bash]\n");
        assert!(new(&d.join("server"), "tailscale", false).unwrap_err().to_string().contains("isn't a whole computer"));
        let shop = d.join("shop");
        new(&shop, "node", false).unwrap();
        new(&shop, "postgres", false).unwrap();
        assert!(shop.join("project.nami").is_file() && shop.join("services/postgres.nami").is_file());
        let listed = std::fs::read_to_string(shop.join("project.nami")).unwrap();
        assert!(listed.contains("\nproject shop {\n"), "{listed}");
        assert!(listed.contains("from ./services import postgres\n") && listed.contains("\tservices {\n\t\tpostgres\n"), "{listed}");
        new(&shop, "postgres", true).unwrap();
        assert_eq!(std::fs::read_to_string(shop.join("project.nami")).unwrap().matches("\t\tpostgres\n").count(), 1, "listed once");
        assert!(new(&shop, "node", false).is_err(), "it's there");
        assert!(new(&shop, &format!("{from}e"), false).unwrap_err().to_string().contains(&format!("did you mean `{from}`?")));
        std::fs::remove_dir_all(&d).ok();
    }
}
