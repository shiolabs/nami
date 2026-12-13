//! Your dotfiles as the files they are: a `home/` folder next to your nami file that mirrors
//! your home. Every file in it is linked to the same place in your home when you apply:
//! home/.config/zed/settings.json is ~/.config/zed/settings.json, home/.gitconfig is
//! ~/.gitconfig. Nothing in the YAML says so; a file taken out of home/ loses its link on the
//! next apply.
//!
//! ```txt
//! ~/.config/nami/
//! ├── user.nami.yaml
//! └── home/
//!     ├── .gitconfig
//!     └── .config/zed/settings.json
//! ```
//!
//! In a config repo, `shared/home/` is every computer's and `<computer>/<login>/home/` this
//! computer's: each is the home/ of a nami file, and a file builds on the set it lists, so
//! per file the computer's own wins over the shared one. Beside a system.nami.yaml, `etc/`
//! mirrors the computer's /etc the same way.
//!
//! A file nami knows a program reads (its package file's `settings-files:`) is linked while
//! that program is installed. The explicit `~/<path>: { source: ./... }` form keeps working,
//! for a file of another name or one file in two places, and wins over home/.

use std::path::{Path, PathBuf};

use serde_yaml::{Mapping, Value};

/// The folder next to a person's nami file that mirrors their home.
pub const HOME: &str = "home";
/// The folder next to a computer's nami file that mirrors its /etc.
pub const ETC: &str = "etc";
/// Paths in your home nami keeps itself: never linked from home/.
const NAMIS: &[&str] = &[".config/nami/", ".local/state/nami/", ".cache/"];

/// Names in home/ that are never linked: git's folder, nami's backups, editors' swap files.
pub fn left_out_name(name: &str) -> bool {
    name == ".git"
        || name == ".DS_Store"
        || name.ends_with(".nami-backup")
        || name.contains(".nami-backup-")
        || name.ends_with(".swp")
        || name.ends_with(".nami-tmp")
        || (name.starts_with(".#") && name.len() > 2)
}

/// Whether ~/`rel` may come from home/.
pub fn linkable(rel: &str) -> bool {
    crate::home::check_rel(rel).is_ok() && !NAMIS.iter().any(|n| rel.starts_with(n) || format!("{rel}/") == *n)
}

