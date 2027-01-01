//! What passes between Settings and the desktop about installs, as files in $XDG_RUNTIME_DIR.
//! Settings does the installing, one app at a time (`jobs`).
//! - `nami-gui-installs`: a `<ms> <attr>` line per app asked for (e.g. from the launcher);
//!   the running Settings reads and empties it.
//! - `nami-gui-jobs.json`: how each of Settings' installs is going, rewritten on every change.
//!
//! The one that's going is nami in a process of its own, which goes on when Settings ends: what it
//! says and how it ended are in ~/.local/state/nami/gui-job (`Kept`), for the next Settings.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Told {
    pub attr: String,
    pub kind: String,
    /// "waiting", "going", "done" or "failed".
    pub state: String,
    #[serde(default)]
    pub said: String,
    /// ms since 1970.
    pub asked: u64,
    /// Kept so a later Settings can retry after this one has gone.
    #[serde(default)]
    pub file: PathBuf,
    #[serde(default)]
    pub ops: Vec<Value>,
    /// The Settings that does it; 0 from one before it was said.
    #[serde(default)]
    pub pid: u32,
}

/// What's said of an install whose Settings ended before it did.
pub const ENDED: &str = "Settings closed before it finished";

impl Told {
    /// As its own process has it, when it's still to do and `alive` says its Settings is gone;
    /// failed without one.
    fn settled(mut self, alive: impl Fn(u32) -> bool, kept: Option<&Kept>) -> Told {
        if matches!(self.state.as_str(), "waiting" | "going") && !alive(self.pid) {
            if let Some(kept) = kept.filter(|k| self.state == "going" && k.attr == self.attr) {
                match kept.now() {
                    Now::Going => return self,
                    Now::Ended(Ok(())) if !kept.left_out() => {
                        self.state = "done".into();
                        return self;
                    }
                    Now::Ended(end) => {
                        self.state = "failed".into();
                        self.said = end.err().unwrap_or_else(|| ENDED.into());
                        return self;
                    }
                    Now::Gone => {}
                }
            }
            self.state = "failed".into();
            self.said = ENDED.into();
        }
        self
    }
}

/// Whether process `pid` is a Settings still: its number may be another program's by now.
fn is_settings(pid: u32) -> bool {
    pid != 0 && std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim().starts_with("nami-gui") || c.trim().starts_with(".nami-gui"))
}

/// An older line is from a Settings that never started, so it's dropped.
const FRESH_MS: u64 = 2 * 60 * 1000;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn runtime(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(name))
}

pub fn ask(attr: &str) -> Result<(), String> {
    use std::io::Write;
    let file = runtime("nami-gui-installs").ok_or("no XDG_RUNTIME_DIR")?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    writeln!(f, "{} {attr}", now_ms()).map_err(|e| e.to_string())
}

/// Renamed away first, so each request is taken once.
pub fn take_asked() -> Vec<String> {
    let Some(file) = runtime("nami-gui-installs") else { return Vec::new() };
    let taking = file.with_extension("taking");
    if std::fs::rename(&file, &taking).is_err() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(&taking).unwrap_or_default();
    let _ = std::fs::remove_file(&taking);
    asked_in(&text, now_ms())
}

fn asked_in(text: &str, now: u64) -> Vec<String> {
    let mut asked: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some((at, attr)) = line.trim().split_once(' ') else { continue };
        let fresh = at.parse::<u64>().is_ok_and(|at| at + FRESH_MS >= now);
        // Flathub ids look like `flathub:org.example.App`.
        let name_ok = !attr.is_empty() && attr.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+:".contains(c));
        if fresh && name_ok && !asked.iter().any(|a| a == attr) {
            asked.push(attr.to_string());
        }
    }
    asked
}

pub fn read() -> Vec<Told> {
    let Some(file) = runtime("nami-gui-jobs.json") else { return Vec::new() };
    let all: Vec<Told> = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let kept = kept();
    all.into_iter().map(|t| t.settled(is_settings, kept.as_ref())).collect()
}

/// A file set aside while an install runs: its text meanwhile, as last applied, and after (it
/// worked or failed).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Held {
    pub file: PathBuf,
    pub written: String,
    pub applied: String,
    pub ok: String,
    pub failed: String,
}

