//! A Git repository at a commit as a source of a flake, fetched with Git: one with submodules, one
//! whose host makes no archives, and one whose archive leaves files out. The tree is read from
//! Git's objects, never checked out: nothing of the repository's own runs or changes a file.

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{bail, ensure, Context, Result};

use crate::aur::vcs::{git_cmd, relative_to};
use crate::flake_read::word;

/// Of all files of a source together: as much as the evaluator reads.
const MOST: u64 = 1 << 30;
/// Of one file in the folder Git writes to.
const MOST_FILE: u64 = 4 << 30;
const MOST_REPOSITORIES: usize = 500;
/// Submodules of submodules.
const DEEPEST: usize = 10;

enum Node {
    Folder(BTreeMap<Vec<u8>, Node>),
    File { program: bool, bytes: Vec<u8> },
    Link(Vec<u8>),
}

struct Fetching<'a> {
    git: &'a Path,
    tmp: &'a Path,
    repositories: usize,
    bytes: u64,
}

/// The commit's NAR and its time. `at`: a folder to fetch in, emptied after.
pub fn nar(git: &Path, at: &Path, url: &str, rev: &str, submodules: bool) -> Result<(u64, Vec<u8>)> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = at.join(format!(".git-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&tmp).with_context(|| format!("making {}", tmp.display()))?;
    let got = (|| {
        let mut f = Fetching { git, tmp: &tmp, repositories: 0, bytes: 0 };
        let (time, files) = f.commit(url, rev, submodules, 0)?;
        let mut out = Vec::with_capacity(f.bytes as usize + (f.bytes as usize) / 8);
        word(&mut out, b"nix-archive-1");
        write(&mut out, &Node::Folder(files));
        Ok((time, out))
    })();
    let _ = crate::store::remove_tree(&tmp);
    got
}

fn write(out: &mut Vec<u8>, n: &Node) {
    let mut words = |some: &[&[u8]]| some.iter().for_each(|w| word(out, w));
    match n {
        Node::File { program, bytes } => {
            words(&[b"(", b"type", b"regular"]);
            if *program {
                words(&[b"executable", b""]);
            }
            words(&[b"contents", bytes, b")"]);
        }
        Node::Link(to) => words(&[b"(", b"type", b"symlink", b"target", to, b")"]),
        Node::Folder(files) => {
            words(&[b"(", b"type", b"directory"]);
            for (name, n) in files {
                for w in [&b"entry"[..], b"(", b"name", name, b"node"] {
                    word(out, w);
                }
                write(out, n);
                word(out, b")");
            }
            word(out, b")");
        }
    }
}

/// An entry of `git ls-tree -r -t -z`.
struct Entry {
    mode: String,
    id: String,
    path: Vec<u8>,
}

fn entries(said: &[u8]) -> Result<Vec<Entry>> {
    said.split(|b| *b == 0)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let tab = l.iter().position(|b| *b == b'\t').context("Git's list of files can't be read")?;
            let about = std::str::from_utf8(&l[..tab])?;
            let mut about = about.split(' ');
            let (Some(mode), Some(_), Some(id)) = (about.next(), about.next(), about.next()) else { bail!("Git's list of files can't be read") };
            Ok(Entry { mode: mode.into(), id: id.into(), path: l[tab + 1..].to_vec() })
        })
        .collect()
}

/// Puts `n` at `path`, in folders that are there already: Git lists each before what's in it.
fn put(files: &mut BTreeMap<Vec<u8>, Node>, path: &[u8], n: Node) -> Result<()> {
    let mut at = files;
    let mut parts = path.split(|b| *b == b'/').peekable();
    while let Some(p) = parts.next() {
        ensure!(!p.is_empty() && p != b"." && p != b".." && !p.contains(&0), "{:?} isn't a path a repository can have", String::from_utf8_lossy(path));
        if parts.peek().is_none() {
            ensure!(at.insert(p.to_vec(), n).is_none(), "{:?} is in it twice", String::from_utf8_lossy(path));
            return Ok(());
        }
        let Some(Node::Folder(f)) = at.get_mut(p) else { bail!("{:?} is in no folder", String::from_utf8_lossy(path)) };
        at = f;
    }
    bail!("a file without a name")
}

/// `.gitmodules`, by path: `git config -z --get-regexp`'s answer.
fn addresses(said: &[u8]) -> BTreeMap<Vec<u8>, String> {
    let (mut paths, mut urls) = (BTreeMap::new(), BTreeMap::new());
    for l in said.split(|b| *b == 0) {
        let text = String::from_utf8_lossy(l);
        let Some((key, value)) = text.split_once('\n') else { continue };
        let Some(key) = key.strip_prefix("submodule.") else { continue };
        if let Some(n) = key.strip_suffix(".path") {
            paths.insert(n.to_string(), value.trim_end_matches('/').to_string());
        } else if let Some(n) = key.strip_suffix(".url") {
            urls.insert(n.to_string(), value.to_string());
        }
    }
    paths.into_iter().filter_map(|(n, p)| Some((p.into_bytes(), urls.remove(&n)?))).collect()
}

