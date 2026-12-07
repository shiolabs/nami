//! `nami package fork`: a package of your own to change, copied from a community package (its
//! folder in someone's repo) or started from a catalog package (`extends:` it), in your
//! packages/ folder, with a `forked-from:` line saying where it came from; your file lists the
//! copy instead. `nami package diff` says what changed there since.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Serialize;

use crate::build::FORKED_FROM;
use crate::store::Store;

#[derive(Debug, Serialize, PartialEq)]
pub struct Forked {
    /// The copy's folder.
    pub folder: PathBuf,
    /// What the file lists now (`./packages/fzf`).
    pub listed: String,
    pub file: PathBuf,
    pub forked_from: String,
}

/// Where your recipes go: the packages/ folder nearest your file (your config repo's), else
/// one next to it (~/.config/nami/packages).
pub fn packages_dir(file: &Path) -> PathBuf {
    let base = file.parent().unwrap_or(Path::new("."));
    crate::config::packages_dir(base).unwrap_or_else(|| base.join(crate::config::PACKAGES_DIR))
}

/// `forked-from:` after the comments at its top, which say what it is.
pub fn with_forked_from(text: &str, from: &str) -> String {
    let mut out = String::new();
    let mut put = false;
    for line in text.lines() {
        if line.starts_with(&format!("{FORKED_FROM}:")) {
            continue;
        }
        if !put && !line.trim_start().starts_with('#') {
            out += &format!("{FORKED_FROM}: {from}\n");
            put = true;
        }
        out += line;
        out.push('\n');
    }
    if !put {
        out += &format!("{FORKED_FROM}: {from}\n");
    }
    out
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        let ty = e.file_type()?;
        if ty.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else if ty.is_file() {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

/// A catalog package as a recipe to change: what you add goes on top of its own build.
pub fn starter(name: &str, version: &str) -> String {
    format!(
        "# {name} from nami's catalog, as a package of your own: setup steps you add here\n\
         # (services, files, shell lines) go with the catalog's program; patches, deps or flags\n\
         # rebuild it with them. `nami package diff {name}` says when the catalog has a newer version.\n\
         {FORKED_FROM}: {name}@{version}\n\
         extends: {name}\n"
    )
}

/// Copy `what` (a recipe's address, or a catalog package's name) into `file`'s packages/ folder
/// and list the copy in `file` instead. `src` is the folder an address was fetched to, at
/// `commit` (None for a catalog package, which takes `version`).
pub fn fork_into(file: &Path, what: &str, fetched: Option<(&Path, &str)>, version: Option<&str>) -> Result<Forked> {
    let name = match fetched {
        Some(_) => crate::community::folder_name(what).ok_or_else(|| anyhow!("{what}: which package?"))?,
        None => crate::index::split_version(what).0.to_string(),
    };
    ensure!(crate::gitref::name_ok(&name), "{name:?} isn't a folder's name");
    let packages = packages_dir(file);
    let folder = packages.join(&name);
    if folder.exists() {
        bail!("{} is there already: change that one, or move it away first", folder.display());
    }
    let forked_from = match fetched {
        Some((dir, commit)) => {
            let r = crate::gitref::parse(what, crate::gitref::Use::Repo)?;
            let mut at = r.clone();
            at.git_ref = Some(commit.to_string());
            copy_dir(dir, &folder).with_context(|| format!("copying {what}"))?;
            let recipe = crate::oldnames::find_in(&folder, crate::build::RECIPE_FILE);
            let text = std::fs::read_to_string(&recipe)?;
            let from = at.to_string();
            std::fs::write(&recipe, with_forked_from(&text, &from))?;
            from
        }
        None => {
            let version = version.unwrap_or_default();
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join(crate::build::RECIPE_FILE), starter(&name, version))?;
            format!("{name}@{version}")
        }
    };
    // The file lists the copy: in place of the address (or the catalog's name), else added.
    let base = file.parent().unwrap_or(Path::new("."));
    // (Both as the file system has them: on a Mac /var is /private/var, and a path reached
    // through the link and one not would share nothing, and the copy be listed by its full path.)
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let listed = format!("./{}", crate::recipe::relative_to(&real(&folder), &real(&crate::config::absolute(base))).display());
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut ops = crate::config::remove_package_in(&text, what, base);
    if ops.is_empty() && fetched.is_none() {
        ops = crate::config::remove_package_in(&text, &name, base);
    }
    let mut after = text.clone();
    for op in &ops {
        after = crate::config_edit::apply(&after, op)?;
    }
    for op in crate::config::add_package(&after, &listed)? {
        after = crate::config_edit::apply(&after, &op)?;
    }
    if after != text {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::store::write_atomic(&std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf()), after.as_bytes())?;
    }
    Ok(Forked { folder, listed, file: file.to_path_buf(), forked_from })
}