/// The install that's going, on disk: all that the next Settings needs to go on with it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Kept {
    pub attr: String,
    pub kind: String,
    pub file: PathBuf,
    pub ops: Vec<Value>,
    pub asked: u64,
    #[serde(default)]
    pub approved: Option<String>,
    pub held: Vec<Held>,
    /// The Settings that does it.
    pub pid: u32,
    /// Where it is; not written.
    #[serde(skip)]
    pub at: PathBuf,
}

#[derive(Debug, PartialEq)]
pub enum Now {
    Going,
    Ended(Result<(), String>),
    /// It didn't end, and isn't running: the person logged out, or the computer went off.
    Gone,
}

/// Where the install that's going is kept; None where its process can't be told from another's.
pub fn job_folder() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    Some(state.join("nami/gui-job"))
}

pub fn kept() -> Option<Kept> {
    kept_in(&job_folder()?)
}

fn kept_in(at: &Path) -> Option<Kept> {
    let kept: Kept = serde_json::from_slice(&std::fs::read(at.join("job.json")).ok()?).ok()?;
    Some(Kept { at: at.to_path_buf(), ..kept })
}

impl Kept {
    /// Whether the Settings that started it is still there, and has it.
    pub fn owned(&self) -> bool {
        self.pid != std::process::id() && is_settings(self.pid)
    }

    /// (The files' text is in it: for the person alone.)
    pub fn write(&self) -> std::io::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.at)?;
        let new = self.at.join("job.new");
        let _ = std::fs::remove_file(&new);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
        std::io::Write::write_all(&mut f, &serde_json::to_vec(self)?)?;
        std::fs::rename(new, self.at.join("job.json"))
    }

    pub fn now(&self) -> Now {
        // Cut off only if it's so twice: a process that's starting or ending can look like none.
        match self.seen() {
            Now::Gone => {
                std::thread::sleep(std::time::Duration::from_millis(50));
                self.seen()
            }
            now => now,
        }
    }

    fn seen(&self) -> Now {
        // (Read before the end is looked for: it may end in between.)
        let running = self.running();
        match std::fs::read_to_string(self.at.join("end")) {
            Ok(code) if code.trim() == "0" => Now::Ended(Ok(())),
            Ok(_) => Now::Ended(Err(last_lines(&std::fs::read_to_string(self.at.join("err")).unwrap_or_default()))),
            Err(_) if running => Now::Going,
            Err(_) => Now::Gone,
        }
    }

    /// Its process, by its number and its folder in its arguments.
    fn running(&self) -> bool {
        let Some(pid) = std::fs::read_to_string(self.at.join("pid")).ok().and_then(|p| p.trim().parse::<u32>().ok()) else { return false };
        let at = self.at.to_string_lossy();
        match std::fs::read(format!("/proc/{pid}/cmdline")) {
            // As it starts and ends it has no arguments for a moment. (Another's, or the kernel's, isn't it.)
            Ok(c) if c.is_empty() => {
                use std::os::unix::fs::MetadataExt;
                let mine = std::fs::metadata(format!("/proc/{pid}")).is_ok_and(|m| m.uid() == unsafe { libc::getuid() });
                mine && std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.rsplit(") ").next().unwrap_or_default().starts_with(['Z', 'X']))
            }
            Ok(c) => c.split(|b| *b == 0).any(|a| a == at.as_bytes()),
            Err(_) => false,
        }
    }

    /// nami went on without it ("leaving out krita: ...").
    fn left_out(&self) -> bool {
        let left = format!("leaving out {}:", self.attr);
        ["out", "err"].iter().any(|f| std::fs::read_to_string(self.at.join(f)).is_ok_and(|t| t.contains(&left)))
    }

    /// Runs `program` with its output and how it ended in files: no pipe to Settings, whose end
    /// would end it too.
    pub fn start(&self, program: &std::ffi::OsStr, args: &[String]) -> std::io::Result<()> {
        use std::os::unix::process::CommandExt;
        for f in ["out", "err", "end", "pid"] {
            let _ = std::fs::remove_file(self.at.join(f));
        }
        // (`exit` last: a shell becomes its last command, which wouldn't look like the job.)
        const RUN: &str = r#"at=$1; shift; umask 077; echo $$ >"$at/pid.sh"; mv "$at/pid.sh" "$at/pid"; "$@" >"$at/out" 2>"$at/err" </dev/null; echo $? >"$at/end.new"; mv "$at/end.new" "$at/end"; exit 0"#;
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", RUN, "sh"]).arg(&self.at).arg(program).args(args);
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).process_group(0);
        let mut child = cmd.spawn()?;
        // (Known before the shell gets to say it. Never half written: it would look ended.)
        let new = self.at.join("pid.new");
        let _ = std::fs::write(&new, child.id().to_string()).and_then(|()| std::fs::rename(&new, self.at.join("pid")));
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    /// What it says, from its first line, until it ended. `say` is false when nobody listens.
    pub fn follow(&self, mut say: impl FnMut(String) -> bool) -> Result<(), String> {
        let mut read = [(self.at.join("out"), 0usize), (self.at.join("err"), 0)];
        loop {
            let now = self.now();
            for (file, at) in &mut read {
                let all = std::fs::read(&*file).unwrap_or_default();
                let new = all.get(*at..).unwrap_or_default();
                let whole = if now == Now::Going { new.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1) } else { new.len() };
                *at += whole;
                for line in String::from_utf8_lossy(&new[..whole]).lines() {
                    if !say(line.to_string()) {
                        return Err(String::new());
                    }
                }
            }
            match now {
                Now::Going => std::thread::sleep(std::time::Duration::from_millis(150)),
                Now::Ended(end) => return end,
                Now::Gone => return Err(ENDED.into()),
            }
        }
    }

    pub fn forget(&self) {
        let _ = std::fs::remove_file(self.at.join("job.json"));
        for f in ["out", "err", "end", "pid"] {
            let _ = std::fs::remove_file(self.at.join(f));
        }
    }
}

