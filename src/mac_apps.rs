//! A Mac's apps in Applications: each profile's `Applications/*.app`, copied into
//! `~/Applications/nami Apps`, or `/Applications/nami Apps` for everyone's, so Spotlight,
//! Launchpad, the Dock and Finder have them as any other app.
//!
//! Copies, not links: Spotlight and Launchpad don't follow links into /nix/store, and an alias
//! breaks once a store path goes. Files are copied byte for byte so signatures hold; links
//! inside the bundle stay links, links out of it are copied as what they point to. /nix is its
//! own volume, so store apps are real copies; a cask's app lives on the Mac's volume and is
//! cloned instead.
//!
//! The folder's `.nami-apps` lists which apps are nami's; every profile change syncs those
//! and touches nothing else there. macOS-only calls are behind `cfg(target_os = "macos")` so
//! the rest is tested on Linux too.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};

pub const FOLDER: &str = "nami Apps";
/// Which of the folder's apps are nami's, and from which store path.
pub const LIST: &str = ".nami-apps";

/// An app a package has: `Foo.app`, at `source`.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub source: String,
    /// From Homebrew's casks, by its token: quarantined, so macOS asks before it first opens.
    pub cask: Option<String>,
}

/// What `.nami-apps` says of one app: its store path, and its cask (`cask:<token>`) if any.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub source: String,
    pub cask: Option<String>,
}

pub fn folder(system: bool, root: &Path) -> Option<PathBuf> {
    if system {
        return Some(root.join("Applications").join(FOLDER));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join("Applications").join(FOLDER))
}

/// The apps of a generation's store paths, in order. A name two packages have is the first one's.
pub fn of(root: &Path, paths: &[String]) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for path in paths {
        let Some(dir) = follow(root, &Path::new(path).join("Applications")) else { continue };
        let Ok(entries) = fs::read_dir(on_disk(root, &dir)) else { continue };
        let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| usable(n)).collect();
        names.sort();
        for name in names {
            let source = format!("{path}/Applications/{name}");
            let Some(real) = follow(root, Path::new(&source)).map(|p| on_disk(root, &p)).filter(|p| p.is_dir()) else { continue };
            // A folder that isn't an app is a suite: a folder with apps in it, copied whole.
            if !name.ends_with(".app") && bundles(&real).is_empty() {
                continue;
            }
            if apps.iter().any(|a| a.name == name) {
                crate::say!("warning: two packages have {name}; Applications has the first one's");
                continue;
            }
            apps.push(App { name, source, cask: None });
        }
    }
    apps
}

/// An app's name, or a suite's (a folder of apps).
fn usable(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\t', '\n'])
}

/// The apps a copy has: itself, or a suite's apps at its top.
fn bundles(p: &Path) -> Vec<PathBuf> {
    // (Also an app under the names it has while being swapped: .X.app.nami-new, .X.app.nami-old.)
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let name = name.strip_suffix(".nami-new").or_else(|| name.strip_suffix(".nami-old")).unwrap_or(&name);
    if name.ends_with(".app") {
        return vec![p.to_path_buf()];
    }
    let mut out: Vec<PathBuf> = fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|a| a.extension().is_some_and(|e| e == "app") && a.symlink_metadata().is_ok_and(|m| m.is_dir())).collect();
    out.sort();
    out
}

fn shown(name: &str) -> &str {
    name.strip_suffix(".app").unwrap_or(name)
}

pub fn read_list(folder: &Path) -> BTreeMap<String, Listed> {
    let text = fs::read_to_string(folder.join(LIST)).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut cols = l.split('\t');
            let (name, source) = (cols.next()?, cols.next()?);
            let cask = cols.next().and_then(|c| c.strip_prefix(crate::casks::PREFIX)).map(String::from);
            usable(name).then(|| (name.to_string(), Listed { source: source.to_string(), cask }))
        })
        .collect()
}

fn write_list(folder: &Path, list: &BTreeMap<String, Listed>) -> Result<()> {
    let text: String = list
        .iter()
        .map(|(n, l)| match &l.cask {
            Some(c) => format!("{n}\t{}\t{}{c}\n", l.source, crate::casks::PREFIX),
            None => format!("{n}\t{}\n", l.source),
        })
        .collect();
    crate::store::write_atomic(&folder.join(LIST), text.as_bytes())
}

