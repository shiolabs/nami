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
    if crate::lang::is(text) {
        let op = crate::config_edit::Op::Set { path: vec![FORKED_FROM.into()], value: from.into() };
        return crate::config_edit::apply(text, &op).unwrap_or_else(|_| text.to_string());
    }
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

/// The copy's folder name: an address's last folder, or a catalog package's name.
pub fn copy_name(what: &str, fetched: bool) -> Result<String> {
    let name = if fetched { crate::community::folder_name(what).ok_or_else(|| anyhow!("{what}: which package?"))? } else { crate::index::split_version(what).0.to_string() };
    ensure!(crate::gitref::name_ok(&name), "{name:?} isn't a folder's name");
    Ok(name)
}

/// The copy's files in `folder`: an address's folder (`fetched`: where it was fetched to, at
/// which commit) with a forked-from line, or a package file that extends a catalog package at
/// `version`. Returns what its forked-from line says.
pub fn write_copy(folder: &Path, what: &str, fetched: Option<(&Path, &str)>, version: Option<&str>) -> Result<String> {
    let name = copy_name(what, fetched.is_some())?;
    match fetched {
        Some((dir, commit)) => {
            let from = at_commit(what, commit)?;
            copy_dir(dir, folder).with_context(|| format!("copying {what}"))?;
            crate::convert::folder(folder);
            set_forked_from(folder, &from)?;
            Ok(from)
        }
        None => {
            let version = version.unwrap_or_default();
            std::fs::create_dir_all(folder)?;
            let file = folder.join(crate::build::RECIPE_FILE);
            let text = starter(&name, version);
            std::fs::write(&file, crate::convert::text_of(&file, &text).unwrap_or(text))?;
            Ok(format!("{name}@{version}"))
        }
    }
}

/// A package's address at a commit: `github:bob/x/packages/fzf@<commit>`.
pub fn at_commit(address: &str, commit: &str) -> Result<String> {
    let mut r = crate::gitref::parse(address, crate::gitref::Use::Repo)?;
    r.git_ref = Some(commit.to_string());
    Ok(r.to_string())
}

/// Where a copy in your own GitHub repo is listed from.
pub fn copy_address(owner: &str, repo: &str, name: &str) -> String {
    format!("github:{owner}/{repo}/{}/{name}", crate::config::PACKAGES_DIR)
}

/// `file` lists `listed` in place of `what` (or of the catalog package `name`), else adds it.
pub fn list_instead(file: &Path, what: &str, name: &str, catalog: bool, listed: &str) -> Result<()> {
    let base = file.parent().unwrap_or(Path::new("."));
    let text = std::fs::read_to_string(file).unwrap_or_default();
    // An address said yes to at a commit is listed without it.
    let plain = crate::community::without_ref(what);
    let what = if crate::community::is_recipe_address(plain) { plain } else { what };
    let mut ops = crate::config::remove_package_in(&text, what, base);
    if ops.is_empty() && catalog {
        ops = crate::config::remove_package_in(&text, name, base);
    }
    let mut after = text.clone();
    for op in &ops {
        after = crate::config_edit::apply(&after, op)?;
    }
    for op in crate::config::add_package(&after, listed)? {
        after = crate::config_edit::apply(&after, &op)?;
    }
    if after != text {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::store::write_atomic(&std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf()), after.as_bytes())?;
    }
    Ok(())
}

/// Copy `what` (a recipe's address, or a catalog package's name) into `file`'s packages/ folder
/// and list the copy in `file` instead. `fetched` is the folder an address was fetched to, at
/// its commit (None for a catalog package, which takes `version`).
pub fn fork_into(file: &Path, what: &str, fetched: Option<(&Path, &str)>, version: Option<&str>) -> Result<Forked> {
    let name = copy_name(what, fetched.is_some())?;
    let folder = packages_dir(file).join(&name);
    if folder.exists() {
        bail!("{} is there already: change that one, or move it away first", folder.display());
    }
    let forked_from = write_copy(&folder, what, fetched, version)?;
    // The file lists the copy: in place of the address (or the catalog's name), else added.
    let base = file.parent().unwrap_or(Path::new("."));
    // (Both as the file system has them: on a Mac /var is /private/var, and a path reached
    // through the link and one not would share nothing, and the copy be listed by its full path.)
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let listed = format!("./{}", crate::recipe::relative_to(&real(&folder), &real(&crate::config::absolute(base))).display());
    list_instead(file, what, &name, fetched.is_none(), &listed)?;
    Ok(Forked { folder, listed, file: file.to_path_buf(), forked_from })
}

