//! A tap's cask nami can't read as data (tap.rs) is run, as Homebrew runs it, once someone said
//! yes to its file: Homebrew's own cask code (Homebrew/brew's Library, at the commit nami pins
//! here) loads the file with Homebrew's portable Ruby and makes the JSON Homebrew's API has of it, which is
//! planned as any cask is; its preflight and postflight (blocks and steps) run the same way as
//! it's installed, on its download and its apps before nami puts them in place.
//!
//! None of it runs as root: nami refuses before. On a Mac each run is in sandbox-exec, with no
//! network, writing only to the cask's own folder (its download, and its apps before they're
//! put in place), reading nobody's home but that folder, and not starting other apps,
//! launchd jobs or sudo.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;

/// Homebrew 7.0.21: the cask code nami runs, whatever Homebrew the computer has (none, mostly).
pub const BREW_COMMIT: &str = "013bf00d550d9645bbbb3bc62071157d5069ec9f";
/// The sha256 of GitHub's tar.gz of that commit.
const BREW_SHA256: &str = "e50f89d06cfdbf562029b0e90c49061127badbaf331897911c04913d7aa29955";
const BREW_MAX: u64 = 64 << 20;
/// Where Homebrew downloads its portable Ruby from (cmd/vendor-install.sh): GitHub Packages, by
/// the sha256 the Library names, with its anonymous token.
const PORTABLE_RUBY: &str = "https://ghcr.io/v2/homebrew/core/portable-ruby/blobs/sha256:";
const PORTABLE_RUBY_AUTH: &str = "Bearer QQ==";
const RUBY_MAX: u64 = 128 << 20;
/// nami's own Ruby, between nami and Homebrew's code: what it loads and runs (cask.rb).
pub const DRIVER: &str = concat!(include_str!("brew_env.rb"), include_str!("cask.rb"));
const OUT_MAX: u64 = 16 << 20;
const EVAL_FOR: Duration = Duration::from_secs(120);
const FLIGHT_FOR: Duration = Duration::from_secs(600);

/// The sha256 of a cask's file: what a yes is to.
pub fn digest(text: &str) -> String {
    crate::catalog::sha256_hex(text.as_bytes())
}

/// What runs a cask's file: Ruby, and Homebrew's Library.
#[derive(Debug, Clone)]
pub struct Tools {
    /// `bin/ruby`.
    pub ruby: PathBuf,
    /// Homebrew's `Library` folder.
    pub library: PathBuf,
}

/// Homebrew's Library at BREW_COMMIT and Homebrew's portable Ruby for this Mac's processor, at
/// the version and sha256 that Library names, both fetched into nami's casks cache the first
/// time they're needed (the Ruby where Homebrew keeps it: the Library's vendor/portable-ruby).
pub fn tools() -> Result<Tools> {
    let cache = super::cache_dir().context("no home folder for Homebrew's cask code")?;
    let library = library_in(&cache)?;
    let arm = cfg!(target_arch = "aarch64");
    Ok(Tools { ruby: portable_ruby(&library, arm)?, library })
}

/// What the Library names of its portable Ruby for a Mac (`vendor/portable-ruby-version`,
/// `vendor/portable-ruby-<arm64|x86_64>-darwin`): its version, and its bottle's sha256.
pub fn portable_ruby_pin(library: &Path, arm: bool) -> Result<(String, String)> {
    let vendor = library.join("Homebrew/vendor");
    let version = std::fs::read_to_string(vendor.join("portable-ruby-version")).context("Homebrew's Library names no portable Ruby")?.trim().to_string();
    ensure!(!version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '_'), "Homebrew's portable Ruby version {version:?} isn't one");
    let file = vendor.join(format!("portable-ruby-{}-darwin", if arm { "arm64" } else { "x86_64" }));
    let info = std::fs::read_to_string(&file).with_context(|| format!("Homebrew's Library has no {}", file.display()))?;
    let sha = info.lines().find_map(|l| l.trim().strip_prefix("ruby_SHA=")).map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    ensure!(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()), "Homebrew's Library names no sha256 for its portable Ruby");
    Ok((version, sha))
}

