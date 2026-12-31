//! The nami file: its format, its docs (`nami options`), `nami check` and `nami export`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use crate::home;
use crate::index::Index;
use crate::profile::Manifest;
use crate::secrets::Kind;
use crate::store::Cache;

macro_rules! sealed_example {
    () => {
        "YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSB0cmF5LWV4YW1wbGUK"
    };
}

// Must come after sealed_example!, which options.rs and the tests use.
mod check;
pub mod computer;
mod elsewhere;
mod merge;
mod options;
mod packages;
mod provides;
mod read;

pub use check::*;
pub use elsewhere::*;
pub use merge::*;
pub use options::*;
pub use packages::*;
pub use read::*;

/// nami file. Unknown keys are errors, so typos don't silently do nothing.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub packages: Vec<String>,
    /// Extra binary caches, tried after cache.nixos.org and before building locally.
    #[serde(default)]
    pub caches: Vec<Cache>,
    /// Where a copy of everything from outside nixpkgs is kept, by its hash (keep.rs).
    #[serde(default)]
    pub keep: Option<String>,
    /// After each apply, delete all but the newest N changes.
    #[serde(default, rename = "history")]
    pub history: Option<usize>,
    /// When old changes go: `30d`, `off` or `{ older-than, keep }`. Unset: 30 days, newest 3 kept.
    #[serde(default, deserialize_with = "crate::cleanup::deserialize")]
    pub cleanup: Option<crate::cleanup::Policy>,
    #[serde(default)]
    pub home: Option<home::Home>,
    /// GSettings/dconf: schema -> key -> value.
    #[serde(default)]
    pub settings: Option<crate::settings::Settings>,
    #[serde(default)]
    pub unfree: Option<bool>,
    /// systemd units: name -> true for a package's unit, or settings (services.rs).
    #[serde(default)]
    pub services: serde_yaml::Mapping,
    /// Files under /etc, system file only: path -> text, settings or `{ source: ... }`.
    #[serde(default)]
    pub files: serde_yaml::Mapping,
    #[serde(default)]
    pub os: Option<computer::Os>,
    /// Libraries swapped into packages without rebuilding: package -> recipe replacing it.
    #[serde(default)]
    pub replace: std::collections::BTreeMap<String, String>,
    /// The same in one package only, from `- firefox: { replace: ... }`.
    #[serde(default, rename = "replace-in")]
    pub replace_in: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
}

impl Config {
    pub fn allow_unfree(&self) -> bool {
        self.unfree.unwrap_or(true)
    }

    pub fn replace_plan(&self) -> crate::replace::Plan {
        crate::replace::Plan { everywhere: self.replace.clone(), only: self.replace_in.clone() }
    }
}

/// nami file names: ~/.config/nami/user.nami, /etc/nami/system.nami and project.nami. Sets are any name.nami.
pub const USER_FILE: &str = "user.nami";
pub const SYSTEM_FILE: &str = "system.nami";
pub const PROJECT_FILE: &str = "project.nami";
/// In a config repo: what the computers share, each listed by the computers that use it.
pub const SHARED_DIR: &str = "shared";
/// At the top of a config repo: a bare name in `packages:` is looked up here.
pub const PACKAGES_DIR: &str = "packages";

/// The login whose folder `dir` is, as <computer>/<login>/ with a user.nami.
pub fn person_of(dir: &std::path::Path) -> Option<String> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let computer = dir.parent()?;
    (crate::oldnames::is_file(&dir.join(USER_FILE)) && crate::oldnames::is_file(&computer.join(SYSTEM_FILE)) && !name.starts_with('.') && name != SHARED_DIR).then_some(name)
}

pub fn person_file(computer: &std::path::Path, login: &str) -> std::path::PathBuf {
    crate::oldnames::find(&computer.join(login).join(USER_FILE))
}

pub fn people(computer: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(computer)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| crate::oldnames::is_file(&e.path().join(USER_FILE)))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && n != SHARED_DIR)
        .collect();
    names.sort();
    names
}

pub fn is_computer_dir(dir: &std::path::Path) -> bool {
    crate::oldnames::is_file(&dir.join(SYSTEM_FILE)) || !people(dir).is_empty()
}