/// A copy in a GitHub repo that `file` lists, by its name or address: its address, without a ref.
pub fn listed_copy(file: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let name = crate::community::without_ref(name);
    crate::config::listed_packages(&text)
        .into_iter()
        .map(|(have, _)| crate::community::without_ref(&have).to_string())
        .find(|a| crate::community::is_recipe_address(a) && (a == name || crate::community::folder_name(a).as_deref() == Some(name)))
}

/// A package file's text without its forked-from line: what a merge compares.
pub fn without_forked_from(text: &str) -> String {
    text.split_inclusive('\n').filter(|l| !l.starts_with(&format!("{FORKED_FROM}:")) && !l.starts_with(&format!("\t{FORKED_FROM} "))).collect()
}

/// Sets a copy's forked-from line.
pub fn set_forked_from(dir: &Path, from: &str) -> Result<()> {
    let recipe = crate::oldnames::find_in(dir, crate::build::RECIPE_FILE);
    let text = std::fs::read_to_string(&recipe).with_context(|| format!("no package file in {}", dir.display()))?;
    std::fs::write(&recipe, with_forked_from(&text, from))?;
    Ok(())
}

/// A folder as it'd be copied here: in the language, whichever its own repo has.
struct AsCopied(PathBuf);

impl AsCopied {
    fn of(dir: &Path) -> Result<AsCopied> {
        // (Its own name kept: a package with none is called by its folder.)
        let at = AsCopied(crate::new::private_scratch("nami-diff")?);
        let to = at.0.join(dir.file_name().unwrap_or_default());
        copy_dir(dir, &to)?;
        crate::convert::folder(&to);
        Ok(at)
    }

    fn dir(&self) -> PathBuf {
        std::fs::read_dir(&self.0).ok().and_then(|mut d| d.next()?.ok()).map_or_else(|| self.0.clone(), |e| e.path())
    }
}

