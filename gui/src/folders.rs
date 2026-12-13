//! The package folders your user.nami.yaml lists (`- ./dev`), and those they list in turn
//! (`- ./go` in dev/package.nami.yaml): each one's file, so the window lists their apps and
//! settings files too, each with the file it's in, and a change goes to that file.
//!
//! Only folders of your own on this computer (`./`, `../`, `/`, `~/`); a repo's
//! (`github:...`) is a package of its own, listed as one.

use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// Its package.nami.yaml (or a set's own .nami.yaml).
    pub file: PathBuf,
    /// The file as it's said: from your user.nami.yaml's folder (`dev/go/package.nami.yaml`).
    pub shown: String,
    /// What it says, as `nami config get --json` has it.
    pub value: Value,
}

/// How deep folders go in folders before the rest are left out (a loop is left out anyway).
const DEEPEST: usize = 8;

/// A `packages:` entry's name: `./dev`, or `- ./zed: {...}`'s.
fn name_of(entry: &Value) -> Option<&str> {
    match entry {
        Value::String(s) => Some(s),
        Value::Object(m) if m.len() == 1 => m.keys().next().map(String::as_str),
        _ => None,
    }
}

/// Whether an entry is a folder or set of your own: a path.
pub fn is_path(entry: &Value) -> bool {
    name_of(entry).is_some_and(|n| n.starts_with("./") || n.starts_with("../") || n.starts_with('/') || n.starts_with("~/"))
}

/// The file an entry that's a path stands for: a set's own file, or the folder's package.nami.yaml.
fn file_of(name: &str, dir: &Path, home: &Path) -> PathBuf {
    let at = match name.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => dir.join(name),
    };
    let at = lexical(&at);
    if crate::nami::is_nami_file(at.file_name().and_then(|n| n.to_str()).unwrap_or_default()) {
        at
    } else {
        crate::nami::existing(at.join("package.nami.yaml"))
    }
}

/// The file of an entry that's a path, in a file in `dir`; None for one that isn't.
pub fn file_for(entry: &Value, dir: &Path) -> Option<PathBuf> {
    let name = name_of(entry).filter(|_| is_path(entry))?;
    Some(file_of(name, dir, &PathBuf::from(std::env::var_os("HOME").unwrap_or_default())))
}

/// `file` as said from `base` (your user.nami.yaml's folder): `dev/go/package.nami.yaml`, else in full.
fn shown(file: &Path, base: &Path, home: &Path) -> String {
    let file = lexical(file);
    if let Ok(rel) = file.strip_prefix(lexical(base)) {
        return rel.display().to_string();
    }
    match file.strip_prefix(home) {
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => file.display().to_string(),
    }
}

/// `a/./b/../c` is `a/c`, without asking the disk.
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// Every folder `user` (the file at `user_file`) lists, and the folders they list, depth
/// first in the order they're listed, each once. `read` gives a file's contents (None: it
/// isn't there, or nami can't read it: left out).
pub fn walk(user_file: &Path, user: &Value, home: &Path, read: &dyn Fn(&Path) -> Option<Value>) -> Vec<Folder> {
    let base = user_file.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut out: Vec<Folder> = Vec::new();
    let mut seen = vec![lexical(user_file)];
    fn go(file_value: &Value, dir: &Path, base: &Path, home: &Path, depth: usize, read: &dyn Fn(&Path) -> Option<Value>, seen: &mut Vec<PathBuf>, out: &mut Vec<Folder>) {
        if depth > DEEPEST {
            return;
        }
        for e in crate::pages::packages(file_value) {
            let Some(name) = name_of(&e).filter(|_| is_path(&e)) else { continue };
            let file = file_of(name, dir, home);
            let key = std::fs::canonicalize(&file).unwrap_or_else(|_| lexical(&file));
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let Some(value) = read(&file) else { continue };
            out.push(Folder { shown: shown(&file, base, home), file: file.clone(), value: value.clone() });
            let inner = file.parent().map(Path::to_path_buf).unwrap_or_default();
            go(&value, &inner, base, home, depth + 1, read, seen, out);
        }
    }
    go(user, &base, &base, home, 0, read, &mut seen, &mut out);
    out
}

