//! Where things are in nami's own folder, sorted by what they are. nami's folder is
//! /nami, or /nix/var/nami where `/` can't hold it and on a Mac ([`crate::migrate::var_dir`]).
//! The store stays /nix/store, untouched.
//!
//! ```text
//! bin/            nami itself                      } addresses other things name (units, boot
//! profiles/       the computer's and each person's } entries, shells, links in homes): they
//! os/             namiOS only: system-N, firmware/, secure-boot/   never move
//! uninstall.sh
//! state/          what must be kept: db/, built/, catalog/, records, the lock
//! keys/           what's trusted, and the computer's secret keys
//! cache/          always safe to delete
//! backends/<n>/   a backend's records of the computer's (Homebrew's on a Mac)
//! ```
//! The daemon's socket is in /run/nami (a Mac's /var/run/nami).
//!
//! Before, everything was loose at the top. [`settle`] moves a computer's folder over once, as
//! root, and leaves a link at each old place ([`old_names`]: what's kept, and the caches), so an
//! older nami (or an older namiOS generation's programs) still finds it. A folder made sorted
//! (an image, an installer) has the same links. Until it's moved ([`moved`]: state/layout is
//! there), every path here is the old one, so a new nami works on a computer an older one set up.
//!
//! The links can go when no computer can start or run anything from before the move: no namiOS
//! generation made before it is left (they're cleaned up as updates come), and a few releases on,
//! so nobody self-updates from one that old. Until then [`settle`] keeps them.

use std::path::{Path, PathBuf};

/// state/layout: there once a computer's folder is sorted.
pub const MARK: &str = "state/layout";

/// What's kept: the folders a computer's folder is sorted into.
pub const STATE: &str = "state";
pub const CATALOG: &str = "state/catalog";
pub const KEYS: &str = "keys";
pub const CACHE: &str = "cache";
pub const OS: &str = "os";
pub const BACKENDS: &str = "backends";

pub const DAEMON_SOCKET: &str = "daemon.sock";

