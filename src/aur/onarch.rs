//! An AUR package nixpkgs' libraries didn't build, built with makepkg on Arch Linux, with
//! Arch's libraries: the fallback for a package the nixpkgs build doesn't cover.
//!
//! - Arch Linux at one date of its archive (archive.archlinux.org): its bootstrap system (its
//!   signature checked against the Arch Linux keyring), and the packages pacman picks from the
//!   repos of that date. nami.lock keeps the date, and each package's address and sha256.
//! - pacman, in a user namespace of nami's (bwrap), installs base-devel and the package's
//!   depends and makedepends as on Arch (a dependency from the AUR is built the same way
//!   first). makepkg fetches the sources (each checked against the PKGBUILD's sums, and its
//!   sha256 kept in nami.lock), then builds with no network.
//! - What gets installed: the package's files and the libraries of its Arch dependencies,
//!   with its programs set to Arch's loader and those libraries. They never mix with nixpkgs'
//!   or the computer's.
//! - keep: keeps the bootstrap, the Arch packages and the built package, so `apply --locked`
//!   lays it out again from them, offline.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, ensure, Context, Result};

use super::srcinfo::{self, Package, SourceKind};
use super::{arch, make, store_name, Aur, Made, Repo};
use crate::store::remove_tree;

const ARCHIVE: &str = "https://archive.archlinux.org";
/// nami.lock's record of the date: `https://archive.archlinux.org/repos/2026/12/09/`.
fn date_url(date: &str) -> String {
    format!("{ARCHIVE}/repos/{date}/")
}

/// The archive's date nami.lock has for this package (`2026/12/09`), if it was built on Arch.
pub fn pinned(pins: &[crate::lock::Download]) -> Option<String> {
    pins.iter().find_map(|d| d.url.strip_prefix(&format!("{ARCHIVE}/repos/")).and_then(|r| r.strip_suffix('/')).filter(|r| is_date(r)).map(String::from))
}

fn is_date(d: &str) -> bool {
    let p: Vec<&str> = d.split('/').collect();
    p.len() == 3 && p[0].len() == 4 && p[1].len() == 2 && p[2].len() == 2 && p.iter().all(|x| x.bytes().all(|b| b.is_ascii_digit()))
}

/// Yesterday (UTC), as the archive names its days: the newest day it has whole.
fn yesterday() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    crate::openpgp::date(now.saturating_sub(86400)).replace('-', "/")
}

/// An error's gist, in one line: what's said as the reason nixpkgs' build failed.
pub fn short_reason(e: &anyhow::Error) -> String {
    let text = format!("{e:#}").replace("; nothing was installed", "").replace("nothing was installed: ", "");
    let mut parts: Vec<&str> = text.split("; ").filter(|p| !p.starts_with("full log:") && !p.contains("nothing was installed") && !p.trim().is_empty()).collect();
    if parts.is_empty() {
        parts.push(&text);
    }
    let s = parts.join("; ").replace('\n', " ");
    let s = s.split(" full log:").next().unwrap_or(&s).trim().to_string();
    clip(&s, 220)
}

/// At most `n` characters. A longer text ends at its last whole clause (before a `. `, `; `,
/// `, ` or `: ` outside brackets and quotes, in the second half), else at its last whole word
/// outside them, else at its last whole word, with "…". (tests/lib/aur-classify.py's clip.)
pub fn clip(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= n {
        return s.to_string();
    }
    let head = &chars[..n - 1];
    let (mut depth, mut clauses, mut words) = (0usize, Vec::new(), Vec::new());
    for (i, &c) in head.iter().enumerate() {
        if c == ' ' && depth == 0 {
            words.push(i);
            if i > n / 2 && ".;,:".contains(head[i - 1]) {
                clauses.push(i - 1);
            }
        }
        if "([{<‘".contains(c) {
            depth += 1;
        } else if ")]}>’".contains(c) {
            depth = depth.saturating_sub(1);
        }
    }
    if let Some(&at) = clauses.last() {
        return head[..at].iter().collect();
    }
    let at = match words.last() {
        Some(&w) if w >= n / 3 => w,
        _ => head.iter().rposition(|&c| c == ' ').unwrap_or(0),
    };
    let cut: String = if at >= n / 3 { head[..at].iter().collect() } else { head.iter().collect() };
    cut.trim_end_matches(['.', ';', ',', ':', ' ']).to_string() + "…"
}