/// A file read as nami reads it, for [`walk`]: its YAML, `!secret`s as `{"!secret": ...}`.
pub fn read(file: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(file).ok()?;
    let yaml = crate::nami::yaml(&text).ok()?;
    Some(match serde_json::to_value(yaml).ok()? {
        Value::Null => Value::Object(Default::default()),
        v => v,
    })
}

/// Whether a folder lists apps of its own (`packages:` with more than other folders in it):
/// then it's a folder of apps, not one app.
pub fn lists_apps(f: &Folder) -> bool {
    // A recipe (its own program: `source:`, `extends:`...) is one package, whatever it lists.
    let own = ["source", "extends", "install", "build", "version"].iter().any(|k| f.value.get(*k).is_some());
    !own && f.value.get("packages").and_then(Value::as_array).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files() -> Vec<(&'static str, Value)> {
        vec![
            ("/h/cfg/apps/package.nami.yaml", json!({ "packages": ["cask:zen", "firefox"] })),
            ("/h/cfg/dev/package.nami.yaml", json!({ "packages": ["./go", "./py", "./gone", "./dev2.nami.yaml"] })),
            ("/h/cfg/dev/go/package.nami.yaml", json!({ "packages": ["go", "gopls", "../go"], "env": { "GOPATH": "x" } })),
            ("/h/cfg/dev/py/package.nami.yaml", json!({ "packages": ["uv", "../../apps"] })),
            ("/h/cfg/dev/dev2.nami.yaml", json!({ "packages": ["jq"] })),
            ("/h/shared/package.nami.yaml", json!({ "files": { "~/.x": "y" } })),
        ]
    }

    fn walked(user: Value) -> Vec<(String, String)> {
        let all = files();
        let read = move |p: &Path| all.iter().find(|(f, _)| Path::new(f) == p).map(|(_, v)| v.clone());
        walk(Path::new("/h/cfg/user.nami.yaml"), &user, Path::new("/h"), &read).into_iter().map(|f| (f.file.display().to_string(), f.shown)).collect()
    }

    /// Folders in folders, each once (a loop, or one listed twice, isn't walked again), in
    /// the order they're listed; one that isn't there is left out.
    #[test]
    fn nested_folders_each_once_with_their_file() {
        let got = walked(json!({ "packages": ["./apps", "./dev", "gimp", { "./apps": {} }, "~/shared", "github:ada/p/packages/bat"] }));
        assert_eq!(got, vec![
            ("/h/cfg/apps/package.nami.yaml".to_string(), "apps/package.nami.yaml".to_string()),
            ("/h/cfg/dev/package.nami.yaml".into(), "dev/package.nami.yaml".into()),
            ("/h/cfg/dev/go/package.nami.yaml".into(), "dev/go/package.nami.yaml".into()),
            ("/h/cfg/dev/py/package.nami.yaml".into(), "dev/py/package.nami.yaml".into()),
            ("/h/cfg/dev/dev2.nami.yaml".into(), "dev/dev2.nami.yaml".into()),
            ("/h/shared/package.nami.yaml".into(), "~/shared/package.nami.yaml".into()),
        ]);
    }

    #[test]
    fn only_paths_are_folders() {
        assert!(is_path(&json!("./dev")));
        assert!(is_path(&json!({ "../zed": { "x": 1 } })));
        assert!(is_path(&json!("~/cfg/x")));
        assert!(!is_path(&json!("go")));
        assert!(!is_path(&json!("github:ada/p/packages/bat")));
        assert!(!is_path(&json!("flathub:org.x.Y")));
    }
}