/// Make `folder` have `apps` as copies, and none of the others nami put there. `user`: a
/// person's own folder, which Launch Services is told of at once (it watches /Applications).
/// Failures are said and tried again at the next change: they never stop one.
pub fn sync(folder: &Path, apps: &[App], root: &Path, user: bool) -> Result<()> {
    let had = read_list(folder);
    if apps.is_empty() && had.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(folder).with_context(|| format!("can't make {}", folder.display()))?;
    // What an earlier run left half done.
    for e in fs::read_dir(folder)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && (name.ends_with(".nami-new") || name.ends_with(".nami-old")) {
            let _ = remove(&e.path());
        }
    }
    let mut list = had.clone();
    for app in apps {
        let dest = folder.join(&app.name);
        let there = dest.symlink_metadata().is_ok();
        match had.get(&app.name) {
            Some(from) if from.source == app.source && there => continue,
            None if there => {
                crate::say!("warning: {} isn't nami's copy, so nami leaves it alone", dest.display());
                continue;
            }
            _ => {}
        }
        let open = there && is_open(&dest);
        match put(root, app, folder, &dest, user) {
            Ok(()) => {
                list.insert(app.name.clone(), Listed { source: app.source.clone(), cask: app.cask.clone() });
                let name = shown(&app.name);
                if !there {
                    crate::say!("Added {name} to Applications.");
                } else if open {
                    crate::say!("Updated {name} in Applications. It's open: quit it and open it again to use the new version.");
                } else {
                    crate::say!("Updated {name} in Applications.");
                }
            }
            Err(e) => crate::say!("warning: couldn't add {} to {}: {e:#}", shown(&app.name), folder.display()),
        }
    }
    for name in had.keys() {
        if apps.iter().any(|a| &a.name == name) {
            continue;
        }
        let dest = folder.join(name);
        if dest.symlink_metadata().is_err() {
            list.remove(name);
            continue;
        }
        unregister(&dest, user);
        match remove(&dest) {
            Ok(()) => {
                list.remove(name);
                crate::say!("Removed {} from Applications.", shown(name));
            }
            Err(e) => crate::say!("warning: couldn't remove {} from {}: {e:#}. You can drag it to the Trash.", shown(name), folder.display()),
        }
    }
    if list != had {
        write_list(folder, &list)?;
    }
    if list.is_empty() {
        let _ = fs::remove_file(folder.join(LIST));
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

fn put(root: &Path, app: &App, folder: &Path, dest: &Path, user: bool) -> Result<()> {
    let real = follow(root, Path::new(&app.source)).with_context(|| format!("{} isn't there", app.source))?;
    // (A link in it to the folder /nix leads to is the store all the same.)
    let real = crate::mac_store::logical(root, &real);
    let new = folder.join(format!(".{}.nami-new", app.name));
    let _ = remove(&new);
    // A cask's app on the Mac's own volume is cloned and shares its blocks; anything else is copied.
    let cloned = !real.starts_with("/nix") && clone(&real, &new).is_ok();
    if !cloned {
        let _ = remove(&new);
        if let Err(e) = copy_tree(root, &real, &new, 0) {
            let _ = remove(&new);
            return Err(e);
        }
    }
    match &app.cask {
        // (But for an app its cask's postflight took the mark off, as its kept folder lists.)
        Some(_) => {
            let off = real.parent().map(crate::casks::not_quarantined).unwrap_or_default();
            let kept_as = |b: &Path| real.join(b.strip_prefix(&new).unwrap_or(Path::new("")));
            bundles(&new).iter().filter(|b| !off.contains(&kept_as(b.as_path()))).for_each(|b| quarantine(b));
        }
        None => unquarantine(&new),
    }
    if dest.symlink_metadata().is_ok() && swap(&new, dest).is_ok() {
        // Swapped at once (APFS): never a moment without the app.
        let _ = remove(&new);
    } else if dest.symlink_metadata().is_ok() {
        let old = folder.join(format!(".{}.nami-old", app.name));
        let _ = remove(&old);
        if let Err(e) = fs::rename(dest, &old) {
            let _ = remove(&new);
            return Err(e).with_context(|| format!("can't move the copy that's there ({})", dest.display()));
        }
        fs::rename(&new, dest)?;
        unregister(&old, user);
        let _ = remove(&old);
    } else {
        fs::rename(&new, dest)?;
    }
    register(dest, user);
    Ok(())
}

/// A bundle cloned whole with macOS's clonefile, owned by whoever clones it, its folders then
/// writable as a copy's are. Fails across volumes and on Linux, leaving nothing half made.
fn clone(src: &Path, dest: &Path) -> std::io::Result<()> {
    clone_whole(src, dest)?;
    fn writable(p: &Path) {
        let Ok(meta) = p.symlink_metadata() else { return };
        if meta.is_dir() {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode((meta.permissions().mode() & 0o7777) | 0o700));
            for e in fs::read_dir(p).into_iter().flatten().flatten() {
                writable(&e.path());
            }
        }
    }
    writable(dest);
    Ok(())
}

