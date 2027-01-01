//! Git sources (`git+https://…`, most `-git` packages), pinned to one commit, and the AUR's
//! own repos.
//!
//! - The branch, tag or default branch a source follows is looked up when the package is
//!   asked about: its commit is what's said yes to, goes into nami.lock as the address
//!   `<repo>#commit=<commit>` with the sha256 of what was fetched, and every later build uses
//!   that commit. A `#commit=` source is that commit already.
//! - Fetched with git, as makepkg does (the whole repo, its tags too, so `git describe`
//!   works), then checked to have the commit, and kept as one file: a git bundle. The commit
//!   names everything in it, so a bundle fetched again that differs only in how git packed it
//!   is the same source: nami.lock's `#commit=` is what's compared, not the bundle's sha256.
//! - An abbreviated `#commit=` is looked up in the repo once fetched, and must name one commit.
//! - In the build, makepkg's checkout: `$srcdir/<name>` at the commit, on a branch `makepkg`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, ensure, Context, Result};
use sha2::{Digest, Sha256};

pub use super::srcinfo::GitRef;
use super::Private;
use crate::store::{base_name, Store};

/// The address nami.lock keeps a git source's pinned commit under.
pub fn pinned_url(repo: &str, commit: &str) -> String {
    format!("git+{repo}#commit={commit}")
}

/// `git+<repo>#commit=<commit>` -> (repo, commit).
pub fn parse_pinned(url: &str) -> Option<(&str, &str)> {
    let (repo, commit) = url.strip_prefix("git+")?.rsplit_once("#commit=")?;
    is_full_commit(commit).then_some((repo, commit))
}

/// The commit nami.lock has for `repo`, if it has one.
pub fn pinned_commit(pins: &[crate::lock::Download], repo: &str) -> Option<(String, String)> {
    pins.iter().find_map(|d| parse_pinned(&d.url).filter(|(r, _)| *r == repo).map(|(_, c)| (c.to_lowercase(), d.sha256.clone())))
}