/// Homebrew's portable Ruby, in the Library's vendor/portable-ruby/<version> (where Homebrew
/// keeps it, so its code knows it as its own): downloaded and checked once. Its `bin/ruby`.
pub fn portable_ruby(library: &Path, arm: bool) -> Result<PathBuf> {
    let (version, sha) = portable_ruby_pin(library, arm)?;
    let vendor = library.join("Homebrew/vendor");
    let dir = vendor.join("portable-ruby").join(&version);
    let whole = dir.join(".nami-whole");
    if std::fs::read_to_string(&whole).is_ok_and(|s| s.trim() == sha) && dir.join("bin/ruby").is_file() {
        return Ok(dir.join("bin/ruby"));
    }
    let _ = crate::store::remove_tree(&dir);
    let url = format!("{PORTABLE_RUBY}{sha}");
    crate::say!("Downloading Homebrew's portable Ruby {version}, to run the cask's code");
    let answer = super::http().get(&url).set("Authorization", PORTABLE_RUBY_AUTH).call().map_err(|e| match e {
        crate::net::Error::Status(code, _) => anyhow::anyhow!("GitHub Packages answered {code} for Homebrew's portable Ruby ({url})"),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't reach GitHub Packages for Homebrew's portable Ruby ({t})"),
    })?;
    let mut data = Vec::new();
    answer.into_reader().take(RUBY_MAX + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= RUBY_MAX, "Homebrew's portable Ruby is bigger than it is");
    let got = crate::catalog::sha256_hex(&data);
    ensure!(got == sha, "Homebrew's portable Ruby {version} isn't the one its Library names (its sha256 is {got}), so nami doesn't run it");
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp = vendor.join(format!(".portable-ruby.part-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = crate::store::remove_tree(&tmp);
    crate::archive::unpack_bytes(&data, &tmp, false).context("unpacking Homebrew's portable Ruby")?;
    let unpacked = tmp.join("portable-ruby").join(&version);
    ensure!(unpacked.join("bin/ruby").is_file(), "Homebrew's portable Ruby has no bin/ruby");
    std::fs::write(unpacked.join(".nami-whole"), &sha)?;
    std::fs::create_dir_all(vendor.join("portable-ruby"))?;
    if std::fs::rename(&unpacked, &dir).is_err() && !dir.join("bin/ruby").is_file() {
        let _ = crate::store::remove_tree(&tmp);
        bail!("can't put Homebrew's portable Ruby in {}", dir.display());
    }
    let _ = crate::store::remove_tree(&tmp);
    Ok(dir.join("bin/ruby"))
}

/// Homebrew's Library at BREW_COMMIT, under `cache` (downloaded and checked once).
pub fn library_in(cache: &Path) -> Result<PathBuf> {
    let dir = cache.join(format!("homebrew-{}", &BREW_COMMIT[..12]));
    let lib = dir.join("Library");
    // (Written last, once it's all there.)
    let whole = dir.join(".nami-whole");
    if std::fs::read_to_string(&whole).is_ok_and(|s| s.trim() == BREW_SHA256) {
        return Ok(lib);
    }
    let _ = crate::store::remove_tree(&dir);
    let url = format!("https://codeload.github.com/Homebrew/brew/tar.gz/{BREW_COMMIT}");
    let answer = super::http().get(&url).call().map_err(|e| match e {
        crate::net::Error::Status(code, _) => anyhow::anyhow!("GitHub answered {code} for Homebrew's cask code ({url})"),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't reach GitHub for Homebrew's cask code ({t})"),
    })?;
    let mut data = Vec::new();
    answer.into_reader().take(BREW_MAX + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= BREW_MAX, "Homebrew's cask code is bigger than it is");
    let got = crate::catalog::sha256_hex(&data);
    ensure!(got == BREW_SHA256, "Homebrew's cask code at {} isn't the one nami pins (its sha256 is {got}), so nami doesn't run it", &BREW_COMMIT[..12]);
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let tmp = cache.join(format!("homebrew-{}.part-{}-{n}", &BREW_COMMIT[..12], std::process::id()));
    let _ = crate::store::remove_tree(&tmp);
    crate::archive::unpack_bytes(&data, &tmp, true).context("unpacking Homebrew's cask code")?;
    ensure!(tmp.join("Library/Homebrew/global.rb").is_file(), "Homebrew's cask code has no Library/Homebrew/global.rb");
    std::fs::write(tmp.join(".nami-whole"), BREW_SHA256)?;
    if std::fs::rename(&tmp, &dir).is_err() {
        // (Another nami put it there meanwhile.)
        let _ = crate::store::remove_tree(&tmp);
    }
    ensure!(std::fs::read_to_string(&whole).is_ok_and(|s| s.trim() == BREW_SHA256), "Homebrew's cask code isn't in {}", dir.display());
    Ok(lib)
}

/// What a cask's file does to run: never as root.
pub fn as_person() -> Result<()> {
    ensure!(!crate::profile::is_root(), "nami runs a tap's cask file only as the person installing it, never as root, so it can't install it for everyone on this computer (--system)");
    Ok(())
}

/// Before or after its apps are put in place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Preflight,
    Postflight,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Phase::Preflight => "preflight",
            Phase::Postflight => "postflight",
        }
    }
}

