//! Sorting a computer's folder into the layout (layout.rs), once, as root: from `nami` (the
//! migration as it starts, migrate.rs) and whenever root's nami opens the store.
//!
//! Each step is atomic, so a crash or power cut anywhere leaves something [`settle`] finishes
//! the next time, and every old place keeps working throughout:
//!   - a file: hard-linked to its new place, then the old name replaced by a link (one rename),
//!     so it's never missing and its open handles (the lock's) stay the same file;
//!   - a folder: swapped with a link made at its new place (renameat2's RENAME_EXCHANGE), so
//!     the old name always reaches it;
//!   - a cache: moved, a link left too (an older nami makes and reads it there).
//! state/layout is written last, once all that's kept is in place: until then nami reads the
//! old places, which reach the new ones.
//!
//! An older nami run since (an older namiOS generation, a downgrade) writes files by renaming
//! over them, which puts a real file where a link was: the newer of the two is kept, and the
//! link made again. A cache it makes again at the top replaces the one in cache/ (it's newer).

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::{real_dir, MARK};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// Kept: moved, and a link left at the old place.
    Kept,
    /// Kept, namiOS's: only where os/ is.
    KeptOs,
    /// A cache: moved, a link left too (layout.rs' old_names).
    Cache,
    /// Work of the moment, maybe in use by an older nami that doesn't lock the store (its
    /// self-update runs a release's setup.sh from there): never moved; gone once it's empty.
    Temp,
}
use Kind::*;

/// Old place (at the top of nami's folder) -> new place. The lock first: it's held throughout.
const ITEMS: &[(&str, &str, Kind)] = &[
    ("lock", "state/lock", Kept),
    ("db", "state/db", Kept),
    ("built", "state/built", Kept),
    ("index.json", "state/catalog/index.json", Kept),
    ("index.idx", "state/catalog/index.idx", Kept),
    ("index.idx-tie", "state/catalog/index.idx-tie", Kept),
    ("index-source", "state/catalog/index-source", Kept),
    ("index-resolved", "state/catalog/index-resolved", Kept),
    ("index-unsigned-ok", "state/catalog/index-unsigned-ok", Kept),
    ("versions-source", "state/catalog/versions-source", Kept),
    ("drvs-source", "state/catalog/drvs-source", Kept),
    ("icons-source", "state/catalog/icons-source", Kept),
    ("catalog-seen.json", "state/catalog/catalog-seen.json", Kept),
    // An offline installer's catalog (packaging/setup.sh), which index-source names.
    ("catalog", "state/catalog/offline", Kept),
    ("units.json", "state/units.json", Kept),
    ("etc-files.json", "state/etc-files.json", Kept),
    ("updated", "state/updated", Kept),
    ("test-computer", "state/test-computer", Kept),
    ("nixos-mirror", "state/nixos-mirror", Kept),
    // The computer's key: secrets/ was its folder alone, so secrets becomes a link to keys/.
    ("secrets", "keys", Kept),
    ("catalog-keys.json", "keys/catalog-keys.json", Kept),
    ("release-keys", "keys/release-keys", Kept),
    ("caches.json", "keys/caches.json", Kept),
    ("catalog-caches.json", "keys/catalog-caches.json", Kept),
    ("secure-boot", "os/secure-boot", KeptOs),
    ("sources", "cache/sources", Cache),
    ("drvs", "cache/drvs", Cache),
    ("menus", "cache/menus", Cache),
    ("versions", "cache/versions", Cache),
    ("icons", "cache/icons", Cache),
    ("icons.new", "cache/icons.new", Cache),
    ("layers", "cache/layers", Cache),
    ("builds", "cache/builds", Cache),
    ("logs", "cache/logs", Cache),
    ("catalogs", "cache/catalogs", Cache),
    ("plates", "cache/plates", Cache),
    ("remote", "cache/remote", Cache),
    ("run-once", "cache/run-once", Cache),
    ("bundle-projects", "cache/bundle-projects", Cache),
    ("staging", "cache/staging", Cache),
    ("self-update", "cache/self-update", Temp),
    ("programs.tsv", "cache/programs.tsv", Cache),
    ("programs.refreshing", "cache/programs.refreshing", Cache),
    ("casks", "cache/homebrew", Cache),
];