impl Drop for AsCopied {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What `nami package diff --apply` took into a copy.
#[derive(Debug, Serialize, PartialEq)]
pub struct Applied {
    /// Its forked-from line before, and now.
    pub was: String,
    pub forked_from: String,
    /// Each file it changed, and how.
    pub files: Vec<(PathBuf, crate::recipe::merge::Took)>,
    /// The files with lines both sides changed, between markers.
    pub conflicts: Vec<PathBuf>,
}

/// Takes what changed where the copy in `dir` came from into it: each file merged three ways
/// (the original at the forked-from commit, the original now, the copy), and forked-from moved
/// to now. None: nothing changed there.
pub fn apply_upstream(dir: &Path, store: &Store, catalog_version: impl Fn(&str) -> Option<String>) -> Result<Option<Applied>> {
    let was = forked_from(dir)?;
    if was.starts_with("github:") {
        let r = crate::gitref::parse(&was, crate::gitref::Use::Repo)?;
        let crate::gitref::Repo::GitHub { owner, repo } = &r.repo else { bail!("{was}: not a GitHub repo") };
        let then = r.git_ref.clone().ok_or_else(|| anyhow!("{was}: which commit? ({FORKED_FROM}: says one, after @)"))?;
        let spec = format!("{owner}/{repo}/{}", r.path);
        let (old, _, _) = crate::project::fetch_github(store, &format!("{spec}@{then}"))?;
        let (new, sha, _) = crate::project::fetch_github(store, &spec)?;
        if sha == then {
            return Ok(None);
        }
        ensure!(new.is_dir(), "{} has no {} any more: your copy was left unchanged", r.repo_text(), r.path);
        let forked_from = at_commit(&was, &sha)?;
        crate::convert::folder(dir);
        let (old, new) = (AsCopied::of(&old)?, AsCopied::of(&new)?);
        let label = format!("{}@{}", crate::community::without_ref(&was), &sha[..12]);
        let files = crate::recipe::merge::merge_folder(&old.dir(), dir, &new.dir(), &label, |_, t| without_forked_from(t))?;
        let conflicts = files.iter().filter(|(_, t)| *t == crate::recipe::merge::Took::Conflict).map(|(p, _)| p.clone()).collect();
        set_forked_from(dir, &forked_from)?;
        return Ok(Some(Applied { was, forked_from, files, conflicts }));
    }
    let (name, then) = crate::index::split_version(&was);
    let now = catalog_version(name).ok_or_else(|| anyhow!("the catalog has no {name} any more"))?;
    if Some(now.as_str()) == then {
        return Ok(None);
    }
    // It extends the catalog's package, so the new version comes with it: the line says so.
    let forked_from = format!("{name}@{now}");
    set_forked_from(dir, &forked_from)?;
    Ok(Some(Applied { was, forked_from, files: Vec::new(), conflicts: Vec::new() }))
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
        let changes = if sha == then { Vec::new() } else { folder_changes(&AsCopied::of(&old)?.dir(), &AsCopied::of(&new)?.dir(), &r.path) };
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
        let t = with_forked_from("// fzf\npackage fzf {\n\tversion 1\n}\n", "github:ada/r/packages/fzf@abc");
        assert_eq!(crate::lang::from_str(&t).unwrap()[FORKED_FROM], "github:ada/r/packages/fzf@abc", "{t}");
        assert_eq!(without_forked_from(&t), "// fzf\npackage fzf {\n\tversion 1\n}\n");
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
        let file = home.join("user.nami");
        std::fs::write(&file, "packages:\n  - firefox\n  - github:ada/nami-packages/packages/fzf\n").unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/community/ada-nami-packages/packages/fzf");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let f = fork_into(&file, "github:ada/nami-packages/packages/fzf", Some((&src, sha)), None).unwrap();
        assert_eq!(f.folder, home.join("packages/fzf"));
        assert_eq!(f.listed, "./packages/fzf");
        assert_eq!(f.forked_from, format!("github:ada/nami-packages/packages/fzf@{sha}"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "packages:\n  - firefox\n  - ./packages/fzf\n");
        assert!(home.join("packages/fzf/checks.nami").is_file() && home.join("packages/fzf/nami.lock").is_file());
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
        let file = home.join("user.nami");
        std::fs::write(&file, "packages:\n  - jq\n").unwrap();
        let f = fork_into(&file, "jq", None, Some("1.7.1")).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "packages:\n  - ./packages/jq\n");
        let text = std::fs::read_to_string(f.folder.join("package.nami")).unwrap();
        assert!(text.contains("\tforked-from jq@1.7.1\n\textends jq\n") && text.contains("from nixpkgs import jq\n"), "{text}");
        assert_eq!(crate::build::program_of(&text).as_deref(), Some("jq"), "the catalog's jq, until it changes the build");
        let root = home.join("root");
        let store = Store::open_direct(&root, false).unwrap();
        let up = upstream(&f.folder, &store, |_| Some("1.8.1".into())).unwrap();
        assert_eq!(up.changes, vec!["jq: 1.8.1 in the catalog now (your copy started from 1.7.1)".to_string()]);
        assert!(upstream(&f.folder, &store, |_| Some("1.7.1".into())).unwrap().changes.is_empty());
        // --apply: the catalog's new version comes through extends:; forked-from says it.
        assert_eq!(apply_upstream(&f.folder, &store, |_| Some("1.7.1".into())).unwrap(), None);
        let a = apply_upstream(&f.folder, &store, |_| Some("1.8.1".into())).unwrap().unwrap();
        assert_eq!((a.was.as_str(), a.forked_from.as_str()), ("jq@1.7.1", "jq@1.8.1"));
        assert!(a.files.is_empty() && a.conflicts.is_empty());
        assert_eq!(forked_from(&f.folder).unwrap(), "jq@1.8.1");
        assert!(std::fs::read_to_string(f.folder.join("package.nami")).unwrap().contains("\tforked-from jq@1.8.1\n\textends jq\n"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn addresses_at_a_commit_and_in_your_repo() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(at_commit("github:bob/tools/packages/fzf", sha).unwrap(), format!("github:bob/tools/packages/fzf@{sha}"));
        // One said yes to at a commit, copied at another: the copy's.
        assert_eq!(at_commit("github:bob/tools/packages/fzf@main", sha).unwrap(), format!("github:bob/tools/packages/fzf@{sha}"));
        assert_eq!(copy_address("ada", "nami-packages", "fzf"), "github:ada/nami-packages/packages/fzf");
        assert!(crate::community::is_recipe_address(&copy_address("ada", "nami-packages", "fzf")));
        assert_eq!(copy_name("github:bob/tools/packages/fzf@main", true).unwrap(), "fzf");
        assert_eq!(copy_name("jq@1.7", false).unwrap(), "jq");
        assert_eq!(without_forked_from("# fzf\nforked-from: github:bob/x/packages/fzf@1\nname: fzf\n"), "# fzf\nname: fzf\n");
    }

    #[test]
    fn a_copy_in_your_repo_listed_in_place_of_the_original() {
        let home = scratch("listed");
        let file = home.join("user.nami");
        std::fs::write(&file, "packages:\n  - firefox\n  - github:bob/tools/packages/fzf\n").unwrap();
        list_instead(&file, "github:bob/tools/packages/fzf@0123456789abcdef0123456789abcdef01234567", "fzf", false, "github:ada/nami-packages/packages/fzf").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "packages:\n  - firefox\n  - github:ada/nami-packages/packages/fzf\n");
        // Found by its name, or its address with or without a commit; a local name isn't it.
        for n in ["fzf", "github:ada/nami-packages/packages/fzf", "github:ada/nami-packages/packages/fzf@abc"] {
            assert_eq!(listed_copy(&file, n).as_deref(), Some("github:ada/nami-packages/packages/fzf"), "{n}");
        }
        assert_eq!(listed_copy(&file, "firefox"), None);
        // A catalog package's copy: in place of its name.
        std::fs::write(&file, "packages:\n  - jq\n").unwrap();
        list_instead(&file, "jq", "jq", true, "github:ada/nami-packages/packages/jq").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "packages:\n  - github:ada/nami-packages/packages/jq\n");
        // Into a repo: the copy's files and forked-from, written where it's said.
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/community/ada-nami-packages/packages/fzf");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let into = home.join("repo/packages/fzf");
        assert_eq!(write_copy(&into, "github:bob/tools/packages/fzf", Some((&src, sha)), None).unwrap(), format!("github:bob/tools/packages/fzf@{sha}"));
        assert!(into.join("checks.nami").is_file());
        assert_eq!(forked_from(&into).unwrap(), format!("github:bob/tools/packages/fzf@{sha}"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn taking_in_a_community_original_s_changes() {
        // The original at two commits, in a mirror as GitHub's tarballs would have it.
        let home = scratch("apply");
        let (one, two) = ("1".repeat(40), "2".repeat(40));
        let mirror = home.join("mirror/bob/tools");
        std::fs::create_dir_all(mirror.join("refs")).unwrap();
        for (sha, version) in [(&one, "0.75.0"), (&two, "0.76.0")] {
            let tree = home.join(format!("t/tools-{sha}/packages/fzf"));
            std::fs::create_dir_all(&tree).unwrap();
            std::fs::write(tree.join("package.nami"), format!("# fzf\nname: fzf\nversion: {version}\nsummary: a finder\n")).unwrap();
            assert!(std::process::Command::new("tar").args(["-czf", &mirror.join(format!("{sha}.tar.gz")).display().to_string(), "-C", &home.join("t").display().to_string(), &format!("tools-{sha}")]).status().unwrap().success());
        }
        std::fs::write(mirror.join("refs/HEAD"), &two).unwrap();
        // SAFETY: this test alone reads NAMI_GITHUB_MIRROR (fetch_github), and sets it only here.
        unsafe { std::env::set_var("NAMI_GITHUB_MIRROR", home.join("mirror")) };
        let store = Store::open_direct(&home.join("root"), false).unwrap();
        let copy = home.join("packages/fzf");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join("package.nami"), format!("# fzf\nforked-from: github:bob/tools/packages/fzf@{one}\nname: fzf\nversion: 0.75.0\nsummary: my finder\n")).unwrap();
        let a = apply_upstream(&copy, &store, |_| None).unwrap().unwrap();
        unsafe { std::env::remove_var("NAMI_GITHUB_MIRROR") };
        assert_eq!(a.forked_from, format!("github:bob/tools/packages/fzf@{two}"));
        assert_eq!(a.files, vec![(PathBuf::from("package.nami"), crate::recipe::merge::Took::Changed)]);
        assert_eq!(std::fs::read_to_string(copy.join("package.nami")).unwrap(), format!("// fzf\npackage fzf {{\n\tversion 0.76.0\n\tsummary \"my finder\"\n\tforked-from github:bob/tools/packages/fzf@{two}\n}}\n"));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