/// The JSON Homebrew's API would have of the cask `token` whose file is `text`, made by
/// Homebrew's cask code in `dir` (a folder of its own, removed after).
pub fn evaluate(tools: &Tools, text: &str, token: &str, dir: &Path) -> Result<Value> {
    let out = dir.join("out.json");
    let (code, said) = run(tools, text, token, dir, "json", &[out.as_os_str().into()], &[dir], EVAL_FOR)?;
    if code != Some(0) {
        bail!("{}", failed("reading it with Homebrew's cask code", &said));
    }
    let mut data = Vec::new();
    std::fs::File::open(&out).context("Homebrew's cask code made no JSON of it")?.take(OUT_MAX + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= OUT_MAX, "Homebrew's cask code made more JSON of it than a cask has");
    let v: Value = serde_json::from_slice(&data).context("Homebrew's cask code made JSON nami can't read")?;
    ensure!(v.get("token").and_then(Value::as_str) == Some(token), "the file is a cask other than {token}");
    Ok(v)
}

/// The cask's preflight or postflight, run on its download (`staged`) and its apps (`appdir`),
/// which is all it may change, from a folder of its own in `work`. Its steps fail as
/// Homebrew's do: one whose cask says it may fail (`must_succeed: false`) doesn't.
pub fn run_phase(tools: &Tools, text: &str, token: &str, phase: Phase, staged: &Path, appdir: &Path, work: &Path) -> Result<()> {
    let dir = work.join(format!("ruby-{}", phase.word()));
    let _ = crate::store::remove_tree(&dir);
    std::fs::create_dir_all(&dir)?;
    let (code, said) = run(tools, text, token, &dir, phase.word(), &[staged.as_os_str().into(), appdir.as_os_str().into()], &[&dir, staged, appdir], FLIGHT_FOR)?;
    let _ = crate::store::remove_tree(&dir);
    if code != Some(0) {
        bail!("{}", failed(&format!("its {}", phase.word()), &said));
    }
    Ok(())
}

/// What Homebrew's steps know of their cask, with no file to load it from.
#[derive(Debug, Clone)]
pub struct StepsContext {
    pub name: String,
    pub token: String,
    pub version: String,
}