/// Every file in `dir`, as paths in it, sorted: plain files and links, never folders.
pub fn files_in(dir: &Path) -> Vec<String> {
    fn go(dir: &Path, rel: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if left_out_name(&name) {
                continue;
            }
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            match e.path().symlink_metadata() {
                Ok(m) if m.is_dir() => go(&e.path(), &r, out),
                Ok(m) if m.is_file() || m.file_type().is_symlink() => out.push(r),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    go(dir, "", &mut out);
    out.sort();
    out
}

/// Whether `own` (a nami file's own value) says itself where `key` comes from: in `files:`,
/// or under a package.
fn says(own: &Value, key: &str) -> bool {
    own.get("files").and_then(|f| f.get(key)).is_some()
        || own.get("packages").and_then(Value::as_sequence).into_iter().flatten().any(|p| {
            p.as_mapping().filter(|m| m.len() == 1).and_then(|m| m.values().next()).and_then(|s| s.get(key)).is_some()
        })
}

/// `{ source: ./home/... }`.
pub fn source(repo: &str) -> Value {
    Value::Mapping(Mapping::from_iter([(Value::from("source"), Value::String(format!("./{repo}")))]))
}

/// The `files:` entries a nami file's folder gives: each file in home/ (a person's file) as
/// `~/<path>: { source: ./home/<path> }`, or in etc/ (the computer's) as `/etc/<path>`.
/// What the file says itself stays as it says.
pub fn folder_entries(own: &mut Value, base: &Path, person: bool) {
    let (dir, prefix) = if person { (HOME, "~/") } else { (ETC, "/etc/") };
    // A nami file right in your home (an older nami's ~/user.nami.yaml): ~/home is yours.
    let home = std::env::var_os("HOME").map(PathBuf::from).and_then(|h| h.canonicalize().ok());
    if person && home.is_some() && base.canonicalize().ok() == home {
        return;
    }
    // A file read from `/` (or whose folder is the computer's own /etc or /home): no folder of its own.
    let real = base.join(dir).canonicalize().ok();
    if base.canonicalize().is_ok_and(|b| b == Path::new("/")) || real.as_deref().is_some_and(|r| r == Path::new("/etc") || r == Path::new("/home")) {
        return;
    }
    let mut found = Vec::new();
    for rel in files_in(&base.join(dir)) {
        if person && !linkable(&rel) {
            continue;
        }
        if !person && crate::home::check_rel(&rel).is_err() {
            continue;
        }
        let key = format!("{prefix}{rel}");
        if !says(own, &key) {
            found.push((key, source(&format!("{dir}/{rel}"))));
        }
    }
    if found.is_empty() {
        return;
    }
    let Some(m) = own.as_mapping_mut() else { return };
    let files = m.entry("files".into()).or_insert_with(|| Value::Mapping(Mapping::new()));
    if files.is_null() {
        *files = Value::Mapping(Mapping::new());
    }
    if let Some(f) = files.as_mapping_mut() {
        for (k, v) in found {
            f.insert(Value::String(k), v);
        }
    }
}

/// Whether a package's settings file `path` (`~/.claude/rules/*.md`) is ~/`rel`.
pub fn is_path(path: &str, rel: &str) -> bool {
    let Some(p) = path.strip_prefix("~/") else { return false };
    match p.split_once('*') {
        None => p == rel,
        // The folder of a file per name: all of them.
        Some((head, _)) if head.strip_suffix('/') == Some(rel) => true,
        Some((head, tail)) => rel.len() > head.len() + tail.len() && rel.starts_with(head) && rel.ends_with(tail) && !rel[head.len()..rel.len() - tail.len()].contains('/'),
    }
}

/// The package whose program reads ~/`rel`, among nami's own package files with
/// `settings-files:`.
pub fn program_of(rel: &str) -> Option<String> {
    crate::package_settings::builtins().into_iter().find(|d| d.files.iter().any(|f| is_path(&f.path, rel))).map(|d| d.package)
}

/// The package that reads ~/`rel`: one listed in `listed` whose package file says so (your
/// own packages/ folder's, or nami's), else one of nami's own.
pub fn owner(rel: &str, listed: &[String], base: &Path) -> Option<String> {
    listed
        .iter()
        .find_map(|entry| {
            let decl = crate::package_settings::lookup(entry, base).ok().flatten()?;
            decl.files.iter().any(|f| is_path(&f.path, rel)).then(|| crate::config::entry_name(entry).to_string())
        })
        .or_else(|| program_of(rel))
}

/// The entry in `text`'s packages: whose program reads ~/`rel`, as written there
/// (`zed-editor`, `zed-editor@0.150`), by its package file's `settings-files:`.
pub fn listed_owner(text: &str, base: &Path, rel: &str) -> Option<String> {
    crate::config::listed_packages(text).into_iter().find_map(|(name, written)| {
        let key = item_key(&written)?;
        let decl = crate::package_settings::lookup(&name, base).ok().flatten()?;
        decl.files.iter().any(|f| is_path(&f.path, rel)).then_some(key)
    })
}

/// A `packages:` item's name as written: `- git` or `- git:` with its setup under it.
fn item_key(written: &Value) -> Option<String> {
    match written {
        Value::String(s) => Some(s.clone()),
        Value::Mapping(m) if m.len() == 1 => m.keys().next()?.as_str().map(String::from),
        _ => None,
    }
}

/// The plain names of what a loaded value's `packages:` lists.
pub fn listed_names(value: &Value) -> Vec<String> {
    value
        .get("packages")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(|p| match p {
            Value::String(s) => Some(s.clone()),
            Value::Mapping(m) if m.len() == 1 => m.keys().next()?.as_str().map(String::from),
            _ => None,
        })
        .collect()
}

/// The commands a package's program goes by, when not its own name.
const COMMANDS: &[(&str, &[&str])] = &[
    ("zed-editor", &["zeditor", "zed"]),
    ("helix", &["hx"]),
    ("golang", &["go"]),
    ("go", &["go"]),
    ("claude-code", &["claude"]),
    ("neovim", &["nvim"]),
    ("vscode", &["code"]),
];

/// Whether a command of `package`'s is on this computer: in PATH, your apps or the computer's.
pub fn command_here(package: &str) -> bool {
    let plain = crate::config::entry_name(package);
    let names: Vec<&str> = COMMANDS.iter().find(|(p, _)| *p == plain).map(|(_, c)| c.to_vec()).unwrap_or_default().into_iter().chain([plain]).collect();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([home.join(".local/state/nami/profile/bin"), home.join(".local/bin"), crate::migrate::here().join("profiles/default/bin")]);
    dirs.extend(["/run/current-system/sw/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin", "/bin"].map(PathBuf::from));
    names.iter().any(|n| dirs.iter().any(|d| d.join(n).is_file()))
}

/// Whether a command of `package`'s is here from outside nami: in PATH or the usual places,
/// but not in nami's own profiles, where the setup says what's there. (A program the apply
/// takes out is still in the profile while it runs.)
pub fn command_outside_nami(package: &str) -> bool {
    let plain = crate::config::entry_name(package);
    let names: Vec<&str> = commands_of(plain).into_iter().chain([plain]).collect();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let nami = [home.join(".local/state/nami/profile"), crate::migrate::here(), PathBuf::from(format!("/{}", crate::migrate::VAR)), PathBuf::from("/run/current-system")];
    let nami_real: Vec<PathBuf> = nami.iter().filter_map(|n| n.canonicalize().ok()).collect();
    let ours = |d: &Path| {
        let real = d.canonicalize().unwrap_or_else(|_| d.to_path_buf());
        nami.iter().any(|n| d.starts_with(n)) || nami_real.iter().any(|n| real.starts_with(n))
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([home.join(".local/bin")]);
    dirs.extend(["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin", "/bin"].map(PathBuf::from));
    names.iter().any(|n| dirs.iter().filter(|d| !ours(d)).any(|d| d.join(n).is_file()))
}

fn commands_of(package: &str) -> Vec<&'static str> {
    COMMANDS.iter().find(|(p, _)| *p == package).map(|(_, c)| c.to_vec()).unwrap_or_default()
}

/// Whether `package` is installed for you: in your setup (`listed`) or the computer's, or as a
/// command from outside nami. A listed entry of another source counts by its name or its
/// command: `cask:zed` is zed-editor.
pub fn installed(package: &str, listed: &[String], system: &[String]) -> bool {
    let plain = crate::index::split_version(crate::config::entry_name(package)).0;
    let named = |l: &String| {
        let l = crate::config::source_of(l).map_or(l.as_str(), |_| l.split_once(':').map_or(l.as_str(), |(_, n)| n));
        let l = crate::index::split_version(crate::config::entry_name(l)).0;
        l == plain || commands_of(plain).contains(&l)
    };
    listed.iter().any(named) || system.iter().any(named) || command_outside_nami(plain)
}

/// The computer's packages, as its nami file lists them (empty when it can't be read).
pub fn system_packages() -> Vec<String> {
    std::fs::read_to_string(crate::config::system_file()).map(|t| crate::config::listed_packages(&t).into_iter().map(|(n, _)| n).collect()).unwrap_or_default()
}

/// Whether a loaded `files:` entry for ~/`rel` is home/'s own: `{ source: <...>/home/<rel> }`.
pub fn from_home_dir(rel: &str, v: &Value) -> bool {
    let Some(src) = v.as_mapping().filter(|m| m.len() == 1).and_then(|m| m.get("source")).and_then(Value::as_str) else { return false };
    src.ends_with(&format!("/{HOME}/{rel}"))
}

/// home/'s files whose program isn't installed: taken out of `value` (a person's whole file,
/// loaded), to be linked once it is. Returns each path (`~/...`) with its package.
pub fn leave_out_uninstalled(value: &mut Value, base: &Path) -> Vec<(String, String)> {
    let listed = listed_names(value);
    let mut system: Option<Vec<String>> = None;
    let mut out = Vec::new();
    let Some(files) = value.get_mut("files").and_then(Value::as_mapping_mut) else { return out };
    let keys: Vec<Value> = files.keys().cloned().collect();
    for k in keys {
        let Some(rel) = k.as_str().and_then(|k| k.strip_prefix("~/")).map(String::from) else { continue };
        if !files.get(&k).is_some_and(|v| from_home_dir(&rel, v)) {
            continue;
        }
        let Some(pkg) = owner(&rel, &listed, base) else { continue };
        let system = system.get_or_insert_with(system_packages);
        if !installed(&pkg, &listed, system) {
            files.remove(&k);
            out.push((format!("~/{rel}"), pkg));
        }
    }
    out
}

thread_local! {
    static WAITING: std::cell::RefCell<Vec<(String, String)>> = Default::default();
}

pub fn set_waiting(w: Vec<(String, String)>) {
    WAITING.with(|x| *x.borrow_mut() = w);
}

/// home/'s files the last file loaded left out (`~/...`), each with the package it waits for.
pub fn waiting() -> Vec<(String, String)> {
    WAITING.with(|x| x.borrow().clone())
}

/// The home/ folders a person's nami file `file` has: its own (this computer's, in a config
/// repo), and the one beside the set it builds on (the shared one), when it lists one here.
pub fn home_dirs(file: &Path) -> (PathBuf, Option<PathBuf>) {
    let base = crate::cmd::files::base_of(file);
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let shared = crate::config::listed_packages(&text).into_iter().map(|(n, _)| n).find(|n| crate::config::is_set_file(n) && !crate::layers::is_remote(n)).and_then(|set| {
        let path = crate::oldnames::find(&base.join(&set));
        let dir = path.parent()?.to_path_buf();
        Some(dir.canonicalize().unwrap_or(dir).join(HOME))
    });
    (base.join(HOME), shared)
}

/// Where a file you keep goes: the shared home/ when there is one, or with `this_computer`
/// (and without one) the nami file's own.
pub fn home_dir_for(file: &Path, this_computer: bool) -> PathBuf {
    let (own, shared) = home_dirs(file);
    match shared {
        Some(s) if !this_computer => s,
        _ => own,
    }
}

/// Whether `dir`, or the folder it would be made in, can be written to.
pub fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Some(at) = dir.ancestors().find(|a| a.exists()) else { return false };
    let Ok(c) = std::ffi::CString::new(at.as_os_str().as_bytes()) else { return false };
    // SAFETY: a valid C string; access() only reads it.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

// ---------- files you could keep ----------

/// Settings files people often have, offered when they're files of their own in your home.
pub const COMMON: &[&str] = &[
    ".bashrc", ".zshrc", ".zshenv", ".profile", ".bash_profile", ".gitconfig", ".config/git/config", ".config/git/ignore", ".vimrc", ".tmux.conf",
    ".inputrc", ".npmrc", ".wezterm.lua", ".ssh/config", ".editorconfig", ".config/starship.toml", ".config/nvim/init.lua", ".config/nvim/init.vim",
    ".config/helix/config.toml", ".config/Code/User/settings.json", ".config/zed/settings.json", ".config/ghostty/config", ".config/kitty/kitty.conf",
    ".config/alacritty/alacritty.toml", ".config/fish/config.fish", ".config/tmux/tmux.conf",
];

/// Folders in ~/.config that are an app's own data, never offered whole.
const NOT_SETTINGS: &[&str] = &[
    "nami", "google-chrome", "chromium", "BraveSoftware", "Code", "VSCodium", "discord", "Slack", "Signal", "Element", "Electron", "pulse", "dconf",
    "ibus", "systemd", "autostart", "menus", "Trolltech.conf", "mimeapps.list", "user-dirs.dirs", "user-dirs.locale", "gnome-session", "evolution",
    "libreoffice", "obs-studio", "spotify", "Microsoft", "unity3d", "JetBrains", "go", "environment.d", "fontconfig", "gtk-3.0", "gtk-4.0", "dbus-1",
];

/// Parts of a name that mean an app's state, not its settings.
const STATE_WORDS: &[&str] = &["cache", "history", "log", "logs", "state", "lock", "sock", "socket", "pid", "session", "sessions", "tmp", "temp", "crash", "backup", "trash", "recent", "storage", "cookies", "db", "sqlite"];

/// The largest file offered: settings are small.
pub const LARGEST: u64 = 256 * 1024;

/// Why ~/`rel` (in `home`) isn't a file to keep, or None.
pub fn not_settings(home: &Path, rel: &str) -> Option<&'static str> {
    let path = home.join(rel);
    let Ok(meta) = path.symlink_metadata() else { return Some("not there") };
    if meta.file_type().is_symlink() {
        return Some("a link");
    }
    if !meta.is_file() {
        return Some("not a plain file");
    }
    let low = rel.to_ascii_lowercase();
    let state = low.split('/').any(|part| part.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| STATE_WORDS.contains(&w)));
    if state || low.ends_with("_history") || low.ends_with("history") {
        return Some("an app's state (cache, history, logs)");
    }
    if meta.len() > LARGEST {
        return Some("large");
    }
    let Ok(head) = std::fs::read(&path) else { return Some("can't be read") };
    if head.iter().take(8192).any(|b| *b == 0) || std::str::from_utf8(&head).is_err() {
        return Some("not text");
    }
    None
}

