//! Git sources (`git+https://…`, most `-git` packages), pinned to one commit.
//!
//! - The branch, tag or default branch a source follows is looked up once, when the package
//!   is first built (or upgraded): its commit goes into nami.lock, as the address
//!   `<repo>#commit=<commit>` with the sha256 of what was fetched, and every later build
//!   uses that commit. A `#commit=` source is that commit already.
//! - Fetched with git, as makepkg does (the whole repo, its tags too, so `git describe`
//!   works), then checked to have the commit, and kept as one file: a git bundle. The commit
//!   names everything in it, so a bundle fetched again that differs only in how git packed it
//!   is the same source.
//! - In the build, makepkg's checkout: `$srcdir/<name>` at the commit, on a branch `makepkg`.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

use anyhow::{anyhow, bail, ensure, Context, Result};
use sha2::{Digest, Sha256};

use super::srcinfo::GitRef;
use crate::store::{base_name, remove_tree, Store};

/// The address nami.lock keeps a git source's pinned commit under.
pub fn pinned_url(repo: &str, commit: &str) -> String {
    format!("git+{repo}#commit={commit}")
}

/// The commit nami.lock has for `repo`, if it has one.
pub fn pinned_commit(pins: &[crate::lock::Download], repo: &str) -> Option<(String, String)> {
    let prefix = format!("git+{repo}#commit=");
    pins.iter().find_map(|d| d.url.strip_prefix(&prefix).filter(|c| is_full_commit(c)).map(|c| (c.to_string(), d.sha256.clone())))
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
    let mut tries = 0;
    let answer = loop {
        match store.http().get(&url).set("User-Agent", "git/2.47.0").timeout(std::time::Duration::from_secs(30)).call() {
            Err(crate::net::Error::Transport(_)) if tries < 2 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_secs(2 * tries));
            }
            r => break r.map_err(|e| anyhow!("asking {repo} for its branches and tags: {e}"))?,
        }
    };
    answer.into_reader().take(32 << 20).read_to_end(&mut data)?;
    let refs = refs_of(&data);
    ensure!(!refs.is_empty(), "{repo} didn't answer as a git repo");
    Ok(refs)
}

/// What `r` is at in `repo` now: a full commit.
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
        // A short commit: one of the refs', else it's looked up in the repo once fetched.
        if let Some((c, _)) = refs.iter().find(|(c, _)| c.starts_with(short.as_str())) {
            return Ok(c.clone());
        }
        bail!("{repo}: the commit {short} is abbreviated, and no branch or tag is at it: nami needs the whole commit to pin it");
    }
    pick(&refs, r).with_context(|| match r {
        GitRef::Branch(b) => format!("{repo} has no branch {b}"),
        GitRef::Tag(t) => format!("{repo} has no tag {t}"),
        _ => format!("{repo} has no default branch"),
    })
}

