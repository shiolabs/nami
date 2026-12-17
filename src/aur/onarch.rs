//! An AUR package nixpkgs' libraries didn't build, built with makepkg on Arch Linux, with
//! Arch's libraries: the fallback for a package the nixpkgs build doesn't cover.
//!
//! - Arch Linux at one date of its archive (archive.archlinux.org): its bootstrap system (its
//!   signature checked against the Arch Linux keyring), and the packages pacman picks from the
//!   repos of that date. nami.lock keeps the date, and each package's address and sha256.
//! - pacman, in a user namespace of nami's (bwrap), installs base-devel and the package's
//!   depends and makedepends as on Arch (a dependency from the AUR is built the same way
//!   first, and goes in without its .install script or pacman hooks).
//! - makepkg gets the sources nami fetched for the nixpkgs build (the same .SRCINFO, sums and
//!   nami.lock pins; a PKGBUILD whose sources differ from its .SRCINFO is refused) and runs
//!   every PKGBUILD function with no network. It sees its own folders, never nami's.
//! - What gets installed: the package's files and the libraries of its Arch dependencies,
//!   with its programs set to Arch's loader and those libraries. They never mix with nixpkgs'
//!   or the computer's.
//! - keep: keeps the bootstrap, the Arch packages and the built package, so `apply --locked`
//!   lays it out again from them, offline.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{BufRead, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, ensure, Context, Result};

use super::prefetch::Prefetched;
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

/// What a sandbox sees besides the Arch root: folders nami made for it alone.
enum Mount<'a> {
    Rw(&'a Path, &'a str),
    Ro(&'a Path, &'a str),
}

/// Where those go in the root: made before any sandbox runs (a read-only root can't get them).
const MOUNT_POINTS: [&str; 7] = ["w/pkg", "w/src", "w/out", "w/git", "w/libs", "build", "nix/store"];

/// A user namespace over an Arch root. The root is writable to uid 0 alone (pacman's steps,
/// which run no PKGBUILD code), so nothing a PKGBUILD runs can change it.
fn sandbox(t: &Tools, root: &Path, uid: u32, network: bool, mounts: &[Mount]) -> Command {
    let mut c = Command::new(&t.bwrap);
    if network {
        c.args(["--unshare-user", "--unshare-pid", "--unshare-ipc", "--unshare-uts"]);
    } else {
        c.arg("--unshare-all");
    }
    c.args(["--die-with-parent", "--uid", &uid.to_string(), "--gid", &uid.to_string()]);
    c.arg(if uid == 0 { "--bind" } else { "--ro-bind" }).arg(root).arg("/");
    if network {
        // (After the root: a mount over it.)
        c.arg("--ro-bind-try").arg("/etc/resolv.conf").arg("/etc/resolv.conf");
    }
    for m in mounts {
        let (flag, from, to) = match m {
            Mount::Rw(f, t) => ("--bind", f, t),
            Mount::Ro(f, t) => ("--ro-bind", f, t),
        };
        c.arg(flag).arg(from).arg(to);
    }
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

/// The lines of output kept for an error (the whole of it goes to the log).
const TAIL: usize = 200;

/// How long one step may take: NAMI_AUR_BUILD_TIMEOUT seconds, else 3 hours.
fn time_limit() -> Duration {
    std::env::var("NAMI_AUR_BUILD_TIMEOUT").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|s| *s > 0).map(Duration::from_secs).unwrap_or(Duration::from_secs(3 * 3600))
}

fn run(c: Command, what: &str, log: &Path) -> Result<()> {
    step(c, what, log, None, false).map(|_| ())
}