/// What nami said as it failed: its last lines, without its notes, which aren't what went wrong.
pub fn last_lines(said: &str) -> String {
    let all: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
    let plain: Vec<&str> = all.iter().copied().filter(|l| !l.starts_with("note: ")).collect();
    let said = if plain.is_empty() { all } else { plain };
    said[said.len().saturating_sub(6)..].join("\n")
}

/// Written to a temporary file and renamed, so readers never see half.
pub fn write(all: &[Told]) {
    let Some(file) = runtime("nami-gui-jobs.json") else { return };
    let new = file.with_extension("new");
    if serde_json::to_vec(all).ok().is_some_and(|text| std::fs::write(&new, text).is_ok()) {
        let _ = std::fs::rename(&new, &file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_whose_settings_ended_failed() {
        let told = |state: &str, pid| Told { attr: "gimp".into(), kind: "install".into(), state: state.into(), said: String::new(), asked: 1, file: PathBuf::new(), ops: Vec::new(), pid };
        let alive = |pid| pid == 7;
        for state in ["waiting", "going"] {
            assert_eq!(told(state, 7).settled(alive, None).state, state);
            let t = told(state, 8).settled(alive, None);
            assert_eq!((t.state.as_str(), t.said.as_str()), ("failed", ENDED));
        }
        assert_eq!(told("done", 8).settled(alive, None).state, "done");
        assert!(!is_settings(0) && !is_settings(std::process::id()) || std::env::current_exe().is_ok_and(|e| e.file_name().is_some_and(|n| n.to_string_lossy().starts_with("nami"))));
        // One written before it said whose.
        let old: Told = serde_json::from_str(r#"{"attr":"gimp","kind":"install","state":"going","asked":1}"#).unwrap();
        assert_eq!(old.settled(alive, None).state, "failed");
    }

    #[test]
    fn only_whats_fresh_and_a_name_is_asked() {
        let now = 10_000_000;
        let text = format!("{} xterm\n{} geogebra\n{} old\n{} rm -rf\n{} xterm\nnonsense\n{} flathub:com.github.tchx84.Flatseal\n{} a;b\n", now - 5, now, now - FRESH_MS - 1, now, now, now, now);
        assert_eq!(asked_in(&text, now), vec!["xterm", "geogebra", "flathub:com.github.tchx84.Flatseal"]);
    }

    fn folder(name: &str) -> PathBuf {
        let at = std::env::temp_dir().join(format!("nami-gui-job-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        at
    }

    /// What's in the job's folder, and what its process is.
    #[cfg(target_os = "linux")]
    fn told(at: &Path) -> String {
        let read = |p: PathBuf| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).replace('\0', " "));
        let pid = read(at.join("pid")).unwrap_or_default();
        let files: Vec<_> = std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
        let of = |f: &str| read(PathBuf::from(format!("/proc/{}/{f}", pid.trim())));
        format!("{files:?} pid {pid:?} err {:?} cmdline {:?} stat {:?}", read(at.join("err")), of("cmdline"), of("stat"))
    }

    fn a_job(at: &Path) -> Kept {
        Kept { attr: "gimp".into(), kind: "install".into(), file: "/home/ada/user.nami".into(), ops: vec![], asked: 1, approved: None, held: vec![], pid: 0, at: at.to_path_buf() }
    }

    fn sh(script: &str) -> Vec<String> {
        vec!["-c".into(), script.into()]
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_next_settings_hears_it_from_the_start() {
        let at = folder("next");
        let job = a_job(&at);
        job.write().unwrap();
        job.start("sh".as_ref(), &sh("echo one; echo two >&2; sleep 0.6; echo three")).unwrap();
        let next = kept_in(&at).unwrap();
        assert_eq!((next.now(), &next), (Now::Going, &job));
        let told = Told { attr: "gimp".into(), kind: "install".into(), state: "going".into(), said: String::new(), asked: 1, file: PathBuf::new(), ops: Vec::new(), pid: 8 };
        assert_eq!(told.clone().settled(|_| false, Some(&next)).state, "going");
        let mut said = Vec::new();
        assert_eq!(next.follow(|l| { said.push(l); true }), Ok(()));
        said.sort();
        assert_eq!(said, ["one", "three", "two"]);
        assert_eq!(told.clone().settled(|_| false, Some(&next)).state, "done");
        // Not one that was only waiting, nor another app's.
        assert_eq!(Told { state: "waiting".into(), ..told.clone() }.settled(|_| false, Some(&next)).state, "failed");
        assert_eq!(Told { attr: "krita".into(), ..told }.settled(|_| false, Some(&next)).state, "failed");
        next.forget();
        assert!(kept_in(&at).is_none());
        let _ = std::fs::remove_dir_all(at);
    }

    /// Run by the next test, in a process of its own: a Settings that waits for its install.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn a_settings_that_is_killed() {
        let Some(at) = std::env::var_os("NAMI_TEST_JOB") else { return };
        let job = a_job(Path::new(&at));
        job.write().unwrap();
        let script = format!("echo one; sleep 1.5; echo two; echo three >&2; touch '{}'", job.at.join("installed").display());
        job.start("sh".as_ref(), &sh(&script)).unwrap();
        let _ = job.follow(|l| { println!("{l}"); true });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_install_outlives_its_settings() {
        let at = folder("killed");
        let name = format!("{}::a_settings_that_is_killed", module_path!().split_once("::").unwrap().1);
        let mut settings = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--ignored", "--nocapture"])
            .env("NAMI_TEST_JOB", &at)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !std::fs::read_to_string(at.join("out")).is_ok_and(|t| t.contains("one")) {
            assert!(std::time::Instant::now() < until, "it never started");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        settings.kill().unwrap();
        settings.wait().unwrap();
        assert!(!at.join("installed").exists());
        let next = kept_in(&at).unwrap();
        assert_eq!(next.now(), Now::Going);
        let mut said = Vec::new();
        assert_eq!(next.follow(|l| { said.push(l); true }), Ok(()));
        said.sort();
        assert_eq!(said, ["one", "three", "two"]);
        assert!(at.join("installed").exists());
        let _ = std::fs::remove_dir_all(at);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn it_never_looks_ended_as_it_starts() {
        let at = folder("starts");
        let job = a_job(&at);
        job.write().unwrap();
        for _ in 0..40 {
            job.start("true".as_ref(), &[]).unwrap();
            loop {
                match job.now() {
                    Now::Going => {}
                    end => break assert_eq!(end, Now::Ended(Ok(())), "{}", told(&at)),
                }
            }
        }
        let _ = std::fs::remove_dir_all(at);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn one_that_failed_or_was_cut_off() {
        let at = folder("cut");
        let job = a_job(&at);
        job.write().unwrap();
        job.start("sh".as_ref(), &sh("echo 'note: a file' >&2; echo 'error: no room' >&2; exit 3")).unwrap();
        assert_eq!(job.follow(|_| true), Err("error: no room".into()));
        job.start("sh".as_ref(), &sh("sleep 30")).unwrap();
        let pid = std::fs::read_to_string(at.join("pid")).unwrap();
        assert_eq!(job.now(), Now::Going);
        // (Its group: the computer going off ends both.)
        assert!(std::process::Command::new("kill").args(["-KILL", "--", &format!("-{}", pid.trim())]).status().unwrap().success());
        assert_eq!(job.follow(|_| true), Err(ENDED.into()));
        assert_eq!(job.now(), Now::Gone);
        let _ = std::fs::remove_dir_all(at);
    }
}
