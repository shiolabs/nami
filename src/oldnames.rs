//! The names nami had when it was tray, still read until 1.0
//! (docs/rename-migration.md): its files (`computer.tray`, `tray.lock`, ...),
//! its environment (`TRAY_*`), its packages (`trayos`, `tray-gui`, ...) and
//! where it kept things (`/nix/var/tray`, `~/.config/tray`, ...). And nami's files' own ending
//! before `.nami.yaml`, `.nami`, read for good, with a note to rename it.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// A nami file's ending, for one in nami's own language.
pub const EXT: &str = ".nami";
/// Its endings in YAML, from before nami had its own: read for good, as other people's repos have
/// them (`github:alice/os#gaming.nami.yaml`), never written.
const YAML: &str = ".nami.yaml";
const YML: &str = ".nami.yml";
const TRAY: &str = ".tray";
const ENDINGS: [&str; 4] = [YAML, YML, EXT, TRAY];

/// Every name the file `name` is read under, the one nami writes first: user.nami, then
/// user.nami.yaml, user.nami.yml and tray's user.tray. system.nami was computer.nami until 0.19,
/// and tray's computer.tray. Empty for a name that isn't a nami file's.
pub fn spellings(name: &str) -> Vec<String> {
    let pair = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
    match name {
        "nami.lock" | "tray.lock" => return pair("nami.lock", "tray.lock"),
        ".nami-recipients" | ".tray-recipients" => return pair(".nami-recipients", ".tray-recipients"),
        "computer.nami" | "computer.tray" => return spellings(&format!("system{EXT}")),
        _ => {}
    }
    let Some(stem) = strip_extension(name).filter(|s| !s.is_empty()) else { return Vec::new() };
    // namiOS's whole computer in one file is made, never edited: it keeps its name.
    if stem.ends_with(".flat") {
        return pair(&format!("{stem}{EXT}"), &format!("{stem}{TRAY}"));
    }
    let mut out: Vec<String> = [EXT, YAML, YML].iter().map(|e| format!("{stem}{e}")).collect();
    if stem == "system" {
        out.extend(["computer.nami".to_string(), "computer.tray".to_string()]);
    } else {
        out.push(format!("{stem}{TRAY}"));
    }
    out
}

/// The other names `new` is read under, in the order they're looked for.
pub fn old_file_names(new: &str) -> Vec<String> {
    spellings(new).into_iter().filter(|n| n != new).collect()
}

/// The name nami writes `old` as, when that's another.
pub fn new_file_name(old: &str) -> Option<String> {
    spellings(old).into_iter().next().filter(|n| n != old)
}

pub fn current(name: &str) -> String {
    new_file_name(name).unwrap_or_else(|| name.to_string())
}

/// A name to change: YAML's, or tray's.
pub fn is_old(name: &str) -> bool {
    new_file_name(name).is_some()
}

pub fn is_named(name: impl AsRef<OsStr>, new: &str) -> bool {
    let name = name.as_ref();
    name == new || spellings(new).iter().any(|o| name == o.as_str())
}

pub fn has_nami_extension(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).and_then(strip_extension).is_some_and(|s| !s.is_empty())
}

pub fn ends_with_extension(entry: &str) -> bool {
    ENDINGS.iter().any(|e| entry.ends_with(e))
}

pub fn strip_extension(name: &str) -> Option<&str> {
    ENDINGS.iter().find_map(|e| name.strip_suffix(e))
}

/// Where the file's name in `entry` (`./work.nami`, `github:alice/os/gaming.nami.yaml@v2`)
/// ends, whichever ending it's written with.
pub fn extension_end(entry: &str) -> Option<usize> {
    ENDINGS.iter().filter_map(|e| entry.rfind(e).map(|i| i + e.len())).max()
}

fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

static SAID: Mutex<Option<HashSet<(PathBuf, bool)>>> = Mutex::new(None);
/// `nami migrate` renames what it finds, so it says nothing of names to change.
static QUIET: AtomicBool = AtomicBool::new(false);

pub fn quiet() {
    QUIET.store(true, Ordering::Relaxed);
}