/// `c` run with its output streamed to `log`, the last lines kept for an error, and stopped
/// after time_limit(). Its stdout, when `keep_stdout` (for short answers).
fn step(mut c: Command, what: &str, log: &Path, stdin: Option<Vec<u8>>, keep_stdout: bool) -> Result<String> {
    use std::sync::{Arc, Mutex};
    c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().with_context(|| format!("running {what}"))?;
    let file = Arc::new(Mutex::new(fs::OpenOptions::new().create(true).append(true).open(log).ok()));
    let tail = Arc::new(Mutex::new(VecDeque::<String>::new()));
    let reader = |r: Box<dyn Read + Send>, keep: bool| {
        let (file, tail) = (file.clone(), tail.clone());
        std::thread::spawn(move || {
            let mut kept = String::new();
            for line in std::io::BufReader::new(r).split(b'\n').map_while(Result::ok) {
                let l = String::from_utf8_lossy(&line).into_owned();
                if let Some(f) = file.lock().unwrap().as_mut() {
                    let _ = writeln!(f, "{l}");
                }
                if keep {
                    kept += &l;
                    kept.push('\n');
                }
                let mut t = tail.lock().unwrap();
                if t.len() == TAIL {
                    t.pop_front();
                }
                t.push_back(l);
            }
            kept
        })
    };
    let out = reader(Box::new(child.stdout.take().expect("piped")), keep_stdout);
    let err = reader(Box::new(child.stderr.take().expect("piped")), false);
    if let (Some(data), Some(mut w)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = w.write_all(&data);
        });
    }
    let limit = time_limit();
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if Instant::now() >= deadline {
            // (bwrap's --die-with-parent and its pid namespace take everything in it along.)
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let stdout = out.join().unwrap_or_default();
    let _ = err.join();
    let Some(status) = status else {
        bail!("{what} took longer than {} minutes, the limit (NAMI_AUR_BUILD_TIMEOUT sets it, in seconds), and was stopped; full log: {}", limit.as_secs() / 60, log.display());
    };
    if !status.success() {
        let tail = tail.lock().unwrap();
        let lines: Vec<&str> = tail.iter().map(String::as_str).filter(|l| !l.trim().is_empty() && !l.contains("LC_") && !l.contains("perl: warning") && !l.contains("locale")).collect();
        let shown = lines[lines.len().saturating_sub(12)..].join("\n");
        for l in shown.lines() {
            crate::say!("  | {l}");
        }
        bail!("{what} failed: {}; full log: {}", why_failed(&lines.join("\n")), log.display());
    }
    Ok(stdout)
}

/// A sha256 in hex, as bytes: an error, not a panic, for anything else.
pub(crate) fn sha_bytes(h: &str) -> Result<[u8; 32]> {
    ensure!(h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()), "{h:?} isn't a sha256");
    let mut o = [0u8; 32];
    for (i, b) in o.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)?;
    }
    Ok(o)
}

/// A name that stays in the folder it's joined to.
fn plain_name(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains('/') && !n.contains('\0')
}

/// A file a sandbox made, copied out to `to` (a new file): a regular file itself, never one a
/// link points to.
fn copy_out(from: &Path, to: &Path) -> Result<()> {
    let mut f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(from).with_context(|| format!("opening {}", from.display()))?;
    ensure!(f.metadata()?.is_file(), "{} isn't a plain file", from.display());
    let mut w = fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o644).open(to).with_context(|| format!("creating {}", to.display()))?;
    std::io::copy(&mut f, &mut w)?;
    Ok(())
}

/// The pid in a work folder's name (`.aur-arch-<pid>-…`, `.aur-arch-dep-<pid>-…`).
fn pid_of(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(".aur-arch-dep-").or_else(|| name.strip_prefix(".aur-arch-"))?;
    rest.split('-').next()?.parse().ok()
}

/// Work folders of builds that were stopped (Ctrl-C) before they cleaned up: their process is gone.
fn remove_stale(cache: &Path) {
    for e in fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(pid) = pid_of(&name)
            && pid != std::process::id()
            && !Path::new("/proc").join(pid.to_string()).exists()
        {
            let _ = remove_tree(&e.path());
        }
    }
}

/// The AUR packages from `chain` on, when `next` is one of them: a cycle.
fn cycle(chain: &[String], next: &str) -> Option<String> {
    let at = chain.iter().position(|c| c == next)?;
    Some(chain[at..].iter().map(String::as_str).chain([next]).collect::<Vec<_>>().join(" -> "))
}

/// The sources and their sums in a .SRCINFO's pkgbase (the x86_64 ones too): what makepkg fetches.
fn source_arrays(text: &str) -> BTreeMap<String, Vec<String>> {
    const KEYS: [&str; 10] = ["source", "noextract", "md5sums", "sha1sums", "sha224sums", "sha256sums", "sha384sums", "sha512sums", "b2sums", "cksums"];
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for l in text.lines() {
        let Some((k, v)) = l.trim().split_once(" = ") else { continue };
        if k == "pkgname" {
            break;
        }
        if KEYS.contains(&k.strip_suffix(&format!("_{}", srcinfo::CARCH)).unwrap_or(k)) {
            out.entry(k.to_string()).or_default().push(v.to_string());
        }
    }
    out
}

/// Where the PKGBUILD's own sources (`makepkg --printsrcinfo`) differ from its .SRCINFO's.
fn sources_differ(listed: &str, printed: &str) -> Option<String> {
    let (a, b) = (source_arrays(listed), source_arrays(printed));
    a.keys().chain(b.keys()).find(|k| a.get(*k) != b.get(*k)).cloned()
}

/// The pacman hook a package's file is (its name), if it is one.
fn hook_name(path: &str) -> Option<&str> {
    let p = path.trim_start_matches("./");
    let name = p.strip_prefix("usr/share/libalpm/hooks/").or_else(|| p.strip_prefix("etc/pacman.d/hooks/"))?;
    (name.ends_with(".hook") && plain_name(name) && !name.starts_with('.')).then_some(name)
}

