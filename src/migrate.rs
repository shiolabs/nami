//! tray's places become nami's (docs/rename-migration.md). Each is renamed in place with one
//! atomic `rename(2)` and its old name left as a relative symlink, so an older tray, older
//! generations and tray's lines in shell files still find it. Where a rename can't be done
//! (a mount point), the new name is a symlink to the old one instead.
//!
//! Since 0.20 nami's own folder is `/nami` ([`to_top`], [`var_dir`]), moved from `/nix/var/nami`
//! the same way.

use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum Moved {
    Nothing,
    Renamed,
    /// The new name made a symlink to the old place, which couldn't be renamed.
    Linked,
    /// Both were there: what was only in the old one was moved in.
    Merged { left: Vec<String> },
}

fn real_dir(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Replace whatever symlink is at `at` in one step: a new one beside it, renamed over it.
pub(crate) fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    let tmp = at.with_file_name(format!(".{}.nami-link", at.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(target, &tmp)?;
    std::fs::rename(&tmp, at)
}

/// `parent/old` becomes `parent/new`, with `old -> new` left behind. `owner` is for root
/// moving someone's folder.
pub fn move_dir(parent: &Path, old: &str, new: &str, owner: Option<(u32, u32)>) -> std::io::Result<Moved> {
    let (from, to) = (parent.join(old), parent.join(new));
    if !real_dir(&from) {
        return Ok(Moved::Nothing);
    }
    let chown = |p: &Path| {
        if let Some((uid, gid)) = owner {
            let _ = std::os::unix::fs::lchown(p, Some(uid), Some(gid));
        }
    };
    if there(&to) {
        if !to.is_dir() {
            return Ok(Moved::Nothing);
        }
        // Both, as something made the new one first: what's only in the old one goes over;
        // what's in both stays, and so does the old one.
        let mut left = Vec::new();
        for e in std::fs::read_dir(&from)?.flatten() {
            let dest = to.join(e.file_name());
            if there(&dest) || std::fs::rename(e.path(), &dest).is_err() {
                left.push(e.file_name().to_string_lossy().into_owned());
            }
        }
        if left.is_empty() && std::fs::remove_dir(&from).is_ok() {
            link(Path::new(new), &from)?;
            chown(&from);
        }
        return Ok(Moved::Merged { left });
    }
    match std::fs::rename(&from, &to) {
        Ok(()) => {
            if let Err(e) = link(Path::new(new), &from) {
                // Never leave the old name missing: back where it was.
                let _ = std::fs::rename(&to, &from);
                return Err(e);
            }
            chown(&from);
            Ok(Moved::Renamed)
        }
        Err(_) => {
            link(Path::new(old), &to)?;
            chown(&to);
            Ok(Moved::Linked)
        }
    }
}

/// As root, on `/`, before nami's state is opened. Quick when done: a few `lstat`s.
pub fn computer(root: &Path) {
    if !crate::profile::is_root() || std::env::var_os("NAMI_NO_MIGRATE").is_some() {
        return;
    }
    if let Err(e) = computer_at(root) {
        eprintln!("warning: moving tray's files to nami's places: {e}");
    }
}

pub fn computer_at(root: &Path) -> std::io::Result<()> {
    let var = root.join("nix/var");
    let old_var = var.join("tray");
    if real_dir(&old_var) {
        // tray's lock, held while it moves; the open file stays the same.
        let lock = std::fs::File::create(old_var.join("lock")).ok();
        if let Some(l) = &lock {
            let _ = l.lock();
        }
        say(&old_var, &var.join("nami"), move_dir(&var, "tray", "nami", None)?);
    }
    match to_top(root) {
        Err(e) => eprintln!("warning: moving nami's folder to /nami: {e} (it stays in /{VAR}, and works there)"),
        Ok(Top::Nothing | Top::Linked) => {}
        Ok(Top::Moved) => eprintln!("nami: its folder is /nami now (/{VAR} still reaches it)"),
        Ok(Top::Merged { left }) if left.is_empty() => eprintln!("nami: moved what was in /{VAR} into /nami"),
        Ok(Top::Merged { left }) => eprintln!("nami: /{VAR} and /nami were both there; nami uses /nami. Still only in /{VAR}: {}", left.join(", ")),
    }
    binary(&var_dir(root).join("bin"))?;
    let lib = root.join("var/lib");
    // namiOS's record of the files it copied into /etc lives in /var/lib/tray, which can't
    // move as a whole (/nix may be mounted from there), so just this folder moves.
    let (old_state, new_state) = (lib.join("tray/etc"), lib.join("nami/etc"));
    if real_dir(&old_state) && !there(&new_state) {
        std::fs::create_dir_all(lib.join("nami"))?;
        std::fs::rename(&old_state, &new_state)?;
        std::os::unix::fs::symlink("../nami/etc", &old_state)?;
        say(&old_state, &new_state, Moved::Renamed);
    }
    for (old, new) in VAR_LIB {
        if real_dir(&lib.join(old)) {
            say(&lib.join(old), &lib.join(new), move_dir(&lib, old, new, None)?);
        }
    }
    // Other Linuxes: `nami` on PATH next to `tray`.
    let local = root.join("usr/local/bin");
    if there(&local.join("tray")) && !there(&local.join("nami")) {
        let _ = std::os::unix::fs::symlink(seen(root).join("bin/nami"), local.join("nami"));
    }
    etc(&root.join("etc"))?;
    system_file(&root.join("etc/nami"));
    sort(&var_dir(root));
    #[cfg(target_os = "macos")]
    match crate::layout::mac_records(root, &var_dir(root)) {
        Ok(moved) => moved.iter().for_each(|(o, n)| eprintln!("nami: {o} is now {n} (its old name still works)")),
        Err(e) => eprintln!("warning: moving nami's records of Homebrew's casks: {e}"),
    }
    Ok(())
}

/// nami's folder sorted into its layout (layout.rs), once; then kept so. Said the once it moves.
pub fn sort(var: &Path) {
    if std::env::var_os("NAMI_NO_MIGRATE").is_some() {
        return;
    }
    match crate::layout::settle(var) {
        Ok(s) => {
            if !s.moved.is_empty() && s.moved.iter().any(|(o, _)| o == "db" || o == "index.json") {
                eprintln!("nami: sorted its folder ({}): state/, keys/, cache/ (the old names still work)", var.display());
            }
            for l in &s.left {
                eprintln!("warning: sorting nami's folder: {l} (it stays where it was, and works there)");
            }
        }
        Err(e) => eprintln!("warning: sorting nami's folder {}: {e} (it stays unchanged and still works)", var.display()),
    }
}

/// The system's file is system.nami.yaml since 0.19: computer.nami or computer.tray is renamed to
/// it and the old name left as a link, for an older nami gone back to. In a git checkout it
/// keeps its name until it's renamed there. With both files, nami uses system.nami.yaml and moves nothing.
fn system_file(dir: &Path) {
    let new = dir.join(crate::config::SYSTEM_FILE);
    if there(&new) || !crate::oldnames::old_paths(&new).iter().any(|o| there(o)) {
        return;
    }
    let _ = crate::oldnames::for_writing(&new);
}

/// The folders in /var/lib that were tray's, and nami's names for them.
/// Not /var/lib/tray: an immutable distro's /nix is mounted from there.
pub const VAR_LIB: &[(&str, &str)] = &[
    ("trayos-backups", "namios-backups"),
    ("tray-backup", "nami-backup"),
    ("trayos", "namios"),
    ("trayos-greeter", "namios-greeter"),
    ("trayos-greeter-walls", "namios-greeter-walls"),
    ("trayos-greeter-look", "namios-greeter-look"),
];

/// The program is `nami`, and `tray` the same one. A `tray` that's a regular file was put
/// there by something that knows the old name; when it's newer than `nami`, keep it.
fn binary(bin: &Path) -> std::io::Result<()> {
    let (tray, nami) = (bin.join("tray"), bin.join("nami"));
    let file = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_file());
    if !file(&tray) {
        if !there(&tray) && file(&nami) {
            std::os::unix::fs::symlink("nami", &tray)?;
        }
        return Ok(());
    }
    let mtime = |p: &Path| p.symlink_metadata().and_then(|m| m.modified()).ok();
    if !file(&nami) || mtime(&tray) > mtime(&nami) {
        std::fs::rename(&tray, &nami)?;
    } else {
        std::fs::remove_file(&tray)?;
    }
    std::os::unix::fs::symlink("nami", &tray)
}

/// `/etc/tray`: a folder becomes `/etc/nami`; a symlink into namiOS's `/etc/tray-config`
/// gets `/etc/nami` pointing to the same place. Either way `/etc/tray -> nami`.
fn etc(etc: &Path) -> std::io::Result<()> {
    let (old, new) = (etc.join("tray"), etc.join("nami"));
    let Ok(meta) = old.symlink_metadata() else { return Ok(()) };
    if meta.is_symlink() {
        let target = std::fs::read_link(&old)?;
        if target == Path::new("nami") {
            return Ok(());
        }
        if !there(&new) {
            std::os::unix::fs::symlink(&target, &new)?;
        }
        if new.is_dir() {
            link(Path::new("nami"), &old)?;
            say(&old, &new, Moved::Renamed);
        }
        return Ok(());
    }
    if meta.is_dir() {
        say(&old, &new, move_dir(etc, "tray", "nami", None)?);
    }
    Ok(())
}

fn say(old: &Path, new: &Path, m: Moved) {
    let (o, n) = (old.display(), new.display());
    match m {
        Moved::Nothing => {}
        Moved::Renamed | Moved::Linked => eprintln!("nami: {o} is now {n} (its old name still works)"),
        Moved::Merged { left } if left.is_empty() => eprintln!("nami: moved what was in {o} into {n}"),
        Moved::Merged { left } => eprintln!("nami: {o} and {n} were both there; nami uses {n}. Still only in {o}: {}", left.join(", ")),
    }
}

pub const HOME_DIRS: &[(&str, &str, &str)] = &[
    (".config", "tray", "nami"),
    (".local/state", "tray", "nami"),
    (".local/share", "tray", "nami"),
    (".cache", "tray", "nami"),
    (".cache", "tray-shelf", "nami-shelf"),
];

/// The person running nami, not as root: root's own home is done by [`home`].
pub fn person() {
    if std::env::var_os("NAMI_NO_MIGRATE").is_some() || std::env::var_os("NAMI_ROOT").is_some() {
        return;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute() && h != Path::new("/")) else { return };
    // Only a home that's theirs, not root's with sudo's HOME kept.
    use std::os::unix::fs::MetadataExt;
    let mine = std::fs::metadata(&home).is_ok_and(|m| m.uid() == unsafe { libc::geteuid() });
    if mine {
        home_of(&home, None);
    }
}

pub fn home_of(home: &Path, owner: Option<(u32, u32)>) {
    for (base, old, new) in HOME_DIRS {
        let parent = home.join(base);
        match move_dir(&parent, old, new, owner) {
            Ok(Moved::Nothing) => {}
            Ok(m) => say(&parent.join(old), &parent.join(new), m),
            Err(e) => eprintln!("warning: moving {} to {}: {e}", parent.join(old).display(), parent.join(new).display()),
        }
    }
}

/// A project's `.tray` is `.nami` now: renamed the first time nami looks. It's never in git.
pub fn project_state(project_dir: &Path) -> PathBuf {
    let (old, new) = (project_dir.join(".tray"), project_dir.join(".nami"));
    if real_dir(&old) && !there(&new) && old.join("..").is_dir() {
        let _ = std::fs::rename(&old, &new);
    }
    new
}

/// nami's own folder: `/nami`. Where `/` can't hold it (read-only as on Silverblue, or on
/// another file system than /nix, so wiped with an ephemeral root) it stays at [`VAR`].
pub const TOP: &str = "nami";
/// Where nami's folder was before 0.20: always reaches it, as the folder or a link to `/nami`.
/// The store stays /nix/store: cache.nixos.org's signed builds name it.
pub const VAR: &str = "nix/var/nami";
/// Relative, so it's the same from an initrd's /newroot: older namiOS boot entries name
/// /nix/var/nami/os/...
pub const TO_TOP: &str = "../../nami";
pub const TO_VAR: &str = "nix/var/nami";

/// nami's folder under `root`: `/nami`, or `/nix/var/nami` where it is, or tray's
/// `/nix/var/tray` while a non-root user can't move it yet. Nothing there: where [`make`] would make it.
pub fn var_dir(root: &Path) -> PathBuf {
    let (top, var) = (root.join(TOP), root.join(VAR));
    if is_top(root) {
        return top;
    }
    if there(&var) {
        return var;
    }
    let tray = root.join("nix/var/tray");
    if real_dir(&tray) {
        return tray;
    }
    if real_dir(&top) || top_possible(root) { top } else { var }
}

/// nami's folder as the computer at `root` names it, for units, launchers and scripts written onto it.
pub fn seen(root: &Path) -> PathBuf {
    Path::new("/").join(var_dir(root).strip_prefix(root).unwrap_or(Path::new(VAR)))
}

pub fn here() -> PathBuf {
    seen(Path::new("/"))
}

/// Is `root`'s `/nami` nami's? A real folder, with the old place a link to it, or nothing, or a
/// stray folder made meanwhile (nami's program is then at /nami: someone's own /nami hasn't got it).
fn is_top(root: &Path) -> bool {
    let (top, var) = (root.join(TOP), root.join(VAR));
    real_dir(&top) && (!real_dir(&var) || top.join("bin/nami").is_file())
}

/// Can `root` have nami's folder at its top? `/` writable and on /nix's file system, so it moves in
/// one step and an ephemeral `/` doesn't take it away.
fn top_possible(root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    if there(&root.join(TOP)) || !writable(root) {
        return false;
    }
    match (std::fs::metadata(root), std::fs::metadata(root.join("nix"))) {
        (Ok(r), Ok(n)) => r.dev() == n.dev(),
        // No /nix yet: it's made on `/`.
        (Ok(_), Err(_)) => true,
        _ => false,
    }
}

fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
    // SAFETY: a path, and the struct statvfs fills.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let ro = unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 || s.f_flag & libc::ST_RDONLY != 0;
    // SAFETY: a path.
    !ro && unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0
}