/// The old names a sorted folder keeps as links, whether it was moved or made sorted (by an
/// image, an installer): (old, new, the new a folder to make). What's kept, and the caches an
/// older nami makes and reads there too, so any nami, older ones included, reads the folder.
/// (An offline installer's catalog and the Secure Boot key are linked only when they're there;
/// work of the moment never.)
pub fn old_names() -> Vec<(&'static str, &'static str, bool)> {
    const DIRS: &[&str] = &["db", "built", "secrets", "sources", "drvs", "menus", "versions", "icons", "layers", "builds", "logs", "catalogs", "plates", "remote", "run-once", "bundle-projects", "staging", "casks"];
    const WHEN_THERE: &[&str] = &["catalog", "secure-boot", "icons.new", "programs.refreshing"];
    ITEMS
        .iter()
        .filter(|(old, _, kind)| *kind != Temp && !WHEN_THERE.contains(old) && !HARD.contains(old) && (*old != "casks" || crate::index::MAC))
        .map(|(old, new, _)| (*old, *new, DIRS.contains(old)))
        .collect()
}

/// Linked only when what they name is there.
const LINKED_WHEN_THERE: &[(&str, &str)] = &[("catalog", "state/catalog/offline"), ("secure-boot", "os/secure-boot")];

/// Compressed firmware remembered loose at the top, or in os/: into firmware/ (layout.rs).
const FIRMWARE: &str = "firmware-v2-";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// Old place -> new place, for what moved this time.
    pub moved: Vec<(String, String)>,
    /// What couldn't move, and why: it stays where it was, and works there.
    pub left: Vec<String>,
    /// Another nami held the lock: nothing was done; next time.
    pub busy: bool,
}

fn empty(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none())
}

fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

fn is_link(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
}

/// Nothing to do: sorted, no real file or folder at an old place, no stray firmware.
fn settled(var: &Path) -> bool {
    if !super::moved(var) {
        return false;
    }
    let Ok(top) = std::fs::read_dir(var) else { return true };
    let top: Vec<std::fs::DirEntry> = top.flatten().collect();
    let has = |n: &str| top.iter().any(|e| e.file_name() == n);
    // Every old name a link, and the folders the links name there.
    if old_names().iter().any(|(old, new, dir)| !has(old) || (*dir && !real_dir(&var.join(new)))) {
        return false;
    }
    if LINKED_WHEN_THERE.iter().any(|(old, new)| !has(old) && there(&var.join(new))) {
        return false;
    }
    let one_file = |a: &Path, b: &Path| matches!((a.symlink_metadata(), b.symlink_metadata()), (Ok(x), Ok(y)) if x.is_file() && x.ino() == y.ino() && x.dev() == y.dev());
    if ITEMS.iter().filter(|(o, _, _)| HARD.contains(o)).any(|(old, new, _)| there(&var.join(new)) && !one_file(&var.join(old), &var.join(new))) {
        return false;
    }
    for e in top {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(FIRMWARE) {
            return false;
        }
        let Some((_, _, kind)) = ITEMS.iter().find(|(old, _, _)| *old == name) else { continue };
        let stray = match kind {
            KeptOs => real_dir(&var.join("os")),
            Temp => empty(&e.path()),
            _ => true,
        };
        if e.file_type().is_ok_and(|t| !t.is_symlink()) && stray {
            return false;
        }
    }
    !std::fs::read_dir(var.join("os")).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with(FIRMWARE))
}