/// The library files nami takes from a package's file list: under usr/lib, no static archives,
/// headers or build files, no `..`.
fn library_file(f: &str) -> Option<&str> {
    let f = f.trim_end_matches('/');
    let rel = f.strip_prefix("usr/lib/")?;
    let skip = rel.is_empty() || rel.ends_with(".a") || rel.starts_with("pkgconfig/") || rel.starts_with("cmake/") || rel.contains("/include/");
    (!skip && rel.split('/').all(plain_name)).then_some(f)
}

/// Copies the listed files (stdin) of the root's usr/lib to /w/libs, inside a sandbox: links
/// stay links (into usr/lib: made relative), and a file only root may read is left out.
const COPY_LIBS: &str = r#"while IFS= read -r f; do
  rel=${f#usr/lib/}; to=/w/libs/$rel; from=/$f
  if [ -L "$from" ]; then
    mkdir -p "${to%/*}"; t=$(readlink "$from"); ln -sfn "${t//\/usr\/lib\//}" "$to"
  elif [ -d "$from" ]; then
    mkdir -p "$to"
  elif [ -f "$from" ]; then
    mkdir -p "${to%/*}"; cp "$from" "$to" 2>/dev/null || true
  fi
done
"#;

/// An Arch system of one day, made: its bootstrap unpacked at `work/root`, pacman pointed at
/// that day's repos (multilib too), makepkg as Arch's with no debug package. Nothing in `work`
/// but the root and the folders under `work/b` is ever mounted in a sandbox.
struct Root {
    work: PathBuf,
    root: PathBuf,
    date: String,
    log: PathBuf,
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = remove_tree(&self.work);
    }
}