#[cfg(target_os = "macos")]
fn clone_whole(src: &Path, dest: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    // <sys/clonefile.h>: links as links, and the clone the caller's (not the source's owner's).
    const CLONE_NOFOLLOW: u32 = 0x0001;
    const CLONE_NOOWNERCOPY: u32 = 0x0002;
    let (s, d) = (std::ffi::CString::new(src.as_os_str().as_bytes())?, std::ffi::CString::new(dest.as_os_str().as_bytes())?);
    // SAFETY: both are NUL-terminated strings that live through the call.
    if unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), CLONE_NOFOLLOW | CLONE_NOOWNERCOPY) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn clone_whole(_src: &Path, _dest: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(target_os = "macos")]
fn swap(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let (a, b) = (std::ffi::CString::new(a.as_os_str().as_bytes())?, std::ffi::CString::new(b.as_os_str().as_bytes())?);
    // SAFETY: both are NUL-terminated strings that live through the call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn swap(_a: &Path, _b: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Copy the store folder `src` to `dest`: files byte for byte with their modes, links within
/// `src` as links, links out of it as what they lead to. Folders are writable so the copy can
/// be removed; files stay read-only, as in the store.
fn copy_tree(root: &Path, src: &Path, dest: &Path, depth: u32) -> Result<()> {
    if depth > 16 {
        bail!("{} has links that lead too far", src.display());
    }
    fs::create_dir(dest).with_context(|| format!("can't make {}", dest.display()))?;
    copy_into(root, src, Path::new(""), dest, depth)?;
    let mode = on_disk(root, src).metadata()?.permissions().mode();
    fs::set_permissions(dest, fs::Permissions::from_mode((mode & 0o7777) | 0o700))?;
    Ok(())
}

fn copy_into(root: &Path, src: &Path, rel: &Path, dest: &Path, depth: u32) -> Result<()> {
    let here = src.join(rel);
    let mut entries: Vec<_> = fs::read_dir(on_disk(root, &here)).with_context(|| format!("can't read {}", here.display()))?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let (to, inner) = (dest.join(rel).join(&name), rel.join(&name));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            let target = fs::read_link(entry.path())?;
            if target.is_relative() && within(&rel.join(&target)) {
                symlink(&target, &to)?;
                continue;
            }
            let led_to = if target.is_absolute() { target.clone() } else { here.join(&target) };
            match follow(root, &led_to) {
                Some(p) if on_disk(root, &p).is_dir() => copy_tree(root, &p, &to, depth + 1)?,
                Some(p) if on_disk(root, &p).is_file() => copy_file(&on_disk(root, &p), &to)?,
                _ => symlink(&target, &to)?,
            }
        } else if kind.is_dir() {
            fs::create_dir(&to)?;
            copy_into(root, src, &inner, dest, depth)?;
            let mode = entry.metadata()?.permissions().mode();
            fs::set_permissions(&to, fs::Permissions::from_mode((mode & 0o7777) | 0o700))?;
        } else {
            copy_file(&entry.path(), &to)?;
        }
    }
    Ok(())
}

fn copy_file(from: &Path, to: &Path) -> Result<()> {
    // (macOS: clonefile where it can, else copyfile, with the file's mode.)
    fs::copy(from, to).with_context(|| format!("can't copy {}", from.display()))?;
    Ok(())
}

fn within(rel: &Path) -> bool {
    let mut depth = 0i32;
    for c in rel.components() {
        match c {
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            _ => return false,
        }
    }
    true
}

fn on_disk(root: &Path, logical: &Path) -> PathBuf {
    if root == Path::new("/") || !logical.starts_with("/nix") {
        return logical.to_path_buf();
    }
    root.join(logical.strip_prefix("/").unwrap_or(logical))
}

/// `path` with every link in it followed (into the store under `root` too); None if it
/// leads nowhere.
pub fn follow(root: &Path, path: &Path) -> Option<PathBuf> {
    let mut done = PathBuf::from("/");
    let mut rest: VecDeque<PathBuf> = path.components().filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir)).map(|c| PathBuf::from(c.as_os_str())).collect();
    let mut hops = 0;
    while let Some(c) = rest.pop_front() {
        if c == Path::new("..") {
            done.pop();
            continue;
        }
        let next = done.join(&c);
        // /nix itself stays /nix, also where it's a link to nami's folder (mac_store): store
        // paths are named as packages name them, whatever /nix leads to.
        if next == Path::new("/nix") {
            done = next;
            continue;
        }
        let meta = fs::symlink_metadata(on_disk(root, &next)).ok()?;
        if !meta.file_type().is_symlink() {
            done = next;
            continue;
        }
        hops += 1;
        if hops > 40 {
            return None;
        }
        let target = fs::read_link(on_disk(root, &next)).ok()?;
        if target.is_absolute() {
            done = PathBuf::from("/");
        }
        for c in target.components().rev() {
            if matches!(c, Component::Normal(_) | Component::ParentDir) {
                rest.push_front(PathBuf::from(c.as_os_str()));
            }
        }
    }
    Some(done)
}