/// A file nami could keep, and why it's offered.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Candidate {
    /// In your home, without `~/`.
    pub file: String,
    /// The package whose program reads it, when nami knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// `settings` (an installed program's, as its package file says), `dotfile` (one people
    /// often have) or `folder` (in an installed program's folder in ~/.config).
    pub kind: &'static str,
    /// Secrets in it, as where they are (`oauth_token, line 3`): sealed before git gets them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
}

/// The files in `home_dir` worth keeping that nami doesn't keep yet: installed programs'
/// settings files, common dotfiles, and the files of ~/.config/<program>/ for programs
/// that are here. `kept` is what nami keeps already (home/'s files, your file's entries).
pub fn candidates(home_dir: &Path, kept: &[String], listed: &[String], base: &Path) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    let system = system_packages();
    let offer = |rel: String, package: Option<String>, kind: &'static str, out: &mut Vec<Candidate>| {
        if !linkable(&rel) || kept.contains(&rel) || out.iter().any(|c| c.file == rel) || not_settings(home_dir, &rel).is_some() {
            return;
        }
        let text = std::fs::read_to_string(home_dir.join(&rel)).unwrap_or_default();
        let secrets = crate::home_secrets::find(&rel, &text).into_iter().map(|s| s.said()).collect();
        out.push(Candidate { file: rel, package, kind, secrets });
    };
    // Installed programs' settings files.
    let mut decls = crate::package_settings::builtins();
    for entry in listed {
        if let Some(d) = crate::package_settings::lookup(entry, base).ok().flatten()
            && !decls.iter().any(|x| x.package == d.package)
        {
            decls.push(d);
        }
    }
    for d in decls.iter().filter(|d| installed(&d.package, listed, &system)) {
        for f in &d.files {
            let Some(p) = f.path.strip_prefix("~/") else { continue };
            match p.split_once('*') {
                None => offer(p.to_string(), Some(d.package.clone()), "settings", &mut out),
                Some((head, _)) => {
                    let dir = head.rsplit_once('/').map_or("", |(d, _)| d);
                    for name in std::fs::read_dir(home_dir.join(dir)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()) {
                        let rel = if dir.is_empty() { name } else { format!("{dir}/{name}") };
                        if is_path(&f.path, &rel) {
                            offer(rel, Some(d.package.clone()), "settings", &mut out);
                        }
                    }
                }
            }
        }
    }
    for rel in COMMON {
        let package = program_of(rel);
        offer(rel.to_string(), package, "dotfile", &mut out);
    }
    // ~/.config/<program>/ for programs here: small folders of text only.
    let mut dirs: Vec<String> = std::fs::read_dir(home_dir.join(".config")).into_iter().flatten().flatten().filter(|e| e.path().symlink_metadata().is_ok_and(|m| m.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    dirs.sort();
    for name in dirs {
        if NOT_SETTINGS.contains(&name.as_str()) || !(command_here(&name) || listed.iter().any(|l| crate::config::entry_name(l) == name)) {
            continue;
        }
        let rels: Vec<String> = files_in(&home_dir.join(".config").join(&name)).into_iter().map(|r| format!(".config/{name}/{r}")).collect();
        let fit: Vec<&String> = rels.iter().filter(|r| not_settings(home_dir, r).is_none()).collect();
        let size: u64 = fit.iter().filter_map(|r| home_dir.join(r).metadata().ok()).map(|m| m.len()).sum();
        if fit.is_empty() || fit.len() > 40 || size > 1024 * 1024 {
            continue;
        }
        for r in fit {
            offer(r.clone(), owner(r, listed, base), "folder", &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-dotfiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn home_mirrors_your_home() {
        let d = tmp("mirror");
        write(&d.join("home/.gitconfig"), "[user]\n");
        write(&d.join("home/.config/zed/settings.json"), "{}");
        write(&d.join("home/.config/zed/settings.json.nami-backup"), "{}");
        write(&d.join("home/.git/config"), "");
        write(&d.join("home/.config/nami/user.nami.yaml"), "");
        assert_eq!(files_in(&d.join("home")), [".config/nami/user.nami.yaml", ".config/zed/settings.json", ".gitconfig"]);
        let mut own: Value = serde_yaml::from_str("packages:\n  - git:\n      ~/.gitconfig: { source: ./mine/gitconfig }\n").unwrap();
        folder_entries(&mut own, &d, true);
        // nami's own folder and what the file says itself stay out.
        let files = own["files"].as_mapping().unwrap();
        assert_eq!(files.len(), 1, "{own:?}");
        assert_eq!(files[&Value::from("~/.config/zed/settings.json")], source("home/.config/zed/settings.json"));
        assert!(from_home_dir(".config/zed/settings.json", &files[&Value::from("~/.config/zed/settings.json")]));
        // A computer's etc/.
        write(&d.join("etc/ssh/sshd_config.d/10-mine.conf"), "PasswordAuthentication no\n");
        let mut sys = Value::Mapping(Mapping::new());
        folder_entries(&mut sys, &d, false);
        assert_eq!(sys["files"]["/etc/ssh/sshd_config.d/10-mine.conf"], source("etc/ssh/sshd_config.d/10-mine.conf"));
        // A file read from `/`: never the computer's /etc or everyone's /home.
        for person in [false, true] {
            let mut v = Value::Mapping(Mapping::new());
            folder_entries(&mut v, Path::new("/"), person);
            assert!(v.get("files").is_none());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_programs_file_is_its_package() {
        assert!(is_path("~/.claude/rules/*.md", ".claude/rules/go.md"));
        assert!(!is_path("~/.claude/rules/*.md", ".claude/rules/a/go.md"));
        assert!(!is_path("~/.claude/rules/*.md", ".claude/rules/.md"));
        assert_eq!(program_of(".config/zed/settings.json").as_deref(), Some("zed-editor"));
        assert_eq!(program_of(".config/nope/x.json"), None);
        let base = Path::new("/nowhere");
        assert_eq!(listed_owner("packages:\n  - jq\n  - zed-editor\n", base, ".config/zed/keymap.json").as_deref(), Some("zed-editor"));
        assert_eq!(listed_owner("packages:\n  - jq\n", base, ".config/zed/keymap.json"), None);
        assert_eq!(owner(".config/helix/config.toml", &["jq".into()], base).as_deref(), Some("helix"));
    }

    #[test]
    fn a_programs_file_waits_for_its_program() {
        let d = tmp("waits");
        let mut v: Value = serde_yaml::from_str(&format!(
            "packages: [jq]\nfiles:\n  ~/.config/zed/settings.json: {{ source: {0}/home/.config/zed/settings.json }}\n  ~/.vimrc: {{ source: {0}/home/.vimrc }}\n  ~/.config/zed/keymap.json: {{ source: ./mine/keymap.json }}\n",
            d.display()
        ))
        .unwrap();
        // (No Zed on the computer that runs the tests: its command isn't there.)
        if command_here("zed-editor") {
            return;
        }
        let out = leave_out_uninstalled(&mut v, &d);
        assert_eq!(out, [("~/.config/zed/settings.json".to_string(), "zed-editor".to_string())]);
        let files = v["files"].as_mapping().unwrap();
        assert!(files.contains_key("~/.vimrc") && files.contains_key("~/.config/zed/keymap.json"), "the explicit form and files of no program stay");
        // Listed: linked.
        let mut v: Value = serde_yaml::from_str(&format!("packages: [zed-editor]\nfiles:\n  ~/.config/zed/settings.json: {{ source: {}/home/.config/zed/settings.json }}\n", d.display())).unwrap();
        assert!(leave_out_uninstalled(&mut v, &d).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A program counts by its listed entry of any source, or a command from outside nami: one
    /// only nami's profile still has is going with this apply.
    #[test]
    fn installed_means_in_the_setup_or_outside_nami() {
        assert!(installed("zed-editor", &["cask:zed".into()], &[]));
        assert!(installed("helix", &["nixpkgs:helix@25.01".into()], &[]));
        assert!(installed("zed-editor", &[], &["zed-editor".into()]));
        assert!(!installed("nami-no-such-program", &["jq".into()], &[]));
        if Path::new("/bin/sh").is_file() {
            assert!(command_outside_nami("sh"), "sh from the distribution");
        }
    }

    #[test]
    fn shared_home_unless_this_computer() {
        let d = tmp("dirs");
        write(&d.join("shared/user.nami.yaml"), "packages: [jq]\n");
        write(&d.join("laptop/ada/user.nami.yaml"), "packages:\n  - ../../shared/user.nami.yaml\n");
        let file = d.join("laptop/ada/user.nami.yaml");
        assert_eq!(home_dirs(&file), (d.join("laptop/ada/home"), Some(d.join("shared/home"))));
        assert_eq!(home_dir_for(&file, false), d.join("shared/home"));
        assert_eq!(home_dir_for(&file, true), d.join("laptop/ada/home"));
        write(&d.join("solo/user.nami.yaml"), "packages: [jq]\n");
        assert_eq!(home_dir_for(&d.join("solo/user.nami.yaml"), false), d.join("solo/home"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_could_be_kept() {
        let d = tmp("candidates");
        let home = d.join("home");
        write(&home.join(".gitconfig"), "[user]\n\tname = Ada\n");
        write(&home.join(".zshrc"), "export GITHUB_TOKEN=gh\x70_abcdefghijklmnopqrstuvwxyz0123456789\n");
        write(&home.join(".bash_history"), "ls\n");
        write(&home.join(".config/helix/config.toml"), "theme = \"onedark\"\n");
        std::fs::create_dir_all(home.join(".config/zed")).unwrap();
        std::os::unix::fs::symlink(home.join(".gitconfig"), home.join(".config/zed/settings.json")).unwrap();
        std::fs::write(home.join(".vimrc"), [0u8, 1, 2]).unwrap();
        let c = candidates(&home, &[".bashrc".into()], &["helix".into()], &d);
        let files: Vec<&str> = c.iter().map(|c| c.file.as_str()).collect();
        assert!(files.contains(&".config/helix/config.toml") && files.contains(&".gitconfig") && files.contains(&".zshrc"), "{files:?}");
        assert!(!files.contains(&".vimrc") && !files.contains(&".bash_history") && !files.contains(&".config/zed/settings.json"), "{files:?}");
        let helix = c.iter().find(|c| c.file == ".config/helix/config.toml").unwrap();
        assert_eq!((helix.package.as_deref(), helix.kind), (Some("helix"), "settings"));
        assert_eq!(c.iter().find(|c| c.file == ".zshrc").unwrap().secrets, ["GITHUB_TOKEN, line 1"]);
        assert_eq!(not_settings(&home, ".bash_history"), Some("an app's state (cache, history, logs)"));
        assert_eq!(not_settings(&home, ".config/nope"), Some("not there"));
        assert_eq!(not_settings(&home, ".config/helix/config.toml"), None);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