pub fn computers(top: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(top)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| is_computer_dir(&e.path()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && n != SHARED_DIR)
        .collect();
    names.sort();
    names
}

/// Whether `dir` is at the top of a repo: a computer's folder or an OS variant's.
pub fn in_config_repo(dir: &std::path::Path) -> bool {
    let Ok(dir) = std::fs::canonicalize(dir) else { return false };
    dir.parent().is_some_and(|top| top.join(".git").exists())
}

pub fn hostname() -> Option<String> {
    if crate::index::MAC {
        return crate::sys::hostname();
    }
    let h = std::fs::read_to_string("/proc/sys/kernel/hostname").ok()?;
    Some(h.trim().to_string()).filter(|h| !h.is_empty())
}

/// The repo's computer to use: the one named, else its only one, else the one named `here`.
pub fn computer_dir(top: &std::path::Path, name: Option<&str>, here: Option<&str>) -> anyhow::Result<std::path::PathBuf> {
    let all = computers(top);
    let which = match name {
        Some(n) => all.iter().find(|a| *a == n).ok_or_else(|| anyhow::anyhow!("{}: no computer {n} there (a folder {n}/ with system.nami, or people's <login>/user.nami); its computers: {}", top.display(), list_or_none(&all)))?,
        // A repo that is one computer or OS has its files at the top.
        None if all.is_empty() && is_computer_dir(top) => return Ok(top.to_path_buf()),
        None if all.len() == 1 => &all[0],
        None => match here.and_then(|h| all.iter().find(|a| *a == h)) {
            Some(a) => a,
            None if all.is_empty() => anyhow::bail!("{}: no computer there (a folder named after it, with its system.nami and each person's <login>/user.nami)", top.display()),
            None => {
                let mine = here.map(|h| format!(" none is named after this one ({h}), so")).unwrap_or_default();
                anyhow::bail!("{} has several computers ({}):{mine} name which, as {}/{}", top.display(), all.join(", "), top.display(), all[0])
            }
        },
    };
    Ok(top.join(which))
}

fn list_or_none(all: &[String]) -> String {
    if all.is_empty() { "none".into() } else { all.join(", ") }
}

/// /etc/nami/system.nami, or under an older name (system.nami, computer.nami) while it has one.
pub fn system_file() -> std::path::PathBuf {
    system_file_in(&std::path::PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())))
}

pub fn system_file_in(root: &Path) -> std::path::PathBuf {
    crate::oldnames::find(&root.join("etc/nami").join(SYSTEM_FILE))
}

/// Your user.nami: ~/.config/nami/user.nami (`$XDG_CONFIG_HOME/nami/user.nami` when that's
/// set), or ~/user.nami in a home that has one: it keeps working. A new one goes in the
/// config folder.
pub fn user_file() -> std::path::PathBuf {
    user_file_in(&std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default())
}

pub fn user_file_in(home: &Path) -> std::path::PathBuf {
    user_file_with(home, std::env::var_os("XDG_CONFIG_HOME").as_deref())
}

/// Where a person's user.nami goes: `$XDG_CONFIG_HOME/nami` when that's set to a full
/// path, else ~/.config/nami.
pub fn user_dir_with(home: &Path, xdg_config_home: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    match xdg_config_home.map(Path::new).filter(|p| p.is_absolute()) {
        Some(x) => x.join("nami"),
        None => home.join(".config/nami"),
    }
}

pub fn user_file_with(home: &Path, xdg_config_home: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    let top = crate::oldnames::find(&home.join(USER_FILE));
    let mine = user_dir_with(home, xdg_config_home);
    // tray's ~/.config/tray, until nami moves it.
    let config = if mine.exists() { mine.clone() } else { mine.with_file_name("tray") };
    let inside = crate::oldnames::find(&config.join(USER_FILE));
    let inside = if inside.symlink_metadata().is_ok() { inside } else { mine.join(USER_FILE) };
    let there = |p: &Path| p.symlink_metadata().is_ok();
    // One linked to the other is one file.
    let same = || std::fs::canonicalize(&top).ok().is_some_and(|t| std::fs::canonicalize(&inside).ok() == Some(t));
    match (there(&top), there(&inside)) {
        (true, true) if same() => top,
        (true, true) => {
            note_once(&format!("{} and {} are both there: nami uses {}. Move what you want to keep into one of them and delete the other", shown(&top), shown(&inside), shown(&top)));
            top
        }
        (true, false) => top,
        _ => inside,
    }
}