fn git_cmd(git: &Path, home: Option<&Path>) -> Command {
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
pub fn fetch(store: &Store, git: &Path, repo: &str, commit: &str, name: &str, want: Option<&str>) -> Result<String> {
    ensure!(is_full_commit(commit), "{commit:?} isn't a whole commit");
    let url = pinned_url(repo, commit);
    let file = format!("{}-{}.bundle", super::store_name(name), &commit[..12]);
    let cache = store.cache_dir().join("sources");
    fs::create_dir_all(&cache)?;
    // Fetched before, by this commit: whatever its bytes, it has this commit.
    let by_commit = cache.join(format!("git-{commit}-{}", super::store_name(name)));
    if let Ok(path) = fs::read_to_string(&by_commit)
        && store.is_valid(base_name(path.trim()))
    {
        let sha = crate::aur::hex(&Sha256::digest(fs::read(store.phys(path.trim()))?));
        crate::keep::note_fetched(&url, &sha);
        return Ok(path.trim().to_string());
    }
    let tmp = cache.join(format!(".git-{}-{}", std::process::id(), &commit[..12]));
    if tmp.symlink_metadata().is_ok() {
        remove_tree(&tmp)?;
    }
    fs::create_dir_all(&tmp)?;
    let result = (|| -> Result<String> {
        let bundle = tmp.join(&file);
        let from_keep = want.is_some_and(|w| crate::keep::take_kept(w, &bundle).is_some());
        if from_keep {
            crate::say!("{file}, from your keep");
        } else {
            crate::say!("fetching {repo} with git, for commit {}", &commit[..12]);
            let mirror = tmp.join("repo.git");
            clone_capped(git, &tmp, repo, &mirror)?;
            if !has_commit(git, &tmp, &mirror, commit) {
                // A commit no branch or tag has any more (a branch pushed over): asked for by itself.
                let _ = git_cmd(git, Some(&tmp)).arg("-C").arg(&mirror).args(["fetch", "--quiet", "origin", commit]).output();
                let _ = git_cmd(git, Some(&tmp)).arg("-C").arg(&mirror).args(["update-ref", &format!("refs/nami/{commit}"), commit]).output();
            }
            let out = git_cmd(git, Some(&tmp)).arg("-C").arg(&mirror).args(["bundle", "create", "--quiet"]).arg(&bundle).arg("--all").output()?;
            ensure!(out.status.success(), "packing {repo}: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        // The commit is what's pinned: a bundle without it is no source of this. (A bundle is
        // read as a local file: git's file protocol, off for anything fetched, is on for it.)
        let check = tmp.join("check.git");
        let out = git_cmd(git, Some(&tmp)).args(["-c", "protocol.file.allow=always", "clone", "--quiet", "--bare"]).arg(&bundle).arg(&check).output()?;
        ensure!(out.status.success() && has_commit(git, &tmp, &check, commit), "{repo} has no commit {commit}: nami.lock pins one the repo doesn't have (a branch pushed over?)");
        let sha = crate::aur::hex(&Sha256::digest(fs::read(&bundle)?));
        crate::keep::keep_file(&bundle, &sha, &url, "source", &file);
        crate::keep::note_fetched(&url, &sha);
        let path = store.add_path(&bundle, &file)?;
        fs::write(&by_commit, &path)?;
        Ok(path)
    })();
    let _ = remove_tree(&tmp);
    result
}

/// The files `want` picks in a bundle's commit (paths in the repo), with their contents.
pub fn files_at(git: &Path, bundle: &Path, commit: &str, want: &dyn Fn(&str) -> bool) -> Result<Vec<(String, Vec<u8>)>> {
    let tmp = std::env::temp_dir().join(format!("nami-aur-files-{}-{}", std::process::id(), &commit[..12]));
    let _ = remove_tree(&tmp);
    fs::create_dir_all(&tmp)?;
    let result = (|| -> Result<Vec<(String, Vec<u8>)>> {
        let repo = tmp.join("r.git");
        let out = git_cmd(git, Some(&tmp)).args(["-c", "protocol.file.allow=always", "clone", "--quiet", "--bare"]).arg(bundle).arg(&repo).output()?;
        ensure!(out.status.success(), "reading {}: {}", bundle.display(), String::from_utf8_lossy(&out.stderr).trim());
        let out = git_cmd(git, Some(&tmp)).arg("-C").arg(&repo).args(["ls-tree", "-r", "-z", "--name-only", commit]).output()?;
        ensure!(out.status.success(), "listing {commit}: {}", String::from_utf8_lossy(&out.stderr).trim());
        let mut files = Vec::new();
        for path in out.stdout.split(|b| *b == 0).filter_map(|p| std::str::from_utf8(p).ok()).filter(|p| !p.is_empty() && want(p)) {
            let o = git_cmd(git, Some(&tmp)).arg("-C").arg(&repo).args(["cat-file", "blob", &format!("{commit}:{path}")]).output()?;
            if o.status.success() && o.stdout.len() < 64 << 20 {
                files.push((path.to_string(), o.stdout));
            }
        }
        Ok(files)
    })();
    let _ = remove_tree(&tmp);
    result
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
    let tmp = std::env::temp_dir().join(format!("nami-aur-sub-{}-{}", std::process::id(), &commit[..12]));
    let _ = remove_tree(&tmp);
    fs::create_dir_all(&tmp)?;
    let result = (|| -> Result<Vec<Submodule>> {
        let bare = tmp.join("r.git");
        let out = git_cmd(git, Some(&tmp)).args(["-c", "protocol.file.allow=always", "clone", "--quiet", "--bare"]).arg(bundle).arg(&bare).output()?;
        ensure!(out.status.success(), "reading {}: {}", bundle.display(), String::from_utf8_lossy(&out.stderr).trim());
        let o = git_cmd(git, Some(&tmp)).arg("-C").arg(&bare).args(["cat-file", "blob", &format!("{commit}:.gitmodules")]).output()?;
        if !o.status.success() {
            return Ok(Vec::new());
        }
        let modules = tmp.join("gitmodules");
        fs::write(&modules, &o.stdout)?;
        let o = git_cmd(git, Some(&tmp)).arg("config").arg("--file").arg(&modules).args(["--get-regexp", r"^submodule\..*\.(path|url)$"]).output()?;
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
            let o = git_cmd(git, Some(&tmp)).arg("-C").arg(&bare).args(["ls-tree", commit, "--", &path]).output()?;
            // `160000 commit <sha>\t<path>`: the commit it's pinned to.
            let text = String::from_utf8_lossy(&o.stdout);
            let Some(sha) = text.split_whitespace().nth(2).filter(|_| text.split_whitespace().nth(1) == Some("commit")) else { continue };
            out.push(Submodule { url: relative_to(repo, &url), commit: sha.to_string() });
        }
        Ok(out)
    })();
    let _ = remove_tree(&tmp);
    result
}

/// A submodule's address made whole, as git makes a relative one (`../other.git`) from the
/// repo's own.
fn relative_to(repo: &str, url: &str) -> String {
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

/// `git clone --mirror`, stopped once the repo passes MAX_REPO.
fn clone_capped(git: &Path, home: &Path, repo: &str, mirror: &Path) -> Result<()> {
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
        std::thread::sleep(std::time::Duration::from_secs(2));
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
        let pins = vec![crate::lock::Download { url: u, sha256: "e".repeat(64) }];
        assert_eq!(pinned_commit(&pins, "https://github.com/a/b.git"), Some((c.to_string(), "e".repeat(64))));
        assert_eq!(pinned_commit(&pins, "https://github.com/a/b"), None);
    }
}
