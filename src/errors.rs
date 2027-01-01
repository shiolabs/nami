//! nami's errors for scripts and agents: with `--json`, a failed command prints
//! `{"error": {"code": "...", "message": "...", "hint": "..."}}` on stdout as well as its
//! plain message on stderr. The codes are few and stable (`CODES`, `nami help json`): a new
//! kind of failure gets one of these, not a new code. An error without one is classified
//! by its words, since it may have come through the daemon as text.

use std::fmt;

/// What went wrong, in a word a program can match on. Each is described in `CODES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    InvalidArgs,
    NotFound,
    InvalidFile,
    NeedsAdmin,
    NeedsInput,
    NeedsPerson,
    Network,
    Conflict,
    Denied,
    NotRunning,
    Unsupported,
    Failed,
}

/// Every code, with what it means, as the docs list them.
pub const CODES: &[(Code, &str)] = &[
    (Code::InvalidArgs, "The command line or a value on it is wrong."),
    (Code::NotFound, "A package, file, change, window, network or page that isn't there."),
    (Code::InvalidFile, "A nami file has an error in it."),
    (Code::NeedsAdmin, "It changes the computer for everyone: an administrator's password is needed."),
    (Code::NeedsInput, "It would ask a question and nobody can answer: pass the answer as a flag (--yes, --password-stdin)."),
    (Code::NeedsPerson, "An agent may not do it without a person (agents.nami): nothing was changed. Ask the person, or propose it if requests are on."),
    (Code::Network, "No connection, or a download failed. Trying again later may work."),
    (Code::Conflict, "Something else is changing it, it changed meanwhile, or it already exists."),
    (Code::Denied, "Refused: a wrong password, or not allowed."),
    (Code::NotRunning, "The namiOS desktop isn't running in this session."),
    (Code::Unsupported, "Not on this computer: no hardware for it, or not namiOS."),
    (Code::Failed, "Anything else."),
];

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidArgs => "invalid_args",
            Code::NotFound => "not_found",
            Code::InvalidFile => "invalid_file",
            Code::NeedsAdmin => "needs_admin",
            Code::NeedsInput => "needs_input",
            Code::NeedsPerson => "needs_person",
            Code::Network => "network",
            Code::Conflict => "conflict",
            Code::Denied => "denied",
            Code::NotRunning => "not_running",
            Code::Unsupported => "unsupported",
            Code::Failed => "failed",
        }
    }

    pub fn of_str(word: &str) -> Option<Code> {
        CODES.iter().map(|(c, _)| *c).find(|c| c.as_str() == word)
    }

    /// The exit code, one per code: 2 for the command line, as clap's; 75 for the network
    /// (EX_TEMPFAIL); 77 for needing an administrator or a person (EX_NOPERM, shared); 1 for
    /// anything else.
    pub fn exit_code(self) -> i32 {
        match self {
            Code::Failed => 1,
            Code::InvalidArgs => 2,
            Code::NotFound => 3,
            Code::InvalidFile => 4,
            Code::NeedsInput => 5,
            Code::Conflict => 6,
            Code::Denied => 7,
            Code::NotRunning => 8,
            Code::Unsupported => 9,
            Code::Network => 75,
            Code::NeedsAdmin | Code::NeedsPerson => 77,
        }
    }

    /// What to do about it, when the error doesn't say.
    fn hint(self) -> Option<&'static str> {
        match self {
            Code::NeedsAdmin => Some("Run it as an administrator, or ask one; Settings asks for their password."),
            Code::NeedsPerson => Some("Ask the person, or an administrator with `nami propose`."),
            Code::NeedsInput => Some("Pass the answer as a flag (--yes, --password-stdin); see the command's --help."),
            Code::Network => Some("Check the connection and try again."),
            Code::InvalidFile => Some("`nami check <file>` lists what's wrong, with line numbers."),
            Code::NotRunning => Some("Run it in the namiOS session of the person logged in (XDG_RUNTIME_DIR set)."),
            _ => None,
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug)]
pub struct Coded {
    pub code: Code,
    pub message: String,
    pub hint: Option<String>,
    /// Which failure of its code it is (`REASONS`), when nami knows.
    pub reason: Option<&'static str>,
    /// More for scripts: `file`, `line`, `pointer`, `fix`, `choices`, `problems`.
    pub data: Option<serde_json::Value>,
}

impl fmt::Display for Coded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Coded {}

pub fn coded(code: Code, message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Coded { code, message: message.into(), hint: None, reason: None, data: None })
}

pub fn coded_hint(code: Code, message: impl Into<String>, hint: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Coded { code, message: message.into(), hint: Some(hint.into()), reason: None, data: None })
}

/// An error with its reason and more for scripts (an object: its fields go in `error`).
pub fn reasoned(code: Code, reason: &'static str, message: impl Into<String>, hint: impl Into<String>, data: serde_json::Value) -> anyhow::Error {
    anyhow::Error::new(Coded { code, message: message.into(), hint: Some(hint.into()), reason: Some(reason), data: Some(data) })
}

