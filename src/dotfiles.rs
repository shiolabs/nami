//! A program's own settings file, kept in your config repo and linked into your home.
//!
//! `nami home adopt` moves a file into `files/` next to your nami file and links it back;
//! `nami import` writes a Home Manager module's settings there the same way:
//!
//! ```yaml
//! packages:
//!   - zed-editor:
//!       ~/.config/zed/settings.json:
//!         source: ./files/zed/settings.json
//! ```
//!
//! A file's name in the repo is its path in your home without the `.config/` it starts with
//! (`Library/Application Support/` on a Mac), or else without its leading dot:
//! ~/.config/zed/settings.json is files/zed/settings.json, ~/.claude/CLAUDE.md is
//! files/claude/CLAUDE.md, ~/.gitconfig is files/gitconfig. A name another file already has
//! gets a number: files/zed/settings-2.json.

use std::path::Path;

use anyhow::Result;
use serde_yaml::{Mapping, Value};

use crate::config_edit::Op;

/// The folder next to a nami file that holds its files.
pub const DIR: &str = "files";

/// `rel` (a path in your home) as named under files/.
pub fn repo_name(rel: &str) -> String {
    let rest = [".config/", "Library/Application Support/", "Library/Preferences/"].iter().find_map(|p| rel.strip_prefix(p).filter(|r| !r.is_empty())).unwrap_or(rel);
    rest.strip_prefix('.').filter(|r| !r.is_empty() && !r.starts_with('/')).unwrap_or(rest).to_string()
}

/// `zed/settings.json` as its `n`th: `zed/settings-2.json`.
fn numbered(name: &str, n: usize) -> String {
    let (dir, file) = name.rsplit_once('/').map_or(("", name), |(d, f)| (d, f));
    let (stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (file, String::new()),
    };
    let file = format!("{stem}-{n}{ext}");
    if dir.is_empty() { file } else { format!("{dir}/{file}") }
}

