//! A cask's install steps (`preflight_steps`, `postflight_steps`): Homebrew's steps as data,
//! read before anything runs. Each is one of three kinds:
//!
//! - nami's own: quitting an app at the path the cask names (`terminate_process` of
//!   `/Applications/X.app`, as Zoom's installer package opens Zoom), and a message (`warn`).
//!   nami does these itself, as the person: Homebrew's `pkill` would reach further.
//! - run by Homebrew's own code in nami's sandbox (ruby.rs): commands (`run`) and changes to the
//!   cask's download and apps (`move`, `remove`, `write`, `symlink`, `set_permissions`, ...).
//! - refused, by name: anything as root (`sudo: true`, `set_ownership`, a keychain's
//!   certificates), and anything outside the cask's download and apps (your home folder,
//!   Homebrew's own folders, its formulae).

use serde_json::Value;

/// A step nami does itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Own {
    /// Quit the app at `app` (an absolute path to a `.app`) if it's open: the person's own
    /// processes whose program is in it. Tried `attempts` times, a second apart.
    Quit { app: String, attempts: u32, must: bool, failure: Option<String> },
    /// Something its cask says as it's installed.
    Say(String),
}

impl Own {
    /// What it does, said plainly (the question, `nami info`).
    pub fn said(&self, when: &str) -> String {
        match self {
            Own::Quit { app, .. } => format!("quits {app} if it's open (your own), {when}"),
            Own::Say(m) => format!("says, {when}: {m}"),
        }
    }
}

/// Steps that change files: where they may point (their base, or a path that starts with one
/// of these places).
const FILE_STEPS: &[&str] = &["mkdir", "mkdir_p", "touch", "move", "move_children", "move_contents", "copy", "remove", "inreplace", "symlink", "write", "set_permissions", "change_dylib_id"];
const INSIDE_BASES: &[&str] = &["staged_path", "appdir", "temp", "relative"];
const INSIDE_TEMPLATES: &[&str] = &["{{staged_path}}", "{{appdir}}", "{{temp}}"];
/// A step's places, by its keys.
const PLACES: &[&str] = &["path", "source", "target", "paths", "stdout_path", "writable_paths"];

/// Each step of a `<kind>` artifact (its value, `[{ "steps": [...] }]`), sorted: those run in the
/// sandbox, and nami's own. Err: why nami doesn't run one, naming it.
pub fn sort(kind: &str, v: &Value) -> Result<(Vec<Value>, Vec<Own>), String> {
    let mut sandboxed = Vec::new();
    let mut own = Vec::new();
    let groups: Vec<&Value> = match v {
        Value::Array(a) => a.iter().collect(),
        other => vec![other],
    };
    for g in groups {
        let steps = g.get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
        for s in steps {
            let t = s.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
            let root = s.get("sudo").is_some_and(|x| x == &Value::Bool(true));
            match t.as_str() {
                _ if root => return Err(format!("its {kind} run a {t} step as root (sudo)")),
                "terminate_process" => own.push(quit(kind, &s)?),
                "warn" => own.push(Own::Say(s.get("message").and_then(Value::as_str).unwrap_or_default().to_string())),
                "run" => {
                    if let Some(p) = outside(&s, &["stdout_path", "writable_paths"]) {
                        return Err(format!("its {kind} run a command that writes to {p}, outside its download and apps"));
                    }
                    if s.get("command").and_then(|c| c.get("base")).and_then(Value::as_str).is_some_and(|b| b == "homebrew_prefix" || b.starts_with("formula")) {
                        return Err(format!("its {kind} run a program from Homebrew's own folder"));
                    }
                    sandboxed.push(s);
                }
                t if FILE_STEPS.contains(&t) => {
                    if let Some(p) = outside(&s, PLACES) {
                        return Err(format!("its {kind} change {p}, outside its download and apps"));
                    }
                    sandboxed.push(s);
                }
                "set_ownership" | "delete_keychain_certificate" => return Err(format!("its {kind} {}, which needs root", if t == "set_ownership" { "change who owns files" } else { "remove a certificate from a keychain" })),
                t => return Err(format!("its {kind} have a step nami doesn't run ({t})")),
            }
        }
    }
    Ok((sandboxed, own))
}