/// A YAML mistake in file `name`, at its line (`user.nami:3: ...`), with what to do.
pub fn yaml_mistake(name: &str, m: crate::yaml_text::Mistake) -> anyhow::Error {
    let at = if m.line == 0 { name.to_string() } else { format!("{name}:{}", m.line) };
    anyhow::Error::new(Coded { code: Code::InvalidFile, message: format!("{at}: {}", m.message), hint: m.hint, reason: Some("invalid_value"), data: Some(serde_json::json!({ "file": name, "line": m.line })) })
}

/// Whether an error is the network's, by its words, since it may have come through the
/// daemon as text.
pub fn offline(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "dns", "resolve", "name or service not known", "temporary failure in name resolution", "network is unreachable", "connection refused", "connection reset", "timed out", "could not connect", "failed to connect", "no route to host", "couldn't reach",
    ]
    .iter()
    .any(|w| t.contains(w))
}

const DAEMON_START: &str = if crate::index::MAC {
    "Start it with `sudo launchctl bootstrap system /Library/LaunchDaemons/dev.namios.daemon.plist`, or `sudo nami self-update`."
} else {
    "Start it with `sudo systemctl start nami-daemon`."
};
/// How the daemon, which other accounts' nami needs, is started on this computer.
pub fn daemon_start() -> &'static str {
    let there = |p: &str| std::path::Path::new(p).exists();
    if !cfg!(test) && !crate::index::MAC && !there("/run/systemd/system") {
        for (script, start) in [("/etc/init.d/nami-daemon", "Start it with `sudo rc-service nami-daemon start`."), ("/etc/sv/nami-daemon", "Start it with `sudo sv up nami-daemon`.")] {
            if there(script) {
                return start;
            }
        }
    }
    start_of(cfg!(test) || crate::index::MAC || there("/run/systemd/system"), || std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default())
}

fn start_of(service_manager: bool, kernel: impl Fn() -> String) -> &'static str {
    if service_manager {
        DAEMON_START
    } else if kernel().to_lowercase().contains("microsoft") {
        "WSL runs without systemd, which starts the daemon. Add `systemd=true` under `[boot]` in /etc/wsl.conf, then run `wsl --shutdown` in Windows."
    } else {
        "This computer has no init system nami knows: run `nami daemon` as root, or nami itself as root."
    }
}

/// An error as people read it: the system's words for common ones in plain ones, a cause
/// said once, not twice, and what to do when there's something.
pub fn plain(text: &str, hint: Option<String>) -> (String, Option<String>) {
    let mut t = text.to_string();
    while let Some(at) = t.find(" (os error ") {
        match t[at..].find(')') {
            Some(end) => t.replace_range(at..at + end + 1, ""),
            None => break,
        }
    }
    if let Some(host) = t.split("dns name '").nth(1).and_then(|r| r.split(['\'', ':']).next()).filter(|h| !h.is_empty()) {
        let what = t.split(": ").next().unwrap_or_default();
        let what = match what.strip_prefix("fetching ") {
            Some(url) => format!("can't download {}", url.rsplit('/').find(|s| !s.is_empty()).unwrap_or(url)),
            None => what.to_string(),
        };
        return (format!("{what}: couldn't reach {host}"), Some("Check that this computer is online, then try again.".into()));
    }
    if t.contains("connecting to the nami daemon") && (t.contains("Connection refused") || t.contains("No such file")) {
        return ("the nami daemon isn't running".into(), Some(daemon_start().into()));
    }
    for (system, plain) in [
        ("No such file or directory", "it doesn't exist"),
        ("Permission denied", "permission denied"),
        ("Read-only file system", "it can't be changed (a read-only disk)"),
        ("No space left on device", "the disk is full"),
        ("Directory not empty", "the folder isn't empty"),
        ("File exists", "it's already there"),
    ] {
        t = t.replace(system, plain);
    }
    // `reading x: it doesn't exist` -> `x doesn't exist`.
    for (verb, now) in [("reading ", "can't read "), ("writing ", "can't write "), ("opening ", "can't open ")] {
        if let Some(rest) = t.strip_prefix(verb) {
            t = match rest.split_once(": it doesn't exist") {
                Some((what, after)) if !what.contains(": ") => format!("{what} doesn't exist{after}"),
                _ => format!("{now}{rest}"),
            };
            break;
        }
    }
    let mut parts: Vec<&str> = Vec::new();
    for p in t.split(": ") {
        if p.len() < 12 || !parts.contains(&p) {
            parts.push(p);
        }
    }
    let t = parts.join(": ");
    let hint = hint.or_else(|| t.contains("permission denied").then(|| "It needs an administrator: try it with `sudo`.".to_string()));
    (t, hint)
}