/// Sort `var`, nami's folder, into the layout; then keep it sorted. Quick when there's nothing
/// to do (a read of the folder). Only as root on a real computer: the caller sees to that.
pub fn settle(var: &Path) -> std::io::Result<Settled> {
    let mut s = Settled::default();
    if !real_dir(var) || settled(var) {
        return Ok(s);
    }
    // The lock: the old one if it's there (it moves while held, staying the same file), else
    // a new one at its new place, with the old name a link to it.
    std::fs::create_dir_all(var.join("state"))?;
    let old_lock = var.join("lock");
    if !there(&old_lock) {
        std::fs::OpenOptions::new().create(true).append(true).open(var.join("state/lock"))?;
        let _ = std::os::unix::fs::symlink("state/lock", &old_lock);
    }
    let lock = std::fs::OpenOptions::new().create(true).append(true).open(&old_lock)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            s.busy = true;
            return Ok(s);
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    for d in ["state/catalog", "keys", "cache"] {
        std::fs::create_dir_all(var.join(d))?;
    }
    let namios = real_dir(&var.join("os"));
    let mut kept_all = true;
    for (old, new, kind) in ITEMS {
        if *kind == KeptOs && !namios {
            continue;
        }
        let (from, to) = (var.join(old), var.join(new));
        let done = match kind {
            Kept | KeptOs => keep(&from, &to, new),
            Cache => cache(&from, &to),
            Temp => Ok(real_dir(&from) && empty(&from) && std::fs::remove_dir(&from).is_ok()).map(|_| false),
        };
        match done {
            Ok(true) => s.moved.push((old.to_string(), new.to_string())),
            Ok(false) => {}
            Err(e) => {
                s.left.push(format!("{old}: {e}"));
                kept_all &= matches!(kind, Cache | Temp);
            }
        }
    }
    // The old names as links, the same on every sorted folder.
    for (old, new, dir) in old_names() {
        let (at, to) = (var.join(old), var.join(new));
        let made = (|| {
            if dir && !there(&to) {
                std::fs::create_dir_all(&to)?;
            }
            if !there(&at) {
                std::os::unix::fs::symlink(new, &at)?;
            }
            Ok::<_, std::io::Error>(())
        })();
        if let Err(e) = made {
            s.left.push(format!("{old}: {e}"));
        }
    }
    for (old, new, _) in ITEMS.iter().filter(|(o, _, _)| HARD.contains(o)) {
        let (at, to) = (var.join(old), var.join(new));
        if !there(&at) && to.is_file() {
            if let Err(e) = hard_link_at(&to, &at) {
                s.left.push(format!("{old}: {e}"));
            }
        }
    }
    for (old, new) in LINKED_WHEN_THERE {
        let (at, to) = (var.join(old), var.join(new));
        if !there(&at) && there(&to) {
            if let Err(e) = std::os::unix::fs::symlink(new, &at) {
                s.left.push(format!("{old}: {e}"));
            }
        }
    }
    // Compressed firmware: one place, os/firmware (cache/firmware off namiOS).
    let into = var.join(if namios { "os/firmware" } else { "cache/firmware" });
    for dir in [var.to_path_buf(), var.join("os")] {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            if !name.to_string_lossy().starts_with(FIRMWARE) || !e.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            std::fs::create_dir_all(&into)?;
            let dest = into.join(&name);
            // The same memo twice (the top's copy is for images): either is right.
            let r = if there(&dest) { std::fs::remove_file(e.path()) } else { std::fs::rename(e.path(), &dest) };
            match r {
                Ok(()) => s.moved.push((e.path().strip_prefix(var).unwrap_or(&e.path()).display().to_string(), dest.strip_prefix(var).unwrap_or(&dest).display().to_string())),
                Err(e) => s.left.push(format!("{}: {e}", name.to_string_lossy())),
            }
        }
    }
    if kept_all && !there(&var.join(MARK)) {
        crate::store::write_atomic(&var.join(MARK), b"1\n").map_err(std::io::Error::other)?;
    }
    drop(lock);
    Ok(s)
}

/// What's kept: `from` to `to`, a link to it left at `from` (`rel`, from nami's folder). True
/// when something moved.
fn keep(from: &Path, to: &Path, rel: &str) -> std::io::Result<bool> {
    let Ok(meta) = from.symlink_metadata() else { return Ok(false) };
    let hard = HARD.iter().any(|h| from.file_name().is_some_and(|n| n == *h));
    if meta.file_type().is_symlink() {
        // Ours, made before such a file's old name was a hard link: one now. Else, or
        // someone else's: as it is.
        if hard && std::fs::read_link(from).is_ok_and(|t| t == Path::new(rel)) && to.is_file() {
            hard_link_at(to, from)?;
            return Ok(true);
        }
        return Ok(false);
    }
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    if meta.is_dir() {
        if !there(to) {
            return swap_in(from, to, rel).map(|_| true);
        }
        merge(from, to)?;
        // Emptied: the folder becomes the link.
        return to_link(from, rel).map(|_| true);
    }
    match to.symlink_metadata() {
        Err(_) => {
            // The same file under both names, then the old name a link: never missing.
            if std::fs::hard_link(from, to).is_err() {
                std::fs::copy(from, to)?;
            }
        }
        // Halfway (both names, one file) or an older nami's newer copy: the newer is kept.
        Ok(m) if m.ino() == meta.ino() && m.dev() == meta.dev() => {
            if hard {
                // Its old name is that same file, as it should be.
                return Ok(false);
            }
        }
        Ok(m) if newer(&meta, &m) => std::fs::rename(from, to)?,
        Ok(_) => {}
    }
    if hard {
        hard_link_at(to, from)?;
    } else {
        crate::migrate::link(Path::new(rel), from)?;
    }
    Ok(true)
}

/// Files whose old name is a hard link, not a symbolic one: an older nami takes them only as a
/// plain file of root's (catalog.rs' release keys, which a link could point anywhere).
const HARD: &[&str] = &["release-keys"];