/// A file name of Arch's (`glib2-2.90.2-1-x86_64.pkg.tar.zst`): its package's name.
pub fn package_of(file: &str) -> Option<&str> {
    let stem = file.strip_suffix(".pkg.tar.zst").or_else(|| file.strip_suffix(".pkg.tar.xz"))?;
    let mut it = stem.rsplitn(4, '-');
    let (_arch, _rel, _ver, name) = (it.next()?, it.next()?, it.next()?, it.next()?);
    srcinfo::valid_name(name).then_some(name)
}

/// The programs it runs here: bwrap and bsdtar, nixpkgs'.
struct Tools {
    bwrap: PathBuf,
    bsdtar: PathBuf,
}

/// A user namespace over an Arch root: `root` as /, the work folder at /w.
fn sandbox(t: &Tools, root: &Path, work: &Path, uid: u32, network: bool) -> Command {
    let mut c = Command::new(&t.bwrap);
    if network {
        c.args(["--unshare-user", "--unshare-pid", "--unshare-ipc", "--unshare-uts"]);
    } else {
        c.arg("--unshare-all");
    }
    c.args(["--die-with-parent", "--uid", &uid.to_string(), "--gid", &uid.to_string()]);
    if uid == 0 {
        c.arg("--bind").arg(root).arg("/");
    } else {
        c.arg("--ro-bind").arg(root).arg("/");
    }
    if network {
        // (After the root: a mount over it.)
        c.arg("--ro-bind-try").arg("/etc/resolv.conf").arg("/etc/resolv.conf");
    }
    c.arg("--bind").arg(work).arg("/w");
    c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    c.env_clear().env("PATH", "/usr/bin").env("LANG", "C").env("HOME", if uid == 0 { "/root" } else { "/tmp" });
    c
}

/// What makepkg's or pacman's output says went wrong: the step makepkg names, with the line
/// before its own messages (the compiler's, go's, cargo's).
fn why_failed(tail: &str) -> String {
    let lines: Vec<&str> = tail.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if let Some(at) = lines.iter().position(|l| l.starts_with("==> ERROR: A failure occurred in ")) {
        let step = lines[at].trim_start_matches("==> ERROR: A failure occurred in ").trim_end_matches('.');
        let before = lines[..at].iter().rev().find(|l| !l.starts_with("==>") && !l.starts_with("->") && !l.contains("Waiting for unfinished jobs"));
        return match before {
            Some(b) => format!("its {step} failed: {b}"),
            None => format!("its {step} failed"),
        };
    }
    lines.iter().rev().find(|l| l.starts_with("error:") || l.starts_with("==> ERROR:")).or(lines.last()).map(|l| l.to_string()).unwrap_or_else(|| "no output".into())
}

fn run(mut c: Command, what: &str) -> Result<String> {
    let out = c.output().with_context(|| format!("running {what}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty() && !l.contains("LC_") && !l.contains("perl: warning") && !l.contains("locale")).collect();
        let tail = tail[tail.len().saturating_sub(12)..].join("\n");
        for l in tail.lines() {
            crate::say!("  | {l}");
        }
        bail!("{what} failed: {}", why_failed(&tail));
    }
    Ok(text)
}

/// An Arch system of one day, made: its bootstrap unpacked at `work/root`, pacman pointed at
/// that day's repos (multilib too), makepkg as Arch's with no debug package.
struct Root {
    work: PathBuf,
    root: PathBuf,
    date: String,
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = remove_tree(&self.work);
    }
}