/// `f` with those notes left out: what it does is say it better.
pub fn quietly<T>(f: impl FnOnce() -> T) -> T {
    let was = QUIET.swap(true, Ordering::Relaxed);
    let out = f();
    QUIET.store(was, Ordering::Relaxed);
    out
}

/// Once a run for each file (`rename` and the other notes apart), on stderr.
fn once(path: &Path, rename: bool, what: impl FnOnce() -> String) -> bool {
    if QUIET.load(Ordering::Relaxed) {
        return false;
    }
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let first = said.get_or_insert_with(HashSet::new).insert((path.to_path_buf(), rename));
    if first {
        eprintln!("{}", what());
    }
    first
}

/// What nami says of a file it read under a name to change.
pub fn rename_note(path: &Path) -> Option<String> {
    let n = name(path);
    let new = new_file_name(&n).filter(|_| is_old(&n))?;
    Some(format!("note: {} is in YAML; nami migrate makes it {new}, in nami's own language", path.display()))
}

/// Someone else's file, not theirs to rename: a layer from a repo, the store's, or (without
/// sudo) the computer's in /etc/nami, which `sudo nami migrate` renames.
pub fn not_theirs(path: &Path) -> bool {
    // (A Mac's /nix can be a link to a folder: a path through that folder is the store's too.)
    let path = &crate::mac_store::logical(Path::new("/"), path);
    path.starts_with("/nix/store") || path.starts_with(crate::layers::own_dir()) || path.starts_with(crate::layers::system_dir()) || (in_etc_nami(path) && !crate::profile::is_root())
}

/// In the computer's /etc/nami (under `NAMI_ROOT` too).
fn in_etc_nami(path: &Path) -> bool {
    path.ancestors().any(|a| a.ends_with("etc/nami"))
}

/// The file `new` names under whichever of its names it has ([`spellings`]): the first that's
/// there, else `new` as written. With two there as two files, the first, and a note once a run;
/// under a name to change, a note saying so.
pub fn find(new: &Path) -> PathBuf {
    let Some(n) = new.file_name().and_then(|n| n.to_str()) else { return new.to_path_buf() };
    let all: Vec<PathBuf> = spellings(n).into_iter().map(|o| new.with_file_name(o)).collect();
    // A link to a name that's gone isn't the file, when another name is there.
    let Some(at) = all.iter().position(|p| p.exists()).or_else(|| all.iter().position(|p| there(p))) else { return new.to_path_buf() };
    // A `.nami` in YAML is from before `.nami.yaml`, which took its place: a file with that name
    // is the one that's been used since.
    let at = if at == 0 && !in_the_language(&all[0]) { all.iter().take(3).skip(1).position(|p| p.exists()).map_or(at, |i| i + 1) } else { at };
    let found = &all[at];
    if let Some(other) = all.iter().find(|o| *o != found && o.exists() && !same_file(found, o)) {
        once(found, false, || format!("note: both {} and {} are in {}: nami uses {} ({} can go)", name(found), name(other), parent(found), name(found), name(other)));
    }
    if let Some(note) = rename_note(found).filter(|_| crate::bring::yaml_goes() && !not_theirs(found)) {
        once(found, true, || note);
    }
    found.clone()
}

/// Whether a `.nami` file is in nami's own language ([`crate::lang`]), so that's its name.
pub fn in_the_language(path: &Path) -> bool {
    name(path).ends_with(EXT) && std::fs::read_to_string(path).is_ok_and(|t| crate::lang::is(&t))
}

pub fn find_in(dir: &Path, name: &str) -> PathBuf {
    find(&dir.join(name))
}

pub fn exists(new: &Path) -> bool {
    find(new).exists()
}

pub fn is_file(new: &Path) -> bool {
    find(new).is_file()
}