pub fn classify(e: &anyhow::Error) -> (Code, Option<String>) {
    for cause in e.chain() {
        if let Some(c) = cause.downcast_ref::<Coded>() {
            return (c.code, c.hint.clone().or_else(|| c.code.hint().map(str::to_string)));
        }
        if let Some(m) = cause.downcast_ref::<crate::yaml_text::Mistake>() {
            return (Code::InvalidFile, m.hint.clone().or_else(|| Code::InvalidFile.hint().map(str::to_string)));
        }
    }
    let code = e.chain().find_map(|cause| {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind::*;
            return match io.kind() {
                NotFound => Some(Code::NotFound),
                PermissionDenied => Some(Code::Denied),
                AlreadyExists => Some(Code::Conflict),
                ConnectionRefused | ConnectionReset | ConnectionAborted | NotConnected | TimedOut | HostUnreachable | NetworkUnreachable | NetworkDown => Some(Code::Network),
                _ => None,
            };
        }
        if cause.downcast_ref::<serde_yaml::Error>().is_some() {
            return Some(Code::InvalidFile);
        }
        None
    });
    let text = format!("{e:#}");
    if text.contains("No space left on device") {
        return (Code::Failed, Some("Free some space on its disk: `nami gc` removes packages no change uses.".into()));
    }
    let code = code.unwrap_or_else(|| by_words(&text));
    (code, code.hint().map(str::to_string))
}

/// A code by an error's words alone: one that came through the daemon is only text.
pub fn by_words(text: &str) -> Code {
    let t = text.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if t.contains("may not do this without a person") {
        Code::NeedsPerson
    } else if t.contains("hasn't been tried") || t.contains("failed its try") {
        Code::Denied
    } else if offline(text) || any(&["download", "http error", "status code 5", "certificate"]) && any(&["fail", "couldn't", "error"]) {
        Code::Network
    } else if any(&["administrator", "admin's password", "needs root", "as root", "run with sudo", "permission denied (are you root"]) {
        Code::NeedsAdmin
    } else if any(&["run in a terminal", "no terminal to ask", "pass --yes", "or pass --yes", "nobody to answer"]) {
        Code::NeedsInput
    } else if file_line(&t) || any(&["unknown key", "isn't valid yaml", "did not find expected", "mapping values are not allowed", "invalid type:", "expected a ", " line ", "at line"]) && any(&[".nami", "nami file", "yaml"]) {
        Code::InvalidFile
    } else if any(&["unknown package", "not installed", "doesn't exist", "isn't there", "no such file", "not found", "no package in the catalog has", "isn't in the catalog"]) {
        Code::NotFound
    } else if any(&["is locked", "already running", "another nami", "changed since", "already exists", "is in use"]) {
        Code::Conflict
    } else if any(&["wrong password", "not allowed", "refused", "permission denied"]) {
        Code::Denied
    } else {
        Code::Failed
    }
}

fn file_line(text: &str) -> bool {
    [".nami:", ".nami:", ".nami.yml:"].iter().flat_map(|e| text.match_indices(e)).any(|(at, m)| text[at + m.len()..].chars().next().is_some_and(|c| c.is_ascii_digit()))
}

pub fn json_of(e: &anyhow::Error) -> serde_json::Value {
    let args: Vec<String> = std::env::args().skip(1).collect();
    json_said(e, &args, crate::agents::asking())
}

/// A hint that names `nami propose`, while requests are off: what to do instead.
pub fn hint_now(hint: Option<String>, asking: bool) -> Option<String> {
    if !asking && hint.as_ref().is_some_and(|h| h.contains("nami propose")) { Some(crate::agents::REQUESTS_OFF.into()) } else { hint }
}

/// The error as JSON, its fixes made from the command line it came from (`args`, without the program).
pub fn json_with_args(e: &anyhow::Error, args: &[String]) -> serde_json::Value {
    json_said(e, args, true)
}

fn json_said(e: &anyhow::Error, args: &[String], asking: bool) -> serde_json::Value {
    let (code, hint) = classify(e);
    let hint = hint_now(hint, asking);
    let message = crate::config::plain_message(&format!("{e:#}"));
    let mut v = shape(code, &message, hint.as_deref());
    let coded = e.chain().find_map(|c| c.downcast_ref::<Coded>());
    let reason = coded.and_then(|c| c.reason).or_else(|| reason_by_words(code, &message, hint.as_deref()));
    if let Some(r) = reason {
        v["error"]["reason"] = serde_json::Value::String(r.to_string());
    }
    if let Some(serde_json::Value::Object(data)) = coded.and_then(|c| c.data.clone()) {
        for (k, d) in data {
            v["error"][k] = d;
        }
    }
    if v["error"].get("fix").is_none() {
        let fixes = reason.map(|r| fixes_by_words(r, &message, hint.as_deref(), args)).unwrap_or_default();
        if let Some(first) = fixes.first() {
            v["error"]["fix"] = first.clone();
        }
        if fixes.len() > 1 {
            v["error"]["choices"] = serde_json::Value::Array(fixes);
        }
    }
    v
}