pub fn is_full_commit(c: &str) -> bool {
    c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Every ref in git's ref advertisement (smart HTTP's info/refs, or `git ls-remote`'s
/// lines): (commit, name).
pub fn refs_of(data: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut add = |line: &str| {
        let line = line.split('\0').next().unwrap_or_default().trim_end();
        if let Some((sha, name)) = line.split_once([' ', '\t'])
            && is_full_commit(sha)
        {
            out.push((sha.to_lowercase(), name.trim().to_string()));
        }
    };
    // pkt-lines: four hex digits of length, then the line.
    // (`git ls-remote` prints `<commit>\t<name>` lines instead.)
    if data.len() >= 4 && data[..4].iter().all(u8::is_ascii_hexdigit) && data.get(40) != Some(&b'\t') {
        let mut at = 0;
        while at + 4 <= data.len() {
            let Some(len) = std::str::from_utf8(&data[at..at + 4]).ok().and_then(|h| usize::from_str_radix(h, 16).ok()) else { break };
            if len < 4 {
                at += 4;
                continue;
            }
            let Some(line) = data.get(at + 4..at + len) else { break };
            add(&String::from_utf8_lossy(line));
            at += len;
        }
    } else {
        for line in String::from_utf8_lossy(data).lines() {
            add(line);
        }
    }
    out
}

/// The commit `r` is among `refs`: a tag's peeled commit (`^{}`) when it has one.
pub fn pick(refs: &[(String, String)], r: &GitRef) -> Option<String> {
    let find = |name: &str| refs.iter().find(|(_, n)| n == name).map(|(c, _)| c.clone());
    match r {
        GitRef::Commit(c) => Some(c.clone()),
        GitRef::Head => find("HEAD").or_else(|| find("refs/heads/main")).or_else(|| find("refs/heads/master")),
        GitRef::Branch(b) => find(&format!("refs/heads/{b}")),
        GitRef::Tag(t) => find(&format!("refs/tags/{t}^{{}}")).or_else(|| find(&format!("refs/tags/{t}"))),
    }
}

/// A repo's refs over HTTPS, as git asks for them (no git needed).
pub fn remote_refs(store: &Store, repo: &str) -> Result<Vec<(String, String)>> {
    ensure!(repo.starts_with("https://") || repo.starts_with("http://"), "{repo}: nami looks up git refs over https");
    let url = format!("{}/info/refs?service=git-upload-pack", repo.trim_end_matches('/'));
    let mut data = Vec::new();
    let answer = super::get_retrying(store, &url, 30, Some("git/2.47.0")).map_err(|e| anyhow!("asking {repo} for its branches and tags: {e}"))?;
    answer.into_reader().take(32 << 20).read_to_end(&mut data)?;
    let refs = refs_of(&data);
    ensure!(!refs.is_empty(), "{repo} didn't answer as a git repo");
    Ok(refs)
}

/// What `r` is at in `repo` now: a full commit, or an abbreviated `#commit=` no ref is at
/// (looked up once the repo is fetched).
pub fn resolve(store: &Store, git: Option<&Path>, repo: &str, r: &GitRef) -> Result<String> {
    if let GitRef::Commit(c) = r
        && is_full_commit(c)
    {
        return Ok(c.clone());
    }
    let refs = if repo.starts_with("http") {
        remote_refs(store, repo)?
    } else {
        let git = git.context("a git:// source needs git to look it up")?;
        let out = git_cmd(git, None).args(["ls-remote", "--", repo]).output().with_context(|| format!("running git ls-remote {repo}"))?;
        ensure!(out.status.success(), "git ls-remote {repo}: {}", String::from_utf8_lossy(&out.stderr).trim());
        refs_of(&out.stdout)
    };
    if let GitRef::Commit(short) = r {
        let at: Vec<&String> = refs.iter().map(|(c, _)| c).filter(|c| c.starts_with(short.as_str())).collect();
        return Ok(match at.first() {
            Some(c) if at.iter().all(|o| o == c) => (*c).clone(),
            _ => short.clone(),
        });
    }
    pick(&refs, r).with_context(|| match r {
        GitRef::Branch(b) => format!("{repo} has no branch {b}"),
        GitRef::Tag(t) => format!("{repo} has no tag {t}"),
        _ => format!("{repo} has no default branch"),
    })
}

pub(crate) fn git_cmd(git: &Path, home: Option<&Path>) -> Command {
    let mut c = Command::new(git);
    c.env_clear()
        .env("PATH", git.parent().map(|p| p.display().to_string()).unwrap_or_default())
        .env("HOME", home.map(|h| h.display().to_string()).unwrap_or_else(|| "/nonexistent".into()))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ASKPASS", "/bin/false")
        .env("SSL_CERT_FILE", crate::runtime::ca_bundle().unwrap_or_default());
    c.args(["-c", "protocol.file.allow=never", "-c", "protocol.ext.allow=never", "-c", "core.hooksPath=/dev/null", "-c", "pack.threads=1"]);
    c
}

/// `repo` at `commit` in the store, as one git bundle: from nami's cache or your keep when
/// it's the file nami.lock has (`want`), else fetched with git and checked to have the commit.
/// `within`: a ref the commit must be on (an AUR repo's `refs/heads/master`). An abbreviated
/// commit is looked up in the repo. Returns the bundle and the whole commit.
pub fn fetch(store: &Store, git: &Path, repo: &str, commit: &str, name: &str, want: Option<&str>, within: Option<&str>) -> Result<(String, String)> {
    ensure!(commit.len() >= 7 && commit.len() <= 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()), "{commit:?} isn't a commit");
    let cache = store.cache_dir().join("sources");
    fs::create_dir_all(&cache)?;
    let by_commit = |c: &str| cache.join(format!("git-{c}-{}", super::store_name(name)));
    // Fetched before, by this commit: whatever its bytes, it has this commit.
    if is_full_commit(commit)
        && let Ok(path) = fs::read_to_string(by_commit(commit))
        && store.is_valid(base_name(path.trim()))
    {
        let sha = crate::aur::hex(&Sha256::digest(fs::read(store.phys(path.trim()))?));
        crate::keep::note_fetched(&pinned_url(repo, commit), &sha);
        return Ok((path.trim().to_string(), commit.to_string()));
    }
    let tmp = Private::new_in(&cache, "git")?;
    let tmp = tmp.path();
    let bundle = tmp.join("source.bundle");
    let from_keep = is_full_commit(commit) && want.is_some_and(|w| crate::keep::take_kept(w, &bundle).is_some());
    let mut full = commit.to_lowercase();
    if from_keep {
        crate::say!("{}-{}.bundle, from your keep", super::store_name(name), &commit[..12]);
    } else {
        crate::say!("fetching {repo} with git, for commit {}", &commit[..commit.len().min(12)]);
        let mirror = tmp.join("repo.git");
        clone_capped(git, tmp, repo, &mirror)?;
        full = full_commit(git, tmp, &mirror, commit).with_context(|| format!("{repo}"))?;
        if !has_commit(git, tmp, &mirror, &full) {
            // A commit no branch or tag has any more (a branch pushed over): asked for by itself.
            let _ = git_cmd(git, Some(tmp)).arg("-C").arg(&mirror).args(["fetch", "--quiet", "origin", &full]).output();
            let _ = git_cmd(git, Some(tmp)).arg("-C").arg(&mirror).args(["update-ref", &format!("refs/nami/{full}"), &full]).output();
        }
        let out = git_cmd(git, Some(tmp)).arg("-C").arg(&mirror).args(["bundle", "create", "--quiet"]).arg(&bundle).arg("--all").output()?;
        ensure!(out.status.success(), "packing {repo}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    // The commit is what's pinned: a bundle without it is no source of this.
    let check = tmp.join("check.git");
    bare_from_bundle(git, tmp, &bundle, &check)?;
    ensure!(has_commit(git, tmp, &check, &full), "{repo} has no commit {full}: nami.lock pins one the repo doesn't have (a branch pushed over?)");
    if let Some(r) = within {
        ensure!(reachable(git, tmp, &check, &full, r), "{repo}: commit {full} isn't on its {}: nami builds only commits the repo itself has", r.trim_start_matches("refs/heads/"));
    }
    let url = pinned_url(repo, &full);
    let file = format!("{}-{}.bundle", super::store_name(name), &full[..12]);
    let sha = crate::aur::hex(&Sha256::digest(fs::read(&bundle)?));
    crate::keep::keep_file(&bundle, &sha, &url, "source", &file);
    crate::keep::note_fetched(&url, &sha);
    let named = tmp.join(&file);
    fs::rename(&bundle, &named)?;
    let path = store.add_path(&named, &file)?;
    fs::write(by_commit(&full), &path)?;
    Ok((path, full))
}

/// The whole commit `c` names in `repo`: one commit, or it's refused.
fn full_commit(git: &Path, home: &Path, repo: &Path, c: &str) -> Result<String> {
    if is_full_commit(c) {
        return Ok(c.to_lowercase());
    }
    let out = git_cmd(git, Some(home)).arg("-C").arg(repo).args(["rev-parse", "--verify", "--quiet", &format!("{c}^{{commit}}")]).output()?;
    let full = String::from_utf8_lossy(&out.stdout).trim().to_lowercase();
    ensure!(out.status.success() && is_full_commit(&full), "the abbreviated commit {c} names no single commit there (none, or more than one)");
    Ok(full)
}

/// A bundle as a bare repo at `dest` (git's file protocol, off for anything fetched, is on for
/// a bundle: it's read as a local file).
fn bare_from_bundle(git: &Path, home: &Path, bundle: &Path, dest: &Path) -> Result<()> {
    let out = git_cmd(git, Some(home)).args(["-c", "protocol.file.allow=always", "clone", "--quiet", "--bare"]).arg(bundle).arg(dest).output()?;
    ensure!(out.status.success(), "reading {}: {}", bundle.display(), String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

/// `repo` cloned into `home` and checked: at `commit`, else at the tip of `within`; on
/// `within` when it's given. Returns the bare repo and the whole commit.
pub fn clone_at(git: &Path, home: &Path, repo: &str, commit: Option<&str>, within: Option<&str>) -> Result<(PathBuf, String)> {
    let mirror = home.join("repo.git");
    clone_capped(git, home, repo, &mirror)?;
    let full = match commit {
        Some(c) => full_commit(git, home, &mirror, c)?,
        None => full_commit(git, home, &mirror, within.unwrap_or("HEAD")).with_context(|| format!("{repo} has no commits"))?,
    };
    ensure!(has_commit(git, home, &mirror, &full), "{repo} has no commit {full}");
    if let Some(r) = within {
        ensure!(reachable(git, home, &mirror, &full, r), "{repo}: commit {full} isn't on its {}: nami builds only commits the repo itself has", r.trim_start_matches("refs/heads/"));
    }
    Ok((mirror, full))
}

/// The files of a bundle's commit, written into `dest` (a new folder).
pub fn bundle_tree(git: &Path, bundle: &Path, commit: &str, dest: &Path) -> Result<()> {
    let tmp = Private::new("git-tree")?;
    let bare = tmp.path().join("r.git");
    bare_from_bundle(git, tmp.path(), bundle, &bare)?;
    export_tree(git, tmp.path(), &bare, commit, dest)
}

/// The most an AUR repo's files may be, all together.
const MAX_TREE: u64 = 256 << 20;

/// The plain files of `commit` written into `dest`, as git has them (so their contents are the
/// commit's). Links, submodules and paths with `..` are left out: an AUR repo is a PKGBUILD and
/// the files beside it.
pub fn export_tree(git: &Path, home: &Path, bare: &Path, commit: &str, dest: &Path) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let out = git_cmd(git, Some(home)).arg("-C").arg(bare).args(["ls-tree", "-r", "-z", "--full-tree", commit]).output()?;
    ensure!(out.status.success(), "listing {commit}: {}", String::from_utf8_lossy(&out.stderr).trim());
    fs::create_dir_all(dest)?;
    let mut total = 0u64;
    for entry in out.stdout.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let entry = String::from_utf8_lossy(entry);
        let Some((meta, path)) = entry.split_once('\t') else { continue };
        let mut m = meta.split(' ');
        let (mode, kind, object) = (m.next().unwrap_or_default(), m.next().unwrap_or_default(), m.next().unwrap_or_default());
        if kind != "blob" || !(mode == "100644" || mode == "100755") {
            continue;
        }
        if path.starts_with('/') || path.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
            continue;
        }
        let o = git_cmd(git, Some(home)).arg("-C").arg(bare).args(["cat-file", "blob", object]).output()?;
        ensure!(o.status.success(), "reading {path} at {commit}");
        total += o.stdout.len() as u64;
        ensure!(total < MAX_TREE, "it's bigger than an AUR repo can be");
        let at = dest.join(path);
        fs::create_dir_all(at.parent().unwrap_or(dest))?;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(if mode == "100755" { 0o755 } else { 0o644 })
            .open(&at)
            .with_context(|| format!("writing {path}"))?;
        f.write_all(&o.stdout)?;
    }
    Ok(())
}

/// The files `want` picks in a bundle's commit (paths in the repo), with their contents.
pub fn files_at(git: &Path, bundle: &Path, commit: &str, want: &dyn Fn(&str) -> bool) -> Result<Vec<(String, Vec<u8>)>> {
    let tmp = Private::new("aur-files")?;
    let tmp = tmp.path();
    let repo = tmp.join("r.git");
    bare_from_bundle(git, tmp, bundle, &repo)?;
    let out = git_cmd(git, Some(tmp)).arg("-C").arg(&repo).args(["ls-tree", "-r", "-z", "--name-only", commit]).output()?;
    ensure!(out.status.success(), "listing {commit}: {}", String::from_utf8_lossy(&out.stderr).trim());
    let mut files = Vec::new();
    for path in out.stdout.split(|b| *b == 0).filter_map(|p| std::str::from_utf8(p).ok()).filter(|p| !p.is_empty() && want(p)) {
        let o = git_cmd(git, Some(tmp)).arg("-C").arg(&repo).args(["cat-file", "blob", &format!("{commit}:{path}")]).output()?;
        if o.status.success() && o.stdout.len() < 64 << 20 {
            files.push((path.to_string(), o.stdout));
        }
    }
    Ok(files)
}

/// A git submodule of a repo at a commit: the address .gitmodules gives (one relative to the
/// repo made whole, as git makes it) and the commit the repo pins it to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submodule {
    pub url: String,
    pub commit: String,
}