/// A path as it's shown to people: in their home folder, with ~.
pub fn shown(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    match path.strip_prefix(&home) {
        Ok(rel) if !home.as_os_str().is_empty() && home != Path::new("/") => format!("~/{}", rel.display()),
        _ => path.display().to_string(),
    }
}

/// Whether unfree packages may be installed, per the file last applied or your user.nami.
pub fn unfree_allowed(managed: Option<&std::path::Path>) -> bool {
    let file = managed.map(std::path::Path::to_path_buf).unwrap_or_else(user_file);
    std::fs::read_to_string(file).ok()
        .and_then(|t| crate::yaml_text::from_str(&t).ok())
        .and_then(|v| v.get("unfree").and_then(serde_yaml::Value::as_bool))
        .unwrap_or(true)
}

pub const TOP_KEYS: &[&str] = &["format", "packages", "caches", "keep", "history", "cleanup", "settings", "unfree", "services", "files", "replace", "replace-in"];

pub(crate) fn absolute(base: &Path) -> std::path::PathBuf {
    let base = if base.as_os_str().is_empty() { Path::new(".") } else { base };
    base.canonicalize().unwrap_or_else(|_| base.to_path_buf())
}


thread_local! {
    /// Package folders loaded so far: name in `packages:` -> what it sets up.
    static FOLDERS: std::cell::RefCell<std::collections::BTreeMap<String, serde_yaml::Mapping>> = Default::default();
    /// Folders the top file leaves out with `without:`, wherever they're listed.
    static LEFT_OUT: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    /// Login screens the computer doesn't use, left out as `without:` does.
    static UNUSED: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    /// Files that listed an unused one; desktops still do, like niri without GDM.
    /// The parts the top file picks (its `desktop:`, `login-screen:` and `kernel:`), by name; those
    /// nothing lists, listed for it; and the others that provide one, left out (provides.rs).
    static PICKED: std::cell::RefCell<std::collections::BTreeMap<&'static str, Vec<String>>> = Default::default();
    /// Package folders this file and what it lists have, of all in FOLDERS.
    static THIS_FILES: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    /// Package folders that are a component for namiOS's desktop and nothing else ([`crate::components::alone`]).
    static COMPONENTS: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    static BROUGHT: std::cell::RefCell<Vec<String>> = Default::default();
    /// What the packages it lists leave out (a distribution's own `without:`), wherever it's listed
    /// but in the top file itself.
    static THEIR_WITHOUT: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    static NOT_PICKED: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    /// The last file's [`NOT_PICKED`], kept once it's read: `nami check` finds them in its
    /// `packages`, and they aren't the catalog's.
    static SET_ASIDE: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    static LISTED_UNUSED: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
}

pub fn is_package_file(name: &str) -> bool {
    FOLDERS.with(|f| f.borrow().contains_key(crate::index::split_version(name).0))
}

/// What a listed package folder sets up besides its program; a computer nami didn't make goes without.
pub fn package_setup(name: &str) -> Vec<String> {
    let name = crate::index::split_version(name).0;
    let Some(m) = FOLDERS.with(|f| f.borrow().get(name).cloned()) else { return Vec::new() };
    let count = |k: &str| m.get(k).map_or(0, |v| v.as_sequence().map(Vec::len).or(v.as_mapping().map(serde_yaml::Mapping::len)).unwrap_or(1));
    let mut out = Vec::new();
    let mut say = |k: &str, one: &str, many: &str| match count(k) {
        0 => {}
        1 => out.push(one.to_string()),
        _ => out.push(many.to_string()),
    };
    say("services", "its service", "its services");
    say("groups", "its group", "its groups");
    say("files", "its file", "its files");
    say("login", "its login rules", "its login rules");
    say("setuid", "a program that acts as root", "programs that act as root");
    say("name-lookup", "its name lookup", "its name lookup");
    say("drivers", "its drivers", "its drivers");
    say("libraries", "libraries for programs built for other distributions", "libraries for programs built for other distributions");
    say("boot", "its boot parts", "its boot parts");
    say("settings", "its desktop settings", "its desktop settings");
    say("env", "its environment", "its environment");
    say("packages", "what it brings along", "what it brings along");
    out
}