fn real_dir(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Sorted already: the paths here are the new ones. Remembered once true (it stays true).
pub fn moved(var: &Path) -> bool {
    static SEEN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    if SEEN.lock().unwrap().iter().any(|v| v == var) {
        return true;
    }
    let yes = var.join(MARK).symlink_metadata().is_ok_and(|m| m.is_file());
    if yes {
        SEEN.lock().unwrap().push(var.to_path_buf());
    }
    yes
}

/// `new` (under `var`) once moved, else `old`.
fn at(var: &Path, new: &str, old: &str) -> PathBuf {
    var.join(if moved(var) { new } else { old })
}

// ---------- state/ ----------

pub fn state(var: &Path) -> PathBuf {
    at(var, STATE, "")
}

/// A record per store path nami put there.
pub fn db(var: &Path) -> PathBuf {
    at(var, "state/db", "db")
}

/// Which recipe built which outputs (build.rs' BUILT_DIR).
pub fn built(var: &Path) -> PathBuf {
    at(var, "state/built", crate::build::BUILT_DIR)
}

/// The catalog in use and where it comes from: index.json (and index.idx beside it),
/// index-source, index-resolved, index-unsigned-ok, versions-source, drvs-source,
/// icons-source, catalog-seen.json.
pub fn catalog(var: &Path) -> PathBuf {
    at(var, CATALOG, "")
}

/// The store's lock, held by root's nami for its whole run and by the daemon per request.
pub fn lock(var: &Path) -> PathBuf {
    at(var, "state/lock", "lock")
}

/// System units nami wrote (services.rs).
pub fn units(var: &Path) -> PathBuf {
    state(var).join("units.json")
}

/// /etc files nami wrote (etc.rs).
pub fn etc_files(var: &Path) -> PathBuf {
    state(var).join("etc-files.json")
}

/// When the daily update last went well.
pub fn updated(var: &Path) -> PathBuf {
    state(var).join("updated")
}

/// Marks a computer we test on (site.rs).
pub fn test_mark(var: &Path) -> PathBuf {
    state(var).join(crate::site::TEST_MARK)
}

/// An admin's mirror of cache.nixos.org.
pub fn nixos_mirror(var: &Path) -> PathBuf {
    state(var).join("nixos-mirror")
}

// ---------- keys/ ----------

/// `nami push`'s signing keys: here before and after.
pub fn signing_keys(var: &Path) -> PathBuf {
    var.join(KEYS)
}

/// The computer's own key, which opens its secrets (secrets/age.key before).
pub fn computer_key(var: &Path) -> PathBuf {
    at(var, "keys/age.key", "secrets/age.key")
}

/// The keys catalogs (and nami's releases) must be signed by.
pub fn catalog_keys(var: &Path) -> PathBuf {
    at(var, "keys/catalog-keys.json", "catalog-keys.json")
}

pub fn release_keys(var: &Path) -> PathBuf {
    at(var, "keys/release-keys", crate::catalog::RELEASE_KEYS_FILE)
}

/// The binary caches root's `caches:` lists.
pub fn caches(var: &Path) -> PathBuf {
    at(var, "keys/caches.json", "caches.json")
}

/// The binary caches the signed catalog names.
pub fn catalog_caches(var: &Path) -> PathBuf {
    at(var, "keys/catalog-caches.json", crate::store::CATALOG_CACHES)
}

// ---------- cache/ ----------

/// Root's caches: sources, drvs, menus, versions, icons, layers, builds, logs, ...
pub fn cache(var: &Path) -> PathBuf {
    at(var, CACHE, "")
}

// ---------- os/ ----------

/// namiOS's systems. Its being there is what makes a computer namiOS (nami_os.rs), so
/// nothing else is ever put in it on another computer.
pub fn os(var: &Path) -> PathBuf {
    var.join(OS)
}

/// The computer's Secure Boot key and certificate (namiOS's).
pub fn secure_boot(var: &Path) -> PathBuf {
    at(var, "os/secure-boot", "secure-boot")
}

/// Compressed firmware, remembered (namiOS's system/firmware.rs): in os/ on namiOS, in the
/// cache on a computer that only makes namiOS's images.
pub fn firmware(var: &Path) -> PathBuf {
    if !moved(var) {
        return var.to_path_buf();
    }
    if real_dir(&os(var)) { var.join("os/firmware") } else { var.join("cache/firmware") }
}

// ---------- backends/ ----------

/// A backend's records of the computer's.
pub fn backend(var: &Path, name: &str) -> PathBuf {
    var.join(BACKENDS).join(name)
}

// ---------- the daemon ----------

/// Where nami's things of the moment are, gone at each start: /run/nami, a Mac's /var/run/nami.
pub fn run_dir(root: &Path) -> PathBuf {
    root.join(if crate::index::MAC { "var/run/nami" } else { "run/nami" })
}

/// The daemon's socket, where it listens now.
pub fn daemon_socket_at(root: &Path) -> PathBuf {
    run_dir(root).join(DAEMON_SOCKET)
}

/// Where it was: in nami's folder. A link to the new one while the daemon runs, for older
/// programs; or a socket of its own, from an older generation's daemon.
pub fn old_daemon_socket(root: &Path) -> PathBuf {
    crate::migrate::var_dir(root).join(DAEMON_SOCKET)
}

/// The socket to reach the daemon at: its own place, or the old one an older daemon listens at.
pub fn daemon_socket(root: &Path) -> PathBuf {
    let new = daemon_socket_at(root);
    if new.exists() {
        return new;
    }
    let old = old_daemon_socket(root);
    if old.exists() { old } else { new }
}

/// The old socket's place as a link to the new one, relative so it's right from any root.
pub fn link_old_socket(root: &Path) -> std::io::Result<()> {
    let var = crate::migrate::var_dir(root);
    let rel = var.strip_prefix(root).unwrap_or(Path::new("nami"));
    let up: PathBuf = rel.components().map(|_| "..").collect();
    let target = up.join(daemon_socket_at(Path::new("")));
    crate::migrate::link(&target, &var.join(DAEMON_SOCKET))
}

#[path = "layout_move.rs"]
mod moving;
pub use moving::{old_names, settle};
#[cfg(any(target_os = "macos", test))]
pub use moving::mac_records;

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
