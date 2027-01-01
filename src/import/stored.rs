//! The store paths a flake's values name, as `nami import` finds them: a package in a binary cache,
//! or a source (the flake's own files, an input's) that the reader (`flake_ask`) wrote to
//! ~/.cache/nami/flakes.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::store::STORE_DIR;

type Cached = Box<dyn Fn(&str) -> bool + Send + Sync>;
static CACHED: OnceLock<Cached> = OnceLock::new();

/// How nami asks whether a binary cache has a store path. Set by main, which has the store.
pub fn set_cached(f: impl Fn(&str) -> bool + Send + Sync + 'static) {
    let _ = CACHED.set(Box::new(f));
}

type Git = dyn Fn() -> Option<PathBuf> + Send + Sync;
static GIT: OnceLock<Box<Git>> = OnceLock::new();

/// How nami gets Git's program, for a flake's inputs. Set by main, which has the store.
pub fn set_git(f: impl Fn() -> Option<PathBuf> + Send + Sync + 'static) {
    let _ = GIT.set(Box::new(f));
}

pub fn git() -> Option<PathBuf> {
    GIT.get()?()
}

/// Those of `paths` a binary cache has: a package's.
pub fn in_a_cache(paths: &BTreeSet<String>) -> BTreeSet<String> {
    let Some(has) = CACHED.get() else { return BTreeSet::new() };
    let (queue, out) = (Mutex::new(paths.iter()), Mutex::new(BTreeSet::new()));
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                loop {
                    let Some(p) = queue.lock().unwrap().next() else { break };
                    if p.strip_prefix("/nix/store/").is_some_and(has) {
                        out.lock().unwrap().insert(p.clone());
                    }
                }
            });
        }
    });
    out.into_inner().unwrap()
}

/// Where flakes are read from: their downloads, and the sources a configuration's values name.
pub fn root() -> PathBuf {
    crate::sys::cache_home().unwrap_or_else(|| PathBuf::from("/tmp")).join("nami/flakes")
}

pub fn size(dir: &Path, deadline: Instant) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let mut total = 0;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        if Instant::now() > deadline {
            break;
        }
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => todo.push(e.path()),
                Ok(m) => total += m.blocks() * 512,
                Err(_) => {}
            }
        }
    }
    total
}

/// Where a store path's file is on disk: where the reader wrote it, its links followed there. One
/// that leads out of the store is nowhere: it would be a file of this computer's.
pub fn real(path: &Path) -> PathBuf {
    let to = canonical_in(&root(), path);
    if path.starts_with(STORE_DIR) && !to.starts_with(STORE_DIR) {
        return root().join("outside");
    }
    on_disk(&root(), &to)
}

/// The path with every link followed, as a store path.
pub fn canonical(path: &Path) -> PathBuf {
    canonical_in(&root(), path)
}

fn on_disk(root: &Path, logical: &Path) -> PathBuf {
    if logical.starts_with("/nix/store") {
        root.join(logical.strip_prefix("/").unwrap())
    } else {
        logical.to_path_buf()
    }
}

/// `path` as seen from inside `root`, absolute links resolved within it. What isn't under
/// /nix/store is the machine's.
fn canonical_in(root: &Path, path: &Path) -> PathBuf {
    if !path.starts_with("/nix/store") {
        return path.to_path_buf();
    }
    let parts = |p: &Path| -> Vec<std::ffi::OsString> {
        let mut v: Vec<_> = p
            .components()
            .filter_map(|c| match c {
                Component::Normal(n) => Some(n.to_os_string()),
                Component::ParentDir => Some("..".into()),
                _ => None,
            })
            .collect();
        v.reverse();
        v
    };
    let mut logical = PathBuf::from("/");
    let mut todo = parts(path);
    let mut hops = 0;
    while let Some(name) = todo.pop() {
        if name == ".." {
            logical.pop();
            continue;
        }
        let next = logical.join(&name);
        match std::fs::read_link(on_disk(root, &next)) {
            Ok(target) if hops < 40 => {
                hops += 1;
                if target.is_absolute() {
                    logical = PathBuf::from("/");
                }
                todo.extend(parts(&target));
            }
            _ => logical = next,
        }
    }
    logical
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_among_the_sources() {
        let t = std::env::temp_dir().join(format!("nami-stored-{}", std::process::id()));
        let store = t.join("nix/store");
        std::fs::create_dir_all(store.join("aaa-theme/share/icons/X")).unwrap();
        std::fs::write(store.join("aaa-theme/share/icons/X/index.theme"), "x").unwrap();
        std::fs::create_dir_all(store.join("bbb-home-files/.local/share/icons")).unwrap();
        std::os::unix::fs::symlink("/nix/store/aaa-theme/share/icons/X", store.join("bbb-home-files/.local/share/icons/X")).unwrap();
        std::os::unix::fs::symlink("../X/index.theme", store.join("aaa-theme/share/icons/X/rel")).unwrap();
        let c = |p: &str| canonical_in(&t, Path::new(p));
        assert_eq!(c("/nix/store/bbb-home-files/.local/share/icons/X"), PathBuf::from("/nix/store/aaa-theme/share/icons/X"));
        assert_eq!(c("/nix/store/bbb-home-files/.local/share/icons/X/rel"), PathBuf::from("/nix/store/aaa-theme/share/icons/X/index.theme"));
        assert_eq!(on_disk(&t, &c("/nix/store/bbb-home-files/.local/share/icons/X/rel")), store.join("aaa-theme/share/icons/X/index.theme"));
        assert_eq!(c("/etc/hostname"), PathBuf::from("/etc/hostname"));
        std::fs::remove_dir_all(&t).unwrap();
    }
}