/// Whether `name` is a set: a package folder with no program or output of that name in the
/// catalog, or a component, which has none whatever the catalog has by its name.
pub fn is_set(name: &str, index: &Index) -> bool {
    if COMPONENTS.with(|p| p.borrow().contains(name)) {
        return true;
    }
    let program = index.get(name).is_ok() || name.rsplit_once('.').is_some_and(|(n, out)| index.get(n).is_ok_and(|p| p.outputs.contains_key(out)));
    is_package_file(name) && !program
}

pub fn is_set_file(entry: &str) -> bool {
    if crate::layers::is_remote(entry) {
        return remote_set(entry).is_some();
    }
    crate::oldnames::ends_with_extension(entry) && (entry.starts_with("./") || entry.starts_with("../") || entry.starts_with('/'))
}

/// `github:alice/os/gaming.nami@v2` is gaming.nami of github:alice/os at v2, for layers.rs.
fn remote_set(entry: &str) -> Option<String> {
    let rest = &entry[crate::oldnames::extension_end(entry)?..];
    (rest.is_empty() || (rest.starts_with('@') && !rest.contains('/'))).then(|| entry.to_string())
}

/// Which file a nami file is. The same keys mean the same in each.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scope {
    System,
    User,
}

impl Scope {
    /// By name: user.nami is a person's; system.nami and package.nami are the computer's.
    /// Another set is a person's if it sets a shell, aliases or files in ~/. A set that
    /// another file includes takes that file's scope.
    pub fn of(name: &str, value: &Value) -> Scope {
        match Path::new(name).file_name().and_then(|f| f.to_str()).map(crate::oldnames::current).as_deref() {
            Some(USER_FILE) => Scope::User,
            Some(SYSTEM_FILE | "package.nami") => Scope::System,
            _ => {
                // (`shell dux-shell` picks a computer's; a person's has lines in it.)
                let personal = ["aliases", "shell", "login-shell"].iter().any(|k| value.get(k).is_some_and(|v| *k != "shell" || !v.is_string()))
                    || value.get("files").and_then(Value::as_mapping).is_some_and(|f| f.keys().any(|k| k.as_str().is_some_and(|p| p.starts_with("~/"))));
                if personal { Scope::User } else { Scope::System }
            }
        }
    }
}

pub const COMPUTER_KEYS: &[&str] = &[
    "desktop", "compositor", "lock-screen", "notifications", "desktop-roles", "login-screen", "distribution", "hostname", "timezone", "language", "keyboard", "users", "without", "environment", "wrappers",
    "login", "login-services", "groups", "name-lookup", "units", "mask", "build", "build-tools", "early-boot", "initrd-programs", "initrd-modules",
    "kernel-modules", "firmware", "graphics", "graphics-32bit", "kernel-options", "checks", "secure-boot", "wifi", "kernel", "libraries", "updates",
];

/// `updates:` values. On namiOS `manual` keeps nami-update.timer off; elsewhere
/// nami adds or removes the timer (src/auto_update.rs).
pub const UPDATES: &[&str] = &["auto", "manual"];

pub const UPDATE_TIMER: &str = "nami-update.timer";

pub fn updates_of(value: &Value) -> anyhow::Result<bool> {
    match value.get("updates") {
        None | Some(Value::Null) => Ok(true),
        Some(Value::String(s)) if s == "auto" => Ok(true),
        Some(Value::String(s)) if s == "manual" => Ok(false),
        Some(v) => anyhow::bail!("updates: auto or manual, not {}", serde_yaml::to_string(v).unwrap_or_default().trim()),
    }
}