/// What changed where a copy came from since it was made.
#[derive(Debug, Serialize, PartialEq)]
pub struct Upstream {
    pub forked_from: String,
    /// The commit (or version) it's at there now.
    pub now: String,
    /// Unified diffs, a file each; empty: nothing changed.
    pub changes: Vec<String>,
}

/// A copy's folder: a folder, or a name in your packages/.
pub fn find_copy(what: &str, file: &Path) -> Result<PathBuf> {
    let p = Path::new(what);
    if p.is_dir() {
        return Ok(p.to_path_buf());
    }
    let d = packages_dir(file).join(what);
    ensure!(d.is_dir(), "no package called {what} in {}", packages_dir(file).display());
    Ok(d)
}

pub fn forked_from(dir: &Path) -> Result<String> {
    let text = std::fs::read_to_string(crate::oldnames::find_in(dir, crate::build::RECIPE_FILE)).with_context(|| format!("no package file in {}", dir.display()))?;
    let v: serde_yaml::Value = crate::yaml_text::from_str(&text)?;
    v.get(FORKED_FROM).and_then(|f| f.as_str()).map(String::from).ok_or_else(|| anyhow!("{} says nothing of where it was copied from (no {FORKED_FROM}: line)", dir.display()))
}

/// Each file's changes between two copies of a recipe folder.
pub fn folder_changes(old: &Path, new: &Path, label: &str) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for d in [old, new] {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_file()) {
                names.insert(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names
        .into_iter()
        .filter_map(|n| {
            let a = std::fs::read_to_string(old.join(&n)).unwrap_or_default();
            let b = std::fs::read_to_string(new.join(&n)).unwrap_or_default();
            let d = crate::file_diff::unified(&a, &b, &format!("{label}/{n} (your copy's start)"), &format!("{label}/{n} (now)"));
            (!d.is_empty()).then_some(d)
        })
        .collect()
}

/// What changed upstream: for a repo's recipe, its folder then and now (`fetch` gets an
/// address's folder and commit); for a catalog package, its version then and now.
pub fn upstream(dir: &Path, store: &Store, catalog_version: impl Fn(&str) -> Option<String>) -> Result<Upstream> {
    let from = forked_from(dir)?;
    if from.starts_with("github:") {
        let r = crate::gitref::parse(&from, crate::gitref::Use::Repo)?;
        let crate::gitref::Repo::GitHub { owner, repo } = &r.repo else { bail!("{from}: not a GitHub repo") };
        let then = r.git_ref.clone().ok_or_else(|| anyhow!("{from}: which commit? ({FORKED_FROM}: says one, after @)"))?;
        let spec = format!("{owner}/{repo}/{}", r.path);
        let (old, _, _) = crate::project::fetch_github(store, &format!("{spec}@{then}"))?;
        let (new, sha, _) = crate::project::fetch_github(store, &spec)?;
        let changes = if sha == then { Vec::new() } else { folder_changes(&old, &new, &r.path) };
        return Ok(Upstream { forked_from: from, now: sha, changes });
    }
    let (name, then) = crate::index::split_version(&from);
    let now = catalog_version(name).ok_or_else(|| anyhow!("the catalog has no {name} any more"))?;
    let changes = if Some(now.as_str()) == then { Vec::new() } else { vec![format!("{name}: {} in the catalog now (your copy started from {})", now, then.unwrap_or("?"))] };
    Ok(Upstream { forked_from: from, now, changes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-fork-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn forked_from_goes_after_the_comments() {
        let t = with_forked_from("# fzf\n# more\nname: fzf\n", "github:ada/r/packages/fzf@abc");
        assert_eq!(t, "# fzf\n# more\nforked-from: github:ada/r/packages/fzf@abc\nname: fzf\n");
        // A copy of a copy says where it came from last.
        let t = with_forked_from("forked-from: github:bob/x/packages/fzf@1\nname: fzf\n", "github:ada/r/packages/fzf@2");
        assert_eq!(t, "forked-from: github:ada/r/packages/fzf@2\nname: fzf\n");
        // And it reads: forked-from: is no part of the build or the setup.
        let (build, setup) = crate::build::split_package(&t).unwrap();
        assert!(build.is_none() && !setup.contains_key("forked-from"));
    }

    #[test]
    fn a_community_recipe_copied_and_listed() {
        let home = scratch("community");
        let file = home.join("user.nami.yaml");
        std::fs::write(&file, "packages:\n  - firefox\n  - github:ada/nami-packages/packages/fzf\n").unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/community/ada-nami-packages/packages/fzf");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let f = fork_into(&file, "github:ada/nami-packages/packages/fzf", Some((&src, sha)), None).unwrap();
        assert_eq!(f.folder, home.join("packages/fzf"));
        assert_eq!(f.listed, "./packages/fzf");
        assert_eq!(f.forked_from, format!("github:ada/nami-packages/packages/fzf@{sha}"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "packages:\n  - firefox\n  - ./packages/fzf\n");
        assert!(home.join("packages/fzf/checks.nami.yaml").is_file() && home.join("packages/fzf/nami.lock").is_file());
        assert_eq!(forked_from(&f.folder).unwrap(), f.forked_from);
        let real = |p: &Path| std::fs::canonicalize(p).unwrap();
        assert_eq!(real(&find_copy("fzf", &file).unwrap()), real(&f.folder));
        // Once only.
        assert!(fork_into(&file, "github:ada/nami-packages/packages/fzf", Some((&src, sha)), None).unwrap_err().to_string().contains("there already"));
        // The copy changed upstream: what changed is said, file by file.
        let newer = scratch("newer");
        copy_dir(&src, &newer).unwrap();
        std::fs::write(newer.join("package.nami.yaml"), std::fs::read_to_string(src.join("package.nami.yaml")).unwrap().replace("0.75.0", "0.76.0")).unwrap();
        let changes = folder_changes(&src, &newer, "packages/fzf");
        assert_eq!(changes.len(), 1);
        assert!(changes[0].contains("-version: 0.75.0") && changes[0].contains("+version: 0.76.0"), "{}", changes[0]);
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&newer).unwrap();
    }

    #[test]
    fn a_catalog_package_as_a_starting_recipe() {
        let home = scratch("catalog");
        let file = home.join("user.nami.yaml");
        std::fs::write(&file, "packages:\n  - jq\n").unwrap();
        let f = fork_into(&file, "jq", None, Some("1.7.1")).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "packages:\n  - ./packages/jq\n");
        let text = std::fs::read_to_string(f.folder.join("package.nami.yaml")).unwrap();
        assert!(text.contains("forked-from: jq@1.7.1\nextends: jq\n"), "{text}");
        assert_eq!(crate::build::program_of(&text).as_deref(), Some("jq"), "the catalog's jq, until it changes the build");
        let root = home.join("root");
        let store = Store::open_direct(&root, false).unwrap();
        let up = upstream(&f.folder, &store, |_| Some("1.8.1".into())).unwrap();
        assert_eq!(up.changes, vec!["jq: 1.8.1 in the catalog now (your copy started from 1.7.1)".to_string()]);
        assert!(upstream(&f.folder, &store, |_| Some("1.7.1".into())).unwrap().changes.is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