impl Fetching<'_> {
    fn git(&self, repo: &Path) -> std::process::Command {
        use std::os::unix::process::CommandExt;
        let mut c = git_cmd(self.git, Some(self.tmp));
        // HTTPS alone, also where a server sends it on to; one that stops answering is left.
        c.args(["-c", "protocol.allow=never", "-c", "protocol.https.allow=always", "-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=60", "-c", "gc.auto=0", "-c", "maintenance.auto=false", "-c", "credential.helper="]);
        c.arg("-C").arg(repo).stdin(Stdio::null());
        // SAFETY: setrlimit alone, which may be called there.
        unsafe {
            c.pre_exec(|| {
                let l = libc::rlimit { rlim_cur: MOST_FILE as _, rlim_max: MOST_FILE as _ };
                libc::setrlimit(libc::RLIMIT_FSIZE, &l);
                Ok(())
            });
        }
        c
    }

    fn said(&self, repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let o = self.git(repo).args(args).output().with_context(|| format!("running {}", self.git.display()))?;
        ensure!(o.status.success(), "git {}: {}", args[0], String::from_utf8_lossy(&o.stderr).trim());
        Ok(o.stdout)
    }

    /// The commit alone; where a server gives only its branches and tags, all of those.
    fn fetch(&self, repo: &Path, url: &str, rev: &str) -> Result<()> {
        let has = || self.said(repo, &["cat-file", "-e", &format!("{rev}^{{commit}}")]).is_ok();
        let mut why = None;
        for wait in [0, 1, 4] {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            match self.said(repo, &["fetch", "--quiet", "--depth=1", "--no-tags", "--no-write-fetch-head", "--", url, rev]) {
                Ok(_) if has() => return Ok(()),
                Ok(_) => break,
                Err(e) => {
                    let text = format!("{e:#}").to_lowercase();
                    why = Some(e);
                    if ["not found", "401", "403", "404", "terminal prompts", "not our ref", "unadvertised"].iter().any(|w| text.contains(w)) {
                        break;
                    }
                }
            }
        }
        let all = self.said(repo, &["fetch", "--quiet", "--no-write-fetch-head", "--", url, "+refs/heads/*:refs/heads/*", "+refs/tags/*:refs/tags/*"]);
        if has() {
            return Ok(());
        }
        Err(why.or(all.err()).unwrap_or_else(|| anyhow::anyhow!("it has no commit {rev}")))
    }

    fn commit(&mut self, url: &str, rev: &str, submodules: bool, deep: usize) -> Result<(u64, BTreeMap<Vec<u8>, Node>)> {
        let whose = |e: anyhow::Error| e.context(format!("{url} at {}", rev.get(..12).unwrap_or(rev)));
        (|| {
            ensure!(url.starts_with("https://"), "not over HTTPS");
            ensure!(rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()), "{rev:?} isn't a commit");
            ensure!(deep <= DEEPEST, "submodules more than {DEEPEST} deep");
            self.repositories += 1;
            ensure!(self.repositories <= MOST_REPOSITORIES, "over {MOST_REPOSITORIES} submodules");
            let repo = self.tmp.join(self.repositories.to_string());
            std::fs::create_dir(&repo)?;
            self.said(&repo, &["init", "--quiet", "--bare"])?;
            self.fetch(&repo, url, rev)?;
            let time = String::from_utf8_lossy(&self.said(&repo, &["show", "--no-patch", "--no-show-signature", "--format=%ct", rev])?).trim().parse().context("its commit has no time")?;
            let all = entries(&self.said(&repo, &["ls-tree", "-r", "-t", "-z", "--full-tree", rev])?)?;
            let modules = match submodules && all.iter().any(|e| e.path == b".gitmodules") {
                true => addresses(&self.said(&repo, &["config", "--blob", &format!("{rev}:.gitmodules"), "-z", "--get-regexp", r"^submodule\..*\.(path|url)$"]).unwrap_or_default()),
                false => BTreeMap::new(),
            };
            let mut files = BTreeMap::new();
            self.blobs(&repo, &all, &mut files)?;
            let _ = crate::store::remove_tree(&repo);
            for e in all.iter().filter(|e| e.mode == "160000") {
                // (One .gitmodules doesn't name stays an empty folder, as Git leaves it.)
                let Some(theirs) = modules.get(&e.path) else { continue };
                let (_, sub) = self.commit(&relative_to(url, theirs), &e.id, true, deep + 1).with_context(|| format!("its submodule {}", String::from_utf8_lossy(&e.path)))?;
                let mut at = &mut files;
                for p in e.path.split(|b| *b == b'/') {
                    let Some(Node::Folder(f)) = at.get_mut(p) else { bail!("its submodule has no folder") };
                    at = f;
                }
                *at = sub;
            }
            Ok((time, files))
        })()
        .map_err(whose)
    }

    /// Every file of the tree, its contents as Git keeps them.
    fn blobs(&mut self, repo: &Path, all: &[Entry], files: &mut BTreeMap<Vec<u8>, Node>) -> Result<()> {
        let mut child = self.git(repo).args(["cat-file", "--batch"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let mut to = child.stdin.take().unwrap();
        let ask: String = all.iter().filter(|e| e.mode.starts_with("10") || e.mode == "120000").map(|e| format!("{}\n", e.id)).collect();
        let asking = std::thread::spawn(move || to.write_all(ask.as_bytes()));
        let mut from = std::io::BufReader::new(child.stdout.take().unwrap());
        let got = (|| {
            for e in all {
                let n = match e.mode.as_str() {
                    "040000" | "160000" => Node::Folder(BTreeMap::new()),
                    m => {
                        let mut head = String::new();
                        from.read_line(&mut head)?;
                        let size: u64 = head.trim_end().strip_prefix(&format!("{} blob ", e.id)).and_then(|s| s.parse().ok()).with_context(|| format!("Git has no {}", String::from_utf8_lossy(&e.path)))?;
                        self.bytes += size;
                        ensure!(self.bytes <= MOST, "over {} GB of files", MOST >> 30);
                        let mut bytes = vec![0; size as usize];
                        from.read_exact(&mut bytes)?;
                        from.read_exact(&mut [0])?;
                        match m {
                            "120000" => Node::Link(bytes),
                            _ => Node::File { program: m == "100755", bytes },
                        }
                    }
                };
                put(files, &e.path, n)?;
            }
            Ok(())
        })();
        let _ = child.kill();
        let _ = child.wait();
        let _ = asking.join();
        got
    }
}

/// A file that keeps a commit's source.
pub fn key(url: &str, rev: &str, submodules: bool) -> String {
    use sha2::Digest;
    let of: String = sha2::Sha256::digest(url).iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("clone-{of}-{rev}{}", if submodules { "-submodules" } else { "" })
}

/// nixpkgs' git, from the binary cache: its program.
pub fn program(store: &crate::store::Store, index: &crate::index::Index) -> Result<PathBuf> {
    let path = index.get("git")?.outputs.get("out").cloned().flatten().context("git has no out output")?;
    store.realise(std::slice::from_ref(&path))?;
    Ok(store.phys(&path).join("bin/git"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_as_a_nar() {
        let mut files = BTreeMap::new();
        for (path, n) in [
            (&b"a"[..], Node::Folder(BTreeMap::new())),
            (b"a/run", Node::File { program: true, bytes: b"#!/bin/sh\n".to_vec() }),
            (b"a-b", Node::File { program: false, bytes: b"x".to_vec() }),
            (b"link", Node::Link(b"a/run".to_vec())),
        ] {
            put(&mut files, path, n).unwrap();
        }
        assert!(put(&mut files, b"a", Node::Link(b"/".to_vec())).is_err() && put(&mut files, b"b/c", Node::Link(b"/".to_vec())).is_err() && put(&mut files, b"../c", Node::Link(b"/".to_vec())).is_err());
        let mut nar = Vec::new();
        word(&mut nar, b"nix-archive-1");
        write(&mut nar, &Node::Folder(files));
        // The same files on disk make the same NAR.
        let d = std::env::temp_dir().join(format!("nami-flake-git-{}", std::process::id()));
        let _ = crate::store::remove_tree(&d);
        crate::nar::unpack(&mut &*nar, &d).unwrap();
        assert_eq!(std::fs::read_link(d.join("link")).unwrap(), Path::new("a/run"));
        let mut again = Vec::new();
        crate::nar::dump(&d, &mut again).unwrap();
        assert!(again == nar);
        crate::store::remove_tree(&d).unwrap();
    }

    #[test]
    fn what_gitmodules_says() {
        let a = addresses(b"submodule.one.path\nthird/one\0submodule.one.url\n../one.git\0submodule.b.url\nhttps://x/b\0submodule.a.b.path\nc\0submodule.a.b.url\nhttps://x/c\0");
        assert_eq!(a, BTreeMap::from([(b"third/one".to_vec(), "../one.git".to_string()), (b"c".to_vec(), "https://x/c".to_string())]));
        assert_eq!(relative_to("https://github.com/ada/tools", "../one.git"), "https://github.com/ada/one.git");
        let e = entries(b"160000 commit 1234\tthird/one\x00100755 blob ab\ta b\0").unwrap();
        assert_eq!((e[0].mode.as_str(), e[1].id.as_str(), e[1].path.as_slice()), ("160000", "ab", &b"a b"[..]));
        assert_ne!(key("https://a", "1", true), key("https://a", "1", false));
    }
}