/// Whether the computer updates itself: `updates:` isn't manual and the timer isn't in
/// `without:`. A file that can't be read leaves it on.
pub fn updates_itself(text: &str) -> bool {
    let Ok(v) = crate::yaml_text::from_str(text) else { return true };
    let without = v.get("without").and_then(Value::as_sequence).into_iter().flatten().any(|w| w.as_str() == Some(UPDATE_TIMER));
    updates_of(&v).unwrap_or(true) && !without
}
/// The keys only namiOS acts on, as a list: `hostname:, users: and env:`.
pub fn only_on_nami_os(text: &str) -> Option<String> {
    let keys: Vec<String> = only_on_nami_os_keys(text).iter().map(|k| format!("{k}:")).collect();
    match keys.split_last()? {
        (last, []) => Some(last.clone()),
        (last, rest) => Some(format!("{} and {last}", rest.join(", "))),
    }
}

pub(crate) fn only_on_nami_os_keys(text: &str) -> Vec<String> {
    let Ok(v) = crate::yaml_text::from_str(text) else { return Vec::new() };
    let Some(m) = v.as_mapping() else { return Vec::new() };
    m.keys().filter_map(Value::as_str).filter(|k| (COMPUTER_KEYS.contains(k) && !["wifi", "updates"].contains(k)) || ["env", "settings"].contains(k)).map(String::from).collect()
}

pub fn is_plain_entry(p: &str) -> bool {
    !(p.starts_with("./") || p.starts_with("../") || p.starts_with('/') || p.starts_with("github:") || crate::releases::is_release(p) || crate::aur::is_aur(p) || crate::langs::is_lang(p) || crate::conda::is_conda(p) || crate::flathub::is_flathub(p) || crate::casks::is_cask(p) || crate::appstore::is_appstore(p) || crate::formulae::is_formula(p) || crate::bundle_app::is_entry(p) || crate::python_env::parse(p).is_some())
}

pub const USER_KEYS: &[&str] = &["env", "aliases", "shell", "login-shell", "keep-settings", "namios"];

/// Keys only a package.nami has: parts of Linux many packages add to.
pub const PACKAGE_KEYS: &[&str] = &["login", "setuid", "groups", "name-lookup", "drivers", "boot", "secure-boot", "hardware", "libraries", "provides"];

/// Keys of the earlier format, and where what they said goes now.
pub(crate) const FORMER_KEYS: &[(&str, &str)] = &[
    ("units", "a file now, in `files`: /etc/systemd/system/<name> (each person's: /etc/systemd/user/<name>)"),
    ("mask", "`exclude` now (a service there is kept off)"),
    ("from", "gone: a name alone is looked up in the nearest packages/ folder above the file, then in the catalog"),
    ("environment", "`environment` now"),
    ("login-services", "under login: now (<program>: login, su or its rules)"),
    ("wrappers", "setuid: now, a path each (bin/sudo)"),
    ("build", "a file now, made by a script: `<path> { script, tools }` in `files`"),
    ("build-tools", "`tools` of the file made by a script now (`<path> { script, tools }` in `files`)"),
    ("early-boot", "boot: microcode: now"),
    ("kernel", "`kernel` in `boot` (linux_zen), or the package that provides one, in a computer's own file (`kernel kernel-zen`)"),
    ("initrd-programs", "boot: initrd-programs: now"),
    ("initrd-modules", "boot: initrd-modules: now"),
    ("kernel-modules", "drivers: kernel-modules: now"),
    ("firmware", "drivers: firmware: now"),
    ("graphics", "drivers: graphics: now"),
    ("graphics-32bit", "under drivers: (drivers: graphics-32bit: [...]), in a package.nami"),
    ("kernel-options", "`kernel-options` in `boot`, in a package.nami"),
    ("checks", "in a checks.nami next to the package.nami now"),
];

pub use crate::format::{FORMAT, NEWER_NAMI, RENAMED_KEYS};

pub const HOME_KEYS: &[&str] = &["env", "aliases", "shell", "login-shell", "files"];