pub fn make(root: &Path) -> std::io::Result<PathBuf> {
    let dir = var_dir(root);
    if dir.is_dir() {
        return Ok(dir);
    }
    let var = root.join(VAR);
    if dir == root.join(TOP) {
        match std::fs::create_dir(&dir) {
            Ok(()) | Err(_) if dir.is_dir() => {}
            _ => {
                std::fs::create_dir_all(&var)?;
                return Ok(var);
            }
        }
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        if std::fs::create_dir_all(root.join("nix/var")).is_ok() && !there(&var) {
            let _ = std::os::unix::fs::symlink(TO_TOP, &var);
        }
        return Ok(dir);
    }
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Top {
    /// At the top already, nothing installed, or someone's own `/nami` there.
    Nothing,
    Moved,
    /// It can't be moved, being on another file system: `/nami` links to it.
    Linked,
    /// Moved before, and a folder made at the old place since: its contents moved in.
    Merged { left: Vec<String> },
}

/// `/nix/var/nami` becomes `/nami` once, as root, with the old place a relative link to it.
///
/// renameat2's RENAME_EXCHANGE swaps the folder with a link put at `/nami` first, so
/// `/nix/var/nami` is never missing even for a moment: a 0.19 daemon running all along keeps
/// its open files and socket. Two namis at once serialize on /nix/var's lock. A folder made
/// at the old place anyway is merged in.
pub fn to_top(root: &Path) -> std::io::Result<Top> {
    let (top, var) = (root.join(TOP), root.join(VAR));
    if is_top(root) {
        if real_dir(&var) {
            return merge_into(&var, &top);
        }
        if !there(&var) && root.join("nix/var").is_dir() {
            std::os::unix::fs::symlink(TO_TOP, &var)?;
        }
        return Ok(Top::Nothing);
    }
    if !real_dir(&var) {
        return Ok(Top::Nothing);
    }
    // At /nami: nothing, or a link of ours. Anything else is someone's own: it stays.
    let ours = |t: PathBuf| t == Path::new(TO_VAR) || t == Path::new(TO_TOP);
    if top.symlink_metadata().is_ok() && !std::fs::read_link(&top).is_ok_and(ours) {
        return Ok(Top::Nothing);
    }
    if !movable(root) {
        return Ok(link_up(root));
    }
    // One at a time; the lock is on /nix/var, which doesn't move.
    let lock = std::fs::File::open(root.join("nix/var"))?;
    lock.lock()?;
    if !real_dir(&var) || is_top(root) {
        return Ok(Top::Nothing);
    }
    let was_link = there(&top);
    if !was_link {
        // A link to itself until the swap: nothing used /nami before.
        std::os::unix::fs::symlink(TO_TOP, &top)?;
    }
    match exchange(&var, &top) {
        Ok(()) => {
            if was_link {
                // The swapped link pointed down: now at the old place, it points up.
                link(Path::new(TO_TOP), &var)?;
            }
            Ok(Top::Moved)
        }
        // No swap on this file system: rename, then link, with a moment without it.
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS)) => {
            std::fs::remove_file(&top)?;
            crate::oldnames::move_once(&var, &top)?;
            match std::os::unix::fs::symlink(TO_TOP, &var) {
                Ok(()) => Ok(Top::Moved),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => merge_into(&var, &top),
                Err(e) => Err(e),
            }
        }
        Err(_) => {
            link(Path::new(TO_VAR), &top)?;
            Ok(Top::Linked)
        }
    }
}

