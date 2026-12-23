//! Programs installed without nami that nami could install itself: what apt was asked for by
//! hand, pip --user's, pipx's and uv's tools, npm -g's, cargo install's, and on a Mac Homebrew's
//! formulae and casks. Read from each tool's own records; nothing is run.
//!
//! `nami status` counts them, `nami state` lists them, and `nami adopt` installs them with nami
//! and lists them in your file. One that a nami file already lists, under any source, isn't
//! from outside any more: the old copy just hasn't been taken away.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::import::moving::{Apps, Match};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outside {
    /// As its tool names it: htop, ruff, @angular/cli.
    pub name: String,
    /// The tool that installed it: apt, pip, pipx, uv, npm, cargo, brew.
    pub by: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// What installs it with nami: `htop`, `pypi:ruff`. Empty: nami's sources don't have it.
    pub entries: Vec<String>,
    /// The command that takes the outside one away.
    pub remove: String,
}

/// A name as two tools would both spell it: lower case, `_` and `.` as `-` (PyPI's rule).
fn plain(name: &str) -> String {
    name.to_lowercase().replace(['_', '.'], "-")
}

/// The names a nami entry covers: `pypi:ruff` and `ruff@0.4` cover ruff, `cask:ghostty` ghostty.
pub fn covers(entry: &str) -> String {
    let e = crate::index::strip_nixpkgs(entry);
    let e = crate::config::source_of(e).map_or(e, |s| &e[s.len() + 1..]);
    let e = match e.rsplit_once('@') {
        Some((a, v)) if !a.is_empty() && v.starts_with(|c: char| c.is_ascii_digit()) => a,
        _ => e,
    };
    plain(e)
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect();
    v.sort();
    v
}

fn field(text: &str, key: &str) -> Option<String> {
    text.lines().take_while(|l| !l.is_empty()).find_map(|l| l.strip_prefix(key)?.strip_prefix(':').map(|v| v.trim().to_string()))
}

/// pip --user: what was asked for by name (pip leaves a REQUESTED file) and has a command, one
/// pip wrote into ~/.local/bin (its RECORD says so, for a script and for a program in the wheel
/// alike). A library someone imports isn't a program to install.
fn pip(home: &Path, out: &mut Vec<Outside>) {
    for py in names_in(&home.join(".local/lib")).into_iter().filter(|n| n.starts_with("python3")) {
        let site = home.join(".local/lib").join(py).join("site-packages");
        for d in names_in(&site).into_iter().filter(|n| n.ends_with(".dist-info")) {
            let dir = site.join(&d);
            let commands = std::fs::read_to_string(dir.join("RECORD")).is_ok_and(|t| t.lines().any(|l| l.starts_with("../../../bin/")));
            let by_pip = std::fs::read_to_string(dir.join("INSTALLER")).is_ok_and(|t| t.trim() == "pip");
            if !dir.join("REQUESTED").exists() || !commands || !by_pip {
                continue;
            }
            let meta = std::fs::read_to_string(dir.join("METADATA")).unwrap_or_default();
            let Some(name) = field(&meta, "Name") else { continue };
            out.push(Outside { entries: vec![format!("pypi:{}", plain(&name))], remove: format!("pip uninstall {name}"), name, by: "pip", version: field(&meta, "Version").unwrap_or_default() });
        }
    }
}

/// pipx's and uv's tools: a folder each.
fn python_tools(home: &Path, out: &mut Vec<Outside>) {
    for (dir, by, remove) in [(".local/share/pipx/venvs", "pipx", "pipx uninstall"), (".local/pipx/venvs", "pipx", "pipx uninstall"), (".local/share/uv/tools", "uv", "uv tool uninstall")] {
        for name in names_in(&home.join(dir)) {
            if out.iter().any(|o| o.by == by && o.name == name) {
                continue;
            }
            out.push(Outside { entries: vec![format!("pypi:{}", plain(&name))], remove: format!("{remove} {name}"), name, by, version: String::new() });
        }
    }
}

/// Where `npm install -g` puts things: the system's, and a prefix of the person's own.
fn npm_roots(root: &Path, home: &Path) -> Vec<PathBuf> {
    let mut roots = vec![root.join("usr/local/lib/node_modules"), root.join("usr/lib/node_modules"), home.join(".npm-global/lib/node_modules"), home.join(".local/lib/node_modules")];
    if let Some(prefix) = std::fs::read_to_string(home.join(".npmrc")).ok().and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("prefix").map(|v| v.trim_start_matches([' ', '=']).trim().to_string()))) {
        let prefix = prefix.strip_prefix("~/").map(|r| home.join(r)).or_else(|| prefix.strip_prefix("${HOME}/").map(|r| home.join(r))).unwrap_or_else(|| PathBuf::from(&prefix));
        roots.push(prefix.join("lib/node_modules"));
    }
    for v in names_in(&home.join(".nvm/versions/node")) {
        roots.push(home.join(".nvm/versions/node").join(v).join("lib/node_modules"));
    }
    roots.dedup();
    roots
}