/// A git source's bundle as makepkg's SRCDEST has one (a mirror), with what it follows set to
/// the pinned commit, so makepkg checks out that one with no network.
fn git_mirror(git: &Path, bundle: &Path, dest: &Path, commit: &str, follows: Option<&srcinfo::GitRef>) -> Result<()> {
    let g = |args: &[&std::ffi::OsStr]| -> Result<()> {
        let out = Command::new(git).args(args).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_TERMINAL_PROMPT", "0").output()?;
        ensure!(out.status.success(), "git {}: {}", args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" "), String::from_utf8_lossy(&out.stderr).trim());
        Ok(())
    };
    let s = |x: &str| std::ffi::OsString::from(x);
    g(&[&s("clone"), &s("--quiet"), &s("--mirror"), bundle.as_os_str(), dest.as_os_str()])?;
    let in_it = |args: &[&str]| -> Result<()> {
        let mut a = vec![s("-C"), dest.as_os_str().to_owned()];
        a.extend(args.iter().map(|x| s(x)));
        g(&a.iter().map(|x| x.as_os_str()).collect::<Vec<_>>())
    };
    match follows {
        Some(srcinfo::GitRef::Branch(b)) => in_it(&["update-ref", &format!("refs/heads/{b}"), commit]),
        Some(srcinfo::GitRef::Tag(t)) => in_it(&["update-ref", &format!("refs/tags/{t}"), commit]),
        Some(srcinfo::GitRef::Head) => {
            in_it(&["update-ref", "refs/heads/nami-pinned", commit])?;
            in_it(&["symbolic-ref", "HEAD", "refs/heads/nami-pinned"])
        }
        // (A commit it names is the pinned one; a submodule is checked out by its commit.)
        Some(srcinfo::GitRef::Commit(_)) | None => Ok(()),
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
        ensure!(is_date(date), "{date:?} isn't a day of Arch's archive");
        let cache = self.store.cache_dir();
        let work = cache.join(format!(".aur-arch-{}-{}", std::process::id(), store_name(name)));
        if work.symlink_metadata().is_ok() {
            remove_tree(&work)?;
        }
        fs::create_dir_all(&work)?;
        let logs = cache.join("logs");
        fs::create_dir_all(&logs)?;
        let log = logs.join(format!("aur-arch-{}.log", store_name(name)));
        let _ = fs::remove_file(&log);
        let r = Root { root: work.join("root.x86_64"), work, date: date.to_string(), log };
        // The bootstrap of the month: Arch's release of its first day.
        let (y, m) = (&date[..4], &date[5..7]);
        let url = format!("{ARCHIVE}/iso/{y}.{m}.01/archlinux-bootstrap-x86_64.tar.zst");
        let want = self.pin_of(&url);
        let want_bytes = want.as_deref().map(sha_bytes).transpose().with_context(|| format!("nami.lock's sha256 of {url}"))?;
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
        run(c, "unpacking Arch's bootstrap", &r.log)?;
        ensure!(r.root.join("usr/bin/pacman").exists(), "Arch's bootstrap has no pacman");
        // (The bootstrap's / is read-only, to its owner too.)
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&r.root, fs::Permissions::from_mode(0o755))?;
        for d in MOUNT_POINTS {
            fs::create_dir_all(r.root.join(d)).with_context(|| format!("making /{d} in Arch's root"))?;
        }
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
        // (As many jobs as memory allows, as nami's own builds: a core each with 2 GiB.)
        let jobs = make::build_jobs();
        let mk = fs::read_to_string(etc.join("makepkg.conf"))?;
        fs::write(etc.join("makepkg.conf"), format!("{mk}\nOPTIONS+=(!debug)\nMAKEFLAGS=\"-j{jobs}\"\nPKGEXT='.pkg.tar.zst'\n"))?;
        Ok(r)
    }

    /// pacman's keyring, from the bootstrap's archlinux-keyring (gpg's agent stopped after,
    /// so the namespace ends).
    fn arch_keys(&self, t: &Tools, r: &Root) -> Result<()> {
        let mut c = sandbox(t, &r.root, 0, false, &[]);
        c.args(["/usr/bin/bash", "-c", "pacman-key --init && pacman-key --populate archlinux; s=$?; gpgconf --homedir /etc/pacman.d/gnupg --kill all; exit $s"]);
        run(c, "setting up pacman's keyring", &r.log)
    }

    /// The Arch packages for `names` installed in the root, as pacman picks them on that day
    /// (or exactly nami.lock's, offline). AUR ones (`local`: built files) go in after them,
    /// without their .install scripts or the pacman hooks they bring.
    fn arch_install(&mut self, t: &Tools, r: &Root, names: &[String], local: &[PathBuf], what: &str) -> Result<usize> {
        // pacman's cache is nami's, shared by every build (each file is checked by pacman, and
        // by its sha256 where nami.lock has one).
        let cache = self.store.cache_dir().join("arch-packages");
        fs::create_dir_all(&cache)?;
        let with_cache = [Mount::Rw(&cache, "/var/cache/pacman/pkg")];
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
            // (`--`: a name from a PKGBUILD is never one of pacman's options.)
            let mut c = sandbox(t, &r.root, 0, true, &with_cache);
            c.args(["/usr/bin/pacman", "-Syuw", "--noconfirm", "--needed", "--", "base-devel"]).args(names);
            run(c, "pacman, fetching Arch's packages", &r.log)?;
            // The files pacman picked: what's installed below, and what nami.lock keeps.
            let mut c = sandbox(t, &r.root, 0, false, &with_cache);
            c.args(["/usr/bin/pacman", "-Sup", "--print-format", "%f", "--needed", "--", "base-devel"]).args(names);
            step(c, "pacman, listing Arch's packages", &r.log, None, true)?.lines().map(|l| l.trim().to_string()).filter(|l| package_of(l).is_some()).collect()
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
        let mut c = sandbox(t, &r.root, 0, false, &with_cache);
        c.args(["/usr/bin/pacman", "-U", "--noconfirm", "--needed", "--overwrite", "*", "--"]).args(files.iter().map(|f| Path::new("/var/cache/pacman/pkg").join(f.file_name().unwrap())));
        run(c, "pacman, installing Arch's packages", &r.log)?;
        if !local.is_empty() {
            // The AUR's, in a folder of their own: no .install script, and their hooks masked
            // (pacman runs a hook of the later folder, here a link to /dev/null, instead).
            let deps = r.work.join("b-deps");
            let hooks = deps.join("hooks");
            fs::create_dir_all(&hooks)?;
            let mut c = sandbox(t, &r.root, 0, false, &[Mount::Ro(&deps, "/w/pkg")]);
            c.args(["/usr/bin/pacman", "-U", "--noconfirm", "--needed", "--overwrite", "*", "--noscriptlet", "--hookdir", "/w/pkg/hooks", "--"]);
            for (i, l) in local.iter().enumerate() {
                let file = l.file_name().unwrap().to_string_lossy().into_owned();
                let data = fs::read(l)?;
                crate::deb::each_entry(arch::tar_reader(&file, &data)?, |e, _| {
                    if let Some(h) = hook_name(&e.path)
                        && hooks.join(h).symlink_metadata().is_err()
                    {
                        std::os::unix::fs::symlink("/dev/null", hooks.join(h))?;
                    }
                    Ok(())
                })?;
                let name = format!("aur-dep-{i}-{file}");
                fs::write(deps.join(&name), &data)?;
                c.arg(format!("/w/pkg/{name}"));
            }
            run(c, "pacman, installing the AUR packages it needs", &r.log)?;
        }
        crate::say!("{what}: {} of Arch's packages from its archive of {}", files.len(), r.date.replace('/', "-"));
        Ok(files.len())
    }

    /// `pkg` built with makepkg in the root, from the sources nami fetched (`fetched`, else
    /// fetched now), with no network: the .pkg.tar.zst, copied out to the work folder.
    fn arch_makepkg(&mut self, t: &Tools, r: &Root, repo: &Repo, pkg: &Package, what: &str, fetched: Option<(&[make::SrcFile], &Prefetched)>) -> Result<PathBuf> {
        let owned;
        let (sources, pre) = match fetched {
            Some(f) => f,
            None => {
                let s = self.sources(repo, pkg, what)?;
                let p = self.prefetch(repo, pkg, &s, what)?;
                owned = (s, p);
                (&owned.0[..], &owned.1)
            }
        };
        // Its own folders, made fresh: the sandbox writes in them, nami reads back only the
        // package it made (copy_out).
        let b = r.work.join("b");
        if b.symlink_metadata().is_ok() {
            remove_tree(&b)?;
        }
        let [pkgdir, src, out, build, gitdir] = ["pkg", "src", "out", "build", "git"].map(|d| b.join(d));
        for d in [&pkgdir, &src, &out, &build, &gitdir] {
            fs::create_dir_all(d)?;
        }
        copy_dir(&repo.dir, &pkgdir)?;
        // Its sources where makepkg looks first (SRCDEST): then it fetches nothing.
        let git = if sources.iter().any(|s| s.git.is_some()) { Some(self.git()?) } else { None };
        let gitconfig = gitdir.join("config");
        fs::write(&gitconfig, "[protocol \"file\"]\n\tallow = always\n")?;
        for (i, s) in sources.iter().enumerate() {
            if s.path.starts_with("/build/startdir/") {
                continue;
            }
            ensure!(plain_name(&s.name), "{what}: its source name {:?} isn't a file name", s.name);
            let from = self.store.phys(&s.path);
            match (&s.git, &git) {
                (Some(commit), Some(git)) if s.submodule => {
                    // (Where `git submodule update` finds that address, as in nami's sandbox.)
                    let at = format!("sub-{i}");
                    git_mirror(git, &from, &gitdir.join(&at), commit, None)?;
                    let url = s.url.clone().unwrap_or_default();
                    for u in [url.clone(), format!("{}.git", url.trim_end_matches(".git"))] {
                        let o = Command::new(git).arg("config").arg("--file").arg(&gitconfig).arg("--add").arg(format!("url./w/git/{at}.insteadOf")).arg(&u).output()?;
                        ensure!(o.status.success(), "git config: {}", String::from_utf8_lossy(&o.stderr).trim());
                    }
                }
                (Some(commit), Some(git)) => {
                    let follows = pkg.sources.iter().find(|p| p.name == s.name).and_then(|p| srcinfo::git_source(&p.location)).map(|(_, f)| f);
                    git_mirror(git, &from, &src.join(&s.name), commit, Some(follows.as_ref().unwrap_or(&srcinfo::GitRef::Head))).with_context(|| format!("{what}: its source {}", s.name))?;
                }
                _ => {
                    let to = src.join(&s.name);
                    fs::copy(&from, &to)?;
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&to, fs::Permissions::from_mode(0o644))?;
                }
            }
        }
        // What its build would download (crates, Go modules, npm packages), fetched before it:
        // where its tools look, as in nami's sandbox.
        if !pre.script.is_empty() {
            fs::write(build.join(".prefetched.sh"), &pre.script)?;
        }
        for (name, text) in &pre.files {
            ensure!(plain_name(name), "a prefetched list named {name:?}");
            fs::write(build.join(name), text)?;
        }
        let store = self.store.phys(crate::store::STORE_DIR);
        let mut mounts = vec![Mount::Rw(&pkgdir, "/w/pkg"), Mount::Rw(&src, "/w/src"), Mount::Rw(&out, "/w/out"), Mount::Rw(&build, "/build"), Mount::Ro(&gitdir, "/w/git")];
        if !pre.inputs.is_empty() {
            mounts.push(Mount::Ro(&store, "/nix/store"));
        }
        let jobs = make::build_jobs().to_string();
        let env = |c: &mut Command| {
            // (fakeroot keeps owners to itself: one user in this namespace, no other to chown to.)
            c.env("SRCDEST", "/w/src").env("PKGDEST", "/w/out").env("BUILDDIR", "/build/makepkg").env("FAKEROOTDONTTRYCHOWN", "1");
            c.env("GIT_CONFIG_GLOBAL", "/w/git/config").env("CARGO_BUILD_JOBS", &jobs).env("CMAKE_BUILD_PARALLEL_LEVEL", &jobs);
        };
        // The PKGBUILD's own sources and sums must be its .SRCINFO's: those nami showed and fetched.
        let mut c = sandbox(t, &r.root, 1000, false, &mounts);
        env(&mut c);
        c.args(["--chdir", "/w/pkg", "/usr/bin/makepkg", "--printsrcinfo"]);
        let printed = step(c, "makepkg --printsrcinfo", &r.log, None, true)?;
        let listed = fs::read_to_string(repo.dir.join(".SRCINFO")).context("its .SRCINFO")?;
        if let Some(k) = sources_differ(&listed, &printed) {
            bail!("{what}'s PKGBUILD has another {k} than its .SRCINFO, which nami showed and fetched: it wasn't built on Arch Linux");
        }
        // Every function of its PKGBUILD, with no network.
        let mut c = sandbox(t, &r.root, 1000, false, &mounts);
        env(&mut c);
        c.args(["--chdir", "/w/pkg", "/usr/bin/bash", "-c", "if [ -f /build/.prefetched.sh ]; then source /build/.prefetched.sh; fi; exec /usr/bin/makepkg --nodeps --noconfirm --nocheck --skippgpcheck --holdver"]);
        crate::say!("{what}: makepkg, on Arch Linux of {}, with no network", r.date.replace('/', "-"));
        run(c, "makepkg", &r.log)?;
        let made = fs::read_dir(&out)?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|n| package_of(n) == Some(pkg.pkgname.as_str()))
            .with_context(|| format!("makepkg made no package called {}", pkg.pkgname))?;
        let built = r.work.join(&made);
        copy_out(&out.join(&made), &built).context("what makepkg made")?;
        let _ = remove_tree(&b);
        Ok(built)
    }

    /// An AUR dependency built on Arch the same way, for pacman: its package file. `chain`:
    /// the AUR packages that need it, its dependent last.
    fn arch_aur_dep(&mut self, name: &str, date: &str, chain: &[String]) -> Result<PathBuf> {
        ensure!(chain.len() < 6, "AUR packages needing AUR packages too deep for Arch's build: {} -> {name}", chain.join(" -> "));
        if let Some(c) = cycle(chain, name) {
            bail!("the AUR packages {c} need each other (a cycle): nami can't build one first on Arch Linux");
        }
        let p = match super::info(self.store, &[name])?.into_iter().next() {
            Some(i) => i.name,
            None => super::provider(self.store, name)?.map(|i| i.name).with_context(|| format!("needs {name}, which neither Arch's packages nor the AUR have"))?,
        };
        if let Some(c) = cycle(chain, &p) {
            bail!("the AUR packages {c} need each other (a cycle): nami can't build one first on Arch Linux");
        }
        crate::say!("aur:{p}: building it on Arch Linux first, for its dependent");
        let repo = self.repo_for(&p, None)?;
        let pkg = repo.info.package(&p)?;
        let chain: Vec<String> = chain.iter().cloned().chain([p.clone()]).collect();
        let (t, root, _) = self.arch_ready(&pkg, date, &chain)?;
        let built = self.arch_makepkg(&t, &root, &repo, &pkg, &format!("aur:{p}"), None)?;
        let keep_at = self.store.cache_dir().join(format!(".aur-arch-dep-{}-{}", std::process::id(), built.file_name().unwrap().to_string_lossy()));
        let _ = fs::remove_file(&keep_at);
        fs::copy(&built, &keep_at)?;
        Ok(keep_at)
    }

    /// A root with everything `pkg` builds with: Arch's packages, and its AUR ones built first.
    fn arch_ready(&mut self, pkg: &Package, date: &str, chain: &[String]) -> Result<(Tools, Root, usize)> {
        let t = self.arch_tools()?;
        let wanted: Vec<String> = pkg.build_depends.iter().chain(&pkg.makedepends).cloned().collect();
        let mut names = Vec::new();
        // (makepkg checks out a git source with git, which a PKGBUILD may leave out.)
        if pkg.sources.iter().any(|s| matches!(s.kind, SourceKind::Vcs(_))) {
            names.push("git".to_string());
        }
        let mut local = Vec::new();
        let db = arch::sync_db(self.store);
        for d in wanted {
            let n = srcinfo::dep_name(&d).to_string();
            if names.contains(&n) {
                continue;
            }
            // A library by its file (libfoo.so=1-64) is Arch's when a package of Arch's provides it.
            let key = srcinfo::soname_of(&d).filter(|_| n.contains(".so")).unwrap_or_else(|| n.clone());
            // (libgcc_s.so without a version is any libgcc_s.so.N Arch has.)
            let in_arch = db.is_none_or(|db| db.packages.contains_key(&n) || db.provided.contains_key(&key) || db.provided.contains_key(&n) || (n.ends_with(".so") && db.provided.keys().any(|k| k.starts_with(&format!("{n}.")))));
            if in_arch {
                names.push(n);
            } else {
                local.push(self.arch_aur_dep(&n, date, chain)?);
            }
        }
        let root = self.arch_root(&t, date, &pkg.pkgname)?;
        self.arch_keys(&t, &root)?;
        let n = self.arch_install(&t, &root, &names, &local, &format!("aur:{}", pkg.pkgname))?;
        for l in &local {
            let _ = fs::remove_file(l);
        }
        Ok((t, root, n))
    }

    /// `pkg` built with makepkg on Arch Linux, laid out with the libraries of its Arch
    /// dependencies. `fetched`: the sources (and prefetched dependencies) the nixpkgs build had.
    pub(super) fn make_on_arch(&mut self, repo: &Repo, pkg: &Package, pkgname: &str, what: &str, fetched: Option<(&[make::SrcFile], &Prefetched)>) -> Result<Made> {
        remove_stale(&self.store.cache_dir());
        let date = pinned(&self.pins).unwrap_or_else(yesterday);
        let (t, root, _) = self.arch_ready(pkg, &date, &[pkgname.to_string()])?;
        // The built package nami.lock has, from your keep; else makepkg.
        let kept_url = format!("aur-built-on-arch:{pkgname}");
        let built = match self.pin_of(&kept_url) {
            Some(sha) if crate::keep::take_kept(&sha, &root.work.join("kept.pkg.tar.zst")).is_some() => root.work.join("kept.pkg.tar.zst"),
            _ => self.arch_makepkg(&t, &root, repo, pkg, what, fetched)?,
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
        let local = LocalDb::read(&root.root, "var/lib/pacman/local")?;
        // (glibc too: its loader runs every program, and PKGBUILDs take it as there.)
        let roots: Vec<String> = info.depends.iter().cloned().chain(["glibc".to_string()]).collect();
        let closure = local.closure(&roots);
        // Copied inside a sandbox, which sees the Arch root alone: a link in it can't reach
        // the computer's files.
        let mut list = String::new();
        for p in &closure {
            for f in local.files.get(p).into_iter().flatten().filter_map(|f| library_file(f)) {
                list += f;
                list.push('\n');
            }
        }
        let libs = root.work.join("libs");
        fs::create_dir_all(&libs)?;
        let mut c = sandbox(&t, &root.root, 1000, false, &[Mount::Rw(&libs, "/w/libs")]);
        c.args(["/usr/bin/bash", "-c", COPY_LIBS]);
        step(c, "copying the libraries of its Arch packages", &root.log, Some(list.into_bytes()), false)?;
        // The stage is in no folder a sandbox had.
        let stage = root.work.join("stage");
        let unpacked = arch::tar_reader(&file, &data).and_then(|r| crate::deb::unpack_parts(vec![crate::deb::Part::Tar(r, false)], &stage)).context("unpacking what makepkg made")?;
        let _ = unpacked;
        ensure!(stage.join("arch").symlink_metadata().is_err(), "{what}'s package has a folder arch/ of its own, where nami puts Arch's libraries");
        fs::create_dir(stage.join("arch"))?;
        fs::rename(&libs, stage.join("arch/lib"))?;
        ensure!(stage.join("arch/lib/ld-linux-x86-64.so.2").symlink_metadata().is_ok(), "Arch's glibc isn't among its dependencies' files");
        let version = store_name(&info.version.replace(':', "_"));
        let src = self.store.add_path(&stage, &format!("{}-{version}-arch-files", store_name(pkgname))).context("adding its files to the store")?;
        let built = make::arch_layout(self.builder, self.index, &store_name(pkgname), &version, &src)?;
        let out = built.install_paths().into_iter().next().context("the build gave nothing")?;
        let bytes = dir_size(&self.store.phys(&out));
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

/// The AUR repo's files; a link stays a link (read in the sandbox alone, never by nami).
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    for e in fs::read_dir(from)?.flatten() {
        let (s, d) = (e.path(), to.join(e.file_name()));
        let kind = e.file_type()?;
        if kind.is_dir() {
            fs::create_dir_all(&d)?;
            copy_dir(&s, &d)?;
        } else if kind.is_file() {
            fs::copy(&s, &d)?;
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&d, fs::Permissions::from_mode(0o644 | (fs::metadata(&s)?.permissions().mode() & 0o111)))?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&s)?, &d)?;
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
    /// The database at `rel` in `root`: its folders and files plain ones, never links.
    pub fn read(root: &Path, rel: &str) -> Result<LocalDb> {
        let mut dir = root.to_path_buf();
        for c in rel.split('/') {
            dir.push(c);
            ensure!(dir.symlink_metadata().is_ok_and(|m| m.is_dir()), "{} isn't a folder", dir.display());
        }
        let read = |p: &Path| -> String {
            let Ok(mut f) = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p) else { return String::new() };
            let mut s = String::new();
            if f.metadata().is_ok_and(|m| m.is_file()) {
                let _ = f.read_to_string(&mut s);
            }
            s
        };
        let mut db = LocalDb::default();
        for e in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?.flatten() {
            if !e.file_type().is_ok_and(|k| k.is_dir()) {
                continue;
            }
            db.add(&read(&e.path().join("desc")), &read(&e.path().join("files")));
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
    fn the_pkgbuilds_sources_must_be_the_srcinfos() {
        let listed = "pkgbase = x\n\tpkgver = 1\n\tsource = x-1.tar.gz::https://e.org/x-1.tar.gz\n\tsource_x86_64 = https://e.org/bin\n\tsha256sums = aa\n\tsha256sums_x86_64 = SKIP\n\tsource_aarch64 = https://e.org/arm\n\npkgname = x\n\tsource = ignored\n";
        // Its version or another arch's sources may differ; what x86_64's makepkg fetches can't.
        let same = listed.replace("pkgver = 1", "pkgver = 2").replace("e.org/arm", "e.org/arm2");
        assert_eq!(sources_differ(listed, &same), None);
        assert_eq!(sources_differ(listed, &listed.replace("sha256sums = aa", "sha256sums = SKIP")).as_deref(), Some("sha256sums"));
        assert_eq!(sources_differ(listed, &listed.replace("source_x86_64 = https://e.org/bin", "source_x86_64 = https://evil.org/bin")).as_deref(), Some("source_x86_64"));
        assert_eq!(sources_differ(listed, &listed.replace("\tsource = x-1", "\tb2sums = bb\n\tsource = x-1")).as_deref(), Some("b2sums"));
    }

    #[test]
    fn a_cycle_of_aur_packages_is_named() {
        let chain = ["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(cycle(&chain, "b").as_deref(), Some("b -> c -> b"));
        assert_eq!(cycle(&chain, "d"), None);
    }

    #[test]
    fn paths_stay_where_they_belong() {
        assert!(plain_name("x-1.tar.gz") && !plain_name("..") && !plain_name("a/b") && !plain_name(""));
        assert_eq!(library_file("usr/lib/libfoo.so.1"), Some("usr/lib/libfoo.so.1"));
        assert_eq!(library_file("usr/lib/gio/modules/"), Some("usr/lib/gio/modules"));
        assert_eq!(library_file("usr/lib/../../etc/shadow"), None);
        assert_eq!(library_file("usr/lib/libfoo.a"), None);
        assert_eq!(library_file("usr/lib/pkgconfig/foo.pc"), None);
        assert_eq!(library_file("usr/bin/foo"), None);
        assert_eq!(hook_name("usr/share/libalpm/hooks/x.hook"), Some("x.hook"));
        assert_eq!(hook_name("./etc/pacman.d/hooks/y.hook"), Some("y.hook"));
        assert_eq!(hook_name("usr/share/libalpm/hooks/sub/z.hook"), None);
        assert_eq!(hook_name("usr/share/libalpm/scripts/x"), None);
        assert_eq!(pid_of(".aur-arch-123-foo"), Some(123));
        assert_eq!(pid_of(".aur-arch-dep-45-foo-1-1-x86_64.pkg.tar.zst"), Some(45));
        assert_eq!(pid_of(".aur-layout-1-x"), None);
    }

    #[test]
    fn a_bad_sha256_is_an_error() {
        assert!(sha_bytes(&"ab".repeat(32)).is_ok());
        assert!(sha_bytes("ab").is_err());
        assert!(sha_bytes(&"é".repeat(32)).is_err());
        assert!(sha_bytes(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn a_file_a_sandbox_made_is_copied_only_when_plain() {
        let dir = std::env::temp_dir().join(format!("nami-copy-out-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("plain"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.join("link")).unwrap();
        assert!(copy_out(&dir.join("plain"), &dir.join("a")).is_ok());
        assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "x");
        assert!(copy_out(&dir.join("link"), &dir.join("b")).is_err());
        assert!(copy_out(&dir, &dir.join("c")).is_err());
        // (Nor over a link where it goes.)
        std::os::unix::fs::symlink(dir.join("plain"), dir.join("d")).unwrap();
        assert!(copy_out(&dir.join("a"), &dir.join("d")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_step_streams_and_times_out() {
        let dir = std::env::temp_dir().join(format!("nami-step-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        let mut c = Command::new("sh");
        // (All on stderr: the two pipes are read apart, in no set order.)
        c.args(["-c", "exec 1>&2; cat; for i in $(seq 1 300); do echo line $i; done; echo oops; exit 3"]);
        let e = step(c, "a step", &log, Some(b"in\n".to_vec()), false).unwrap_err();
        assert!(format!("{e:#}").starts_with("a step failed: oops; full log:"), "{e:#}");
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.contains("in\n") && text.contains("line 1\n") && text.contains("line 300\n"));
        let mut c = Command::new("sh");
        c.args(["-c", "echo hi"]);
        assert_eq!(step(c, "a step", &log, None, true).unwrap(), "hi\n");
        let _ = fs::remove_dir_all(&dir);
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