fn movable(root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    writable(root)
        && match (std::fs::metadata(root), std::fs::metadata(root.join(VAR))) {
            (Ok(r), Ok(v)) => r.dev() == v.dev(),
            _ => false,
        }
}

fn link_up(root: &Path) -> Top {
    let top = root.join(TOP);
    if std::fs::read_link(&top).is_ok_and(|t| t == Path::new(TO_VAR)) || !writable(root) {
        return Top::Nothing;
    }
    match link(Path::new(TO_VAR), &top) {
        Ok(()) => Top::Linked,
        Err(_) => Top::Nothing,
    }
}

pub(crate) fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let (a, b) = (std::ffi::CString::new(a.as_os_str().as_bytes())?, std::ffi::CString::new(b.as_os_str().as_bytes())?);
        const RENAME_EXCHANGE: libc::c_uint = 2;
        // SAFETY: two paths.
        let r = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), RENAME_EXCHANGE) };
        if r == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }
    // A Mac's APFS swap. Its own folder never moves, as its `/` is read-only: this is for tests.
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let (a, b) = (std::ffi::CString::new(a.as_os_str().as_bytes())?, std::ffi::CString::new(b.as_os_str().as_bytes())?);
        // SAFETY: two paths.
        let r = unsafe { libc::renameatx_np(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_SWAP) };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // No swap on this file system: report it as Linux does.
        Err(if e.raw_os_error() == Some(libc::ENOTSUP) { std::io::Error::from_raw_os_error(libc::ENOSYS) } else { e })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (a, b);
        Err(std::io::Error::from_raw_os_error(libc::ENOSYS))
    }
}

/// A stray folder at the old place merged into nami's: what's in both stays nami's. Emptied,
/// it becomes the link again.
fn merge_into(from: &Path, to: &Path) -> std::io::Result<Top> {
    let mut left = Vec::new();
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dest) = (e.path(), to.join(e.file_name()));
        if real_dir(&src) && real_dir(&dest) {
            // Both have db/: the stray one's entries go over one by one.
            if let Top::Merged { left: l } = merge_into(&src, &dest)?
                && !l.is_empty() {
                    left.push(e.file_name().to_string_lossy().into_owned());
                }
            continue;
        }
        if there(&dest) || crate::oldnames::move_once(&src, &dest).is_err() {
            // An empty file made in the moment (a lock): nothing's lost.
            if src.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == 0) && std::fs::remove_file(&src).is_ok() {
                continue;
            }
            left.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    if left.is_empty() && std::fs::remove_dir(from).is_ok() && from.ends_with(VAR) {
        link(Path::new(TO_TOP), from)?;
    }
    Ok(Top::Merged { left })
}

/// `nami migrate`: nami files under a name from before (`user.nami`, tray's `user.tray`,
/// `computer.nami`) get theirs, `.nami.yaml`, with the files they list by a path here (sets,
/// services, package folders' files): `git mv` where git keeps the file, else a plain rename;
/// never over a file that's there. Where another file lists one by its path, that line says
/// the new name; what's in a repo elsewhere (`github:...`) is left as it is. A folder is every
/// nami file in it. What was done, a line each.
pub fn rename_files(starts: &[PathBuf], root: &Path) -> Vec<String> {
    let mut walked = Walked::default();
    for s in starts {
        if real_dir(s) || s.is_dir() {
            for f in nami_files_in(s) {
                walked.walk(&f);
            }
        } else {
            walked.walk(&crate::oldnames::find(s));
        }
    }
    let mut said = Vec::new();
    let mut git: Option<Option<crate::machine::Git>> = None;
    // Old real path -> new real path.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for f in walked.files.clone() {
        match rename_one(&f, &mut git, root, &mut moved) {
            Ok(Some(line)) => said.push(line),
            Ok(None) => {}
            Err(e) => said.push(format!("couldn't rename {}: {e}", f.display())),
        }
    }
    // Each file's lines naming a renamed one by its path.
    let now = |p: &Path| moved.iter().find(|(o, _)| o == p).map(|(_, n)| n.clone());
    for (file, refs) in &walked.refs {
        let at = now(file).unwrap_or_else(|| file.clone());
        let Ok(text) = std::fs::read_to_string(&at) else { continue };
        let mut changed = text.clone();
        let mut lines = Vec::new();
        for (written, target) in refs {
            let Some(new) = now(target) else { continue };
            let Some(new_name) = new.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
            let Some(cut) = written.rfind('/') else { continue };
            let rewritten = format!("{}/{new_name}", &written[..cut]);
            let next = replace_path(&changed, written, &rewritten);
            if next != changed {
                changed = next;
                lines.push(format!("{written} -> {rewritten}"));
            }
        }
        if changed != text {
            match std::fs::write(&at, &changed) {
                Ok(()) => said.push(format!("changed {}: {}", at.display(), lines.join(", "))),
                Err(e) => said.push(format!("couldn't change {}: {e}", at.display())),
            }
        }
    }
    said
}