/// Which failure it is, in a word scripts match on beside its code. Each is described here.
#[cfg_attr(not(test), allow(dead_code))]
pub const REASONS: &[(&str, Code, &str)] = &[
    ("unknown_package", Code::NotFound, "A package name the catalog doesn't have. The fix uses the closest name. `choices` has the others."),
    ("ambiguous_name", Code::InvalidArgs, "A name that is more than one package. `choices` has a fix for each."),
    ("needs_approval", Code::NeedsInput, "A package from someone's repo (a community package, the AUR, a tap), or one built from a registry's code. The fix installs the commit or version shown, with --yes. Also `nami package publish`, whose fix publishes what was shown."),
    ("program_not_listed", Code::Failed, "`nami package publish`: the package installs the catalog's program of its name from GitHub, and not from its folder. `lines` are the ones to add. Nothing was published."),
    ("test_failed", Code::Failed, "`nami package publish`: the package fails the test nami's daily run makes. `step` is read, build or checks, `output` its last lines. Nothing was published."),
    ("needs_try", Code::Denied, "The plan wasn't tried, and `--tried` or the rules for agents (`try-first true`) ask for a passing try first. Nothing was changed. The fix tries it."),
    ("try_failed", Code::Denied, "The plan was tried and a check failed. `failed` names the checks. Nothing was changed."),
    ("plan_changed", Code::Conflict, "The plan isn't the one with this hash any more. `changed` says what changed. The fix applies the new plan."),
    ("not_admin", Code::NeedsAdmin, "It changes system.nami, which only an administrator changes. The fix proposes the change to one."),
    ("agent_not_allowed", Code::NeedsPerson, "The rules for agents (agents.nami) don't allow this change without a person. The fix says what to ask the person, or the `nami propose` for system.nami."),
    ("unknown_key", Code::InvalidFile, "A nami file has a key nami doesn't know. The fix renames it."),
    ("unfree_blocked", Code::Denied, "A package that isn't free software, where the file says `unfree false`."),
    ("invalid_file", Code::InvalidFile, "A nami file has problems. `problems` lists each one in the shape of `nami check --json`. `fix` is the first one's."),
    ("invalid_value", Code::InvalidFile, "A nami file has a wrong value, a value of the wrong kind, or YAML that doesn't read."),
    ("went_back", Code::Failed, "The change was made, then a service it started failed or the network went, so nami went back to the change before. `failed` names the services, `went_back_to` the change. The file is unchanged."),
    ("secret_closed", Code::Denied, "The computer's key can't open a secret in its system.nami. `files` names the files, `computer` and `key` what `nami secret allow` takes. Nothing was changed."),
    ("uncommitted", Code::Conflict, "`nami deploy` deploys a commit, and the config repo has changes that aren't in one. `files` names them. Nothing was changed."),
    ("lock_written", Code::Conflict, "A nami.lock in the config repo lacked something. `nami deploy` wrote it and deployed nothing. The fix commits it."),
    ("server_not_ready", Code::Failed, "A server can't be deployed to: `servers` has each one's `error`. Nothing was changed."),
    ("contact_lost", Code::Failed, "A server made its change and wasn't reached over a new connection in time, so it went back."),
    ("go_back_failed", Code::Failed, "A server's change failed, and it couldn't go back all the way."),
    ("deploy_stopped", Code::Failed, "A deploy failed on a server. `servers` has each one's `result`."),
];

/// The reason by the error's words, as one from the daemon is only text.
pub fn reason_by_words(code: Code, message: &str, hint: Option<&str>) -> Option<&'static str> {
    let t = message.to_lowercase();
    let h = hint.unwrap_or_default();
    Some(if t.contains("unknown package") || t.contains("isn't in the catalog") {
        "unknown_package"
    } else if t.contains(" provides ") && t.contains("say which one") {
        "ambiguous_name"
    } else if code == Code::NeedsInput && h.contains("--yes") && t.contains("nothing was changed") {
        "needs_approval"
    } else if t.contains("hasn't been tried") {
        "needs_try"
    } else if t.contains("failed its try") {
        "try_failed"
    } else if code == Code::NeedsPerson {
        "agent_not_allowed"
    } else if t.contains("the plan changed since you looked") {
        "plan_changed"
    } else if code == Code::NeedsAdmin && (t.contains("administrator") || t.contains("admin's") || h.contains("nami propose")) {
        "not_admin"
    } else if t.contains("isn't free software") {
        "unfree_blocked"
    } else if t.contains("unknown key") {
        "unknown_key"
    } else if t.contains("problem(s); nothing was changed") {
        "invalid_file"
    } else {
        return None;
    })
}

/// A command line as typed: `nami` and its words, quoted where the shell needs it.
fn command_line(args: &[String]) -> String {
    std::iter::once("nami".to_string()).chain(args.iter().map(|a| crate::fixes::shell_word(a))).collect::<Vec<_>>().join(" ")
}

/// The same command with the word `from` as `to`.
fn with_word(args: &[String], from: &str, to: &str) -> Option<Vec<String>> {
    args.iter().any(|a| a == from).then(|| args.iter().map(|a| if a == from { to.to_string() } else { a.clone() }).collect())
}