/// Steps of a cask from Homebrew's API (data, steps.rs sorted them), run by Homebrew's own
/// step code on its download (`staged`) and its apps (`appdir`), as `run_phase` runs a file's.
#[allow(clippy::too_many_arguments)]
pub fn run_steps(tools: &Tools, cx: &StepsContext, phase: Phase, steps: &[Value], staged: &Path, appdir: &Path, work: &Path) -> Result<()> {
    let dir = work.join(format!("ruby-{}-steps", phase.word()));
    let _ = crate::store::remove_tree(&dir);
    std::fs::create_dir_all(&dir)?;
    let payload = serde_json::json!({
        "context": { "name": cx.name, "token": cx.token, "version": cx.version },
        "steps": steps,
    });
    let (code, said) = run(tools, &payload.to_string(), &cx.token, &dir, "steps", &[staged.as_os_str().into(), appdir.as_os_str().into()], &[&dir, staged, appdir], FLIGHT_FOR)?;
    let _ = crate::store::remove_tree(&dir);
    if code != Some(0) {
        bail!("{}", failed(&format!("its {} steps", phase.word()), &said));
    }
    Ok(())
}

/// The plain sentence of a failed run: what failed, and the last thing it said.
fn failed(what: &str, said: &str) -> String {
    let lines = || said.lines().rev().map(str::trim);
    let last = lines()
        .find_map(|l| l.strip_prefix("nami-error: "))
        .or_else(|| lines().find(|l| !l.is_empty() && !l.starts_with("from ") && !l.starts_with('/')))
        .or_else(|| said.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or_default();
    let last: String = last.chars().take(300).collect();
    if last.is_empty() { format!("{what} failed") } else { format!("{what} failed: {last}") }
}

/// Runs the driver on the cask's file, in `dir`; `writable`: all it may write to. Returns its
/// exit code (None: stopped, past `limit`) and what it said.
#[allow(clippy::too_many_arguments)]
fn run(tools: &Tools, text: &str, token: &str, dir: &Path, mode: &str, args: &[std::ffi::OsString], writable: &[&Path], limit: Duration) -> Result<(Option<i32>, String)> {
    as_person()?;
    ensure!(crate::index::MAC || cfg!(test), "nami runs a cask's file only on a Mac");
    ensure!(super::valid_token(token), "{token:?} isn't a cask's name");
    let scratch = dir.join("scratch");
    std::fs::create_dir_all(scratch.join("home"))?;
    std::fs::create_dir_all(scratch.join("tmp"))?;
    let file = dir.join(format!("{token}.rb"));
    std::fs::write(&file, text)?;
    let driver = dir.join("nami-cask.rb");
    std::fs::write(&driver, DRIVER)?;
    let real = |p: &Path| std::fs::canonicalize(p).with_context(|| format!("no {}", p.display()));
    let writable = writable.iter().map(|w| real(w)).collect::<Result<Vec<_>>>()?;
    let library = real(&tools.library)?;
    let ruby_dir = tools.ruby.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut cmd = if crate::index::MAC {
        let home = std::env::var_os("HOME").map(PathBuf::from).and_then(|h| std::fs::canonicalize(h).ok());
        let mut c = Command::new("/usr/bin/sandbox-exec");
        let writable: Vec<&Path> = writable.iter().map(PathBuf::as_path).collect();
        c.arg("-p").arg(profile(&writable, &[&library, Path::new("/nix/store")], home.as_deref())).arg(&tools.ruby);
        c
    } else {
        Command::new(&tools.ruby)
    };
    cmd.args(["--disable=gems,rubyopt", "-W0"]).arg(&driver).arg(mode).arg(&library).arg(&file).arg(&scratch).args(args);
    cmd.env_clear()
        .env("HOME", scratch.join("home"))
        .env("TMPDIR", scratch.join("tmp"))
        .env("PATH", format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", ruby_dir.display()))
        .env("LC_ALL", if crate::index::MAC { "en_US.UTF-8" } else { "C.UTF-8" })
        .env("NAMI_MACOS_VERSION", match super::Platform::here().macos {
            (0, _) => "15.0".to_string(),
            (a, b) => format!("{a}.{b}"),
        })
        .current_dir(&scratch)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("starting {}", tools.ruby.display()))?;
    // What it says, kept to its last part, read as it goes so it never waits on a full pipe.
    let tail = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut kept: Vec<u8> = Vec::new();
            if let Some(mut r) = r {
                let mut buf = [0u8; 8192];
                while let Ok(n) = r.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    kept.extend_from_slice(&buf[..n]);
                    if kept.len() > 64 << 10 {
                        kept.drain(..kept.len() - (32 << 10));
                    }
                }
            }
            kept
        })
    };
    let out = tail(child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
    let err = tail(child.stderr.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
    let start = Instant::now();
    let code = loop {
        if let Some(s) = child.try_wait()? {
            break s.code();
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            bail!("the cask's file ran for more than {} minutes, so nami stopped it", limit.as_secs() / 60);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut said = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    said.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
    Ok((code, said))
}

fn quoted(p: &Path) -> String {
    format!("\"{}\"", p.display().to_string().replace('\\', "\\\\").replace('"', "\\\""))
}

/// sandbox-exec's profile for a run: no network; writes only to `writable`; nothing read in
/// anyone's home (or other disks) but `writable` and `readable`; no other app opened, no
/// launchd job, no sudo. The rest of macOS (its programs and libraries) is as it is.
pub fn profile(writable: &[&Path], readable: &[&Path], home: Option<&Path>) -> String {
    let w: Vec<String> = writable.iter().map(|p| format!("(subpath {})", quoted(p))).collect();
    let w = w.join(" ");
    let reads: Vec<String> = writable.iter().chain(readable).map(|p| format!("(subpath {})", quoted(p))).collect();
    let mut private = vec!["(subpath \"/Users\")".to_string(), "(subpath \"/Volumes\")".into(), "(subpath \"/private/var/root\")".into(), "(subpath \"/private/var/folders\")".into()];
    if let Some(h) = home {
        private.push(format!("(subpath {})", quoted(h)));
    }
    format!(
        "(version 1)
(allow default)
(deny network*)
(deny file-write*)
(allow file-write* {w} (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\"))
(deny file-read* {private})
(allow file-read* {reads})
(allow file-read-metadata)
(deny process-exec (literal \"/usr/bin/sudo\") (literal \"/bin/launchctl\") (literal \"/usr/bin/open\") (literal \"/usr/bin/osascript\"))
(deny mach-lookup (global-name \"com.apple.coreservices.launchservicesd\") (global-name \"com.apple.coreservices.appleevents\"))
(deny appleevent-send)
",
        private = private.join(" "),
        reads = reads.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sandbox_profile() {
        let p = profile(&[Path::new("/Users/ada/.cache/nami/casks/x-work-1")], &[Path::new("/Users/ada/.cache/nami/casks/homebrew-013bf00d550d/Library"), Path::new("/nix/store")], Some(Path::new("/Users/ada")));
        assert!(p.starts_with("(version 1)\n(allow default)\n(deny network*)\n(deny file-write*)\n"));
        assert!(p.contains("(allow file-write* (subpath \"/Users/ada/.cache/nami/casks/x-work-1\") (literal \"/dev/null\")"));
        // Homes are unread, but for its own folders, which come after (the last rule that
        // matches is the one sandbox-exec keeps).
        let deny = p.find("(deny file-read* (subpath \"/Users\") (subpath \"/Volumes\")").unwrap();
        let allow = p.find("(allow file-read* (subpath \"/Users/ada/.cache/nami/casks/x-work-1\") (subpath \"/Users/ada/.cache/nami/casks/homebrew-013bf00d550d/Library\") (subpath \"/nix/store\"))").unwrap();
        assert!(deny < allow);
        assert!(p.contains("(subpath \"/Users/ada\"))\n"));
        assert!(p.contains("(literal \"/usr/bin/sudo\")") && p.contains("(literal \"/bin/launchctl\")") && p.contains("launchservicesd"));
        // A path is quoted as SBPL reads it.
        assert!(profile(&[Path::new("/tmp/a\"b\\c")], &[], None).contains("(subpath \"/tmp/a\\\"b\\\\c\")"));
    }

    /// A Library's vendor files, as Homebrew 7.0.21's are.
    fn fake_library(name: &str) -> PathBuf {
        let lib = scratch(name).join("Library");
        let vendor = lib.join("Homebrew/vendor");
        std::fs::create_dir_all(&vendor).unwrap();
        std::fs::write(vendor.join("portable-ruby-version"), "4.0.10\n").unwrap();
        std::fs::write(vendor.join("portable-ruby-arm64-darwin"), "ruby_TAG=arm64_big_sur\nruby_SHA=832729e175b3c0864c8417ebc2bdcf1509e3856a08bd866c8bb0de806da6964e\n").unwrap();
        std::fs::write(vendor.join("portable-ruby-x86_64-darwin"), "ruby_TAG=big_sur\nruby_SHA=c4f59d993944de5b080720477b9608eab8cf0ecace745d2058de5c1924c3037e\n").unwrap();
        lib
    }

    #[test]
    fn the_portable_ruby_the_library_names() {
        let lib = fake_library("pin");
        assert_eq!(portable_ruby_pin(&lib, true).unwrap(), ("4.0.10".to_string(), "832729e175b3c0864c8417ebc2bdcf1509e3856a08bd866c8bb0de806da6964e".to_string()));
        assert_eq!(portable_ruby_pin(&lib, false).unwrap().1, "c4f59d993944de5b080720477b9608eab8cf0ecace745d2058de5c1924c3037e");
        std::fs::write(lib.join("Homebrew/vendor/portable-ruby-arm64-darwin"), "ruby_TAG=arm64_big_sur\n").unwrap();
        assert!(portable_ruby_pin(&lib, true).is_err());
        std::fs::write(lib.join("Homebrew/vendor/portable-ruby-version"), "../x\n").unwrap();
        assert!(portable_ruby_pin(&lib, false).is_err());
        let _ = std::fs::remove_dir_all(lib.parent().unwrap());
    }

    /// Homebrew's portable Ruby for an Apple silicon Mac, from where Homebrew downloads it:
    /// its sha256 checked, unpacked where Homebrew keeps it, then not downloaded again.
    /// (Network: skipped without it.)
    #[test]
    fn the_portable_ruby_downloaded_and_kept() {
        let lib = fake_library("portable");
        let ruby = match portable_ruby(&lib, true) {
            Ok(r) => r,
            Err(e) if format!("{e:#}").contains("couldn't reach") => {
                eprintln!("skipped: {e:#}");
                return;
            }
            Err(e) => panic!("{e:#}"),
        };
        assert_eq!(ruby, lib.join("Homebrew/vendor/portable-ruby/4.0.10/bin/ruby"));
        assert!(lib.join("Homebrew/vendor/portable-ruby/4.0.10/lib/ruby/gems/4.0.0/gems/fiddle-1.1.8/lib/fiddle.rb").is_file());
        // Kept: the same, with nothing fetched.
        assert_eq!(portable_ruby(&lib, true).unwrap(), ruby);
        let _ = std::fs::remove_dir_all(lib.parent().unwrap());
    }

    #[test]
    fn a_failure_said_plainly() {
        let said = "==> Running /bin/false\nnami-error: Failure while executing `/bin/false` exited with 1. (ErrorDuringExecution)\n";
        assert_eq!(failed("its postflight", said), "its postflight failed: Failure while executing `/bin/false` exited with 1. (ErrorDuringExecution)");
        assert_eq!(failed("its postflight", "Error: it broke\n/x/brew/Library/Homebrew/a.rb:1:in 'x'\n"), "its postflight failed: Error: it broke");
        assert_eq!(failed("its postflight", ""), "its postflight failed");
    }

    /// Ruby 4.0 on this computer (Linux has no portable Ruby for a Mac: one in PATH, such as nixpkgs' ruby_4_0), and
    /// Homebrew's cask code at BREW_COMMIT (downloaded once, into ~/.cache/nami/casks). Without
    /// either, the tests that run a cask's file are skipped.
    pub(crate) fn tools_here() -> Option<Tools> {
        let ruby = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("ruby")).find(|r| r.is_file()))?;
        let v = Command::new(&ruby).args(["-e", "print RUBY_VERSION"]).output().ok()?;
        if !String::from_utf8_lossy(&v.stdout).starts_with("4.0.") {
            eprintln!("skipped: no Ruby 4.0 here");
            return None;
        }
        let cache = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/nami/casks"))?;
        std::fs::create_dir_all(&cache).ok()?;
        match library_in(&cache) {
            Ok(library) => Some(Tools { ruby, library }),
            Err(e) => {
                eprintln!("skipped: {e:#}");
                None
            }
        }
    }

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-cask-ruby-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/taps").join(name)).unwrap()
    }

    /// nikitabobko/tap's AeroSpace, read by Homebrew's own cask code: its app, its program, its
    /// shells' completions and its postflight steps, as Homebrew's API would have them.
    #[test]
    fn aerospace_read_by_homebrews_code() {
        let Some(tools) = tools_here() else { return };
        let dir = scratch("aerospace");
        let v = evaluate(&tools, &fixture("nikitabobko-aerospace.rb"), "aerospace", &dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(v["version"], "0.22.1-Beta");
        assert_eq!(v["url"], "https://github.com/nikitabobko/AeroSpace/releases/download/v0.22.1-Beta/AeroSpace-v0.22.1-Beta.zip");
        let arts = v["artifacts"].as_array().unwrap();
        assert!(arts.iter().any(|a| a["app"] == serde_json::json!(["AeroSpace-v0.22.1-Beta/AeroSpace.app"])));
        assert!(arts.iter().any(|a| a["binary"] == serde_json::json!(["AeroSpace-v0.22.1-Beta/bin/aerospace"])));
        let steps = arts.iter().find_map(|a| a.get("postflight_steps")).unwrap();
        assert_eq!(steps[0]["steps"][0]["command"]["path"], "/usr/bin/xattr");
        assert_eq!(steps[0]["steps"][0]["allow_failure"], true);
        // Planned as any cask is, its postflight said.
        let here = super::super::Platform { arm: true, macos: (15, 1), linux: false };
        let mut c = super::super::Cask::read(&v, &here).unwrap();
        c.runs_code = true;
        let p = super::super::plan(&c, &here).unwrap();
        assert_eq!(p.apps[0].source, "AeroSpace-v0.22.1-Beta/AeroSpace.app");
        assert_eq!(p.programs, vec![super::super::Program { name: "aerospace".into(), source: "AeroSpace-v0.22.1-Beta/bin/aerospace".into(), ..Default::default() }]);
        assert_eq!(p.flights, ["postflight_steps"]);
        let old = super::super::Platform { arm: true, macos: (12, 6), linux: false };
        assert!(super::super::plan(&super::super::Cask::read(&v, &old).unwrap(), &old).unwrap_err().contains("needs macOS 13 or newer"));
    }

    /// What Homebrew loads on a Mac (its os/mac and extend/os/mac files, its cask code,
    /// utils/disclaim.rb) finds every library it needs here: fiddle above all, a gem bundled
    /// with Ruby 4.0, not one of its own.
    #[test]
    fn what_homebrew_loads_on_a_mac_is_here() {
        let Some(tools) = tools_here() else { return };
        let dir = scratch("loads");
        let (code, said) = run(&tools, "cask \"x\" do\nend\n", "x", &dir, "loads", &[], &[&dir], EVAL_FOR).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(code, Some(0), "missing: {said}");
    }

    /// Steps of a cask from Homebrew's API, with no file: run by Homebrew's step code on the
    /// download and apps; nami's own (quitting an app) left to nami; a failing step that must
    /// succeed fails the run.
    #[test]
    fn homebrews_steps_run_without_a_file() {
        let Some(tools) = tools_here() else { return };
        let dir = scratch("steps");
        let (staged, apps) = (dir.join("unpacked"), dir.join("stage/Applications"));
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::create_dir_all(apps.join("X.app")).unwrap();
        let cx = StepsContext { name: "X".into(), token: "x".into(), version: "1.0".into() };
        let steps = vec![
            serde_json::json!({ "type": "write", "path": { "base": "staged_path", "path": "made-{{version}}" }, "content": "hi" }),
            serde_json::json!({ "type": "run", "command": { "path": "/bin/sh" }, "args": ["-c", "echo ok > '{{appdir}}/X.app/ran'"] }),
            serde_json::json!({ "type": "terminate_process", "name": "/Applications/Nothing.app", "match": "full" }),
        ];
        run_steps(&tools, &cx, Phase::Postflight, &steps, &staged, &apps, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(staged.join("made-1.0")).unwrap(), "hi");
        assert_eq!(std::fs::read_to_string(apps.join("X.app/ran")).unwrap(), "ok\n");
        let fails = vec![serde_json::json!({ "type": "run", "command": { "path": "/nonexistent/program" } })];
        let e = run_steps(&tools, &cx, Phase::Postflight, &fails, &staged, &apps, &dir).unwrap_err().to_string();
        assert!(e.starts_with("its postflight steps failed"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A preflight and a postflight in Ruby, and steps: run on the download and the apps, as
    /// Homebrew runs them. A step that may fail doesn't fail the install; one that must, does.
    #[test]
    fn flights_run_as_homebrew_runs_them() {
        let Some(tools) = tools_here() else { return };
        let text = "cask \"agy\" do
  version \"1.0\"
  sha256 :no_check
  url \"https://example.org/agy.zip\"
  app \"Agy.app\"
  preflight do
    File.write(\"#{staged_path}/made-before\", \"hi\")
  end
  postflight do
    system_command \"/bin/sh\", args: [\"-c\", \"echo ok > '#{appdir}/Agy.app/made-after'\"]
  end
  postflight_steps do
    run \"/nonexistent/program\", must_succeed: false
  end
end
";
        let dir = scratch("flights");
        let (staged, apps) = (dir.join("unpacked"), dir.join("stage/Applications"));
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::create_dir_all(apps.join("Agy.app")).unwrap();
        let v = evaluate(&tools, text, "agy", &dir.join("eval")).unwrap();
        let kinds: Vec<String> = v["artifacts"].as_array().unwrap().iter().flat_map(|a| a.as_object().unwrap().keys().cloned()).filter(|k| k != "target").collect();
        assert_eq!(kinds, ["preflight", "app", "postflight_steps", "postflight"]);
        run_phase(&tools, text, "agy", Phase::Preflight, &staged, &apps, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(staged.join("made-before")).unwrap(), "hi");
        assert!(!apps.join("Agy.app/made-after").exists());
        run_phase(&tools, text, "agy", Phase::Postflight, &staged, &apps, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(apps.join("Agy.app/made-after")).unwrap(), "ok\n");
        // A step that must succeed, failing: the run fails, saying so.
        let must = text.replace(", must_succeed: false", "");
        let e = run_phase(&tools, &must, "agy", Phase::Postflight, &staged, &apps, &dir).unwrap_err().to_string();
        assert!(e.starts_with("its postflight failed"), "{e}");
        // A file that isn't the cask it's said to be.
        assert!(evaluate(&tools, text, "other", &dir.join("eval2")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