fn remove(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() {
        make_owner_writable(path);
        fs::remove_dir_all(path).with_context(|| format!("can't remove {}", path.display()))?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn make_owner_writable(path: &Path) {
    let Ok(meta) = path.symlink_metadata() else { return };
    if meta.is_dir() {
        let mode = meta.permissions().mode();
        if mode & 0o700 != 0o700 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o700));
        }
        for e in fs::read_dir(path).into_iter().flatten().flatten() {
            make_owner_writable(&e.path());
        }
    }
}

#[cfg(target_os = "macos")]
const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

/// Tell Launch Services about a new app now, not at its next look. Only for a person's own:
/// macOS watches /Applications.
fn register(app: &Path, user: bool) {
    #[cfg(target_os = "macos")]
    if user {
        for app in bundles(app) {
            let _ = std::process::Command::new(LSREGISTER).arg("-f").arg(&app).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }
    }
    let _ = (app, user);
}

fn unregister(app: &Path, user: bool) {
    #[cfg(target_os = "macos")]
    if user {
        for app in bundles(app) {
            let _ = std::process::Command::new(LSREGISTER).arg("-u").arg(&app).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }
    }
    let _ = (app, user);
}

/// Remove any quarantine mark from a copy made here: Gatekeeper would stop it the first time.
fn unquarantine(app: &Path) {
    #[cfg(target_os = "macos")]
    {
        fn walk(p: &Path) {
            use std::os::unix::ffi::OsStrExt;
            if let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) {
                // SAFETY: both are NUL-terminated strings that live through the call.
                unsafe { libc::removexattr(c.as_ptr(), c"com.apple.quarantine".as_ptr(), libc::XATTR_NOFOLLOW) };
            }
            if p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                for e in fs::read_dir(p).into_iter().flatten().flatten() {
                    walk(&e.path());
                }
            }
        }
        walk(app);
    }
    let _ = app;
}

/// A cask's app, marked as downloaded (`com.apple.quarantine`, as browsers and Homebrew do), so
/// Gatekeeper checks it and macOS asks before it first opens. Only the bundle is marked:
/// Gatekeeper assesses the app as a whole, and its files stay read-only.
fn quarantine(app: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let value = format!("{};{:08x};nami;", crate::casks::QUARANTINE_FLAGS, crate::casks::now());
        if let Ok(c) = std::ffi::CString::new(app.as_os_str().as_bytes()) {
            // SAFETY: the name strings are NUL-terminated, the value is value.len() bytes, and all
            // live through the call.
            let rc = unsafe { libc::setxattr(c.as_ptr(), c"com.apple.quarantine".as_ptr(), value.as_ptr().cast(), value.len(), 0, libc::XATTR_NOFOLLOW) };
            if rc != 0 {
                crate::say!("warning: couldn't mark {} as downloaded: {}", app.display(), std::io::Error::last_os_error());
            }
        }
    }
    let _ = app;
}

// ---------- A cask's fonts ----------
//
// macOS reads fonts from ~/Library/Fonts (a person's) and /Library/Fonts (everyone's), not
// through links, so a cask's fonts are copied there, as Homebrew does. `list` says which of the
// folder's fonts are nami's and where each came from; nothing else there is touched.

pub fn fonts_folder(system: bool, root: &Path) -> Option<PathBuf> {
    if system {
        return Some(root.join("Library/Fonts"));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join("Library/Fonts"))
}

/// Where the list of nami's fonts is kept: the computer's in nami's folder (layout.rs; beside
/// the casks' apps before, a link now), a person's in their Library.
pub fn fonts_list(system: bool, root: &Path) -> Option<PathBuf> {
    if system {
        let var = crate::migrate::var_dir(root);
        if !crate::layout::moved(&var) {
            return Some(root.join("Library/Application Support/nami/fonts"));
        }
        return Some(crate::layout::state(&var).join("fonts"));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join("Library/Application Support/nami/fonts"))
}

fn font_name_ok(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\t', '\n', '\0'])
}