/// Where to write `new`: the file it is ([`find`]), keeping its name; `nami migrate` renames
/// it when its person says so. Only tray's names and computer.nami are renamed, outside a git
/// repo, the old name left a link; in a repo renaming is a change to commit and a surprise
/// to whoever shares it.
pub fn for_writing(new: &Path) -> PathBuf {
    let renamed = new.file_name().and_then(|n| new_file_name(&n.to_string_lossy())).map(|n| new.with_file_name(n));
    let new = renamed.as_deref().unwrap_or(new);
    let old = find(new);
    if old == new || !there(&old) || !before_nami(&name(&old)) {
        return old;
    }
    let dir = new.parent().unwrap_or(Path::new("."));
    if in_git_repo(dir) {
        return old;
    }
    // The old name stays, a link to the new one, for going back to an older nami or tray.
    match move_once(&old, new) {
        Ok(()) => {
            let _ = std::os::unix::fs::symlink(name(new), &old);
            eprintln!("renamed {} to {} (nami's name for it)", old.display(), name(new));
            new.to_path_buf()
        }
        // Another nami moved it a moment ago: root's commands run side by side.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => new.to_path_buf(),
        Err(_) => old,
    }
}

/// tray's names, and computer.nami: renamed when nami writes the file.
fn before_nami(name: &str) -> bool {
    name.ends_with(TRAY) || name == "computer.nami"
}

/// Never over a `new` that's there (RENAME_NOREPLACE): with two namis at once,
/// a plain rename(2) put the old name, by then a link to `new`, over the file.
/// Where the filesystem hasn't got it: a second hard link, then the old name goes.
pub(crate) fn move_once(old: &Path, new: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let (o, n) = (std::ffi::CString::new(old.as_os_str().as_bytes())?, std::ffi::CString::new(new.as_os_str().as_bytes())?);
        const RENAME_NOREPLACE: libc::c_uint = 1;
        let r = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, o.as_ptr(), libc::AT_FDCWD, n.as_ptr(), RENAME_NOREPLACE) };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS)) {
            return Err(e);
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let (o, n) = (std::ffi::CString::new(old.as_os_str().as_bytes())?, std::ffi::CString::new(new.as_os_str().as_bytes())?);
        // SAFETY: two paths.
        let r = unsafe { libc::renameatx_np(libc::AT_FDCWD, o.as_ptr(), libc::AT_FDCWD, n.as_ptr(), libc::RENAME_EXCL) };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOTSUP)) {
            return Err(e);
        }
    }
    match std::fs::hard_link(old, new) {

        Ok(()) => std::fs::remove_file(old),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) if there(new) => Err(std::io::ErrorKind::AlreadyExists.into()),
        Err(_) => std::fs::rename(old, new),
    }
}