#[derive(Default)]
struct Walked {
    /// Each file as found (a link stays a link), in the order met.
    files: Vec<PathBuf>,
    seen: std::collections::HashSet<PathBuf>,
    /// Each file's real path, and the paths it lists as written with what they are.
    refs: Vec<(PathBuf, Vec<(String, PathBuf)>)>,
}

impl Walked {
    fn walk(&mut self, file: &Path) {
        let Ok(real) = std::fs::canonicalize(file) else { return };
        if !real.is_file() || !self.seen.insert(real.clone()) {
            return;
        }
        self.files.push(file.to_path_buf());
        let Ok(text) = std::fs::read_to_string(&real) else { return };
        let Ok(mut value) = serde_yaml::from_str::<serde_yaml::Value>(&text) else { return };
        let base = real.parent().unwrap_or(Path::new("/")).to_path_buf();
        crate::config::resolve_names(&mut value, &base);
        let mut refs = Vec::new();
        let mut next = Vec::new();
        for key in ["packages", "services"] {
            for entry in value.get(key).and_then(serde_yaml::Value::as_sequence).into_iter().flatten() {
                let written = match entry {
                    serde_yaml::Value::String(s) => s.clone(),
                    serde_yaml::Value::Mapping(m) if m.len() == 1 => m.keys().next().and_then(|k| k.as_str()).unwrap_or_default().to_string(),
                    _ => continue,
                };
                if !(written.starts_with("./") || written.starts_with("../") || written.starts_with('/')) {
                    continue;
                }
                let path = base.join(&written);
                if crate::oldnames::ends_with_extension(&written) {
                    let found = crate::oldnames::find(&path);
                    if let Ok(target) = std::fs::canonicalize(&found) {
                        // As it's written, when that's the name it has (else it's read already
                        // under another of its names, and the line can stay).
                        if found == path {
                            refs.push((written.clone(), target));
                        }
                        next.push(found);
                    }
                } else if path.is_dir() {
                    for name in [crate::build::RECIPE_FILE, "checks.nami.yaml"] {
                        let f = crate::oldnames::find(&path.join(name));
                        if f.is_file() {
                            next.push(f);
                        }
                    }
                }
            }
        }
        self.refs.push((real, refs));
        for f in next {
            self.walk(&f);
        }
    }
}

/// Every nami file in `dir`, but in git's, a project's state and build folders.
fn nami_files_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() && !matches!(name.as_str(), ".git" | ".nami" | "node_modules" | "target") {
            out.extend(nami_files_in(&path));
        } else if !kind.is_dir() && crate::oldnames::has_nami_extension(&path) && !name.contains(".flat.") {
            out.push(path);
        }
    }
    out
}

/// `text` with the path `old` as a whole (not the start of a longer one) said as `new`.
fn replace_path(text: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(old) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + old.len()..].chars().next();
        let path_char = |c: char| c.is_alphanumeric() || "._-/~".contains(c);
        let whole = !before.is_some_and(path_char) && !after.is_some_and(path_char);
        out.push_str(&rest[..at]);
        out.push_str(if whole { new } else { old });
        rest = &rest[at + old.len()..];
    }
    out.push_str(rest);
    out
}

/// One file, if its name is from before. A link: the file it points to (in a repo it's
/// that repo's), then the link, by its own name, pointing to it.
fn rename_one(file: &Path, git: &mut Option<Option<crate::machine::Git>>, root: &Path, moved: &mut Vec<(PathBuf, PathBuf)>) -> std::io::Result<Option<String>> {
    let linked = file.symlink_metadata()?.file_type().is_symlink();
    let real = std::fs::canonicalize(file)?;
    let mut said = Vec::new();
    let new_real = match new_path(&real) {
        Some(to) if there(&to) => {
            said.push(format!("{} and {} are both there: nami uses {} ({} can go)", real.display(), name_of(&to), name_of(&to), name_of(&real)));
            real.clone()
        }
        Some(to) => {
            let how = move_file(&real, &to, git, root)?;
            relink_siblings(&real, &to);
            moved.push((real.clone(), to.clone()));
            said.push(format!("renamed {} to {}{how}", real.display(), name_of(&to)));
            to
        }
        None => real.clone(),
    };
    if linked {
        let target = std::fs::read_link(file)?;
        let target = if new_real != real { target.with_file_name(name_of(&new_real)) } else { target };
        let at = new_path(file).filter(|to| !there(to)).unwrap_or_else(|| file.to_path_buf());
        if at != file || new_real != real {
            link(&target, &at)?;
            if at != file {
                std::fs::remove_file(file)?;
                said.push(format!("renamed the link {} to {}", file.display(), name_of(&at)));
            }
        }
    }
    Ok((!said.is_empty()).then(|| said.join("; ")))
}

/// Its name as nami writes it, when it has one from before.
fn new_path(p: &Path) -> Option<PathBuf> {
    let n = name_of(p);
    crate::oldnames::is_old(&n).then(|| crate::oldnames::new_file_name(&n)).flatten().map(|new| p.with_file_name(new))
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// With `git mv` where git keeps it (the change is the repo's to commit), else a rename that
/// never goes over a file. What's said after its line.
fn move_file(from: &Path, to: &Path, git: &mut Option<Option<crate::machine::Git>>, root: &Path) -> std::io::Result<String> {
    let dir = from.parent().unwrap_or(Path::new("/"));
    if crate::oldnames::in_git_repo(dir) {
        let g = git.get_or_insert_with(|| crate::machine::Git::get(root).ok());
        if let Some(g) = g.as_ref() {
            let kept = g.cmd(Some(dir)).args(["ls-files", "--error-unmatch", "--"]).arg(name_of(from)).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
            if kept {
                let out = g.cmd(Some(dir)).args(["mv", "--"]).arg(name_of(from)).arg(name_of(to)).output()?;
                if out.status.success() {
                    let top = g.cmd(Some(dir)).args(["rev-parse", "--show-toplevel"]).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
                    return Ok(format!(" (git mv: commit it in {})", if top.is_empty() { dir.display().to_string() } else { top }));
                }
                return Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()));
            }
        }
    }
    crate::oldnames::move_once(from, to)?;
    Ok(String::new())
}