/// The submodules of `repo` (its address) at `commit`, from its bundle. None for a repo with
/// none, or a .gitmodules that can't be read.
pub fn submodules(git: &Path, bundle: &Path, repo: &str, commit: &str) -> Result<Vec<Submodule>> {
    let tmp = Private::new("aur-sub")?;
    let tmp = tmp.path();
    let bare = tmp.join("r.git");
    bare_from_bundle(git, tmp, bundle, &bare)?;
    let o = git_cmd(git, Some(tmp)).arg("-C").arg(&bare).args(["cat-file", "blob", &format!("{commit}:.gitmodules")]).output()?;
    if !o.status.success() {
        return Ok(Vec::new());
    }
    let modules = tmp.join("gitmodules");
    fs::write(&modules, &o.stdout)?;
    let o = git_cmd(git, Some(tmp)).arg("config").arg("--file").arg(&modules).args(["--get-regexp", r"^submodule\..*\.(path|url)$"]).output()?;
    let mut paths: std::collections::BTreeMap<String, (Option<String>, Option<String>)> = Default::default();
    for line in String::from_utf8_lossy(&o.stdout).lines() {
        let Some((key, value)) = line.split_once(' ') else { continue };
        let Some(rest) = key.strip_prefix("submodule.") else { continue };
        if let Some(name) = rest.strip_suffix(".path") {
            paths.entry(name.to_string()).or_default().0 = Some(value.to_string());
        } else if let Some(name) = rest.strip_suffix(".url") {
            paths.entry(name.to_string()).or_default().1 = Some(value.to_string());
        }
    }
    let mut out = Vec::new();
    for (path, url) in paths.into_values().filter_map(|(p, u)| Some((p?, u?))) {
        let o = git_cmd(git, Some(tmp)).arg("-C").arg(&bare).args(["ls-tree", commit, "--", &path]).output()?;
        // `160000 commit <sha>\t<path>`: the commit it's pinned to.
        let text = String::from_utf8_lossy(&o.stdout);
        let Some(sha) = text.split_whitespace().nth(2).filter(|_| text.split_whitespace().nth(1) == Some("commit")) else { continue };
        out.push(Submodule { url: relative_to(repo, &url), commit: sha.to_string() });
    }
    Ok(out)
}