pub fn old_paths(new: &Path) -> Vec<PathBuf> {
    let Some(n) = new.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
    old_file_names(n).into_iter().map(|o| new.with_file_name(o)).collect()
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn parent(p: &Path) -> String {
    p.parent().map(|d| d.display().to_string()).filter(|d| !d.is_empty()).unwrap_or_else(|| ".".into())
}

/// A path tray wrote, as it is since nami moved tray's folders.
pub fn nami_place(path: &str) -> String {
    let mut p = path.replace("/nix/var/tray/", "/nix/var/nami/").replace("/.local/state/tray/", "/.local/state/nami/").replace("/.config/tray/", "/.config/nami/");
    for (old, new) in [(".config/tray/", ".config/nami/"), (".local/state/tray/", ".local/state/nami/")] {
        if let Some(rest) = p.strip_prefix(old) {
            p = format!("{new}{rest}");
        }
    }
    p
}

/// Also with nami's folder moved to /nami in 0.20.
pub fn same_place(found: &Path, want: &Path) -> bool {
    let one = |p: &str| p.replace("/nix/var/nami/", "/nami/");
    found == want || one(&nami_place(&found.to_string_lossy())) == one(&want.to_string_lossy())
}

pub fn in_git_repo(dir: &Path) -> bool {
    // /etc/nami can be a link into a config repo's checkout.
    let dir = std::fs::canonicalize(dir).or_else(|_| std::path::absolute(dir)).unwrap_or_else(|_| dir.to_path_buf());
    dir.ancestors().any(|d| d.join(".git").exists())
}

/// Each `TRAY_X` that's set, as `NAMI_X` when that one isn't. Unsafe: run it
/// before any thread starts, as another could be reading the environment.
pub unsafe fn environment() {
    for (k, v) in from_old(std::env::vars_os()) {
        // SAFETY: one thread, as the caller says.
        unsafe { std::env::set_var(k, v) };
    }
}

fn from_old(vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> Vec<(String, std::ffi::OsString)> {
    let vars: Vec<(String, std::ffi::OsString)> = vars.filter_map(|(k, v)| Some((k.into_string().ok()?, v))).collect();
    vars.iter()
        .filter_map(|(k, v)| Some((format!("NAMI_{}", k.strip_prefix("TRAY_")?), v.clone())))
        .filter(|(k, _)| !vars.iter().any(|(have, _)| have == k))
        .collect()
}

pub const PACKAGES: &[(&str, &str)] = &[
    ("trayos", "namios"),
    ("trayos-apps", "namios-apps"),
    ("trayos-backups", "namios-backups"),
    ("trayos-bare", "namios-bare"),
    ("trayos-boot", "namios-boot"),
    ("trayos-dev", "namios-dev"),
    ("trayos-dock", "namios-dock"),
    ("trayos-files", "namios-files"),
    ("trayos-greeter", "namios-greeter"),
    ("trayos-icons", "namios-icons"),
    ("trayos-look", "namios-shell"),
    ("trayos-pointer", "namios-pointer"),
    ("trayos-screens", "namios-screens"),
    ("trayos-wallpapers", "namios-wallpapers"),
    ("trayos-windows", "namios-windows"),
    ("tray-gui", "nami-gui"),
    ("tray-polkit", "nami-polkit"),
    // What every desktop needs, and no desktop: it had the name of one until 0.40.
    ("desktop", "graphical-base"),
    // Its bar, launcher, Dock and lock screen, and not only how it looks: until 0.40.
    ("namios-look", "namios-shell"),
];

/// The folder of nami's own package `name` (now's or an old one) in `dir`: by its name now, else by
/// one it had. A packages/ folder of someone's own, in git, keeps what an older nami put there.
pub fn package_folder(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let now = package(name).unwrap_or(name);
    let olds = PACKAGES.iter().filter(|(_, n)| *n == now).map(|(o, _)| *o);
    [now, name].into_iter().chain(olds).map(|n| dir.join(n)).find(|d| is_file(&d.join("package.nami")))
}

pub fn package(old: &str) -> Option<&'static str> {
    PACKAGES.iter().find(|(o, _)| *o == old).map(|(_, n)| *n)
}

pub const KEYS: &[(&str, &str)] = &[("trayos", "namios")];

/// When both are there, what's in both is nami's.
pub fn keys(value: &mut serde_yaml::Value) {
    let Some(m) = value.as_mapping_mut() else { return };
    if let Some(files) = m.get_mut("files").and_then(serde_yaml::Value::as_mapping_mut) {
        let old: Vec<(serde_yaml::Value, String)> = files.keys().filter_map(|k| Some((k.clone(), file_place(k.as_str()?)?))).collect();
        for (k, new) in old {
            let v = files.remove(&k).unwrap_or_default();
            if !files.contains_key(new.as_str()) {
                files.insert(new.into(), v);
            }
        }
    }
    for (old, new) in KEYS {
        if let Some(v) = m.remove(*old) {
            match m.get_mut(*new) {
                Some(n) => under(n, v),
                None => {
                    m.insert((*new).into(), v);
                }
            }
        }
    }
}

pub fn file_place(path: &str) -> Option<String> {
    match path {
        "/etc/tray-backup.conf" => return Some("/etc/nami-backup.conf".into()),
        "~/.config/tray-sync.conf" => return Some("~/.config/nami-sync.conf".into()),
        _ => {}
    }
    path.strip_prefix("/run/tray/").map(|rest| format!("/run/nami/{rest}"))
}

/// When the change is under a nami key the file has only under tray's name,
/// that key is renamed in place first, so the change goes in with what's there.
pub fn keys_in_text(text: &str, path: &[String]) -> String {
    if let [files, place, ..] = path
        && files == "files" {
            let old = [("/etc/nami-backup.conf", "/etc/tray-backup.conf".to_string())].into_iter().find(|(n, _)| n == place).map(|(_, o)| o).or_else(|| place.strip_prefix("/run/nami/").map(|r| format!("/run/tray/{r}")));
            if let Some(old) = old.filter(|o| text.contains(&format!("{o}:")) && !text.contains(&format!("{place}:"))) {
                return text.replace(&format!("{old}:"), &format!("{place}:"));
            }
        }
    let Some((old, new)) = path.first().and_then(|k| KEYS.iter().find(|(_, n)| n == k)) else { return text.to_string() };
    let at = |k: &str| text.lines().any(|l| l.strip_prefix(k).is_some_and(|r| r.starts_with(':')));
    if !at(old) || at(new) {
        return text.to_string();
    }
    let mut out: String = text.lines().map(|l| match l.strip_prefix(old).filter(|r| r.starts_with(':')) {
        Some(rest) => format!("{new}{rest}\n"),
        None => format!("{l}\n"),
    }).collect();
    if !text.ends_with('\n') {
        out.pop();
    }
    out
}

fn under(new: &mut serde_yaml::Value, old: serde_yaml::Value) {
    if let (Some(n), serde_yaml::Value::Mapping(o)) = (new.as_mapping_mut(), old) {
        for (k, v) in o {
            match n.get_mut(&k) {
                Some(have) => under(have, v),
                None => {
                    n.insert(k, v);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computers_file_is_in_etc_nami() {
        assert!(in_etc_nami(Path::new("/etc/nami/system.nami")));
        assert!(in_etc_nami(Path::new("/tmp/root/etc/nami/gaming.nami")));
        assert!(!in_etc_nami(Path::new("/home/ada/.config/nami/user.nami")));
        assert!(!in_etc_nami(Path::new("/home/ada/etc/namis/user.nami")));
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-oldnames-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_both_ways() {
        for (new, old) in [("nami.lock", "tray.lock"), (".nami-recipients", ".tray-recipients")] {
            assert_eq!(old_file_names(new), [old]);
            assert_eq!(new_file_name(old).as_deref(), Some(new));
            assert!(is_named(old, new) && is_named(new, new));
        }
        for stem in ["user", "project", "package", "checks", "gaming"] {
            let new = format!("{stem}.nami");
            let olds = [format!("{stem}.nami.yaml"), format!("{stem}.nami.yml"), format!("{stem}.tray")];
            assert_eq!(old_file_names(&new), olds, "{stem}");
            assert_eq!(spellings(&new)[0], new);
            for old in &olds {
                assert_eq!(new_file_name(old).as_deref(), Some(new.as_str()));
                assert!(is_named(old, &new) && is_named(&new, &new) && is_named(&new, old), "a reference to either finds the other");
            }
            assert!(olds.iter().all(|o| is_old(o)) && !is_old(&new));
        }
        assert_eq!(old_file_names("system.nami"), ["system.nami.yaml", "system.nami.yml", "computer.nami", "computer.tray"]);
        for old in ["system.nami.yaml", "computer.nami", "computer.tray"] {
            assert_eq!(new_file_name(old).as_deref(), Some("system.nami"));
            assert!(is_named(old, "system.nami") && is_old(old));
            assert_eq!(current(old), "system.nami");
        }
        // namiOS's generated whole-system file keeps its name.
        assert_eq!(current("computer.flat.tray"), "computer.flat.nami");
        assert!(!is_old("computer.flat.nami"));
        assert!(old_file_names("README.md").is_empty() && old_file_names(".nami").is_empty() && old_file_names(".nami.yaml").is_empty());
        assert!(!is_named("system.nami.yaml", "user.nami.yaml"));
        for (entry, end) in [("./work.nami", 11), ("github:alice/os/gaming.nami.yaml@v2", 32), ("git+https://x/os.git@v2#gaming.nami", 35), ("./x.tray", 8), ("jq", 0)] {
            assert_eq!(extension_end(entry).unwrap_or(0), end, "{entry}");
        }
        assert!(has_nami_extension(Path::new("a/b.nami.yml")) && has_nami_extension(Path::new("b.nami")) && !has_nami_extension(Path::new(".nami")) && !has_nami_extension(Path::new("b.yaml")));
    }

    #[test]
    fn the_old_name_is_read_when_its_the_only_one() {
        let d = tmp("read");
        assert_eq!(find_in(&d, "system.nami.yaml"), d.join("system.nami.yaml"), "none: the new name");
        std::fs::write(d.join("computer.tray"), "packages: [jq]\n").unwrap();
        assert_eq!(find_in(&d, "system.nami.yaml"), d.join("computer.tray"));
        assert!(is_file(&d.join("system.nami.yaml")));
        std::fs::write(d.join("computer.nami"), "packages: [git]\n").unwrap();
        assert_eq!(find_in(&d, "system.nami.yaml"), d.join("computer.nami"), "the newer old name first");
        std::fs::write(d.join("system.nami"), "packages: [vim]\n").unwrap();
        assert_eq!(find_in(&d, "system.nami"), d.join("system.nami"), "YAML by that name, from before: the only one");
        std::fs::write(d.join("system.nami.yml"), "packages: [vim]\n").unwrap();
        assert_eq!(find_in(&d, "system.nami"), d.join("system.nami.yml"), "what took its place is what's used");
        std::fs::write(d.join("system.nami.yaml"), "packages: [vim]\n").unwrap();
        assert_eq!(find_in(&d, "system.nami"), d.join("system.nami.yaml"));
        std::fs::write(d.join("system.nami"), "system pc {\n}\n").unwrap();
        assert_eq!(find_in(&d, "system.nami.yaml"), d.join("system.nami"), "all of them: the one in the language");
        // Asked for by any of its names, the same file: a reference to gaming.nami finds
        // gaming.nami.yaml, and one to gaming.nami.yaml finds gaming.nami.
        std::fs::write(d.join("gaming.nami"), "packages: [steam]\n").unwrap();
        assert_eq!(find_in(&d, "gaming.nami.yaml"), d.join("gaming.nami"));
        std::fs::write(d.join("work.nami.yaml"), "packages: [jq]\n").unwrap();
        assert_eq!(find_in(&d, "work.nami"), d.join("work.nami.yaml"));
        assert_eq!(find_in(&d, "nothing.nami"), d.join("nothing.nami"), "none: as written");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_old_name_is_noted_once_a_run() {
        let d = tmp("note");
        std::fs::write(d.join("user.nami.yaml"), "packages: [jq]\n").unwrap();
        let said = |p: &Path, rename: bool| SAID.lock().unwrap().as_ref().is_some_and(|s| s.contains(&(p.to_path_buf(), rename)));
        assert_eq!(find_in(&d, "user.nami"), d.join("user.nami.yaml"));
        assert_eq!(said(&d.join("user.nami.yaml"), true), crate::bring::yaml_goes(), "noted, once YAML goes");
        once(&d.join("user.nami.yaml"), true, || "note: said".into());
        assert!(!once(&d.join("user.nami.yaml"), true, || unreachable!("said twice")), "only once a run");
        let note = rename_note(&d.join("user.nami.yaml")).unwrap();
        assert_eq!(note, format!("note: {} is in YAML; nami migrate makes it user.nami, in nami's own language", d.join("user.nami.yaml").display()));
        assert!(rename_note(&d.join("user.nami")).is_none());
        std::fs::write(d.join("user.nami"), "user ada {\n}\n").unwrap();
        assert_eq!(find_in(&d, "user.nami"), d.join("user.nami"));
        assert!(!said(&d.join("user.nami"), true), "nothing to change");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_file_under_both_names_isnt_both() {
        let d = tmp("link");
        std::fs::write(d.join("project.nami.yaml"), "packages: [jq]\n").unwrap();
        std::os::unix::fs::symlink("project.nami.yaml", d.join("project.nami")).unwrap();
        assert!(same_file(&d.join("project.nami.yaml"), &d.join("project.nami")));
        assert_eq!(find_in(&d, "project.nami.yaml"), d.join("project.nami.yaml"));
        assert!(!SAID.lock().unwrap().as_ref().is_some_and(|s| s.contains(&(d.join("project.nami.yaml"), false))), "no note");
        // Both, two files: the new one, and a note.
        std::fs::write(d.join("user.nami.yaml"), "packages: [jq]\n").unwrap();
        std::fs::write(d.join("user.nami"), "packages: [git]\n").unwrap();
        assert_eq!(find_in(&d, "user.nami"), d.join("user.nami.yaml"));
        assert!(SAID.lock().unwrap().as_ref().is_some_and(|s| s.contains(&(d.join("user.nami.yaml"), false))));
        // A link left at a name that's gone isn't the file.
        std::os::unix::fs::symlink("gone.nami", d.join("gaming.nami")).unwrap();
        std::fs::write(d.join("gaming.tray"), "packages: [steam]\n").unwrap();
        assert_eq!(find_in(&d, "gaming.nami.yaml"), d.join("gaming.tray"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn writing_keeps_the_name_and_renames_only_trays() {
        let d = tmp("write");
        std::fs::write(d.join("user.tray"), "packages: [jq]\n").unwrap();
        assert_eq!(for_writing(&d.join("user.nami")), d.join("user.nami"));
        assert!(d.join("user.nami").is_file() && std::fs::read_link(d.join("user.tray")).unwrap() == Path::new("user.nami"), "renamed, the old name a link for an older tray");
        assert_eq!(find_in(&d, "user.nami"), d.join("user.nami"), "one file, two names: no note");
        // A person's file in YAML keeps its name: it's brought as a whole (src/bring.rs).
        std::fs::write(d.join("work.nami.yaml"), "packages: [jq]\n").unwrap();
        assert_eq!(for_writing(&d.join("work.nami")), d.join("work.nami.yaml"));
        assert!(!d.join("work.nami").exists());
        let repo = d.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("laptop")).unwrap();
        std::fs::write(repo.join("laptop/computer.nami"), "packages: [jq]\n").unwrap();
        assert_eq!(for_writing(&repo.join("laptop/system.nami")), repo.join("laptop/computer.nami"), "in a repo it keeps its name");
        assert!(repo.join("laptop/computer.nami").is_file() && !repo.join("laptop/system.nami").exists());
        std::fs::write(d.join("computer.nami"), "packages: [git]\nhostname: pc\n").unwrap();
        assert_eq!(for_writing(&d.join("system.nami")), d.join("system.nami"));
        assert_eq!(std::fs::read_to_string(d.join("system.nami")).unwrap(), "packages: [git]\nhostname: pc\n");
        assert_eq!(std::fs::read_link(d.join("computer.nami")).unwrap(), Path::new("system.nami"));
        assert_eq!(for_writing(&d.join("computer.nami")), d.join("system.nami"));
        assert_eq!(for_writing(&d.join("new.nami")), d.join("new.nami"), "a new file: the new name");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tray_variables_are_read_and_nami_ones_win() {
        let vars = [("TRAY_ROOT", "/old"), ("NAMI_ROOT", "/new"), ("TRAY_CHANNEL", "x"), ("PATH", "/bin"), ("TRAY_", "")];
        let got = from_old(vars.iter().map(|(k, v)| (k.into(), v.into())));
        assert_eq!(got, [("NAMI_CHANNEL".to_string(), "x".into()), ("NAMI_".to_string(), "".into())]);
    }

    #[test]
    fn a_change_under_the_new_key_renames_the_old_one() {
        let path = |p: &str| p.split('.').map(String::from).collect::<Vec<_>>();
        let text = "packages: [jq]\ntrayos:\n  dock: { on: false }\n";
        assert_eq!(keys_in_text(text, &path("namios.accent")), "packages: [jq]\nnamios:\n  dock: { on: false }\n");
        assert_eq!(keys_in_text(text, &path("packages")), text);
        let both = "trayos: { a: 1 }\nnamios: { b: 2 }";
        assert_eq!(keys_in_text(both, &path("namios.c")), both);
    }

    #[test]
    fn trays_links_are_namis() {
        let want = Path::new("/nix/var/nami/profiles/per-user/ada/profile/.home/.config/nami/env.sh");
        assert!(same_place(Path::new("/nix/var/tray/profiles/per-user/ada/profile/.home/.config/tray/env.sh"), want));
        assert!(!same_place(Path::new("/nix/var/tray/profiles/per-user/bob/profile/.home/.config/tray/env.sh"), want));
        assert_eq!(nami_place(".config/tray/env.sh"), ".config/nami/env.sh");
        assert_eq!(nami_place(".config/ghostty/config"), ".config/ghostty/config");
        let top = Path::new("/nami/profiles/per-user/ada/profile/.home/.config/nami/env.sh");
        assert!(same_place(Path::new("/nix/var/nami/profiles/per-user/ada/profile/.home/.config/nami/env.sh"), top));
        assert!(same_place(Path::new("/nix/var/tray/profiles/per-user/ada/profile/.home/.config/tray/env.sh"), top));
        assert!(same_place(top, want), "and where it stayed in /nix/var/nami");
        assert!(!same_place(Path::new("/nix/var/nami/profiles/per-user/bob/profile/.home/.config/nami/env.sh"), top));
    }

    #[test]
    fn files_at_trays_places_are_at_namis() {
        let mut v: serde_yaml::Value = serde_yaml::from_str("files:\n  /etc/tray-backup.conf: { to: disk:B }\n  /run/tray/secrets/backup-password: x\n  /etc/hosts: y\n").unwrap();
        keys(&mut v);
        assert_eq!(v["files"]["/etc/nami-backup.conf"]["to"], serde_yaml::Value::from("disk:B"));
        assert_eq!(v["files"]["/run/nami/secrets/backup-password"], serde_yaml::Value::from("x"));
        assert!(v["files"].get("/etc/tray-backup.conf").is_none() && v["files"]["/etc/hosts"] == serde_yaml::Value::from("y"));
        let path = ["files".to_string(), "/etc/nami-backup.conf".to_string()];
        assert_eq!(keys_in_text("files:\n  /etc/tray-backup.conf:\n    to: x\n", &path), "files:\n  /etc/nami-backup.conf:\n    to: x\n");
    }

    #[test]
    fn old_packages_are_the_new_ones() {
        assert_eq!(package("trayos"), Some("namios"));
        assert_eq!(package("tray-gui"), Some("nami-gui"));
        assert_eq!(package("trayos-look"), Some("namios-shell"));
        assert_eq!(package("firefox"), None);
        assert!(PACKAGES.iter().all(|(o, n)| crate::oldnames::package(o) == Some(n)));
    }

    #[test]
    fn a_computer_listing_trays_packages_gets_namis() {
        let d = tmp("packages");
        for p in ["namios", "trayos", "nami-gui", "htop"] {
            std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
        }
        std::fs::write(d.join("packages/namios/package.nami"), "packages: [niri]\n").unwrap();
        std::fs::write(d.join("packages/trayos/package.tray"), "packages: [niri]\n").unwrap();
        std::fs::write(d.join("packages/nami-gui/package.nami"), "packages: []\n").unwrap();
        std::fs::write(d.join("packages/htop/package.tray"), "packages: [htop]\n").unwrap();
        std::fs::create_dir_all(d.join("pc")).unwrap();
        let mut v: serde_yaml::Value = serde_yaml::from_str("packages: [trayos, tray-gui, htop, firefox]\n").unwrap();
        crate::config::resolve_names(&mut v, &d.join("pc"));
        let got: Vec<&str> = v["packages"].as_sequence().unwrap().iter().filter_map(|p| p.as_str()).collect();
        assert_eq!(got, ["../packages/namios", "../packages/nami-gui", "../packages/htop", "firefox"], "tray's left behind folder isn't used; a package.tray still is");
        std::fs::write(d.join("pc/computer.tray"), "hostname: pc\npackages: [htop]\n").unwrap();
        let file = find_in(&d.join("pc"), "system.nami");
        assert_eq!(file, d.join("pc/computer.tray"));
        let c = crate::config::load(&file).unwrap();
        assert!(c.packages.iter().any(|p| p == "htop"), "{:?}", c.packages);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_old_key_is_read_and_the_new_wins() {
        let mut v: serde_yaml::Value = serde_yaml::from_str("trayos: { dock: { on: false } }\n").unwrap();
        keys(&mut v);
        assert!(v.get("trayos").is_none() && v["namios"]["dock"]["on"] == serde_yaml::Value::Bool(false));
        let mut v: serde_yaml::Value = serde_yaml::from_str("trayos: { a: 1, b: { c: 3, d: 4 } }\nnamios: { a: 2, b: { c: 5 } }\n").unwrap();
        keys(&mut v);
        assert_eq!(v["namios"]["a"], serde_yaml::Value::from(2));
        assert_eq!(v["namios"]["b"]["c"], serde_yaml::Value::from(5));
        assert_eq!(v["namios"]["b"]["d"], serde_yaml::Value::from(4), "what only tray's has is kept");
    }
}