/// `terminate_process` of an app by its path (`match: full`, `/Applications/X.app`), as nami
/// quits it; any other is refused.
fn quit(kind: &str, s: &Value) -> Result<Own, String> {
    let name = s.get("name").and_then(Value::as_str).unwrap_or_default();
    let full = s.get("match").and_then(Value::as_str) == Some("full");
    let app_ok = name.starts_with('/') && name.ends_with(".app") && !name.contains("..") && !name.contains(['{', '*', '?', '\n']);
    if !full || !app_ok {
        return Err(format!("its {kind} stop processes by their name ({name}), not an app by its path"));
    }
    let attempts = s.get("attempts").and_then(Value::as_u64).unwrap_or(1).clamp(1, 10) as u32;
    let must = s.get("must_succeed") == Some(&Value::Bool(true));
    let failure = s.get("failure_message").and_then(Value::as_str).map(String::from);
    Ok(Own::Quit { app: name.to_string(), attempts, must, failure })
}

/// The first of a step's places (`keys`) outside the cask's download and apps, said.
fn outside(s: &Value, keys: &[&str]) -> Option<String> {
    let mut specs = Vec::new();
    for k in keys {
        match s.get(*k) {
            Some(Value::Array(a)) => specs.extend(a.iter()),
            Some(v @ Value::Object(_)) => specs.push(v),
            _ => {}
        }
    }
    for spec in specs {
        let path = spec.get("path").and_then(Value::as_str).unwrap_or_default();
        let base = spec.get("base").and_then(Value::as_str);
        let inside = match base {
            Some(b) if INSIDE_BASES.contains(&b) => !path.split('/').any(|c| c == ".."),
            Some(_) => false,
            None => INSIDE_TEMPLATES.iter().any(|t| path.starts_with(t)) && !path.split('/').any(|c| c == ".."),
        };
        if !inside {
            return Some(match base {
                Some("home") => format!("~/{path} in your home folder"),
                Some("homebrew_prefix") => format!("{path} in Homebrew's folder"),
                Some("caskroom_path") => format!("{path} in Homebrew's Caskroom"),
                Some(b) if b.starts_with("formula") => format!("{path} in one of Homebrew's formulae"),
                _ => path.to_string(),
            });
        }
    }
    None
}

/// The person nami quits an app for: this process's, or as root the person who asked (the
/// daemon's `NAMI_FOR`, sudo's `SUDO_USER`). None: nobody to quit it for.
pub fn person_uid() -> Option<u32> {
    if !crate::profile::is_root() {
        return Some(crate::sys::euid());
    }
    let name = std::env::var("NAMI_FOR").ok().or_else(|| std::env::var("SUDO_USER").ok()).filter(|n| !n.is_empty() && n != "root")?;
    crate::profile::uid_of(&name)
}

/// Of `ps`'s lines (`<pid> <uid> <program>`), the processes of `uid` whose program is in `app`.
pub fn in_app(ps: &str, app: &str, uid: u32) -> Vec<i32> {
    let inside = format!("{}/", app.trim_end_matches('/'));
    ps.lines()
        .filter_map(|l| {
            let mut w = l.trim_start().splitn(3, char::is_whitespace);
            let pid: i32 = w.next()?.parse().ok()?;
            let owner: u32 = w.next()?.trim().parse().ok()?;
            let program = w.next()?.trim_start();
            (owner == uid && program.starts_with(&inside) && pid > 1).then_some(pid)
        })
        .collect()
}