fn read_fonts(list: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(list).unwrap_or_default().lines().filter_map(|l| {
        let (name, source) = l.split_once('\t')?;
        font_name_ok(name).then(|| (name.to_string(), source.to_string()))
    }).collect()
}

/// Make `folder` have `fonts` (a file name, and the file it's copied from), and none of the
/// others nami put there.
pub fn sync_fonts(folder: &Path, list: &Path, fonts: &[(String, PathBuf)]) -> Result<()> {
    let had = read_fonts(list);
    if fonts.is_empty() && had.is_empty() {
        return Ok(());
    }
    let mut now = had.clone();
    for (name, source) in fonts {
        if !font_name_ok(name) {
            continue;
        }
        let dest = folder.join(name);
        let from = source.display().to_string();
        let there = dest.symlink_metadata().is_ok();
        match had.get(name) {
            Some(s) if *s == from && there => continue,
            None if there => {
                crate::say!("warning: {} isn't nami's copy, so nami leaves it alone", dest.display());
                continue;
            }
            _ => {}
        }
        fs::create_dir_all(folder).with_context(|| format!("can't make {}", folder.display()))?;
        // A font is a plain file: one that's a link or a folder isn't copied.
        if !source.symlink_metadata().is_ok_and(|m| m.is_file()) && !fs::metadata(source).is_ok_and(|m| m.is_file()) {
            crate::say!("warning: {} isn't a font file, so it isn't in {}", source.display(), folder.display());
            continue;
        }
        let new = folder.join(format!(".{name}.nami-new"));
        let _ = fs::remove_file(&new);
        let copied = fs::copy(source, &new).and_then(|_| fs::set_permissions(&new, fs::Permissions::from_mode(0o644))).and_then(|_| fs::rename(&new, &dest));
        match copied {
            Ok(()) => {
                crate::say!("Added the font {name} to {}.", folder.display());
                now.insert(name.clone(), from);
            }
            Err(e) => {
                let _ = fs::remove_file(&new);
                crate::say!("warning: couldn't add the font {name} to {}: {e}", folder.display());
            }
        }
    }
    for name in had.keys() {
        if fonts.iter().any(|(n, _)| n == name) {
            continue;
        }
        let dest = folder.join(name);
        match dest.symlink_metadata() {
            Err(_) => {
                now.remove(name);
            }
            Ok(m) if m.is_dir() => {
                now.remove(name);
            }
            Ok(_) => match fs::remove_file(&dest) {
                Ok(()) => {
                    now.remove(name);
                    crate::say!("Removed the font {name} from {}.", folder.display());
                }
                Err(e) => crate::say!("warning: couldn't remove the font {name} from {}: {e}", folder.display()),
            },
        }
    }
    if now != had {
        if now.is_empty() {
            let _ = fs::remove_file(list);
        } else {
            if let Some(dir) = list.parent() {
                fs::create_dir_all(dir)?;
            }
            let text: String = now.iter().map(|(n, s)| format!("{n}\t{s}\n")).collect();
            crate::store::write_atomic(list, text.as_bytes())?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn is_open(app: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let mut pids = vec![0 as libc::pid_t; 8192];
    // SAFETY: the buffer is pids.len() pids long, and its size in bytes is what's passed.
    let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int) };
    let prefix = app.as_os_str().as_bytes();
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    pids.iter().take(n.max(0) as usize).any(|&pid| {
        // SAFETY: proc_pidpath writes at most buf.len() bytes.
        let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        len > 0 && buf[..len as usize].starts_with(prefix) && buf.get(prefix.len()) == Some(&b'/')
    })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn is_open(_app: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_app_being_swapped_is_still_an_app() {
        let d = scratch("swapped");
        for n in [".Rectangle.app.nami-new", ".Rectangle.app.nami-old", "Rectangle.app"] {
            let p = d.join(n);
            std::fs::create_dir_all(p.join("Contents")).unwrap();
            assert_eq!(bundles(&p), vec![p.clone()], "{n}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    use super::*;
    use std::os::unix::fs::MetadataExt;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nami-mac-apps-{name}-{}", std::process::id()));
        if root.exists() {
            make_owner_writable(&root);
            fs::remove_dir_all(&root).unwrap();
        }
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn write(p: &Path, text: &str, mode: u32) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Store paths as nixpkgs has them: alacritty's MacOS folder links out of its bundle, a
    /// framework links inside its own, a wrapper links absolutely to the unwrapped app.
    fn store(root: &Path) {
        let s = |p: &str| root.join("nix/store").join(p);
        write(&s("aaa-alacritty-0.17.0/bin/alacritty"), "alacritty 0.17", 0o555);
        write(&s("aaa-alacritty-0.17.0/Applications/Alacritty.app/Contents/Info.plist"), "<plist/>", 0o444);
        symlink("../../../bin", s("aaa-alacritty-0.17.0/Applications/Alacritty.app/Contents/MacOS")).unwrap();
        let fw = "bbb-itsycal-0.15/Applications/Itsycal.app/Contents/Frameworks/K.framework";
        write(&s(&format!("{fw}/Versions/A/K")), "framework", 0o555);
        symlink("A", s(&format!("{fw}/Versions/Current"))).unwrap();
        symlink("Versions/Current/K", s(&format!("{fw}/K"))).unwrap();
        write(&s("bbb-itsycal-0.15/Applications/Itsycal.app/Contents/MacOS/Itsycal"), "itsycal", 0o555);
        write(&s("ccc-firefox-unwrapped-150/Applications/Firefox.app/Contents/MacOS/firefox"), "firefox 150", 0o555);
        fs::create_dir_all(s("ddd-firefox-150")).unwrap();
        symlink("/nix/store/ccc-firefox-unwrapped-150/Applications", s("ddd-firefox-150/Applications")).unwrap();
        write(&s("eee-alacritty-0.18.0/bin/alacritty"), "alacritty 0.18", 0o555);
        write(&s("eee-alacritty-0.18.0/Applications/Alacritty.app/Contents/Info.plist"), "<plist/>", 0o444);
        symlink("../../../bin", s("eee-alacritty-0.18.0/Applications/Alacritty.app/Contents/MacOS")).unwrap();
        write(&s("fff-ripgrep-15/bin/rg"), "rg", 0o555);
        for e in walk(&root.join("nix/store")) {
            if e.symlink_metadata().unwrap().is_dir() {
                fs::set_permissions(&e, fs::Permissions::from_mode(0o555)).unwrap();
            }
        }
    }

    fn walk(p: &Path) -> Vec<PathBuf> {
        let mut out = vec![p.to_path_buf()];
        if p.symlink_metadata().unwrap().is_dir() {
            for e in fs::read_dir(p).unwrap() {
                out.extend(walk(&e.unwrap().path()));
            }
        }
        out
    }

    fn paths(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| format!("/nix/store/{n}")).collect()
    }

    #[test]
    fn finds_each_packages_apps() {
        let root = scratch("of");
        store(&root);
        let apps = of(&root, &paths(&["fff-ripgrep-15", "aaa-alacritty-0.17.0", "ddd-firefox-150", "bbb-itsycal-0.15", "eee-alacritty-0.18.0"]));
        let got: Vec<(&str, &str)> = apps.iter().map(|a| (a.name.as_str(), a.source.as_str())).collect();
        assert_eq!(got, [
            ("Alacritty.app", "/nix/store/aaa-alacritty-0.17.0/Applications/Alacritty.app"),
            ("Firefox.app", "/nix/store/ddd-firefox-150/Applications/Firefox.app"),
            ("Itsycal.app", "/nix/store/bbb-itsycal-0.15/Applications/Itsycal.app"),
        ]);
        make_owner_writable(&root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn copies_whole_bundles_and_keeps_them_in_step() {
        let root = scratch("sync");
        store(&root);
        let folder = root.join("home/Applications").join(FOLDER);
        let sync_to = |names: &[&str]| sync(&folder, &of(&root, &paths(names)), &root, true).unwrap();

        sync_to(&["fff-ripgrep-15"]);
        assert!(!folder.exists());

        sync_to(&["aaa-alacritty-0.17.0", "bbb-itsycal-0.15", "ddd-firefox-150"]);
        // alacritty's MacOS, a link out of the bundle: a real folder in the copy.
        let macos = folder.join("Alacritty.app/Contents/MacOS");
        assert!(macos.symlink_metadata().unwrap().is_dir());
        assert_eq!(fs::read_to_string(macos.join("alacritty")).unwrap(), "alacritty 0.17");
        assert_eq!(fs::metadata(macos.join("alacritty")).unwrap().permissions().mode() & 0o777, 0o555);
        let fw = folder.join("Itsycal.app/Contents/Frameworks/K.framework");
        assert_eq!(fs::read_link(fw.join("Versions/Current")).unwrap(), Path::new("A"));
        assert_eq!(fs::read_link(fw.join("K")).unwrap(), Path::new("Versions/Current/K"));
        assert_eq!(fs::read_to_string(fw.join("K")).unwrap(), "framework");
        assert_eq!(fs::read_to_string(folder.join("Firefox.app/Contents/MacOS/firefox")).unwrap(), "firefox 150");
        assert!(!folder.join("Firefox.app").symlink_metadata().unwrap().file_type().is_symlink());
        let list = read_list(&folder);
        assert_eq!(list.get("Alacritty.app").map(|l| l.source.as_str()), Some("/nix/store/aaa-alacritty-0.17.0/Applications/Alacritty.app"));
        assert_eq!(list.len(), 3);

        write(&folder.join("notes.txt"), "mine", 0o644);
        write(&folder.join("Mine.app/Contents/Info.plist"), "mine", 0o644);

        // Unchanged: left as it is (the same file, not a new copy).
        let ino = fs::metadata(macos.join("alacritty")).unwrap().ino();
        sync_to(&["aaa-alacritty-0.17.0", "bbb-itsycal-0.15", "ddd-firefox-150"]);
        assert_eq!(fs::metadata(macos.join("alacritty")).unwrap().ino(), ino);

        // Another version: replaced. Firefox removed. Nothing half done left.
        sync_to(&["eee-alacritty-0.18.0", "bbb-itsycal-0.15"]);
        assert_eq!(fs::read_to_string(macos.join("alacritty")).unwrap(), "alacritty 0.18");
        assert!(!folder.join("Firefox.app").exists());
        let mut names: Vec<String> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, [".nami-apps", "Alacritty.app", "Itsycal.app", "Mine.app", "notes.txt"]);

        remove(&folder.join("Itsycal.app")).unwrap();
        sync_to(&["eee-alacritty-0.18.0", "bbb-itsycal-0.15"]);
        assert!(folder.join("Itsycal.app/Contents/MacOS/Itsycal").is_file());

        sync_to(&["fff-ripgrep-15"]);
        assert!(!folder.join("Alacritty.app").exists() && !folder.join(LIST).exists());
        assert!(folder.join("notes.txt").exists() && folder.join("Mine.app").exists());

        sync_to(&["aaa-alacritty-0.17.0"]);
        remove(&folder.join("notes.txt")).unwrap();
        remove(&folder.join("Mine.app")).unwrap();
        sync_to(&[]);
        assert!(!folder.exists());
        make_owner_writable(&root);
        fs::remove_dir_all(&root).unwrap();
    }

    /// /nix a link to nami's folder (mac_store): the apps are found, named and copied as from
    /// a volume, by their /nix/store paths, never the folder's.
    #[test]
    fn nix_as_a_link_to_a_folder() {
        let root = scratch("folder");
        fs::create_dir_all(root.join(crate::mac_store::LINK)).unwrap();
        symlink(crate::mac_store::LINK, root.join("nix")).unwrap();
        store(&root);
        let app = "/nix/store/aaa-alacritty-0.17.0/Applications/Alacritty.app";
        assert_eq!(follow(&root, Path::new(app)).as_deref(), Some(Path::new(app)));
        assert_eq!(follow(&root, Path::new("/nix/store/ddd-firefox-150/Applications/Firefox.app")).as_deref(), Some(Path::new("/nix/store/ccc-firefox-unwrapped-150/Applications/Firefox.app")));
        let apps = of(&root, &paths(&["aaa-alacritty-0.17.0", "ddd-firefox-150"]));
        assert_eq!(apps.iter().map(|a| a.source.as_str()).collect::<Vec<_>>(), [app, "/nix/store/ddd-firefox-150/Applications/Firefox.app"]);
        let folder = root.join("home/Applications").join(FOLDER);
        sync(&folder, &apps, &root, true).unwrap();
        let macos = folder.join("Alacritty.app/Contents/MacOS");
        assert!(macos.symlink_metadata().unwrap().is_dir(), "copied, its links out of the bundle made real");
        assert_eq!(fs::read_to_string(macos.join("alacritty")).unwrap(), "alacritty 0.17");
        assert_eq!(fs::read_to_string(folder.join("Firefox.app/Contents/MacOS/firefox")).unwrap(), "firefox 150");
        assert_eq!(read_list(&folder).get("Alacritty.app").map(|l| l.source.as_str()), Some(app));
        make_owner_writable(&root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_app_of_its_own_is_left_alone() {
        let root = scratch("own");
        store(&root);
        let folder = root.join("Applications").join(FOLDER);
        write(&folder.join("Alacritty.app/Contents/Info.plist"), "my own build", 0o644);
        sync(&folder, &of(&root, &paths(&["aaa-alacritty-0.17.0"])), &root, false).unwrap();
        assert_eq!(fs::read_to_string(folder.join("Alacritty.app/Contents/Info.plist")).unwrap(), "my own build");
        assert!(read_list(&folder).is_empty());
        make_owner_writable(&root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_casks_app_is_listed_as_one() {
        let root = scratch("cask");
        store(&root);
        let folder = root.join("home/Applications").join(FOLDER);
        let mut apps = of(&root, &paths(&["bbb-itsycal-0.15", "aaa-alacritty-0.17.0"]));
        apps.iter_mut().find(|a| a.name == "Itsycal.app").unwrap().cask = Some("itsycal".into());
        sync(&folder, &apps, &root, true).unwrap();
        let text = fs::read_to_string(folder.join(LIST)).unwrap();
        assert!(text.contains("Itsycal.app\t/nix/store/bbb-itsycal-0.15/Applications/Itsycal.app\tcask:itsycal\n"), "{text}");
        assert!(text.contains("Alacritty.app\t/nix/store/aaa-alacritty-0.17.0/Applications/Alacritty.app\n"), "{text}");
        let list = read_list(&folder);
        assert_eq!(list["Itsycal.app"].cask.as_deref(), Some("itsycal"));
        assert_eq!(list["Alacritty.app"].cask, None);
        // The same app again: as it is (a cask's that updated itself isn't replaced).
        let ino = fs::metadata(folder.join("Itsycal.app/Contents/MacOS/Itsycal")).unwrap().ino();
        sync(&folder, &apps, &root, true).unwrap();
        assert_eq!(fs::metadata(folder.join("Itsycal.app/Contents/MacOS/Itsycal")).unwrap().ino(), ino);
        make_owner_writable(&root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_casks_fonts_are_copied_and_taken_away() {
        let root = scratch("fonts");
        let kept = root.join("kept");
        write(&kept.join("Agy Mono.ttf"), "font 1", 0o444);
        write(&kept.join("Agy Sans.otf"), "font 2", 0o444);
        let folder = root.join("home/Library/Fonts");
        let list = root.join("home/Library/Application Support/nami/fonts");
        write(&folder.join("Mine.ttf"), "mine", 0o644);
        write(&folder.join("Agy Sans.otf"), "someone else's", 0o644);
        let both = [("Agy Mono.ttf".to_string(), kept.join("Agy Mono.ttf")), ("Agy Sans.otf".to_string(), kept.join("Agy Sans.otf"))];
        sync_fonts(&folder, &list, &both).unwrap();
        assert_eq!(fs::read_to_string(folder.join("Agy Mono.ttf")).unwrap(), "font 1");
        assert!(!folder.join("Agy Mono.ttf").symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(folder.join("Agy Sans.otf")).unwrap(), "someone else's");
        assert_eq!(read_fonts(&list).keys().collect::<Vec<_>>(), ["Agy Mono.ttf"]);
        // Again: as it is.
        let ino = fs::metadata(folder.join("Agy Mono.ttf")).unwrap().ino();
        sync_fonts(&folder, &list, &both).unwrap();
        assert_eq!(fs::metadata(folder.join("Agy Mono.ttf")).unwrap().ino(), ino);
        // Gone from the profile: removed, and only nami's.
        sync_fonts(&folder, &list, &[]).unwrap();
        assert!(!folder.join("Agy Mono.ttf").exists() && !list.exists());
        assert!(folder.join("Mine.ttf").exists() && folder.join("Agy Sans.otf").exists());
        make_owner_writable(&root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_suite_is_a_folder_of_apps() {
        let root = scratch("suite");
        let s = |p: &str| root.join("nix/store").join(p);
        write(&s("ggg-office/Applications/Office/Word.app/Contents/MacOS/word"), "word", 0o555);
        write(&s("ggg-office/Applications/Office/Shared/x"), "x", 0o444);
        write(&s("ggg-office/Applications/Docs/readme.txt"), "not a suite", 0o444);
        let apps = of(&root, &paths(&["ggg-office"]));
        assert_eq!(apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Office"]);
        let folder = root.join("home/Applications").join(FOLDER);
        sync(&folder, &apps, &root, true).unwrap();
        assert_eq!(fs::read_to_string(folder.join("Office/Word.app/Contents/MacOS/word")).unwrap(), "word");
        assert_eq!(read_list(&folder).keys().collect::<Vec<_>>(), ["Office"]);
        sync(&folder, &[], &root, true).unwrap();
        assert!(!folder.exists());
        make_owner_writable(&root);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn paths_within_a_folder() {
        assert!(within(Path::new("Versions/Current/K")));
        assert!(within(Path::new("Versions/../K")));
        assert!(!within(Path::new("Contents/../../bin")));
        assert!(!within(Path::new("../bin")));
    }
}