/// A nami file with what it `include:`s. Included files come first and the file wins;
/// lists are joined, the file's own entries first, and maps merged key by key.
/// [`load`] without its notices, for a command that only looks.
pub fn load_quietly(file: &Path) -> anyhow::Result<Config> {
    quietly(|| load(file))
}

pub fn load(file: &Path) -> anyhow::Result<Config> {
    let text = std::fs::read_to_string(file).map_err(|e| crate::errors::coded(if e.kind() == std::io::ErrorKind::NotFound { crate::errors::Code::NotFound } else { crate::errors::Code::Failed }, format!("reading {}: {e}", file.display())))?;
    // A linked file's paths are its target's, such as a config repo's.
    let real = std::fs::read_link(file).ok().map(|t| file.parent().unwrap_or(Path::new(".")).join(t));
    load_text(&text, &file.display().to_string(), real.as_deref().unwrap_or(file).parent().unwrap_or(Path::new(".")))
}

pub fn load_text(text: &str, name: &str, base: &Path) -> anyhow::Result<Config> {
    Ok(load_with_layers(text, name, base)?.0)
}

/// A nami file merged with what it lists and includes, as YAML: what an agent's change is
/// read from (crate::agents).
pub fn merged(text: &str, name: &str, base: &Path) -> anyhow::Result<Value> {
    Ok(load_whole(text, name, base)?.0)
}

/// [`load_text`], and the repo layers it includes, pinned in nami.lock in `base`.
pub fn load_with_layers(text: &str, name: &str, base: &Path) -> anyhow::Result<(Config, Vec<crate::layers::Used>)> {
    let (value, mine, used) = load_whole(text, name, base)?;
    Ok((serde_yaml::from_value(inside(value, &mine, name)?).map_err(|e| crate::errors::coded(crate::errors::Code::InvalidFile, format!("{name}: {e}")))?, used))
}

/// The system file merged with all it includes, as YAML, each line noting the file it
/// came from (`nami show --flat`). Secrets stay sealed.
pub fn flat(file: &Path) -> anyhow::Result<String> {
    let text = std::fs::read_to_string(file).map_err(|e| anyhow::anyhow!("reading {}: {e}", file.display()))?;
    flat_text(&text, &file.display().to_string(), file.parent().unwrap_or(Path::new(".")))
}

/// [`flat`]'s text as it's shown, in the language: each line's file is its comment still.
/// `name`: the file it's of.
pub fn flat_shown(flat: &str, name: &str) -> String {
    let kind = if Path::new(name).file_name().is_some_and(|n| crate::oldnames::is_named(n, USER_FILE)) { "user" } else { "system" };
    let title = if kind == "user" { crate::profile::login().unwrap_or_else(|| "me".into()) } else { String::new() };
    let what = if kind == "user" { "the whole setup" } else { "the whole computer" };
    let Ok(text) = crate::convert::convert_in(flat, kind, &title, None) else {
        return format!("# Generated by nami from {name}: {what} in one file. Don't edit; edit {name}.\n{flat}");
    };
    // Where a package is from is in the file that lists it, which its line says.
    let body: String = text.lines().skip_while(|l| !l.starts_with("system") && !l.starts_with("user ")).map(|l| format!("{l}\n")).collect();
    format!("{}{name}: {what} in one file. Don't edit; edit {name}.\n{body}", crate::lang::GENERATED)
}

/// The part of a config repo a computer uses: its folder and the folders its files list.
/// They're copied to /etc/nami-config keeping the layout, so ../shared resolves there too.
pub struct Used {
    pub top: PathBuf,
    /// Folders under `top`; none inside another.
    pub folders: Vec<PathBuf>,
    pub computer: PathBuf,
}

impl Used {
    pub fn rel<'a>(&self, dir: &'a Path) -> &'a Path {
        dir.strip_prefix(&self.top).unwrap_or(Path::new(""))
    }
}