impl Aur<'_> {
    fn arch_tools(&self) -> Result<Tools> {
        let out = |attr: &str, bin: &str| -> Result<PathBuf> {
            let pkg = self.index.get(attr)?;
            let path = ["bin", "out"].into_iter().find_map(|o| pkg.outputs.get(o).cloned().flatten()).with_context(|| format!("{attr} has no output"))?;
            self.store.realise(std::slice::from_ref(&path))?;
            Ok(self.store.phys(&path).join("bin").join(bin))
        };
        Ok(Tools { bwrap: out("bubblewrap", "bwrap")?, bsdtar: out("libarchive", "bsdtar")? })
    }

    fn arch_root(&mut self, t: &Tools, date: &str, name: &str) -> Result<Root> {
        let work = self.store.cache_dir().join(format!(".aur-arch-{}-{}", std::process::id(), store_name(name)));
        if work.symlink_metadata().is_ok() {
            remove_tree(&work)?;
        }
        fs::create_dir_all(&work)?;
        let r = Root { root: work.join("root.x86_64"), work, date: date.to_string() };
        // The bootstrap of the month: Arch's release of its first day.
        let (y, m) = (&date[..4], &date[5..7]);
        let url = format!("{ARCHIVE}/iso/{y}.{m}.01/archlinux-bootstrap-x86_64.tar.zst");
        let want = self.pin_of(&url);
        let want_bytes = want.as_deref().map(|h| -> Result<[u8; 32]> {
            let mut o = [0u8; 32];
            for (i, b) in o.iter_mut().enumerate() {
                *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)?;
            }
            Ok(o)
        }).transpose()?;
        let path = match crate::build::fetch_url(self.store, &url, "archlinux-bootstrap-x86_64.tar.zst", want_bytes.as_ref())? {
            crate::build::Fetched::Ok { path, .. } => path,
            crate::build::Fetched::Mismatch { got } => bail!("{url} isn't the file nami.lock has (sha256 {}): it wasn't used", super::hex(&got)),
        };
        let file = self.store.phys(&path);
        if want.is_none() {
            let sig_url = format!("{url}.sig");
            let mut sig = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(self.store.http().get(&sig_url).call().map_err(|e| anyhow!("fetching {sig_url}: {e}"))?.into_reader(), 1 << 16), &mut sig)?;
            let keys = self.keyring()?;
            let by = crate::openpgp::verify_detached(&keys, &fs::read(&file)?, &sig).map_err(|e| anyhow!("Arch's bootstrap of {y}-{m}: its signature isn't good: {e:#}"))?;
            crate::say!("Arch Linux's bootstrap of {y}-{m}-01: signed by {by}, from the Arch Linux keyring");
        }
        let mut c = Command::new(&t.bsdtar);
        c.arg("-xf").arg(&file).arg("-C").arg(&r.work);
        run(c, "unpacking Arch's bootstrap")?;
        ensure!(r.root.join("usr/bin/pacman").exists(), "Arch's bootstrap has no pacman");
        let etc = r.root.join("etc");
        // The computer's resolv.conf goes over this one in the namespace: a plain file to bind to
        // (the bootstrap's is a link into systemd-resolved's, which isn't there).
        let _ = fs::remove_file(etc.join("resolv.conf"));
        fs::write(etc.join("resolv.conf"), "")?;
        // Names by DNS, as resolv.conf says: no systemd-resolved here to ask.
        let ns = fs::read_to_string(etc.join("nsswitch.conf")).unwrap_or_default();
        let ns: Vec<String> = ns.lines().map(|l| if l.starts_with("hosts:") { "hosts: files dns".to_string() } else { l.to_string() }).collect();
        fs::write(etc.join("nsswitch.conf"), ns.join("\n") + "\n")?;
        fs::write(etc.join("pacman.d/mirrorlist"), format!("Server = {ARCHIVE}/repos/{date}/$repo/os/$arch\n"))?;
        let conf = fs::read_to_string(etc.join("pacman.conf"))?;
        let mut conf: String = conf
            .lines()
            .map(|l| if l.starts_with("CheckSpace") { "#CheckSpace" } else { l })
            .collect::<Vec<_>>()
            .join("\n")
            .replace("[options]", "[options]\nDisableSandbox\nNoProgressBar");
        if !conf.contains("\n[multilib]") {
            conf += "\n[multilib]\nInclude = /etc/pacman.d/mirrorlist\n";
        }
        fs::write(etc.join("pacman.conf"), conf)?;
        let jobs = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let mk = fs::read_to_string(etc.join("makepkg.conf"))?;
        fs::write(etc.join("makepkg.conf"), format!("{mk}\nOPTIONS+=(!debug)\nMAKEFLAGS=\"-j{jobs}\"\nPKGEXT='.pkg.tar.zst'\n"))?;
        Ok(r)
    }

    /// pacman's keyring, from the bootstrap's archlinux-keyring (gpg's agent stopped after,
    /// so the namespace ends).
    fn arch_keys(&self, t: &Tools, r: &Root) -> Result<()> {
        let mut c = sandbox(t, &r.root, &r.work, 0, false);
        c.args(["/usr/bin/bash", "-c", "pacman-key --init && pacman-key --populate archlinux; s=$?; gpgconf --homedir /etc/pacman.d/gnupg --kill all; exit $s"]);
        run(c, "setting up pacman's keyring").map(|_| ())
    }

    /// The Arch packages for `names` installed in the root, as pacman picks them on that day
    /// (or exactly nami.lock's, offline). AUR ones (`local`: built files) go in with them.
    fn arch_install(&mut self, t: &Tools, r: &Root, names: &[String], local: &[PathBuf], what: &str) -> Result<usize> {
        // pacman's cache is nami's, shared by every build (each file is checked by pacman, and
        // by its sha256 where nami.lock has one).
        let cache = self.store.cache_dir().join("arch-packages");
        fs::create_dir_all(&cache)?;
        let with_cache = |c: &mut Command| {
            c.arg("--bind").arg(&cache).arg("/var/cache/pacman/pkg");
        };
        let pinned: Vec<crate::lock::Download> = arch::pinned(&self.pins).into_values().collect();
        let replay = pinned_date_matches(&self.pins, &r.date);
        let names_used: Vec<String> = if replay {
            let mut used = Vec::new();
            for d in &pinned {
                let (_, file) = arch::parse_url(&d.url).context("an Arch package's address")?;
                let dest = cache.join(file);
                let here = dest.is_file() && crate::keep::sha256_file(&dest).is_ok_and(|s| s == d.sha256);
                if !here && crate::keep::take_kept(&d.sha256, &dest).is_none() {
                    let f = arch::fetch(self.store, &d.url, Some(&d.sha256), &mut || self.keyring())?;
                    fs::copy(self.store.phys(&f.store_path), &dest)?;
                }
                used.push(file.to_string());
            }
            used
        } else {
            let mut c = sandbox(t, &r.root, &r.work, 0, true);
            with_cache(&mut c);
            c.args(["/usr/bin/pacman", "-Syuw", "--noconfirm", "--needed", "base-devel"]).args(names);
            run(c, "pacman, fetching Arch's packages")?;
            // The files pacman picked: what's installed below, and what nami.lock keeps.
            let mut c = sandbox(t, &r.root, &r.work, 0, false);
            with_cache(&mut c);
            c.args(["/usr/bin/pacman", "-Sup", "--print-format", "%f", "--needed", "base-devel"]).args(names);
            run(c, "pacman, listing Arch's packages")?.lines().map(|l| l.trim().to_string()).filter(|l| package_of(l).is_some()).collect()
        };
        let files: Vec<PathBuf> = names_used.iter().map(|f| cache.join(f)).collect();
        // Each one recorded and kept by its archive address: the exact version, for good.
        let mut listed = String::new();
        for f in &files {
            let file = f.file_name().unwrap().to_string_lossy().into_owned();
            let Some(name) = package_of(&file) else { continue };
            let sha = crate::keep::sha256_file(f)?;
            let url = arch::url(name, &file);
            if let Some(d) = pinned.iter().find(|d| d.url == url) {
                ensure!(d.sha256 == sha, "{url} isn't the file nami.lock has: it wasn't used");
            }
            crate::keep::keep_file(f, &sha, &url, "source", &file);
            crate::keep::note_fetched(&url, &sha);
            listed += &format!("{file} {sha}\n");
        }
        use sha2::Digest;
        crate::keep::note_fetched(&date_url(&r.date), &super::hex(&sha2::Sha256::digest(listed.as_bytes())));
        let mut c = sandbox(t, &r.root, &r.work, 0, false);
        with_cache(&mut c);
        c.args(["/usr/bin/pacman", "-U", "--noconfirm", "--needed", "--overwrite", "*"]).args(files.iter().map(|f| Path::new("/var/cache/pacman/pkg").join(f.file_name().unwrap())));
        for (i, l) in local.iter().enumerate() {
            let at = r.work.join(format!("aur-dep-{i}-{}", l.file_name().unwrap().to_string_lossy()));
            fs::copy(l, &at)?;
            c.arg(Path::new("/w").join(at.file_name().unwrap()));
        }
        run(c, "pacman, installing Arch's packages")?;
        crate::say!("{what}: {} of Arch's packages from its archive of {}", files.len(), r.date.replace('/', "-"));
        Ok(files.len())
    }

    /// `pkg` built with makepkg in the root: the .pkg.tar.zst, in the work folder.
    fn arch_makepkg(&mut self, t: &Tools, r: &Root, repo: &Repo, pkg: &Package, what: &str) -> Result<PathBuf> {
        let (pkgdir, src, out) = (r.work.join("pkg"), r.work.join("src"), r.work.join("out"));
        for d in [&pkgdir, &src, &out] {
            fs::create_dir_all(d)?;
        }
        copy_dir(&repo.dir, &pkgdir)?;
        // Sources nami.lock has, from your keep: then makepkg needn't fetch them.
        for s in &pkg.sources {
            if s.kind == SourceKind::Download
                && let Some(want) = self.pin_of(&s.location)
            {
                let _ = crate::keep::take_kept(&want, &src.join(&s.name));
            }
        }
        let env = |c: &mut Command| {
            // (fakeroot keeps owners to itself: one user in this namespace, no other to chown to.)
            c.env("SRCDEST", "/w/src").env("PKGDEST", "/w/out").env("BUILDDIR", "/w/build").env("FAKEROOTDONTTRYCHOWN", "1");
        };
        // Its sources, with the network: each checked against the PKGBUILD's sums by makepkg.
        let mut c = sandbox(t, &r.root, &r.work, 1000, true);
        env(&mut c);
        // Then its prepare(), still with the network, as on Arch: many fetch what they build
        // with there (go mod download, cargo fetch).
        c.args(["--chdir", "/w/pkg", "/usr/bin/makepkg", "--nobuild", "--nodeps", "--skippgpcheck", "--noconfirm"]);
        run(c, "makepkg, fetching its sources and running its prepare()")?;
        for s in &pkg.sources {
            if s.kind != SourceKind::Download {
                continue;
            }
            let f = src.join(&s.name);
            if !f.is_file() {
                continue;
            }
            let sha = crate::keep::sha256_file(&f)?;
            if let Some(want) = self.pin_of(&s.location) {
                ensure!(want == sha, "{} changed since nami.lock recorded it: its sha256 is {sha}, the lock says {want}", s.location);
            }
            crate::keep::keep_file(&f, &sha, &s.location, "source", &s.name);
            crate::keep::note_fetched(&s.location, &sha);
        }
        // The build and package(): no network.
        let mut c = sandbox(t, &r.root, &r.work, 1000, false);
        env(&mut c);
        c.args(["--chdir", "/w/pkg", "/usr/bin/makepkg", "--noextract", "--nodeps", "--noconfirm", "--nocheck", "--skippgpcheck", "--holdver"]);
        crate::say!("{what}: makepkg, on Arch Linux of {}", r.date.replace('/', "-"));
        run(c, "makepkg")?;
        let built = fs::read_dir(&out)?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().and_then(|n| n.to_str()).and_then(package_of) == Some(pkg.pkgname.as_str()))
            .with_context(|| format!("makepkg made no package called {}", pkg.pkgname))?;
        Ok(built)
    }

    /// An AUR dependency built on Arch the same way, for pacman: its package file.
    fn arch_aur_dep(&mut self, name: &str, date: &str, depth: usize) -> Result<PathBuf> {
        ensure!(depth < 6, "AUR packages needing AUR packages too deep for Arch's build");
        let p = match super::info(self.store, &[name])?.into_iter().next() {
            Some(i) => i.name,
            None => super::provider(self.store, name)?.map(|i| i.name).with_context(|| format!("needs {name}, which neither Arch's packages nor the AUR have"))?,
        };
        crate::say!("aur:{p}: building it on Arch Linux first, for its dependent");
        let repo = self.repo_for(&p, None)?;
        let pkg = repo.info.package(&p)?;
        let (t, root, _) = self.arch_ready(&repo, &pkg, date, depth)?;
        let built = self.arch_makepkg(&t, &root, &repo, &pkg, &format!("aur:{p}"))?;
        let keep_at = self.store.cache_dir().join(format!(".aur-arch-dep-{}-{}", std::process::id(), built.file_name().unwrap().to_string_lossy()));
        fs::copy(&built, &keep_at)?;
        Ok(keep_at)
    }

    /// A root with everything `pkg` builds with: Arch's packages, and its AUR ones built first.
    fn arch_ready(&mut self, repo: &Repo, pkg: &Package, date: &str, depth: usize) -> Result<(Tools, Root, usize)> {
        let t = self.arch_tools()?;
        let wanted: Vec<String> = pkg.build_depends.iter().chain(&pkg.makedepends).cloned().collect();
        let mut names = Vec::new();
        let mut local = Vec::new();
        let db = arch::sync_db(self.store);
        for d in wanted {
            let n = srcinfo::dep_name(&d).to_string();
            // A library by its file (libfoo.so=1-64) is Arch's when a package of Arch's provides it.
            let key = srcinfo::soname_of(&d).filter(|_| n.contains(".so")).unwrap_or_else(|| n.clone());
            // (libgcc_s.so without a version is any libgcc_s.so.N Arch has.)
            let in_arch = db.is_none_or(|db| db.packages.contains_key(&n) || db.provided.contains_key(&key) || db.provided.contains_key(&n) || (n.ends_with(".so") && db.provided.keys().any(|k| k.starts_with(&format!("{n}.")))));
            if in_arch {
                names.push(n);
            } else {
                local.push(self.arch_aur_dep(&n, date, depth + 1)?);
            }
        }
        let root = self.arch_root(&t, date, &pkg.pkgname)?;
        self.arch_keys(&t, &root)?;
        let n = self.arch_install(&t, &root, &names, &local, &format!("aur:{}", pkg.pkgname))?;
        for l in &local {
            let _ = fs::remove_file(l);
        }
        let _ = repo;
        Ok((t, root, n))
    }

    /// `pkg` built with makepkg on Arch Linux, laid out with the libraries of its Arch
    /// dependencies. `why`: what nixpkgs' build ran into, said with it.
    pub(super) fn make_on_arch(&mut self, repo: &Repo, pkg: &Package, pkgname: &str, what: &str, why: Option<&str>) -> Result<Made> {
        let date = pinned(&self.pins).unwrap_or_else(yesterday);
        let (_t, root, _) = self.arch_ready(repo, pkg, &date, 0)?;
        // The built package nami.lock has, from your keep; else makepkg.
        let kept_url = format!("aur-built-on-arch:{pkgname}");
        let built = match self.pin_of(&kept_url) {
            Some(sha) if crate::keep::take_kept(&sha, &root.work.join("kept.pkg.tar.zst")).is_some() => root.work.join("kept.pkg.tar.zst"),
            _ => {
                let t = self.arch_tools()?;
                self.arch_makepkg(&t, &root, repo, pkg, what)?
            }
        };
        let sha = crate::keep::sha256_file(&built)?;
        crate::keep::keep_file(&built, &sha, &kept_url, "built", &format!("{pkgname}.pkg.tar.zst"));
        crate::keep::note_fetched(&kept_url, &sha);

        // Its files, and the libraries (with their folders: plugins, modules) of the Arch
        // packages it depends on, all the way down: what it runs with.
        let data = fs::read(&built)?;
        let file = built.file_name().unwrap().to_string_lossy().into_owned();
        let file = if file == "kept.pkg.tar.zst" { format!("{pkgname}-0-0-x86_64.pkg.tar.zst") } else { file };
        let info = arch::parse_pkginfo(&String::from_utf8_lossy(&arch::file_in(&file, &data, ".PKGINFO")?.unwrap_or_default()));
        let local = LocalDb::read(&root.root.join("var/lib/pacman/local"))?;
        // (glibc too: its loader runs every program, and PKGBUILDs take it as there.)
        let roots: Vec<String> = info.depends.iter().cloned().chain(["glibc".to_string()]).collect();
        let closure = local.closure(&roots);
        let stage = root.work.join("stage");
        let unpacked = arch::tar_reader(&file, &data).and_then(|r| crate::deb::unpack_parts(vec![crate::deb::Part::Tar(r, false)], &stage)).context("unpacking what makepkg made")?;
        let _ = unpacked;
        let libdir = stage.join("arch/lib");
        fs::create_dir_all(&libdir)?;
        let mut copied = 0usize;
        for p in &closure {
            for f in local.files.get(p).into_iter().flatten() {
                let Some(rel) = f.strip_prefix("usr/lib/") else { continue };
                if rel.is_empty() || rel.ends_with(".a") || rel.starts_with("pkgconfig/") || rel.starts_with("cmake/") || rel.contains("/include/") {
                    continue;
                }
                let from = root.root.join(f);
                let to = libdir.join(rel);
                let meta = match from.symlink_metadata() {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                if meta.is_dir() {
                    fs::create_dir_all(&to)?;
                } else {
                    fs::create_dir_all(to.parent().unwrap())?;
                    if meta.file_type().is_symlink() {
                        let target = fs::read_link(&from)?;
                        let target = target.to_string_lossy().replace("/usr/lib/", "");
                        let _ = std::os::unix::fs::symlink(target, &to);
                    } else {
                        // (One only root may read, as a setuid helper's, isn't a library: left out.)
                        if fs::copy(&from, &to).is_err() {
                            continue;
                        }
                        copied += 1;
                    }
                }
            }
        }
        ensure!(libdir.join("ld-linux-x86-64.so.2").exists(), "Arch's glibc isn't among its dependencies' files");
        let _ = copied;
        let version = store_name(&info.version.replace(':', "_"));
        let src = self.store.add_path(&stage, &format!("{}-{version}-arch-files", store_name(pkgname))).context("adding its files to the store")?;
        let built = make::arch_layout(self.builder, self.index, &store_name(pkgname), &version, &src)?;
        let out = built.install_paths().into_iter().next().context("the build gave nothing")?;
        let bytes = dir_size(&self.store.phys(&out));
        // (Why nixpkgs' didn't is said before the build on Arch Linux starts.)
        let _ = why;
        crate::say!(
            "{what}: built with makepkg on Arch Linux (archive of {}), with {} of Arch's packages as its libraries: {} MB",
            root.date.replace('/', "-"),
            closure.len(),
            bytes.div_ceil(1 << 20)
        );
        Ok(Made { path: out, commit: repo.commit.clone(), name: format!("{}-{version}", store_name(pkgname)), with: Vec::new() })
    }
}