/// Quits the app at `app`, as `Own::Quit` says: SIGTERM to the person's processes in it, as
/// Homebrew's `pkill` sends, then a second's wait, up to `attempts` times. Err: still open
/// after them all.
pub fn quit_app(app: &str, attempts: u32) -> Result<(), String> {
    let Some(uid) = person_uid() else { return Ok(()) };
    let list = || -> Vec<i32> {
        let out = std::process::Command::new("/bin/ps").args(["-axo", "pid=,uid=,comm="]).output();
        out.ok().map(|o| in_app(&String::from_utf8_lossy(&o.stdout), app, uid)).unwrap_or_default()
    };
    for _ in 0..attempts.max(1) {
        let open = list();
        if open.is_empty() {
            return Ok(());
        }
        for pid in open {
            // SAFETY: kill(2) with a pid and a signal number; nothing is borrowed.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    if list().is_empty() { Ok(()) } else { Err(format!("{app} is still open")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Zoom's postflight steps, as Homebrew's API has them: nami's own, quitting the app.
    #[test]
    fn zooms_step_is_naming_its_app() {
        let v = json!([{ "steps": [{ "name": "/Applications/zoom.us.app", "match": "full", "attempts": 3, "notices": ["The Zoom package postinstall script launches the Zoom app"], "failure_message": "Unable to forcibly close zoom.us.app", "type": "terminate_process" }] }]);
        let (sandboxed, own) = sort("postflight_steps", &v).unwrap();
        assert!(sandboxed.is_empty());
        assert_eq!(own, [Own::Quit { app: "/Applications/zoom.us.app".into(), attempts: 3, must: false, failure: Some("Unable to forcibly close zoom.us.app".into()) }]);
        assert_eq!(own[0].said("after its installer runs"), "quits /Applications/zoom.us.app if it's open (your own), after its installer runs");
    }

    #[test]
    fn steps_sorted_and_refused_by_name() {
        let ok = json!([{ "steps": [
            { "type": "run", "command": { "path": "/usr/bin/xattr" }, "args": ["-d", "com.apple.quarantine", "{{appdir}}/X.app"], "allow_failure": true },
            { "type": "move_contents", "source": { "base": "staged_path", "path": "." }, "target": { "base": "staged_path", "path": "Chatty" } },
            { "type": "write", "path": { "base": "staged_path", "path": "unload.sh" }, "content": "x" },
            { "type": "set_permissions", "paths": [{ "base": "staged_path", "path": "X.app" }], "permissions": "a+x" },
            { "type": "warn", "message": "hi" },
        ] }]);
        let (sandboxed, own) = sort("postflight_steps", &ok).unwrap();
        assert_eq!(sandboxed.len(), 4);
        assert_eq!(own, [Own::Say("hi".into())]);
        let refused = |step: Value| sort("preflight_steps", &json!([{ "steps": [step] }])).unwrap_err();
        assert_eq!(refused(json!({ "type": "run", "sudo": true, "command": { "path": "/bin/x" } })), "its preflight_steps run a run step as root (sudo)");
        assert!(refused(json!({ "type": "mkdir_p", "path": { "base": "home", "path": "Library/X" } })).contains("~/Library/X in your home folder"));
        assert!(refused(json!({ "type": "symlink", "source": { "base": "staged_path", "path": "a" }, "target": { "base": "homebrew_prefix", "path": "share/a" } })).contains("in Homebrew's folder"));
        assert!(refused(json!({ "type": "set_ownership", "paths": [] })).contains("which needs root"));
        assert!(refused(json!({ "type": "touch", "path": { "path": "~/.x" } })).contains("change ~/.x, outside"));
        assert!(refused(json!({ "type": "touch", "path": { "base": "staged_path", "path": "../../x" } })).contains("outside"));
        assert!(refused(json!({ "type": "terminate_process", "name": "Zoom" })).contains("by their name (Zoom)"));
        assert!(refused(json!({ "type": "terminate_process", "name": "/Applications/x.app", "match": "full", "sudo": true })).contains("as root"));
        assert!(refused(json!({ "type": "bootstrap_cpython" })).contains("(bootstrap_cpython)"));
        assert!(refused(json!({ "type": "run", "command": { "base": "homebrew_prefix", "path": "bin/x" } })).contains("Homebrew's own folder"));
        assert!(refused(json!({ "type": "run", "command": { "path": "/bin/sh" }, "writable_paths": [{ "path": "/etc" }] })).contains("writes to /etc"));
    }

    #[test]
    fn the_persons_processes_in_the_app() {
        let ps = "  1   0 /sbin/launchd\n 501 501 /Applications/zoom.us.app/Contents/MacOS/zoom.us\n 502 0 /Applications/zoom.us.app/Contents/MacOS/root\n 503 501 /Applications/zoom.us.application/x\n 504 501 /Applications/Other.app/Contents/MacOS/x\n";
        assert_eq!(in_app(ps, "/Applications/zoom.us.app", 501), [501]);
    }
}