pub fn used(file: &Path) -> anyhow::Result<Used> {
    let computer = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?;
    let (loaded, mut sources) = crate::flat::recorded(|| load(file));
    loaded?;
    // People's files list more, like ../../shared/user.nami: they're applied from the copy.
    for p in people(&computer) {
        let (loaded, theirs) = crate::flat::recorded(|| load(&person_file(&computer, &p)));
        loaded?;
        sources.extend(theirs);
    }
    let mut folders: Vec<PathBuf> = sources
        .iter()
        .filter(|s| s.name.starts_with('/'))
        .filter_map(|s| Path::new(&s.name).parent()?.canonicalize().ok())
        .chain([computer.clone()])
        .collect();
    folders.sort();
    folders.dedup();
    let all = folders.clone();
    folders.retain(|f| !all.iter().any(|a| a != f && f.starts_with(a)));
    // The computer's folder is always one down, so ../shared is in the copy too.
    let above = computer.parent().unwrap_or(Path::new("/")).to_path_buf();
    let top = folders.iter().fold(above, |top, f| top.ancestors().find(|a| f.starts_with(a)).unwrap_or(Path::new("/")).to_path_buf());
    Ok(Used { top, folders, computer })
}

pub fn flat_text(text: &str, name: &str, base: &Path) -> anyhow::Result<String> {
    let (value, mut sources) = crate::flat::recorded(|| load_whole(text, name, base));
    // Sources by their path from this file, like ../packages/x.
    let top = absolute(base);
    for s in sources.iter_mut().map(|s| &mut s.name) {
        if !s.starts_with('/') {
            continue;
        }
        let common = top.ancestors().find(|a| Path::new(s.as_str()).starts_with(a)).unwrap_or(Path::new("/"));
        if common != Path::new("/") {
            let up = top.strip_prefix(common).map_or(0, |r| r.components().count());
            let rest = Path::new(s.as_str()).strip_prefix(common).unwrap_or(Path::new(s.as_str()));
            *s = format!("{}{}", "../".repeat(up), rest.display());
        }
    }
    Ok(crate::flat::text(&written_keys(value?.0, &sources), &sources))
}

thread_local! {
    /// Whether the system file read last is a whole computer's: what the setups it lists are for.
    static WHOLE: std::cell::Cell<bool> = std::cell::Cell::new(crate::nami_os::here());
}

/// Whether a system file, as read, is a namiOS computer's: here, on one; or it lists what makes one
/// (`nami usb laptop`, on any Linux).
pub fn is_whole_computer(v: &Value) -> bool {
    let named = |p: &Value| p.as_str().or_else(|| p.as_mapping()?.keys().next()?.as_str()).is_some_and(|n| crate::new::has_base(n.trim_start_matches(OWN_PREFIX)));
    crate::nami_os::here() || ["desktop", "login-screen", "kernel"].iter().any(|k| v.get(k).is_some()) || v.get("packages").and_then(Value::as_sequence).into_iter().flatten().any(named)
}

pub fn parse(text: &str, name: &str, kind: crate::secrets::Kind) -> anyhow::Result<Value> {
    crate::lang::ours_are(crate::new::is_package, crate::new::sets_up, crate::new::in_nixpkgs);
    let mut v: Value = crate::yaml_text::from_str(text).map_err(|e| crate::errors::yaml_mistake(name, e))?;
    // `from nami import base`: nami's, whether or not a packages/ folder here has it. (In YAML a
    // name alone was whichever there was.)
    let of = crate::lang::kind(text);
    if matches!(of, Some("system" | "user" | "setup")) {
        // (nami's setup of nixpkgs' program is namiOS's: elsewhere, and in one person's file when it's
        // the whole computer's, it's the program alone.)
        let whole = match of {
            Some("user") => false,
            Some("setup") => WHOLE.get(),
            _ => is_whole_computer(&v),
        };
        WHOLE.set(whole);
        let program = |n: &str| crate::new::sets_up(n) && if of == Some("user") { crate::new::sets_up_system(n) } else { !whole };
        let now = |n: &str| crate::new::is_package(n).then(|| if program(n) { n.to_string() } else { format!("{OWN_PREFIX}{n}") });
        for p in v.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
            match p {
                Value::String(s) => {
                    if let Some(n) = now(s) {
                        *s = n;
                    }
                }
                Value::Mapping(m) if m.len() == 1 => {
                    if let Some((n, had)) = m.iter().next().and_then(|(k, v)| Some((now(k.as_str()?)?, v.clone()))) {
                        *m = [(n.into(), had)].into_iter().collect();
                    }
                }
                _ => {}
            }
        }
    }
    // In YAML a name alone that only nami has is nami's too, with no copy in packages/ beside it.
    if of.is_none() && !crate::lang::is(text) && name.contains(".nami") && !name.contains("package.nami") {
        let own = |n: &str| (crate::new::is_package(n) && !crate::new::in_nixpkgs(n)).then(|| format!("{OWN_PREFIX}{n}"));
        for p in v.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
            if let Some(n) = p.as_str().and_then(own) {
                *p = Value::String(n);
            }
        }
    }
    modern(&mut v, name)?;
    package_map(&mut v, name)?;
    crate::secrets::mark(&mut v, name, kind)?;
    Ok(v)
}