fn npm(root: &Path, home: &Path, out: &mut Vec<Outside>) {
    for dir in npm_roots(root, home) {
        let mut names = Vec::new();
        for n in names_in(&dir) {
            if n.starts_with('@') {
                names.extend(names_in(&dir.join(&n)).into_iter().map(|m| format!("{n}/{m}")));
            } else {
                names.push(n);
            }
        }
        for name in names {
            // npm and corepack come with node itself.
            if ["npm", "corepack"].contains(&name.as_str()) || out.iter().any(|o| o.by == "npm" && o.name == name) {
                continue;
            }
            let Some(pkg) = std::fs::read_to_string(dir.join(&name).join("package.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
            // A program has a command; anything else there is a library someone linked.
            if pkg.get("bin").is_none() {
                continue;
            }
            out.push(Outside { entries: vec![format!("npm:{name}")], remove: format!("npm uninstall -g {name}"), version: pkg["version"].as_str().unwrap_or_default().to_string(), name, by: "npm" });
        }
    }
}

/// cargo install: `"ripgrep 14.1.0 (registry+https://…)" = ["rg"]` in ~/.cargo/.crates.toml.
/// One built from a folder or a git repo isn't on crates.io under that name for sure: left out.
fn cargo(home: &Path, out: &mut Vec<Outside>) {
    let text = std::fs::read_to_string(home.join(".cargo/.crates.toml")).unwrap_or_default();
    for l in text.lines() {
        let Some(key) = l.trim().strip_prefix('"').and_then(|l| l.split_once('"')).map(|(k, _)| k) else { continue };
        let mut parts = key.split_whitespace();
        let (Some(name), Some(version), Some(source)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if !source.starts_with("(registry+") && !source.starts_with("(sparse+") {
            continue;
        }
        out.push(Outside { name: name.to_string(), by: "cargo", version: version.to_string(), entries: vec![format!("crates:{name}")], remove: format!("cargo uninstall {name}") });
    }
}

/// Homebrew on a Mac: the formulae asked for by name (not what they pulled in), and every cask.
fn brew(root: &Path, out: &mut Vec<Outside>) {
    for prefix in ["opt/homebrew", "usr/local", "home/linuxbrew/.linuxbrew"] {
        let cellar = root.join(prefix).join("Cellar");
        for name in names_in(&cellar) {
            let Some(version) = names_in(&cellar.join(&name)).pop() else { continue };
            let receipt = std::fs::read_to_string(cellar.join(&name).join(&version).join("INSTALL_RECEIPT.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
            if receipt.is_none_or(|r| r["installed_on_request"].as_bool() != Some(true)) {
                continue;
            }
            out.push(Outside { entries: vec![format!("formula:{name}")], remove: format!("brew uninstall {name}"), name, by: "brew", version });
        }
        let caskroom = root.join(prefix).join("Caskroom");
        for name in names_in(&caskroom) {
            let version = names_in(&caskroom.join(&name)).pop().unwrap_or_default();
            out.push(Outside { entries: vec![format!("cask:{name}")], remove: format!("brew uninstall --cask {name}"), name, by: "brew", version });
        }
    }
}

/// apt's, with nami's package for each.
pub fn apt(root: &Path, apps: &Apps) -> Vec<Outside> {
    let mut out = Vec::new();
    for (name, version, matched) in crate::import::apt_by_hand(root, apps) {
        let entries = match matched {
            Match::Pkgs(p) => p,
            // Part of the computer as nami sets it up, or something nami says no to: nothing to adopt.
            Match::Own | Match::No(_) => continue,
            Match::Unknown => Vec::new(),
        };
        out.push(apt_one(name, version, entries));
    }
    out
}

fn apt_one(name: String, version: String, entries: Vec<String>) -> Outside {
    Outside { remove: format!("sudo apt remove {name}"), name, by: "apt", version, entries }
}

/// What these files are now: each one's size and time of change.
pub fn stamp(files: &[PathBuf]) -> String {
    let one = |f: &PathBuf| match std::fs::metadata(f) {
        Ok(m) => format!("{}:{}:{}", f.display(), m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())),
        Err(_) => format!("{}:-", f.display()),
    };
    format!("{} {}", env!("CARGO_PKG_VERSION"), files.iter().map(one).collect::<Vec<_>>().join(" "))
}

/// apt's answer, kept in `file` while `stamp` (dpkg's records and the catalog) stays the same:
/// matching against every package of the catalog takes most of a second, and `nami status`
/// asks each time.
pub fn apt_kept(file: Option<&Path>, stamp: &str, find: impl FnOnce() -> Vec<Outside>) -> Vec<Outside> {
    type Kept = (String, Vec<(String, String, Vec<String>)>);
    if let Some((_, found)) = file.and_then(|f| std::fs::read(f).ok()).and_then(|t| serde_json::from_slice::<Kept>(&t).ok()).filter(|(s, _)| s == stamp) {
        return found.into_iter().map(|(n, v, e)| apt_one(n, v, e)).collect();
    }
    let found = find();
    if let Some(f) = file {
        let kept: Kept = (stamp.to_string(), found.iter().map(|o| (o.name.clone(), o.version.clone(), o.entries.clone())).collect());
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = serde_json::to_vec(&kept).map(|t| std::fs::write(f, t));
    }
    found
}

/// Everything from outside under `root` and `home` that no nami file lists (`listed`: every
/// entry of the system's file and the person's, and what's installed from them). `apt`: apt's,
/// found by the caller, who has the catalog to match them against.
pub fn find(root: &Path, home: &Path, apt: Vec<Outside>, listed: &[String]) -> Vec<Outside> {
    let mut out = apt;
    pip(home, &mut out);
    python_tools(home, &mut out);
    npm(root, home, &mut out);
    cargo(home, &mut out);
    brew(root, &mut out);
    let have: BTreeSet<String> = listed.iter().map(|e| covers(e)).collect();
    out.retain(|o| !have.contains(&plain(&o.name)) && !o.entries.iter().any(|e| have.contains(&covers(e))));
    out
}

/// Those nami can install itself.
pub fn can_adopt(found: &[Outside]) -> Vec<&Outside> {
    found.iter().filter(|o| !o.entries.is_empty()).collect()
}

/// "htop (apt), ruff (pip) and 3 more".
pub fn in_words(found: &[&Outside]) -> String {
    let mut shown: Vec<String> = found.iter().take(3).map(|o| format!("{} ({})", o.name, o.by)).collect();
    if found.len() > 3 {
        shown.push(format!("{} more", found.len() - 3));
    }
    crate::cmd::files::and_list(&shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-outside-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn put(base: &Path, rel: &str, text: &str) {
        let p = base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn each_tools_own_records_are_read() {
        let t = scratch("records");
        let (root, home) = (t.join("root"), t.join("home"));
        // pip --user: ruff asked for, with a command; its dependency and a library aren't programs.
        let site = ".local/lib/python3.12/site-packages";
        put(&home, &format!("{site}/ruff-0.17.8.dist-info/METADATA"), "Metadata-Version: 2.1\nName: ruff\nVersion: 0.17.8\n\nName: not this\n");
        put(&home, &format!("{site}/ruff-0.17.8.dist-info/INSTALLER"), "pip\n");
        put(&home, &format!("{site}/ruff-0.17.8.dist-info/REQUESTED"), "");
        put(&home, &format!("{site}/ruff-0.17.8.dist-info/RECORD"), "../../../bin/ruff,sha256=x,24651584\nruff/__init__.py,sha256=y,10\n");
        put(&home, &format!("{site}/requests-2.34.dist-info/METADATA"), "Name: requests\nVersion: 2.34\n");
        put(&home, &format!("{site}/requests-2.34.dist-info/INSTALLER"), "pip\n");
        put(&home, &format!("{site}/requests-2.34.dist-info/REQUESTED"), "");
        put(&home, &format!("{site}/requests-2.34.dist-info/RECORD"), "requests/__init__.py,sha256=y,10\n");
        put(&home, &format!("{site}/click-8.dist-info/METADATA"), "Name: click\nVersion: 8\n");
        put(&home, &format!("{site}/click-8.dist-info/INSTALLER"), "pip\n");
        put(&home, &format!("{site}/click-8.dist-info/RECORD"), "../../../bin/click,sha256=x,200\n");
        put(&home, ".local/share/pipx/venvs/httpie/pyvenv.cfg", "");
        put(&home, ".local/share/uv/tools/Some_Tool/pyvenv.cfg", "");
        // npm -g: a program, a scoped one, npm itself, and a library without a command.
        put(&root, "usr/local/lib/node_modules/prettier/package.json", r#"{"name":"prettier","version":"3.4.2","bin":"bin/prettier.cjs"}"#);
        put(&root, "usr/local/lib/node_modules/npm/package.json", r#"{"name":"npm","version":"10","bin":{"npm":"x"}}"#);
        put(&root, "usr/local/lib/node_modules/lodash/package.json", r#"{"name":"lodash","version":"4"}"#);
        put(&home, ".npmrc", "prefix = ~/.tools\n");
        put(&home, ".tools/lib/node_modules/@angular/cli/package.json", r#"{"name":"@angular/cli","version":"19.0.1","bin":{"ng":"bin/ng.js"}}"#);
        // cargo install: from crates.io, and one built from a folder.
        put(&home, ".cargo/.crates.toml", "[v1]\n\"ripgrep 14.1.0 (registry+https://github.com/rust-lang/crates.io-index)\" = [\"rg\"]\n\"mine 0.1.0 (path+file:///home/ada/mine)\" = [\"mine\"]\n");
        // Homebrew: jq asked for, oniguruma pulled in by it; a cask.
        put(&root, "opt/homebrew/Cellar/jq/1.7.1/INSTALL_RECEIPT.json", r#"{"installed_on_request":true}"#);
        put(&root, "opt/homebrew/Cellar/oniguruma/6.9.9/INSTALL_RECEIPT.json", r#"{"installed_on_request":false}"#);
        put(&root, "opt/homebrew/Caskroom/ghostty/1.2.0/x", "");

        let found = find(&root, &home, vec![apt_one("htop".into(), "3.3.0-4build1".into(), vec!["htop".into()]), apt_one("unminimize".into(), "0.2.1".into(), vec![])], &[]);
        let said: Vec<String> = found.iter().map(|o| format!("{} {} {} -> {}", o.by, o.name, o.version, o.entries.join(" "))).collect();
        assert_eq!(
            said,
            [
                "apt htop 3.3.0-4build1 -> htop",
                "apt unminimize 0.2.1 -> ",
                "pip ruff 0.17.8 -> pypi:ruff",
                "pipx httpie  -> pypi:httpie",
                "uv Some_Tool  -> pypi:some-tool",
                "npm prettier 3.4.2 -> npm:prettier",
                "npm @angular/cli 19.0.1 -> npm:@angular/cli",
                "cargo ripgrep 14.1.0 -> crates:ripgrep",
                "brew jq 1.7.1 -> formula:jq",
                "brew ghostty 1.2.0 -> cask:ghostty",
            ]
        );
        assert_eq!(found[0].remove, "sudo apt remove htop");
        assert_eq!(found[5].remove, "npm uninstall -g prettier");
        // What nami has no package for is listed, not counted as something to adopt.
        let can = can_adopt(&found);
        assert_eq!(in_words(&can), "htop (apt), ruff (pip), httpie (pipx) and 6 more");
        assert_eq!(in_words(&can[..2]), "htop (apt) and ruff (pip)");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn what_a_nami_file_lists_is_not_from_outside() {
        let t = scratch("listed");
        let (root, home) = (t.join("root"), t.join("home"));
        put(&home, ".local/share/pipx/venvs/httpie/x", "");
        put(&home, ".local/share/pipx/venvs/ruff/x", "");
        put(&home, ".local/share/pipx/venvs/black/x", "");
        put(&home, ".cargo/.crates.toml", "\"ripgrep 14.1.0 (registry+https://github.com/rust-lang/crates.io-index)\" = [\"rg\"]\n");
        // The same name from the same source, from nixpkgs, and at a version: all cover it.
        let listed = ["pypi:httpie".to_string(), "nixpkgs:ruff".to_string(), "ripgrep@14".to_string(), "cask:other".to_string()];
        // apt's too: by the name apt has, or by the nami package it matched.
        let apt = vec![apt_one("htop".into(), String::new(), vec!["htop".into()]), apt_one("fd-find".into(), String::new(), vec!["fd".into()]), apt_one("tree".into(), String::new(), vec!["tree".into()])];
        let listed = [&listed[..], &["htop".to_string(), "fd".to_string()]].concat();
        let found = find(&root, &home, apt, &listed);
        assert_eq!(found.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["tree", "black"]);
        assert_eq!(covers("npm:@angular/cli"), "@angular/cli");
        assert_eq!(covers("pypi:Some_Tool@1.2"), "some-tool");

        // apt's answer is kept while the stamp stays, and found again when it changes.
        let kept = t.join("kept/outside-apt.json");
        let one = || vec![apt_one("htop".into(), "3".into(), vec!["htop".into()])];
        assert_eq!(apt_kept(Some(&kept), "a", one), one());
        assert_eq!(apt_kept(Some(&kept), "a", || panic!("asked again")), one());
        assert_eq!(apt_kept(Some(&kept), "b", Vec::new), []);
        let s = stamp(&[kept.clone(), t.join("nothing")]);
        assert!(s.contains("outside-apt.json:") && s.ends_with("nothing:-"), "{s}");
        let _ = std::fs::remove_dir_all(&t);
    }
}