/// Whether nami.lock's Arch packages are for this day's build (then they're installed as they are).
fn pinned_date_matches(pins: &[crate::lock::Download], date: &str) -> bool {
    pinned(pins).as_deref() == Some(date)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    for e in fs::read_dir(from)?.flatten() {
        let (s, d) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            fs::create_dir_all(&d)?;
            copy_dir(&s, &d)?;
        } else {
            fs::copy(&s, &d)?;
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&d, fs::Permissions::from_mode(0o644 | (fs::metadata(&s)?.permissions().mode() & 0o111)))?;
        }
    }
    Ok(())
}

fn dir_size(p: &Path) -> u64 {
    let mut n = 0;
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            let Ok(m) = e.path().symlink_metadata() else { continue };
            n += if m.is_dir() { dir_size(&e.path()) } else { m.len() };
        }
    }
    n
}

/// pacman's database of what's installed: each package's depends, provides and files.
#[derive(Debug, Default)]
pub struct LocalDb {
    pub depends: BTreeMap<String, Vec<String>>,
    pub provided: BTreeMap<String, String>,
    pub files: BTreeMap<String, Vec<String>>,
}

impl LocalDb {
    pub fn read(dir: &Path) -> Result<LocalDb> {
        let mut db = LocalDb::default();
        for e in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?.flatten() {
            let desc = fs::read_to_string(e.path().join("desc")).unwrap_or_default();
            let files = fs::read_to_string(e.path().join("files")).unwrap_or_default();
            db.add(&desc, &files);
        }
        Ok(db)
    }