/// A nami file's own text, without its includes and with names not looked up.
pub fn parse_config(text: &str, name: &str) -> anyhow::Result<Config> {
    parse_config_in(text, name, None)
}

pub fn parse_config_in(text: &str, name: &str, base: Option<&Path>) -> anyhow::Result<Config> {
    let mut v = parse(text, name, crate::secrets::Kind::Nami)?;
    if let Some(base) = base {
        resolve_names_of(text, &mut v, base, true);
    }
    if v.is_null() {
        return Ok(Config::default());
    }
    let mut v = crate::wifi::expand(v, name)?;
    crate::package_settings::expand(&mut v, name, base.unwrap_or(Path::new(".")), base.is_some_and(|b| says_where_from(text, name, b)))?;
    serde_yaml::from_value(inside(v.clone(), &v, name)?).map_err(|e| crate::errors::coded(crate::errors::Code::InvalidFile, format!("{name}: {e}")))
}

/// A project.nami with its includes, merged as any nami file's are. Returns its value
/// without `include:` and the layers used, pinned in the project's nami.lock.
pub fn load_project(text: &str, name: &str, base: &Path) -> anyhow::Result<(Value, Vec<crate::layers::Used>)> {
    let base = if base.as_os_str().is_empty() { Path::new(".") } else { base };
    merge::again_if_kept(|| {
        let mut layers = crate::layers::Session::project(base);
        if crate::layers::mode() == crate::layers::Mode::Update {
            layers.elsewhere = elsewhere(text, name, base, true).layers;
        }
        let value = load_in(text, name, &top_source(name, base), base, 0, &mut layers, None, Kind::Project, None);
        let used = layers.finish();
        Ok((value?.0, used))
    })
}

pub fn export(m: &Manifest, system: bool) -> String {
    let yaml = export_yaml(m);
    let (kind, title) = if system { ("system", crate::sys::hostname()) } else { ("user", crate::profile::login()) };
    crate::convert::convert_in(&yaml, kind, &title.unwrap_or_else(|| "me".into()), None).unwrap_or(yaml)
}

/// The same as YAML, to convert with more.
pub fn export_yaml(m: &Manifest) -> String {
    let mut out = format!("# Generated by `nami export` from generation {} ({} UTC).\n", m.generation, crate::profile::format_time(m.created));
    if m.packages.is_empty() {
        out += "packages: []\n";
    } else {
        out += "packages:\n";
        for e in &m.packages {
            out += &match crate::index::split_version(&e.attr) {
                (name, Some(v)) => format!("  - {name}: {v}\n"),
                (name, None) => format!("  - {name}\n"),
            };
        }
    }
    if !m.caches.is_empty() {
        out += "caches:\n";
        for c in &m.caches {
            out += &format!("  - url: {}\n    key: {}\n", c.url, c.key);
        }
    }
    if m.services.is_some() || m.etc.is_some() {
        out += "# services and files: this generation has some; copy them from the nami file you applied.\n";
    }
    if m.home.is_some() {
        out += "# home: this generation has dotfiles, but their settings can't be read\n# back from the rendered files; copy them from the nami file you applied.\n";
    }
    out
}

#[cfg(test)]
pub(crate) mod tests;