/// `at` made the same file as `file`, in one rename.
fn hard_link_at(file: &Path, at: &Path) -> std::io::Result<()> {
    let same = |a: &Path| matches!((a.symlink_metadata(), file.symlink_metadata()), (Ok(x), Ok(y)) if x.ino() == y.ino() && x.dev() == y.dev());
    if same(at) {
        return Ok(());
    }
    let tmp = at.with_file_name(format!(".{}.nami-link", at.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_file(&tmp);
    std::fs::hard_link(file, &tmp)?;
    let done = std::fs::rename(&tmp, at);
    // (A rename between two names of one file does nothing: the spare name goes.)
    let _ = std::fs::remove_file(&tmp);
    done
}

fn newer(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    (a.mtime(), a.mtime_nsec()) > (b.mtime(), b.mtime_nsec())
}

/// A folder swapped with a link to its new place: the old name reaches it all along.
fn swap_in(from: &Path, to: &Path, rel: &str) -> std::io::Result<()> {
    std::os::unix::fs::symlink(rel, to)?;
    match crate::migrate::exchange(from, to) {
        Ok(()) => Ok(()),
        // No swap here: moved, then linked, a moment without it.
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS)) => {
            std::fs::remove_file(to)?;
            std::fs::rename(from, to)?;
            std::os::unix::fs::symlink(rel, from)
        }
        Err(e) => {
            let _ = std::fs::remove_file(to);
            Err(e)
        }
    }
}

/// An emptied folder replaced by a link, in one swap.
fn to_link(dir: &Path, rel: &str) -> std::io::Result<()> {
    let tmp = dir.with_file_name(format!(".{}.nami-link", dir.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(rel, &tmp)?;
    match crate::migrate::exchange(dir, &tmp) {
        Ok(()) => std::fs::remove_dir(&tmp),
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS)) => {
            std::fs::remove_dir(dir)?;
            std::fs::rename(&tmp, dir)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// What's in `from` goes into `to`: what only it has, and its files newer than `to`'s.
fn merge(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dest) = (e.path(), to.join(e.file_name()));
        let (Ok(sm), dm) = (src.symlink_metadata(), dest.symlink_metadata()) else { continue };
        match dm {
            Err(_) => std::fs::rename(&src, &dest)?,
            Ok(dm) if sm.is_dir() && dm.is_dir() && !dm.file_type().is_symlink() => {
                merge(&src, &dest)?;
                std::fs::remove_dir(&src)?;
            }
            Ok(dm) if !sm.is_dir() && !dm.is_dir() && newer(&sm, &dm) => std::fs::rename(&src, &dest)?,
            Ok(_) => crate::store::remove_tree(&src).map_err(std::io::Error::other)?,
        }
    }
    Ok(())
}

/// A cache: moved; one made again at the old place since is the newer, so it replaces it.
fn cache(from: &Path, to: &Path) -> std::io::Result<bool> {
    if !there(from) || is_link(from) {
        return Ok(false);
    }
    if there(to) {
        crate::store::remove_tree(to).map_err(std::io::Error::other)?;
    }
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::rename(from, to)?;
    Ok(true)
}

/// A Mac's records outside nami's folder, of the computer's: the installer packages' files
/// (casks) into backends/homebrew/, the list of fonts nami put in /Library/Fonts into state/.
/// A link at the old place, named as the computer names nami's folder. `root` is the Mac's `/`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn mac_records(root: &Path, var: &Path) -> std::io::Result<Vec<(String, String)>> {
    let support = root.join("Library/Application Support/nami");
    let seen = Path::new("/").join(var.strip_prefix(root).unwrap_or(var));
    let mut out = Vec::new();
    for (old, new) in [("pkgs.json", "backends/homebrew/pkgs.json"), ("fonts", "state/fonts")] {
        let (from, to) = (support.join(old), var.join(new));
        let Ok(meta) = from.symlink_metadata() else { continue };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        std::fs::create_dir_all(to.parent().unwrap())?;
        if !there(&to) || to.symlink_metadata().is_ok_and(|m| newer(&meta, &m)) {
            // Another volume, maybe (/nix one of its own): copied, then put in place.
            let tmp = to.with_file_name(format!(".{old}.nami-new"));
            std::fs::copy(&from, &tmp)?;
            std::fs::rename(&tmp, &to)?;
        }
        crate::migrate::link(&seen.join(new), &from)?;
        out.push((from.display().to_string(), to.display().to_string()));
    }
    Ok(out)
}