/// Links beside it to its old name (computer.nami -> system.nami, left for an older nami) now
/// point to its new one.
fn relink_siblings(old: &Path, new: &Path) {
    let old_name = name_of(old);
    for other in crate::oldnames::old_paths(new) {
        if std::fs::read_link(&other).is_ok_and(|t| t == Path::new(&old_name)) {
            let _ = link(Path::new(&name_of(new)), &other);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-migrate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // As `pwd -P` and uninstall.sh see it: a Mac's temp_dir is under /var, a link to /private/var.
        std::fs::canonicalize(&d).unwrap()
    }

    /// Root's commands run side by side, each moving the system's file as it starts: it's moved
    /// once and never lost. Plain rename(2) let the second put the old link over the file.
    #[test]
    fn the_system_file_moves_once_with_namis_side_by_side() {
        for round in 0..100 {
            for tray_link in [false, true] {
                let r = tmp(&format!("side-by-side-{round}-{tray_link}"));
                let etc = r.join("etc/nami");
                std::fs::create_dir_all(&etc).unwrap();
                std::fs::write(etc.join("computer.nami"), "packages: [htop]\n").unwrap();
                // A computer from tray's days has its oldest name too, as a link.
                if tray_link {
                    std::os::unix::fs::symlink("computer.nami", etc.join("computer.tray")).unwrap();
                }
                let namis: Vec<_> = (0..4).map(|_| {
                    let etc = etc.clone();
                    std::thread::spawn(move || system_file(&etc))
                }).collect();
                for n in namis {
                    n.join().unwrap();
                }
                let file = etc.join("system.nami.yaml");
                assert!(file.symlink_metadata().unwrap().is_file(), "round {round}: system.nami.yaml is the file");
                assert_eq!(std::fs::read_to_string(&file).unwrap(), "packages: [htop]\n", "round {round}");
                assert_eq!(std::fs::read_link(etc.join("computer.nami")).unwrap(), Path::new("system.nami.yaml"));
                assert_eq!(std::fs::read_to_string(etc.join("computer.nami")).unwrap(), "packages: [htop]\n", "the old name reads it");
                let _ = std::fs::remove_dir_all(&r);
            }
        }
    }

    /// computer.nami becomes system.nami.yaml once, with its neighbours untouched; never with both
    /// or in a git checkout; a link is moved as a link.
    #[test]
    fn the_system_file_becomes_system_nami() {
        let r = tmp("system-file");
        let etc = r.join("etc/nami");
        std::fs::create_dir_all(&etc).unwrap();
        let text = "hostname: pc\npackages:\n  - htop\nusers:\n  ada: { admin: true }\n";
        std::fs::write(etc.join("computer.nami"), text).unwrap();
        std::fs::write(etc.join("nami.lock"), "{\"packages\": {}}").unwrap();
        std::fs::write(etc.join("computer.nami.before"), "packages: []\n").unwrap();
        system_file(&etc);
        assert_eq!(std::fs::read_to_string(etc.join("system.nami.yaml")).unwrap(), text);
        assert_eq!(std::fs::read_link(etc.join("computer.nami")).unwrap(), Path::new("system.nami.yaml"));
        assert_eq!(std::fs::read_to_string(etc.join("computer.nami")).unwrap(), text, "an older nami reads it by its old name");
        assert!(etc.join("nami.lock").is_file() && etc.join("computer.nami.before").is_file());
        assert_eq!(crate::config::system_file_in(&r), etc.join("system.nami.yaml"));
        system_file(&etc);
        assert_eq!(std::fs::read_to_string(etc.join("system.nami.yaml")).unwrap(), text);
        let t = r.join("tray");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("computer.tray"), text).unwrap();
        system_file(&t);
        assert_eq!(std::fs::read_to_string(t.join("system.nami.yaml")).unwrap(), text);
        let b = r.join("both");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("computer.nami"), "packages: [old]\n").unwrap();
        std::fs::write(b.join("system.nami.yaml"), "packages: [new]\n").unwrap();
        system_file(&b);
        assert_eq!(std::fs::read_to_string(b.join("computer.nami")).unwrap(), "packages: [old]\n");
        assert_eq!(crate::oldnames::find_in(&b, "system.nami.yaml"), b.join("system.nami.yaml"));
        let l = r.join("link");
        std::fs::create_dir_all(l.join("repo/pc")).unwrap();
        std::fs::write(l.join("repo/pc/computer.nami"), text).unwrap();
        std::fs::create_dir_all(l.join("etc")).unwrap();
        std::os::unix::fs::symlink("../repo/pc/computer.nami", l.join("etc/computer.nami")).unwrap();
        system_file(&l.join("etc"));
        assert_eq!(std::fs::read_link(l.join("etc/system.nami.yaml")).unwrap(), Path::new("../repo/pc/computer.nami"));
        assert_eq!(std::fs::read_to_string(l.join("etc/system.nami.yaml")).unwrap(), text);
        let g = r.join("git");
        std::fs::create_dir_all(g.join(".git")).unwrap();
        std::fs::create_dir_all(g.join("pc")).unwrap();
        std::fs::write(g.join("pc/computer.nami"), text).unwrap();
        std::os::unix::fs::symlink(g.join("pc"), r.join("etc-to-repo")).unwrap();
        system_file(&r.join("etc-to-repo"));
        assert!(!there(&g.join("pc/system.nami.yaml")) && g.join("pc/computer.nami").is_file());
        assert_eq!(crate::oldnames::find_in(&r.join("etc-to-repo"), "system.nami.yaml"), r.join("etc-to-repo/computer.nami"));
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn a_folder_moves_and_its_old_name_still_reaches_it() {
        let d = tmp("move");
        std::fs::create_dir_all(d.join("tray/profiles")).unwrap();
        std::os::unix::fs::symlink("/nix/store/abc-profile", d.join("tray/profiles/default-3-link")).unwrap();
        std::fs::write(d.join("tray/lock"), "").unwrap();
        assert_eq!(move_dir(&d, "tray", "nami", None).unwrap(), Moved::Renamed);
        assert!(real_dir(&d.join("nami")));
        assert_eq!(std::fs::read_link(d.join("tray")).unwrap(), Path::new("nami"), "relative: the same from an initrd's /sysroot");
        assert_eq!(std::fs::read_link(d.join("tray/profiles/default-3-link")).unwrap(), Path::new("/nix/store/abc-profile"));
        assert!(d.join("tray/lock").is_file());
        assert_eq!(move_dir(&d, "tray", "nami", None).unwrap(), Moved::Nothing);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn both_there_merges_what_isnt_in_both() {
        let d = tmp("merge");
        std::fs::create_dir_all(d.join("tray/profile")).unwrap();
        std::fs::write(d.join("tray/settings.json"), "old").unwrap();
        std::fs::create_dir_all(d.join("nami")).unwrap();
        std::fs::write(d.join("nami/settings.json"), "new").unwrap();
        assert_eq!(move_dir(&d, "tray", "nami", None).unwrap(), Moved::Merged { left: vec!["settings.json".into()] });
        assert!(d.join("nami/profile").is_dir() && real_dir(&d.join("tray")));
        assert_eq!(std::fs::read_to_string(d.join("nami/settings.json")).unwrap(), "new");
        std::fs::remove_file(d.join("tray/settings.json")).unwrap();
        assert_eq!(move_dir(&d, "tray", "nami", None).unwrap(), Moved::Merged { left: vec![] });
        assert_eq!(std::fs::read_link(d.join("tray")).unwrap(), Path::new("nami"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_computer_moves_its_var_bin_and_etc() {
        let r = tmp("computer");
        std::fs::create_dir_all(r.join("nix/var/tray/bin")).unwrap();
        std::fs::create_dir_all(r.join("nix/var/tray/os")).unwrap();
        std::os::unix::fs::symlink("/nix/store/x-system", r.join("nix/var/tray/os/system-142")).unwrap();
        std::fs::write(r.join("nix/var/tray/bin/tray"), "program").unwrap();
        std::fs::create_dir_all(r.join("var/lib/trayos-backups/ada/repo")).unwrap();
        std::fs::create_dir_all(r.join("var/lib/tray/etc/sudoers.d")).unwrap();
        std::fs::create_dir_all(r.join("var/lib/tray/nix/store")).unwrap();
        std::fs::create_dir_all(r.join("etc/tray-config/pc")).unwrap();
        std::fs::write(r.join("etc/tray-config/pc/computer.tray"), "hostname: pc\n").unwrap();
        std::os::unix::fs::symlink("tray-config/pc", r.join("etc/tray")).unwrap();
        std::fs::create_dir_all(r.join("usr/local/bin")).unwrap();
        std::os::unix::fs::symlink("/nix/var/tray/bin/tray", r.join("usr/local/bin/tray")).unwrap();
        computer_at(&r).unwrap();
        let var = r.join("nix/var");
        assert_eq!(std::fs::read_link(var.join("tray")).unwrap(), Path::new("nami"));
        assert_eq!(std::fs::read_to_string(var.join("nami/bin/nami")).unwrap(), "program");
        assert_eq!(std::fs::read_link(var.join("nami/bin/tray")).unwrap(), Path::new("nami"));
        assert_eq!(std::fs::read_to_string(var.join("tray/bin/tray")).unwrap(), "program", "the old path runs nami");
        assert!(var.join("tray/os/system-142").symlink_metadata().is_ok(), "old generations where they were");
        assert!(r.join("var/lib/namios-backups/ada/repo").is_dir() && r.join("var/lib/trayos-backups/ada/repo").is_dir());
        assert!(r.join("var/lib/nami/etc/sudoers.d").is_dir() && std::fs::read_link(r.join("var/lib/tray/etc")).unwrap() == Path::new("../nami/etc"), "the record of /etc's copies moves");
        assert!(real_dir(&r.join("var/lib/tray/nix/store")), "an immutable distro's /nix stays where it's mounted from");
        assert_eq!(std::fs::read_link(r.join("etc/nami")).unwrap(), Path::new("tray-config/pc"));
        assert_eq!(std::fs::read_link(r.join("etc/tray")).unwrap(), Path::new("nami"));
        assert!(r.join("etc/tray/computer.tray").is_file() && r.join("etc/nami/computer.tray").is_file());
        assert!(r.join("etc/tray-config/pc").is_dir(), "tray-config stays");
        assert_eq!(std::fs::read_link(r.join("usr/local/bin/nami")).unwrap(), Path::new("/nami/bin/nami"));
        assert!(real_dir(&r.join("nami/os")) && std::fs::read_link(var.join("nami")).unwrap() == Path::new(TO_TOP), "and at the top");
        computer_at(&r).unwrap();
        assert_eq!(std::fs::read_link(r.join("etc/tray")).unwrap(), Path::new("nami"));
        // An older updater puts a new program at the old name: it becomes nami.
        std::fs::remove_file(var.join("nami/bin/tray")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(var.join("nami/bin/tray"), "newer").unwrap();
        computer_at(&r).unwrap();
        assert_eq!(std::fs::read_to_string(var.join("nami/bin/nami")).unwrap(), "newer");
        assert_eq!(std::fs::read_link(var.join("nami/bin/tray")).unwrap(), Path::new("nami"));
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn an_etc_folder_is_renamed() {
        let r = tmp("etc");
        std::fs::create_dir_all(r.join("etc/tray")).unwrap();
        std::fs::write(r.join("etc/tray/computer.tray"), "packages: [jq]\n").unwrap();
        computer_at(&r).unwrap();
        assert!(real_dir(&r.join("etc/nami")) && r.join("etc/nami/computer.tray").is_file());
        assert_eq!(std::fs::read_link(r.join("etc/tray")).unwrap(), Path::new("nami"));
        assert!(!r.join("nix/var/nami").exists(), "no var to move: none made");
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn a_home_moves() {
        let h = tmp("home");
        std::fs::create_dir_all(h.join(".local/state/tray/profile")).unwrap();
        std::fs::create_dir_all(h.join(".config/tray")).unwrap();
        std::fs::write(h.join(".config/tray/env.sh"), "export A=b\n").unwrap();
        home_of(&h, None);
        for base in [".local/state", ".config"] {
            assert_eq!(std::fs::read_link(h.join(base).join("tray")).unwrap(), Path::new("nami"));
        }
        assert!(h.join(".config/tray/env.sh").is_file(), "what tray put in .bashrc still reads it");
        assert!(!h.join(".cache/nami").exists() && !h.join(".cache/tray").exists());
        let _ = std::fs::remove_dir_all(&h);
    }

    #[test]
    fn var_falls_back_to_trays_until_moved() {
        let r = tmp("var");
        assert_eq!(var_dir(&r), r.join("nami"), "a new computer's: at the top");
        std::fs::create_dir_all(r.join("nix/var/tray")).unwrap();
        assert_eq!(var_dir(&r), r.join("nix/var/tray"));
        computer_at(&r).unwrap();
        assert_eq!(var_dir(&r), r.join("nami"));
        let _ = std::fs::remove_dir_all(&r);
    }

    /// A computer with nami's folder in /nix/var/nami (0.19's): everything in it the same.
    fn installed(name: &str) -> PathBuf {
        let r = tmp(name);
        let var = r.join(VAR);
        for d in ["bin", "db", "os", "profiles/per-user/ada"] {
            std::fs::create_dir_all(var.join(d)).unwrap();
        }
        std::fs::write(var.join("bin/nami"), "program").unwrap();
        std::fs::write(var.join("db/abc-hello.json"), "{}").unwrap();
        std::fs::write(var.join("lock"), "").unwrap();
        std::os::unix::fs::symlink("/nix/store/x-system", var.join("os/system-7")).unwrap();
        std::os::unix::fs::symlink("nami", r.join("nix/var/tray")).unwrap();
        r
    }

    fn moved(r: &Path) {
        assert!(real_dir(&r.join("nami")), "the folder is at the top");
        assert_eq!(std::fs::read_link(r.join(VAR)).unwrap(), Path::new(TO_TOP), "the old place a relative link to it");
        assert_eq!(std::fs::read_to_string(r.join("nami/bin/nami")).unwrap(), "program");
        assert_eq!(std::fs::read_to_string(r.join(VAR).join("bin/nami")).unwrap(), "program", "the old place reaches it");
        assert_eq!(std::fs::read_to_string(r.join("nix/var/tray/bin/nami")).unwrap(), "program", "tray's name too");
        assert_eq!(std::fs::read_link(r.join("nami/os/system-7")).unwrap(), Path::new("/nix/store/x-system"));
        assert!(r.join("nami/db/abc-hello.json").is_file());
        assert_eq!(var_dir(r), r.join("nami"));
        assert_eq!(seen(r), Path::new("/nami"));
    }

    #[test]
    fn the_folder_moves_to_the_top_once() {
        let r = installed("top");
        assert_eq!(var_dir(&r), r.join(VAR), "where it is until it moves");
        assert_eq!(seen(&r), Path::new("/nix/var/nami"));
        // A file open in it (a daemon's) is the same file after.
        let open = std::fs::File::open(r.join(VAR).join("db/abc-hello.json")).unwrap();
        assert_eq!(to_top(&r).unwrap(), Top::Moved);
        moved(&r);
        use std::os::unix::fs::MetadataExt;
        assert_eq!(open.metadata().unwrap().ino(), std::fs::metadata(r.join("nami/db/abc-hello.json")).unwrap().ino());
        assert_eq!(to_top(&r).unwrap(), Top::Nothing);
        computer_at(&r).unwrap();
        moved(&r);
        // Older boot entries name /nix/var/nami/os/system-7: from an initrd's /newroot the link reaches it.
        let initrd = tmp("top-initrd");
        std::os::unix::fs::symlink(&r, initrd.join("newroot")).unwrap();
        assert_eq!(std::fs::canonicalize(initrd.join("newroot/nix/var/nami/os")).unwrap(), std::fs::canonicalize(r.join("nami/os")).unwrap());
        let _ = std::fs::remove_dir_all(&initrd);
        let _ = std::fs::remove_dir_all(&r);
    }

    /// Root's commands run side by side, each moving it as it starts: moved once, never swapped back.
    #[test]
    fn the_folder_moves_once_with_namis_side_by_side() {
        for round in 0..30 {
            let r = installed(&format!("top-race-{round}"));
            let namis: Vec<_> = (0..8)
                .map(|_| {
                    let r = r.clone();
                    std::thread::spawn(move || to_top(&r).unwrap())
                })
                .collect();
            let done: Vec<Top> = namis.into_iter().map(|n| n.join().unwrap()).collect();
            assert_eq!(done.iter().filter(|d| **d == Top::Moved).count(), 1, "round {round}: {done:?}");
            assert!(done.iter().all(|d| matches!(d, Top::Moved | Top::Nothing)), "round {round}: {done:?}");
            moved(&r);
            let _ = std::fs::remove_dir_all(&r);
        }
    }

    /// A folder made at the old place after the move: merged, and the old place is the link again.
    #[test]
    fn a_stray_folder_at_the_old_place_is_merged() {
        let r = installed("top-split");
        to_top(&r).unwrap();
        let var = r.join(VAR);
        std::fs::remove_file(&var).unwrap();
        std::fs::create_dir_all(var.join("db")).unwrap();
        std::fs::create_dir_all(var.join("profiles/per-user")).unwrap();
        std::fs::write(var.join("lock"), "").unwrap();
        std::fs::write(var.join("db/def-jq.json"), "{}").unwrap();
        std::fs::write(var.join("updated"), "1").unwrap();
        assert_eq!(var_dir(&r), r.join("nami"), "nami's own is the one used, meanwhile");
        assert_eq!(to_top(&r).unwrap(), Top::Merged { left: vec![] });
        moved(&r);
        assert!(r.join("nami/db/def-jq.json").is_file() && r.join("nami/db/abc-hello.json").is_file());
        assert_eq!(std::fs::read_to_string(r.join("nami/updated")).unwrap(), "1");
        std::fs::remove_file(&var).unwrap();
        std::fs::create_dir_all(var.join("bin")).unwrap();
        std::fs::write(var.join("bin/nami"), "other").unwrap();
        assert_eq!(to_top(&r).unwrap(), Top::Merged { left: vec!["bin".into()] });
        assert_eq!(std::fs::read_to_string(r.join("nami/bin/nami")).unwrap(), "program");
        assert_eq!(var_dir(&r), r.join("nami"));
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn a_missing_link_is_put_back() {
        let r = installed("top-link");
        to_top(&r).unwrap();
        std::fs::remove_file(r.join(VAR)).unwrap();
        assert_eq!(var_dir(&r), r.join("nami"));
        assert_eq!(to_top(&r).unwrap(), Top::Nothing);
        moved(&r);
        let _ = std::fs::remove_dir_all(&r);
    }

    /// Someone's own /nami (a folder, a file, a link elsewhere): left as it is, nami where it was.
    #[test]
    fn someones_own_nami_stays() {
        for theirs in ["dir", "file", "link"] {
            let r = installed(&format!("top-theirs-{theirs}"));
            let top = r.join("nami");
            match theirs {
                "dir" => std::fs::create_dir_all(top.join("notes")).unwrap(),
                "file" => std::fs::write(&top, "mine").unwrap(),
                _ => std::os::unix::fs::symlink("/home/ada/nami", &top).unwrap(),
            }
            assert_eq!(to_top(&r).unwrap(), Top::Nothing, "{theirs}");
            assert!(real_dir(&r.join(VAR)), "{theirs}");
            assert_eq!(var_dir(&r), r.join(VAR), "{theirs}");
            assert_eq!(seen(&r), Path::new("/nix/var/nami"));
            let _ = std::fs::remove_dir_all(&r);
        }
    }

    /// uninstall.sh takes nami's folder and its other names, wherever it is; someone's own /nami stays.
    #[test]
    fn the_uninstaller_takes_the_folder_and_its_links() {
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("uninstall.sh")).unwrap();
        let line = |start: &str| text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("uninstall.sh: no {start}")).to_string();
        let (places, found) = (line("top=/nami "), line("if V=$(cd \"$var\""));
        assert_eq!(places, "top=/nami var=/nix/var/nami tray=/nix/var/tray");
        let block = &text[text.find("case $V in").unwrap()..text.find("# (end of nami's folder)").unwrap()];
        let run = |r: &Path| {
            let places = format!("top={0}/nami var={0}/nix/var/nami tray={0}/nix/var/tray", r.display());
            let ok = std::process::Command::new("sh").arg("-euc").arg(format!("{places}\n{found}\n{block}")).status().unwrap();
            assert!(ok.success());
        };
        let gone = |r: &Path, what: &str| {
            for p in ["nami", VAR, "nix/var/tray"] {
                assert!(!there(&r.join(p)), "{what}: {p} is still there");
            }
            assert!(r.join("nix/store").is_dir() && r.join("nix/var/nix").is_dir(), "{what}: the store, and Nix's, stay");
        };
        let r = installed("uninstall-top");
        std::fs::create_dir_all(r.join("nix/store")).unwrap();
        std::fs::create_dir_all(r.join("nix/var/nix")).unwrap();
        to_top(&r).unwrap();
        run(&r);
        gone(&r, "at the top");
        let _ = std::fs::remove_dir_all(&r);
        let r = installed("uninstall-var");
        std::fs::create_dir_all(r.join("nix/store")).unwrap();
        std::fs::create_dir_all(r.join("nix/var/nix")).unwrap();
        std::os::unix::fs::symlink(TO_VAR, r.join("nami")).unwrap();
        run(&r);
        gone(&r, "at the old place");
        let _ = std::fs::remove_dir_all(&r);
        let r = installed("uninstall-theirs");
        std::fs::create_dir_all(r.join("nami/notes")).unwrap();
        run(&r);
        assert!(!there(&r.join(VAR)) && r.join("nami/notes").is_dir());
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn nothing_installed_nothing_moved() {
        let r = tmp("top-none");
        assert_eq!(to_top(&r).unwrap(), Top::Nothing);
        assert!(!there(&r.join("nami")) && !there(&r.join(VAR)));
        let _ = std::fs::remove_dir_all(&r);
    }

    /// A new computer's: /nami with /nix/var/nami a link to it; with a read-only `/`, the old place.
    #[test]
    fn a_new_folder_is_made_where_it_can_be() {
        let r = tmp("make");
        assert_eq!(make(&r).unwrap(), r.join("nami"));
        assert!(real_dir(&r.join("nami")));
        assert_eq!(std::fs::read_link(r.join(VAR)).unwrap(), Path::new(TO_TOP));
        assert_eq!(make(&r).unwrap(), r.join("nami"), "again: the same");
        assert_eq!(var_dir(&r), r.join("nami"));
        let _ = std::fs::remove_dir_all(&r);
        // Root writes anywhere.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        // A read-only `/` (Silverblue): /nix a mount that can be written.
        let ro = tmp("make-ro");
        std::fs::create_dir_all(ro.join("nix/var")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        assert_eq!(var_dir(&ro), ro.join(VAR));
        assert_eq!(make(&ro).unwrap(), ro.join(VAR));
        assert!(real_dir(&ro.join(VAR)) && !there(&ro.join("nami")));
        assert_eq!(seen(&ro), Path::new("/nix/var/nami"));
        std::fs::create_dir_all(ro.join(VAR).join("bin")).unwrap();
        assert_eq!(to_top(&ro).unwrap(), Top::Nothing);
        assert!(real_dir(&ro.join(VAR)) && !there(&ro.join("nami")));
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&ro);
    }

    #[test]
    fn a_projects_state_is_renamed() {
        let p = tmp("project");
        std::fs::create_dir_all(p.join(".tray/postgres")).unwrap();
        assert_eq!(project_state(&p), p.join(".nami"));
        assert!(p.join(".nami/postgres").is_dir() && !p.join(".tray").exists());
        let _ = std::fs::remove_dir_all(&p);
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    /// Each file to `.nami.yaml`, with what it lists by its path, and the lines naming them;
    /// a repo's address and a name that's taken are left alone.
    #[test]
    fn migrate_renames_files_and_the_lines_naming_them() {
        let d = tmp("rename-files");
        std::fs::create_dir_all(d.join("services")).unwrap();
        std::fs::create_dir_all(d.join("packages/tool")).unwrap();
        std::fs::write(d.join("user.nami"), "# mine\npackages:\n  - ./work.nami\n  - github:alice/os/gaming.nami@v2\n  - ./packages/tool\n  - ./both.nami\n  - ./new.nami.yaml\nservices:\n  - ./services/postgres.nami: { port: 5433 }\n  - \"./services/redis.nami\"\n").unwrap();
        std::fs::write(d.join("work.nami"), "packages: [jq, ./more.nami]\n").unwrap();
        std::fs::write(d.join("more.nami"), "packages: [git]  # ./more.nami stays itself in ./more.namix\n").unwrap();
        std::fs::write(d.join("both.nami"), "packages: [old]\n").unwrap();
        std::fs::write(d.join("both.nami.yaml"), "packages: [new]\n").unwrap();
        std::fs::write(d.join("new.nami.yaml"), "packages: [vim]\n").unwrap();
        std::fs::write(d.join("services/postgres.nami"), "run: postgres\n").unwrap();
        std::fs::write(d.join("services/redis.nami"), "run: redis-server\n").unwrap();
        std::fs::write(d.join("packages/tool/package.nami"), "packages: [jq]\n").unwrap();
        std::fs::write(d.join("packages/tool/checks.nami"), "runs: { run: jq --version }\n").unwrap();
        std::fs::write(d.join("other.nami"), "packages: [listed by nobody]\n").unwrap();
        let said = rename_files(&[d.join("user.nami.yaml")], Path::new("/"));
        let joined = said.join("\n");
        for (old, new) in [("user.nami", "user.nami.yaml"), ("work.nami", "work.nami.yaml"), ("more.nami", "more.nami.yaml"), ("services/postgres.nami", "services/postgres.nami.yaml"), ("services/redis.nami", "services/redis.nami.yaml"), ("packages/tool/package.nami", "packages/tool/package.nami.yaml"), ("packages/tool/checks.nami", "packages/tool/checks.nami.yaml")] {
            assert!(!there(&d.join(old)) && d.join(new).is_file(), "{old}: {joined}");
            assert!(joined.contains(&format!("renamed {} to ", d.join(old).display())), "{joined}");
        }
        assert_eq!(read(&d.join("user.nami.yaml")), "# mine\npackages:\n  - ./work.nami.yaml\n  - github:alice/os/gaming.nami@v2\n  - ./packages/tool\n  - ./both.nami\n  - ./new.nami.yaml\nservices:\n  - ./services/postgres.nami.yaml: { port: 5433 }\n  - \"./services/redis.nami.yaml\"\n");
        assert_eq!(read(&d.join("work.nami.yaml")), "packages: [jq, ./more.nami.yaml]\n");
        assert_eq!(read(&d.join("more.nami.yaml")), "packages: [git]  # ./more.nami stays itself in ./more.namix\n", "its own text isn't a list of it");
        assert!(there(&d.join("other.nami")) && there(&d.join("both.nami")), "only what the file lists, by the names it's read under");
        assert!(joined.contains(&format!("changed {}: ./work.nami -> ./work.nami.yaml", d.join("user.nami.yaml").display())), "{joined}");
        assert!(rename_files(&[d.join("user.nami.yaml")], Path::new("/")).is_empty(), "done: nothing more");
        // A folder: every nami file in it. Never over a file that's there: both stay, and it's said.
        let said = rename_files(&[d.clone()], Path::new("/")).join("\n");
        assert!(d.join("other.nami.yaml").is_file() && !there(&d.join("other.nami")), "{said}");
        assert_eq!((read(&d.join("both.nami")).as_str(), read(&d.join("both.nami.yaml")).as_str()), ("packages: [old]\n", "packages: [new]\n"));
        assert!(said.contains("both.nami.yaml are both there"), "{said}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Kept by git: `git mv`, for its person to commit. A link to it (as ~/.config/nami's
    /// user.nami is, into a config repo's checkout) points to the new name, by its own new name.
    #[test]
    fn migrate_uses_git_mv_in_a_repo_and_follows_links() {
        let d = tmp("rename-git");
        let git = |dir: &Path, args: &[&str]| {
            let o = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).into_owned()
        };
        let repo = d.join("cfg");
        std::fs::create_dir_all(repo.join("laptop/ada")).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("laptop/ada/user.nami"), "packages: [../../shared/me.nami]\n").unwrap();
        std::fs::create_dir_all(repo.join("shared")).unwrap();
        std::fs::write(repo.join("shared/me.nami"), "packages: [jq]\n").unwrap();
        std::fs::write(repo.join("laptop/system.nami"), "hostname: laptop\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "files"]);
        std::fs::write(repo.join("laptop/untracked.nami"), "packages: []\n").unwrap();
        let config = d.join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::os::unix::fs::symlink("../cfg/laptop/ada/user.nami", config.join("user.nami")).unwrap();
        let said = rename_files(&[config.join("user.nami")], Path::new("/")).join("\n");
        assert!(said.contains("(git mv: commit it in"), "{said}");
        let status = git(&repo, &["status", "--porcelain"]);
        assert!(status.contains("R") && status.contains("laptop/ada/user.nami -> laptop/ada/user.nami.yaml") && status.contains("R  shared/me.nami -> shared/me.nami.yaml"), "{status}");
        assert_eq!(read(&repo.join("laptop/ada/user.nami.yaml")), "packages: [../../shared/me.nami.yaml]\n");
        assert_eq!(std::fs::read_link(config.join("user.nami.yaml")).unwrap(), Path::new("../cfg/laptop/ada/user.nami.yaml"));
        assert!(!there(&config.join("user.nami")), "the link has the new name too");
        assert!(repo.join("laptop/system.nami").is_file(), "only what was named, and what it lists");
        let said = rename_files(&[repo.clone()], Path::new("/")).join("\n");
        assert!(repo.join("laptop/system.nami.yaml").is_file() && repo.join("laptop/untracked.nami.yaml").is_file(), "{said}");
        let status = git(&repo, &["status", "--porcelain"]);
        assert!(status.contains("R  laptop/system.nami -> laptop/system.nami.yaml") && status.contains("?? laptop/untracked.nami.yaml"), "untracked: a plain rename: {status}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The system's file: its old name, a link left for an older nami, points to the new one.
    #[test]
    fn migrate_keeps_the_old_names_links_working() {
        let d = tmp("rename-links");
        let etc = d.join("etc/nami");
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::write(etc.join("system.nami"), "hostname: pc\n").unwrap();
        std::os::unix::fs::symlink("system.nami", etc.join("computer.nami")).unwrap();
        assert_eq!(crate::config::system_file_in(&d), etc.join("system.nami"));
        rename_files(&[etc.join("system.nami")], Path::new("/"));
        assert_eq!(read(&etc.join("system.nami.yaml")), "hostname: pc\n");
        assert_eq!(std::fs::read_link(etc.join("computer.nami")).unwrap(), Path::new("system.nami.yaml"));
        assert_eq!(crate::config::system_file_in(&d), etc.join("system.nami.yaml"));
        assert_eq!(replace_path("- ./a.nami\n- ./a.nami.yaml\n- x/./a.nami\n- './a.nami'", "./a.nami", "./a.nami.yaml"), "- ./a.nami.yaml\n- ./a.nami.yaml\n- x/./a.nami\n- './a.nami.yaml'");
        let _ = std::fs::remove_dir_all(&d);
    }
}