/// Fixes nami can tell from the error's words and the command line it came from.
fn fixes_by_words(reason: &str, message: &str, hint: Option<&str>, args: &[String]) -> Vec<serde_json::Value> {
    use serde_json::json;
    let hint = hint.unwrap_or_default();
    match reason {
        "unknown_package" => {
            // `unknown package "rigrep"; did you mean: ripgrep, ...`, or `rigrep isn't in the catalog`.
            let bad = message
                .split("unknown package \"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .map(String::from)
                .or_else(|| message.split(" isn't in the catalog").next().and_then(|r| r.rsplit([' ', ':']).next()).map(String::from));
            let Some(bad) = bad else { return Vec::new() };
            let mut names = crate::fixes::suggested(message);
            for n in crate::fixes::suggested(hint) {
                if !names.contains(&n) {
                    names.push(n);
                }
            }
            names.into_iter().filter_map(|n| with_word(args, &bad, &n).map(|a| json!({ "description": format!("Use {n} instead of {bad}"), "command": command_line(&a) }))).collect()
        }
        "ambiguous_name" => {
            // `github:ada/x provides a, b: say which one, as github:ada/x#name`
            let Some((label, rest)) = message.split_once(" provides ") else { return Vec::new() };
            let label = label.rsplit(' ').next().unwrap_or(label);
            let names = rest.split(": say which one").next().unwrap_or_default();
            names
                .split(", ")
                .filter(|n| !n.is_empty() && *n != "nothing")
                .filter_map(|n| with_word(args, label, &format!("{label}#{n}")).map(|a| json!({ "description": format!("Use {label}#{n}"), "command": command_line(&a) })))
                .collect()
        }
        "needs_approval" => {
            // The hint ends `then: nami install --yes <entry>#approved=<commit>`.
            let Some(cmd) = hint.split("then: ").nth(1).map(|c| c.trim().trim_end_matches('.')) else { return Vec::new() };
            let approved = cmd.rsplit(' ').next().unwrap_or_default();
            let entry = approved.split("#approved=").next().unwrap_or(approved);
            // The command as typed, said yes to: its entry carries what was shown.
            let command = match with_word(args, entry, approved) {
                Some(mut a) => {
                    if !a.iter().any(|w| w == "--yes") {
                        a.insert(1.min(a.len()), "--yes".into());
                    }
                    command_line(&a)
                }
                None => cmd.to_string(),
            };
            vec![json!({ "description": format!("Install {entry} at the commit or version shown, after reading what it does (on stderr)"), "command": command, "approved": approved })]
        }
        "agent_not_allowed" => {
            // What was refused: `<agent> may not do this without a person: <what>. Nothing was changed`.
            let what = message.split("without a person: ").nth(1).unwrap_or(message).trim_end_matches(". Nothing was changed").trim_end_matches('.').to_string();
            let system = args.iter().any(|a| a == "--system") || what.contains("system.nami") || hint.contains("nami propose");
            // An install or removal for everyone: the proposal that asks an administrator for it.
            let (verb, op) = match args.first().map(String::as_str) {
                Some("install") => ("install", "add"),
                Some("remove") => ("remove", "remove"),
                _ => ("", ""),
            };
            let names: Vec<&String> = args.iter().skip(1).filter(|a| !a.starts_with('-')).collect();
            let mut fix = json!({
                "description": if what.starts_with("upgrade the computer") { "Ask an administrator to run it, or to allow `system` in /etc/nami/agents.nami" } else if system { "Ask an administrator with `nami propose`, or ask the person to make the change" } else { "Ask the person to make the change, or to allow it in their agents.nami" },
                "ask": format!("May I {what}?"),
            });
            if system && !hint.contains("nami propose") {
                fix["description"] = json!("Ask the person to make the change");
            } else if system && !verb.is_empty() && !names.is_empty() {
                let edits: Vec<serde_json::Value> = names.iter().map(|n| json!({ op: { "path": ["packages"], "value": n } })).collect();
                let edit = if edits.len() == 1 { edits[0].to_string() } else { serde_json::Value::Array(edits).to_string() };
                fix["command"] = json!(format!("nami propose {} --reason \"<why, in a sentence>\"", crate::fixes::shell_word(&edit)));
            }
            vec![fix]
        }
        // The hint names the try: `nami apply [--system] --try --plan-hash <hash>`.
        "needs_try" => match hint.split('`').find(|c| c.starts_with("nami apply") && c.contains("--try")) {
            Some(cmd) => vec![json!({ "description": "Try the plan; apply it if it passes", "command": format!("{cmd} --json") })],
            None => Vec::new(),
        },
        "not_admin" => match hint.split("nami propose ").nth(1) {
            // The hint names the proposal: `nami propose '<edit>' --reason "..."`.
            Some(rest) => vec![json!({ "description": "Ask an administrator for the change", "command": format!("nami propose {}", rest.trim()) })],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

pub fn shape(code: Code, message: &str, hint: Option<&str>) -> serde_json::Value {
    let mut inner = serde_json::json!({ "code": code.as_str(), "message": crate::admin::said(message) });
    if let Some(h) = hint {
        inner["hint"] = serde_json::Value::String(crate::admin::said(h).into_owned());
    }
    serde_json::json!({ "error": inner })
}

static JSON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This run prints JSON (`--json`), so output deep down follows it.
pub fn set_json(on: bool) {
    JSON.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn json() -> bool {
    JSON.load(std::sync::atomic::Ordering::Relaxed)
}

static KEPT_STDOUT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// With --json, a command that only changes something says what it does along the way on
/// stderr, whoever prints it (this code, or a program it runs): stdout is for its one JSON
/// value, printed once `stdout_back` has run.
pub fn stdout_aside() {
    use std::io::Write;
    use std::sync::atomic::Ordering::Relaxed;
    if KEPT_STDOUT.load(Relaxed) >= 0 {
        return;
    }
    let _ = std::io::stdout().flush();
    // SAFETY: calls on this process's own stdout and stderr; the copy isn't passed to programs it runs.
    unsafe {
        let kept = libc::fcntl(1, libc::F_DUPFD_CLOEXEC, 3);
        if kept >= 0 {
            if libc::dup2(2, 1) >= 0 {
                KEPT_STDOUT.store(kept, Relaxed);
            } else {
                libc::close(kept);
            }
        }
    }
}

/// Stdout as it was before `stdout_aside`.
pub fn stdout_back() {
    use std::io::Write;
    let kept = KEPT_STDOUT.swap(-1, std::sync::atomic::Ordering::Relaxed);
    if kept >= 0 {
        let _ = std::io::stdout().flush();
        // SAFETY: as above.
        unsafe {
            libc::dup2(kept, 1);
            libc::close(kept);
        }
    }
}

pub fn wants_json(args: &[String]) -> bool {
    args.iter().skip(1).take_while(|a| *a != "--").any(|a| a == "--json")
}

/// Whether nami may ask anything: not with NAMI_NONINTERACTIVE=1, nor without a terminal.
pub fn may_ask() -> bool {
    !noninteractive() && unsafe { libc::isatty(0) } == 1
}

/// A line typed in the terminal without showing it (a password), after `prompt`.
pub fn read_hidden(prompt: &str) -> anyhow::Result<String> {
    use std::io::Write;
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let mut term: libc::termios = unsafe { std::mem::zeroed() };
    let got = unsafe { libc::tcgetattr(0, &mut term) } == 0;
    if got {
        let mut quiet = term;
        quiet.c_lflag &= !libc::ECHO;
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &quiet) };
    }
    let mut line = String::new();
    let r = std::io::stdin().read_line(&mut line);
    if got {
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &term) };
    }
    eprintln!();
    r?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

/// NAMI_NONINTERACTIVE set to anything but 0, false, no or empty: nothing waits on a
/// question, and the daemon asks polkit for no password box.
pub fn noninteractive() -> bool {
    std::env::var("NAMI_NONINTERACTIVE").is_ok_and(|v| !matches!(v.trim().to_lowercase().as_str(), "" | "0" | "false" | "no"))
}

pub fn needs_input(question: &str, flag: &str) -> anyhow::Error {
    coded_hint(Code::NeedsInput, format!("{question}: nobody to answer (no terminal, or NAMI_NONINTERACTIVE is set)"), format!("Pass {flag}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_one_word_and_back() {
        for (code, about) in CODES {
            assert_eq!(Code::of_str(code.as_str()), Some(*code));
            assert!(!about.is_empty());
            assert!(code.as_str().chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{code}");
        }
        // Scripts match on these words: they stay.
        let words: Vec<&str> = CODES.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(words, ["invalid_args", "not_found", "invalid_file", "needs_admin", "needs_input", "needs_person", "network", "conflict", "denied", "not_running", "unsupported", "failed"]);
    }

    #[test]
    fn the_shape_is_fixed() {
        let v = shape(Code::NotFound, "unknown package \"fooo\"", Some("`nami search fooo` looks for it."));
        assert_eq!(v, serde_json::json!({ "error": { "code": "not_found", "message": "unknown package \"fooo\"", "hint": "`nami search fooo` looks for it." } }));
        let v = shape(Code::Failed, "it broke", None);
        assert_eq!(v, serde_json::json!({ "error": { "code": "failed", "message": "it broke" } }));
        assert!(v["error"].get("hint").is_none());
    }

    #[test]
    fn starting_the_daemon_without_systemd() {
        let wsl = || "6.18.58.1-microsoft-standard-WSL2".to_string();
        assert_eq!(start_of(true, wsl), DAEMON_START);
        assert!(start_of(false, wsl).contains("/etc/wsl.conf"));
        assert!(start_of(false, || "6.18.58".into()).contains("nami daemon"));
    }

    #[test]
    fn a_coded_error_says_its_code_through_context() {
        let (t, h) = plain("reading /home/ada/user.nami: No such file or directory (os error 2)", None);
        assert_eq!((t.as_str(), h), ("/home/ada/user.nami doesn't exist", None));
        let (t, h) = plain("fetching https://ftp.gnu.org/gnu/hello/hello-2.12.1.tar.gz: https://ftp.gnu.org/gnu/hello/hello-2.12.1.tar.gz: Dns Failed: resolve dns name 'ftp.gnu.org:443': failed to lookup address information: Temporary failure in name resolution: failed to lookup address information: Temporary failure in name resolution", None);
        assert_eq!(t, "can't download hello-2.12.1.tar.gz: couldn't reach ftp.gnu.org");
        assert!(h.is_some());
        let (t, h) = plain("connecting to the nami daemon at /nix/var/nami/daemon.sock: Connection refused (os error 111)", None);
        assert_eq!(t, "the nami daemon isn't running");
        assert_eq!(h.as_deref(), Some(DAEMON_START));
        let (t, _) = plain("cask:maccy wasn't installed: connecting to the nami daemon at /nix/var/nami/daemon.sock: Connection refused", None);
        assert_eq!(t, "the nami daemon isn't running");
        let (t, h) = plain("writing /etc/x: Permission denied (os error 13)", None);
        assert_eq!(t, "can't write /etc/x: permission denied");
        assert!(h.unwrap().contains("sudo"));
        let (t, _) = plain("x: something went wrong: something went wrong", None);
        assert_eq!(t, "x: something went wrong");
        let e = coded_hint(Code::Conflict, "the store is busy", "Wait for the other nami.");
        let e = e.context("installing jq");
        let v = json_of(&e);
        assert_eq!(v["error"]["code"], "conflict");
        assert_eq!(v["error"]["hint"], "Wait for the other nami.");
        assert_eq!(v["error"]["message"], "installing jq: the store is busy");
    }

    #[test]
    fn errors_without_a_code_are_read_by_what_they_are() {
        let io = anyhow::Error::new(std::io::Error::new(std::io::ErrorKind::NotFound, "gone")).context("reading ~/user.nami");
        assert_eq!(classify(&io).0, Code::NotFound);
        let yaml = serde_yaml::from_str::<serde_yaml::Value>("a: [").unwrap_err();
        assert_eq!(classify(&anyhow::Error::new(yaml)).0, Code::InvalidFile);
        assert_eq!(classify(&anyhow::anyhow!("unknown package \"fooo\"; did you mean: foo")).0, Code::NotFound);
        assert_eq!(classify(&anyhow::anyhow!("Not changed: that needs an admin's password.")).0, Code::NeedsAdmin);
        assert_eq!(classify(&anyhow::anyhow!("Temporary failure in name resolution")).0, Code::Network);
        let (code, hint) = classify(&anyhow::anyhow!("downloading /nix/store/x failed: No space left on device (os error 28)"));
        assert!(code == Code::Failed && hint.unwrap().contains("nami gc"));
        assert_eq!(classify(&anyhow::anyhow!("user.nami: unknown key `pakages`")).0, Code::InvalidFile);
        assert_eq!(classify(&anyhow::anyhow!("system.nami:12: true or false, not the text \"yes\"")).0, Code::InvalidFile);
        assert_eq!(classify(&anyhow::anyhow!("writing it erases it: run in a terminal to say yes, or pass --yes")).0, Code::NeedsInput);
        assert_eq!(classify(&anyhow::anyhow!("something odd")).0, Code::Failed);
    }

    #[test]
    fn exit_codes_go_with_the_codes() {
        assert_eq!(Code::Network.exit_code(), 75);
        assert_eq!(Code::NeedsAdmin.exit_code(), 77);
        assert_eq!(Code::InvalidArgs.exit_code(), 2);
        assert_eq!(Code::NotFound.exit_code(), 3);
        assert_eq!(Code::Failed.exit_code(), 1);
        // One each but 77, which needs_admin and needs_person share. Scripts check these numbers: they stay.
        let all: Vec<i32> = CODES.iter().map(|(c, _)| c.exit_code()).collect();
        assert_eq!(all, [2, 3, 4, 77, 5, 77, 75, 6, 7, 8, 9, 1]);
    }

    #[test]
    fn the_docs_list_every_code_reason_and_exit_code() {
        let doc = include_str!("../docs/guide/scripts-and-agents.md");
        for (code, _) in CODES {
            assert!(doc.contains(&format!("| `{}` |", code.exit_code())) && doc.contains(&format!("`{code}`")), "{code}");
        }
        for (reason, code, _) in REASONS {
            assert!(doc.contains(&format!("| `{reason}` | `{code}` |")), "{reason}");
        }
        for (reason, _) in crate::fixes::REASONS {
            assert!(doc.contains(&format!("`{reason}`")), "{reason}");
        }
    }

    fn args(a: &str) -> Vec<String> {
        a.split(' ').map(String::from).collect()
    }

    #[test]
    fn every_reason_has_its_code_and_words() {
        for (reason, code, about) in REASONS {
            assert!(reason.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{reason}");
            assert!(CODES.iter().any(|(c, _)| c == code) && !about.is_empty());
        }
        let words: Vec<&str> = REASONS.iter().map(|(r, ..)| *r).collect();
        assert_eq!(words, ["unknown_package", "ambiguous_name", "needs_approval", "program_not_listed", "test_failed", "needs_try", "try_failed", "plan_changed", "not_admin", "agent_not_allowed", "unknown_key", "unfree_blocked", "invalid_file", "invalid_value", "went_back", "secret_closed", "uncommitted", "lock_written", "server_not_ready", "contact_lost", "go_back_failed", "deploy_stopped"]);
    }

    #[test]
    fn an_unknown_package_comes_with_the_command_that_works() {
        let e = coded_hint(Code::NotFound, "unknown package \"rigrep\"; did you mean: ripgrep, ripgrep-all", "`nami search rigrep` looks for it.");
        let v = json_with_args(&e, &args("install rigrep --user --json"));
        assert_eq!(v["error"]["code"], "not_found");
        assert_eq!(v["error"]["reason"], "unknown_package");
        assert_eq!(v["error"]["fix"], serde_json::json!({ "description": "Use ripgrep instead of rigrep", "command": "nami install ripgrep --user --json" }));
        assert_eq!(v["error"]["choices"][1]["command"], "nami install ripgrep-all --user --json");
        assert_eq!(v["error"]["hint"], "`nami search rigrep` looks for it.");
        // Nothing close: no fix, only the hint.
        let e = coded_hint(Code::NotFound, "unknown package \"zzzz\"", "`nami search zzzz` looks for it.");
        let v = json_with_args(&e, &args("install zzzz"));
        assert_eq!(v["error"]["reason"], "unknown_package");
        assert!(v["error"].get("fix").is_none());
    }

    #[test]
    fn an_approval_is_the_command_said_yes_to() {
        let c = "0123456789abcdef0123456789abcdef01234567";
        let e = coded_hint(Code::NeedsInput, "github:ada/p/packages/x is a community package, from someone's repo; nothing was changed", format!("Read what it does above, then: nami install --yes github:ada/p/packages/x#approved={c}"));
        let v = json_with_args(&e, &args("install github:ada/p/packages/x --user --json"));
        assert_eq!(v["error"]["code"], "needs_input");
        assert_eq!(v["error"]["reason"], "needs_approval");
        assert_eq!(v["error"]["fix"]["command"], format!("nami install --yes 'github:ada/p/packages/x#approved={c}' --user --json"));
        assert_eq!(v["error"]["fix"]["approved"], format!("github:ada/p/packages/x#approved={c}"));
    }

    #[test]
    fn an_ambiguous_name_has_a_choice_each() {
        let e = anyhow::anyhow!("github:ada/tools provides fd, rg: say which one, as github:ada/tools#name");
        let v = json_with_args(&e, &args("install github:ada/tools"));
        assert_eq!(v["error"]["reason"], "ambiguous_name");
        let commands: Vec<&str> = v["error"]["choices"].as_array().unwrap().iter().map(|c| c["command"].as_str().unwrap()).collect();
        assert_eq!(commands, ["nami install 'github:ada/tools#fd'", "nami install 'github:ada/tools#rg'"]);
    }

    #[test]
    fn not_an_admin_is_asked_to_propose() {
        let e = coded_hint(Code::NeedsAdmin, "docker is installed for everyone", r#"Ask an administrator for it: nami propose '{"add":{"path":["packages"],"value":"docker"}}' --reason "<why, in a sentence>""#);
        let v = json_with_args(&e, &args("install --user docker"));
        assert_eq!(v["error"]["code"], "needs_admin");
        assert_eq!(v["error"]["reason"], "not_admin");
        assert_eq!(v["error"]["fix"]["command"], r#"nami propose '{"add":{"path":["packages"],"value":"docker"}}' --reason "<why, in a sentence>""#);
        assert_eq!(Code::NeedsAdmin.exit_code(), 77);
    }

    #[test]
    fn needs_a_person_says_what_to_ask() {
        let e = coded_hint(Code::NeedsPerson, "claude-code may not do this without a person: install docker. Nothing was changed", "Ask an administrator with `nami propose` (they approve it), or ask the person to make the change. The rules: /etc/nami/agents.nami.");
        let v = json_with_args(&e, &args("install --system docker --json"));
        assert_eq!((v["error"]["code"].as_str(), v["error"]["reason"].as_str()), (Some("needs_person"), Some("agent_not_allowed")));
        assert_eq!(v["error"]["fix"]["ask"], "May I install docker?");
        assert_eq!(v["error"]["fix"]["command"], r#"nami propose '{"add":{"path":["packages"],"value":"docker"}}' --reason "<why, in a sentence>""#);
        // The person's own file: what to ask them, nothing to run.
        let e = coded_hint(Code::NeedsPerson, "claude-code may not do this without a person: change settings (env). Nothing was changed", "Ask the person to make the change, or to allow it with `allow` or `sources` in ~/.config/nami/agents.nami.");
        let v = json_with_args(&e, &args("apply --user --json"));
        assert_eq!(v["error"]["fix"]["ask"], "May I change settings (env)?");
        assert!(v["error"]["fix"].get("command").is_none());
        assert_eq!(Code::NeedsPerson.exit_code(), 77);
    }

    #[test]
    fn data_goes_into_the_error() {
        let e = reasoned(Code::InvalidFile, "invalid_file", "x has 1 problem(s); nothing was changed", "h", serde_json::json!({ "file": "/x", "line": 3, "pointer": "/packages/0" }));
        let v = json_with_args(&e, &[]);
        assert_eq!((v["error"]["file"].clone(), v["error"]["line"].clone(), v["error"]["pointer"].clone()), (serde_json::json!("/x"), serde_json::json!(3), serde_json::json!("/packages/0")));
        assert_eq!(v["error"]["reason"], "invalid_file");
    }

    #[test]
    fn json_is_asked_for_before_a_double_dash() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(wants_json(&args(&["nami", "list", "--json"])));
        assert!(!wants_json(&args(&["nami", "run", "--", "tool", "--json"])));
        assert!(!wants_json(&args(&["nami", "list"])));
    }
}