/// A submodule's address made whole, as git makes a relative one (`../other.git`) from the
/// repo's own.
pub(crate) fn relative_to(repo: &str, url: &str) -> String {
    if !url.starts_with("./") && !url.starts_with("../") {
        return url.to_string();
    }
    let mut base: Vec<&str> = repo.trim_end_matches('/').split('/').collect();
    let mut rest = url;
    loop {
        if let Some(r) = rest.strip_prefix("./") {
            rest = r;
        } else if let Some(r) = rest.strip_prefix("../") {
            base.pop();
            rest = r;
        } else {
            break;
        }
    }
    format!("{}/{rest}", base.join("/"))
}

/// The most of a repo nami fetches: a browser's or a kernel's history is tens of gigabytes.
const MAX_REPO: u64 = 4 << 30;

/// `git clone --mirror`, stopped once the repo passes MAX_REPO; tried again on a failure that
/// may pass (a network that blinks, a busy server).
fn clone_capped(git: &Path, home: &Path, repo: &str, mirror: &Path) -> Result<()> {
    let mut tries = 0;
    loop {
        match clone_once(git, home, repo, mirror) {
            Err(e) if tries < 2 && may_pass(&format!("{e:#}")) => {
                tries += 1;
                let _ = crate::store::remove_tree(mirror);
                std::thread::sleep(std::time::Duration::from_secs(2 * tries));
            }
            r => return r,
        }
    }
}