    pub fn add(&mut self, desc: &str, files: &str) {
        let fields = |text: &str| -> BTreeMap<String, Vec<String>> {
            let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut key = String::new();
            for l in text.lines() {
                let l = l.trim_end();
                if l.starts_with('%') && l.ends_with('%') && l.len() > 2 {
                    key = l.to_string();
                } else if !l.is_empty() && !key.is_empty() {
                    out.entry(key.clone()).or_default().push(l.to_string());
                }
            }
            out
        };
        let d = fields(desc);
        let Some(name) = d.get("%NAME%").and_then(|v| v.first()).cloned() else { return };
        for p in d.get("%PROVIDES%").into_iter().flatten() {
            self.provided.insert(srcinfo::dep_name(p).to_string(), name.clone());
        }
        self.depends.insert(name.clone(), d.get("%DEPENDS%").cloned().unwrap_or_default());
        self.files.insert(name, fields(files).remove("%FILES%").unwrap_or_default());
    }

    /// The packages `depends` names, and theirs, all the way down.
    pub fn closure(&self, depends: &[String]) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut todo: Vec<String> = depends.to_vec();
        while let Some(d) = todo.pop() {
            let n = srcinfo::dep_name(&d).to_string();
            let name = if self.depends.contains_key(&n) { n } else if let Some(p) = self.provided.get(&n) { p.clone() } else { continue };
            if out.insert(name.clone()) {
                todo.extend(self.depends[&name].iter().cloned());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archives_day_in_the_lock() {
        let pins = vec![
            crate::lock::Download { url: "https://archive.archlinux.org/repos/2026/12/09/".into(), sha256: "a".repeat(64) },
            crate::lock::Download { url: "https://archive.archlinux.org/packages/g/glib2/glib2-2.90.2-1-x86_64.pkg.tar.zst".into(), sha256: "b".repeat(64) },
        ];
        assert_eq!(pinned(&pins).as_deref(), Some("2026/12/09"));
        assert_eq!(pinned(&pins[1..]), None);
        assert!(is_date(&yesterday()));
        assert_eq!(date_url("2026/12/09"), "https://archive.archlinux.org/repos/2026/12/09/");
    }

    #[test]
    fn package_files_by_name() {
        assert_eq!(package_of("glib2-2.90.2-1-x86_64.pkg.tar.zst"), Some("glib2"));
        assert_eq!(package_of("lib32-krb5-1.21.3-1-x86_64.pkg.tar.zst"), Some("lib32-krb5"));
        assert_eq!(package_of("python-foo-bar-1:2.0-3-any.pkg.tar.zst"), Some("python-foo-bar"));
        assert_eq!(package_of("x.tar.gz"), None);
    }

    #[test]
    fn what_it_runs_with_all_the_way_down() {
        let mut db = LocalDb::default();
        db.add("%NAME%\napp-libs\n\n%DEPENDS%\nglib2\nlibfoo.so=1-64\n", "%FILES%\nusr/lib/libapp.so\n");
        db.add("%NAME%\nglib2\n\n%DEPENDS%\nglibc\npcre2\n", "%FILES%\nusr/lib/libglib-2.0.so.0\n");
        db.add("%NAME%\nfoo\n\n%PROVIDES%\nlibfoo.so=1-64\n\n%DEPENDS%\nglibc\n", "");
        db.add("%NAME%\nglibc\n", "%FILES%\nusr/lib/ld-linux-x86-64.so.2\n");
        db.add("%NAME%\npcre2\n\n%DEPENDS%\nglibc\n", "");
        db.add("%NAME%\nunrelated\n", "");
        let c = db.closure(&["glib2>=2.80".into(), "libfoo.so=1-64".into()]);
        assert_eq!(c.into_iter().collect::<Vec<_>>(), ["foo", "glib2", "glibc", "pcre2"]);
    }

    #[test]
    fn what_makepkg_says_went_wrong() {
        let t = "make: *** [Makefile:136: all] Error 2\n==> ERROR: A failure occurred in build().\n    Aborting...\n";
        assert_eq!(why_failed(t), "its build() failed: make: *** [Makefile:136: all] Error 2");
        assert_eq!(why_failed("error: target not found: libfoo.so\n"), "error: target not found: libfoo.so");
    }

    #[test]
    fn a_reason_in_a_line() {
        let e = anyhow!("build failed (exit status: 2); full log: /nami/cache/logs/x.log").context("aur:x's PKGBUILD didn't build; nothing was installed");
        assert_eq!(short_reason(&e), "aur:x's PKGBUILD didn't build: build failed (exit status: 2)");
    }

    #[test]
    fn a_long_reason_ends_at_a_clause_or_a_word() {
        assert_eq!(clip("short", 80), "short");
        // At the last clause outside brackets, whole.
        let s = "one, two three four five six seven eight nine ten (a, b, c, d, e, f, g, h), i j k l m n o p q r s t u v";
        assert_eq!(clip(s, 80), "one, two three four five six seven eight nine ten (a, b, c, d, e, f, g, h)");
        // No clause: at the last word outside brackets.
        let s = "makepkg failed: its build() failed: Refusing to run pnpm: its signature could not be verified (@pnpm/exe: https://registry.npmjs.org/x: error sending request for url (https://registry.npmjs.org/x)). The bytes";
        assert_eq!(clip(s, 140), "makepkg failed: its build() failed: Refusing to run pnpm: its signature could not be verified…");
        assert!(clip(&"x".repeat(300), 100).chars().count() <= 100);
    }
}