/// Where ~/`rel` goes in `base` (the folder of the nami file): `files/<name>`, numbered when
/// another file has that name. A file there with `same` in it already is the one. `taken`
/// holds the names given out so far.
pub fn place(base: &Path, rel: &str, same: Option<&[u8]>, taken: &mut Vec<String>) -> String {
    let name = repo_name(rel);
    // A file where a folder of the path should be: the path's first folder gets the number.
    let blocked = |path: &str| {
        let at = base.join(path);
        at.ancestors().skip(1).take_while(|a| a.starts_with(base) && *a != base).any(|a| a.symlink_metadata().is_ok_and(|m| !m.is_dir()))
    };
    let free = |path: &str| match base.join(path).symlink_metadata() {
        Err(_) => true,
        Ok(m) => m.is_file() && same.is_some_and(|s| std::fs::read(base.join(path)).ok().as_deref() == Some(s)),
    };
    let start = format!("{DIR}/{name}");
    let name = if blocked(&start) {
        let (first, rest) = name.split_once('/').unwrap_or((&name, ""));
        (2..1000).map(|n| format!("{first}-{n}/{rest}")).find(|c| !blocked(&format!("{DIR}/{c}"))).unwrap_or_default()
    } else {
        name
    };
    let path = (1..)
        .map(|n| format!("{DIR}/{}", if n == 1 { name.clone() } else { numbered(&name, n) }))
        .find(|p| !taken.contains(p) && !taken.iter().any(|t| p.starts_with(&format!("{t}/")) || t.starts_with(&format!("{p}/"))) && free(p))
        .unwrap_or_default();
    taken.push(path.clone());
    path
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

/// `{ source: ./files/... }`.
pub fn source(repo: &str) -> Value {
    Value::Mapping(Mapping::from_iter([(Value::from("source"), Value::String(format!("./{repo}")))]))
}

/// The edits that put each `~/...` entry under `package` (listed or not: then it's added,
/// with them under it), or in `files:` without one.
pub fn entry_ops(text: &str, package: Option<&str>, entries: &[(String, Value)]) -> Result<Vec<Op>> {
    let Some(package) = package else {
        return Ok(entries.iter().map(|(k, v)| Op::Set { path: vec!["files".into(), k.clone()], value: v.clone() }).collect());
    };
    let plain = crate::index::split_version(package).0;
    let listed = crate::config::listed_packages(text).into_iter().find(|(n, _)| crate::index::split_version(n).0 == plain);
    let key = listed.as_ref().and_then(|(_, w)| item_key(w)).unwrap_or_else(|| package.to_string());
    // Its own setup already: each entry goes in it.
    if let Some((_, Value::Mapping(w))) = &listed
        && w.values().next().is_some_and(Value::is_mapping)
    {
        return Ok(entries.iter().map(|(k, v)| Op::Set { path: vec!["packages".into(), format!("- {key}"), k.clone()], value: v.clone() }).collect());
    }
    // A plain `- name` (or `name: <version>`) becomes `- name:` with its setup under it.
    let mut own = Mapping::new();
    if let Some((_, Value::Mapping(w))) = &listed
        && let Some(version) = w.values().next().filter(|v| !v.is_null())
    {
        own.insert("version".into(), version.clone());
    }
    for (k, v) in entries {
        own.insert(Value::String(k.clone()), v.clone());
    }
    let mut ops = Vec::new();
    if let Some((_, w)) = listed {
        ops.push(Op::Remove { path: vec!["packages".into()], value: w });
    }
    ops.push(Op::Add { path: vec!["packages".into()], value: Value::Mapping(Mapping::from_iter([(Value::String(key), Value::Mapping(own))])) });
    Ok(ops)
}

/// Whether `dir`, or the folder it would be made in, can be written to.
pub fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Some(at) = dir.ancestors().find(|a| a.exists()) else { return false };
    let Ok(c) = std::ffi::CString::new(at.as_os_str().as_bytes()) else { return false };
    // SAFETY: a valid C string; access() only reads it.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_the_repo() {
        assert_eq!(repo_name(".config/zed/settings.json"), "zed/settings.json");
        assert_eq!(repo_name(".claude/CLAUDE.md"), "claude/CLAUDE.md");
        assert_eq!(repo_name(".gitconfig"), "gitconfig");
        assert_eq!(repo_name("Library/Application Support/go/env"), "go/env");
        assert_eq!(repo_name("notes/todo.md"), "notes/todo.md");
        assert_eq!(numbered("zed/settings.json", 2), "zed/settings-2.json");
        assert_eq!(numbered("gitconfig", 3), "gitconfig-3");
        assert_eq!(numbered("x/.hidden", 2), "x/.hidden-2");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let d = std::env::temp_dir().join(format!("nami-dotfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("files/zed")).unwrap();
        std::fs::write(d.join("files/zed/settings.json"), "{}").unwrap();
        let mut taken = Vec::new();
        assert_eq!(place(&d, ".config/zed/settings.json", Some(b"{ \"a\": 1 }"), &mut taken), "files/zed/settings-2.json");
        // The same text: the same file.
        assert_eq!(place(&d, ".config/zed/settings.json", Some(b"{}"), &mut Vec::new()), "files/zed/settings.json");
        // Given out already in this run.
        assert_eq!(place(&d, "zed/settings.json", None, &mut taken), "files/zed/settings-3.json");
        // A file where a folder goes.
        std::fs::write(d.join("files/claude"), "x").unwrap();
        assert_eq!(place(&d, ".claude/CLAUDE.md", None, &mut taken), "files/claude-2/CLAUDE.md");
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
    }

    #[test]
    fn entries_go_under_their_package() {
        let src = || vec![("~/.config/zed/settings.json".to_string(), source("files/zed/settings.json"))];
        let edit = |text: &str, pkg: Option<&str>| entry_ops(text, pkg, &src()).unwrap().iter().fold(text.to_string(), |t: String, op| crate::config_edit::apply(&t, op).unwrap());
        assert_eq!(edit("packages:\n  - jq\n", None), "packages:\n  - jq\nfiles:\n  ~/.config/zed/settings.json:\n    source: ./files/zed/settings.json\n");
        assert_eq!(
            edit("packages:\n  - zed-editor\n  - jq\n", Some("zed-editor")),
            "packages:\n  - jq\n  - zed-editor:\n      ~/.config/zed/settings.json:\n        source: ./files/zed/settings.json\n"
        );
        let t = edit("packages:\n  - zed-editor:\n      ~/.config/zed/keymap.json:\n        source: ./files/zed/keymap.json\n  - jq\n", Some("zed-editor"));
        assert!(t.contains("        source: ./files/zed/keymap.json\n      ~/.config/zed/settings.json:\n        source: ./files/zed/settings.json\n  - jq\n"), "{t}");
        let t = edit("packages:\n  - zed-editor: 0.150\n", Some("zed-editor"));
        assert!(t.contains("  - zed-editor:\n      version: '0.150'\n      ~/.config/zed/settings.json:\n"), "{t}");
    }
}