/// A failure another try may not have: not one of a repo that isn't there, nor one too big.
fn may_pass(err: &str) -> bool {
    let e = err.to_lowercase();
    !["not found", "404", "403", "401", "doesn't fetch a git repo that big", "does not appear to be a git repository"].iter().any(|w| e.contains(w))
}

fn clone_once(git: &Path, home: &Path, repo: &str, mirror: &Path) -> Result<()> {
    let mut child = git_cmd(git, Some(home))
        .args(["clone", "--quiet", "--mirror", "--", repo])
        .arg(mirror)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("running git clone {repo}"))?;
    loop {
        if let Some(status) = child.try_wait()? {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            ensure!(status.success(), "fetching {repo} with git: {}", err.trim());
            return Ok(());
        }
        if size_of(mirror) > MAX_REPO {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{repo} is over {} GB of git history: nami doesn't fetch a git repo that big", MAX_REPO >> 30);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

fn size_of(p: &Path) -> u64 {
    let Ok(m) = p.symlink_metadata() else { return 0 };
    if !m.is_dir() {
        return m.len();
    }
    fs::read_dir(p).map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0)
}

fn has_commit(git: &Path, home: &Path, repo: &Path, commit: &str) -> bool {
    git_cmd(git, Some(home)).arg("-C").arg(repo).args(["cat-file", "-e", &format!("{commit}^{{commit}}")]).status().is_ok_and(|s| s.success())
}

/// Whether `commit` is `within` or before it.
fn reachable(git: &Path, home: &Path, repo: &Path, commit: &str, within: &str) -> bool {
    git_cmd(git, Some(home)).arg("-C").arg(repo).args(["merge-base", "--is-ancestor", commit, within]).status().is_ok_and(|s| s.success())
}

/// Who made the commits after `old` up to `new` (none when `old` isn't before `new`).
pub fn authors_between(git: &Path, home: &Path, repo: &Path, old: &str, new: &str) -> (usize, Vec<String>) {
    let Ok(o) = git_cmd(git, Some(home)).arg("-C").arg(repo).args(["log", "--format=%an", &format!("{old}..{new}")]).output() else { return (0, Vec::new()) };
    if !o.status.success() {
        return (0, Vec::new());
    }
    let text = String::from_utf8_lossy(&o.stdout);
    let mut names: Vec<String> = Vec::new();
    let mut n = 0;
    for l in text.lines().filter(|l| !l.is_empty()) {
        n += 1;
        if !names.iter().any(|x| x == l) {
            names.push(l.to_string());
        }
    }
    (n, names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_from_git_and_ls_remote() {
        let line = |s: &str| format!("{:04x}{s}", s.len() + 4);
        let (a, b, t, p) = ("a".repeat(40), "b".repeat(40), "c".repeat(40), "d".repeat(40));
        let data = format!(
            "{}0000{}{}{}{}{}0000",
            line("# service=git-upload-pack\n"),
            line(&format!("{a} HEAD\0multi_ack symref=HEAD:refs/heads/main\n")),
            line(&format!("{a} refs/heads/main\n")),
            line(&format!("{b} refs/heads/dev\n")),
            line(&format!("{t} refs/tags/v1\n")),
            line(&format!("{p} refs/tags/v1^{{}}\n")),
        );
        let refs = refs_of(data.as_bytes());
        assert_eq!(refs.len(), 5);
        assert_eq!(pick(&refs, &GitRef::Head), Some(a.clone()));
        assert_eq!(pick(&refs, &GitRef::Branch("dev".into())), Some(b.clone()));
        assert_eq!(pick(&refs, &GitRef::Tag("v1".into())), Some(p.clone()), "an annotated tag: its commit");
        assert_eq!(pick(&refs, &GitRef::Tag("v2".into())), None);
        let ls = format!("{a}\tHEAD\n{t}\trefs/tags/v1\n");
        let refs = refs_of(ls.as_bytes());
        assert_eq!(pick(&refs, &GitRef::Head), Some(a.clone()));
        assert_eq!(pick(&refs, &GitRef::Tag("v1".into())), Some(t), "a light tag: the commit itself");
    }

    #[test]
    fn a_submodules_address_made_whole() {
        assert_eq!(relative_to("https://github.com/a/b.git", "../c.git"), "https://github.com/a/c.git");
        assert_eq!(relative_to("https://github.com/a/b", "../../x/c"), "https://github.com/x/c");
        assert_eq!(relative_to("https://github.com/a/b.git", "https://gitlab.com/q/r.git"), "https://gitlab.com/q/r.git");
    }

    #[test]
    fn the_lock_keeps_the_commit() {
        let c = "a856562dc26bb1ea060e167983cd22ca6bcac9ec";
        let u = pinned_url("https://github.com/a/b.git", c);
        assert_eq!(u, format!("git+https://github.com/a/b.git#commit={c}"));
        assert_eq!(parse_pinned(&u), Some(("https://github.com/a/b.git", c)));
        assert_eq!(parse_pinned("git+https://github.com/a/b.git#commit=abc"), None);
        let pins = vec![crate::lock::Download { url: u, sha256: "e".repeat(64) }];
        assert_eq!(pinned_commit(&pins, "https://github.com/a/b.git"), Some((c.to_string(), "e".repeat(64))));
        assert_eq!(pinned_commit(&pins, "https://github.com/a/b"), None);
    }

    #[test]
    fn a_failure_that_may_pass_is_tried_again() {
        assert!(may_pass("fetching x with git: fatal: unable to access 'x': Could not resolve host: x"));
        assert!(may_pass("fetching x with git: error: RPC failed; HTTP 502"));
        assert!(!may_pass("fetching x with git: remote: Repository not found."));
        assert!(!may_pass("x is over 4 GB of git history: nami doesn't fetch a git repo that big"));
    }

    /// A real repo, through nixpkgs' or the computer's git: skipped where there's none.
    fn git() -> Option<PathBuf> {
        std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join("git")).find(|g| g.is_file())
    }

    fn commit_in(git: &Path, dir: &Path, file: &str, text: &str) -> String {
        fs::write(dir.join(file), text).unwrap();
        let run = |args: &[&str]| {
            let o = Command::new(git).arg("-C").arg(dir).args(["-c", "user.name=Ada", "-c", "user.email=ada@example.org", "-c", "commit.gpgsign=false"]).args(args).env("HOME", dir).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        run(&["add", "-A"]);
        run(&["commit", "-qm", text]);
        run(&["rev-parse", "HEAD"])
    }

    #[test]
    fn a_commit_is_checked_on_its_branch_and_its_files_read() {
        let Some(git) = git() else {
            eprintln!("no git here: skipped");
            return;
        };
        let tmp = Private::new("vcs-test").unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        assert!(Command::new(&git).args(["init", "-q", "-b", "master"]).arg(&src).status().unwrap().success());
        let one = commit_in(&git, &src, "PKGBUILD", "pkgname=a\n");
        std::os::unix::fs::symlink("/etc/passwd", src.join("link")).unwrap();
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub/x.patch"), "p").unwrap();
        let two = commit_in(&git, &src, "PKGBUILD", "pkgname=b\n");
        // A commit on another branch only: not the repo's own.
        assert!(Command::new(&git).arg("-C").arg(&src).args(["checkout", "-qb", "other"]).status().unwrap().success());
        let other = commit_in(&git, &src, "PKGBUILD", "pkgname=evil\n");
        let url = format!("file://{}", src.display());
        // (A local repo here: git's file protocol, off for anything fetched, is on for the test.)
        let home = tmp.path().join("h");
        fs::create_dir_all(&home).unwrap();
        let clone = |c: Option<&str>| {
            let h = home.join(format!("c{}", c.map(|c| &c[..7]).unwrap_or("tip")));
            fs::create_dir_all(&h).unwrap();
            let mirror = h.join("repo.git");
            let o = git_cmd(&git, Some(&h)).args(["-c", "protocol.file.allow=always", "clone", "--quiet", "--mirror", &url]).arg(&mirror).output().unwrap();
            assert!(o.status.success());
            let full = full_commit(&git, &h, &mirror, c.unwrap_or("refs/heads/master"))?;
            ensure!(reachable(&git, &h, &mirror, &full, "refs/heads/master"), "isn't on its master");
            Ok::<_, anyhow::Error>((h, mirror, full))
        };
        let (h, mirror, tip) = clone(None).unwrap();
        assert_eq!(tip, two);
        assert_eq!(clone(Some(&one[..8])).unwrap().2, one, "an abbreviated commit, made whole");
        assert!(clone(Some(&other)).is_err(), "a commit only another branch has");
        assert!(clone(Some(&"0".repeat(40))).is_err(), "a made-up commit");
        let out = h.join("files");
        export_tree(&git, &h, &mirror, &two, &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("PKGBUILD")).unwrap(), "pkgname=b\n");
        assert_eq!(fs::read_to_string(out.join("sub/x.patch")).unwrap(), "p");
        assert!(out.join("link").symlink_metadata().is_err(), "a link is left out");
        assert_eq!(authors_between(&git, &h, &mirror, &one, &two), (1, vec!["Ada".to_string()]));
    }
}
