//! The store, read-only for everyone but nami. `nami store-lock` (nami-store.service, as the
//! computer starts) mounts /nix/store over itself read-only; root's nami, and the daemon, take a
//! mount namespace of their own and make it writable there ([`write`]). So a program nami has put
//! there stays what it was checked to be, whoever's root changes things.
//!
//! What nami mounts besides (a system's own, as it's switched to) still reaches the computer: `/`
//! is shared, and only this one mount's flag differs. Where there's Nix, the store is its to look
//! after; without systemd, or where nami may not mount (most containers), it stays as it was.

use std::ffi::CString;
use std::io;
use std::path::Path;

use anyhow::{Context, Result};

/// Whether `at` is a mount of its own, and read-only there: from /proc/self/mountinfo (the last
/// line for a place is the one on top). None: it's no mount.
fn read_only(mountinfo: &str, at: &str) -> Option<bool> {
    mountinfo.lines().rev().find_map(|l| {
        let f: Vec<&str> = l.split(' ').collect();
        (f.get(4) == Some(&at)).then(|| f.get(5).is_some_and(|o| o.split(',').any(|o| o == "ro")))
    })
}

fn state(store: &Path) -> Option<bool> {
    let at = store.canonicalize().ok()?;
    read_only(&std::fs::read_to_string("/proc/self/mountinfo").ok()?, at.to_str()?)
}

pub fn is_locked(store: &Path) -> bool {
    state(store) == Some(true)
}

#[cfg(target_os = "linux")]
fn mount(from: Option<&Path>, at: &Path, flags: libc::c_ulong) -> io::Result<()> {
    let c = |p: &Path| CString::new(p.as_os_str().as_encoded_bytes()).map_err(io::Error::other);
    let (from, at) = (from.map(c).transpose()?, c(at)?);
    // SAFETY: C paths that outlive the call; no filesystem type or data, as a bind mount has none.
    let r = unsafe { libc::mount(from.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()), at.as_ptr(), std::ptr::null(), flags, std::ptr::null()) };
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// `nami store-lock`: the store read-only from now on, for this mount namespace and those under it.
#[cfg(target_os = "linux")]
pub fn lock(store: &Path) -> Result<()> {
    if is_locked(store) {
        return Ok(());
    }
    // (Over itself, once: a mount of its own is what has a flag of its own.)
    if state(store).is_none() {
        mount(Some(store), store, libc::MS_BIND).with_context(|| format!("mounting {} over itself", store.display()))?;
    }
    mount(None, store, libc::MS_REMOUNT | libc::MS_BIND | libc::MS_RDONLY).with_context(|| format!("making {} read-only", store.display()))
}

/// `nami store-lock --off`, for a repair: writable again until the computer starts next.
#[cfg(target_os = "linux")]
pub fn unlock(store: &Path) -> Result<()> {
    if !is_locked(store) {
        return Ok(());
    }
    mount(None, store, libc::MS_REMOUNT | libc::MS_BIND).with_context(|| format!("making {} writable", store.display()))
}

/// The store writable for this process and what it starts, and for no one else. Before any thread:
/// one started already would keep the computer's view of it.
#[cfg(target_os = "linux")]
pub fn write(store: &Path) -> Result<()> {
    if !is_locked(store) {
        return Ok(());
    }
    // SAFETY: takes no pointers; this process's own view of the mounts, a copy of the computer's.
    if unsafe { libc::unshare(libc::CLONE_NEWNS) } != 0 {
        return Err(io::Error::last_os_error()).context("a view of the store of nami's own (it's read-only for everyone else)");
    }
    mount(None, store, libc::MS_REMOUNT | libc::MS_BIND).with_context(|| format!("making {} writable for nami", store.display()))
}

#[cfg(not(target_os = "linux"))]
pub fn write(_: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mount_on_top_says() {
        let info = "21 1 0:1 / / rw,noatime shared:1 - ext4 /dev/a rw\n\
                    30 21 0:1 /nix/store /nix/store rw,noatime shared:1 - ext4 /dev/a rw\n";
        assert_eq!(read_only(info, "/nix/store"), Some(false));
        assert_eq!(read_only(&format!("{info}31 30 0:1 /nix/store /nix/store ro,noatime shared:1 - ext4 /dev/a rw\n"), "/nix/store"), Some(true));
        assert_eq!(read_only(info, "/nix"), None);
        // The filesystem's own flag, after the dash, isn't the mount's.
        assert_eq!(read_only("30 21 0:1 / /nix/store rw - ext4 /dev/a ro\n", "/nix/store"), Some(false));
    }
}
