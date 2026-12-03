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

    /// The exit code: 2 for the command line, as clap's; 75 for the network (EX_TEMPFAIL);
    /// 77 for needing an administrator (EX_NOPERM); 1 for the rest.
    pub fn exit_code(self) -> i32 {
        match self {
            Code::InvalidArgs => 2,
            Code::Network => 75,
            Code::NeedsAdmin => 77,
            _ => 1,
        }
    }

    /// What to do about it, when the error doesn't say.
    fn hint(self) -> Option<&'static str> {
        match self {
            Code::NeedsAdmin => Some("Run it as an administrator, or ask one; Settings asks for their password."),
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
}

impl fmt::Display for Coded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Coded {}

pub fn coded(code: Code, message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Coded { code, message: message.into(), hint: None })
}

pub fn coded_hint(code: Code, message: impl Into<String>, hint: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Coded { code, message: message.into(), hint: Some(hint.into()) })
}

/// A YAML mistake in file `name`, at its line (`user.nami.yaml:3: ...`), with what to do.
pub fn yaml_mistake(name: &str, m: crate::yaml_text::Mistake) -> anyhow::Error {
    let at = if m.line == 0 { name.to_string() } else { format!("{name}:{}", m.line) };
    anyhow::Error::new(Coded { code: Code::InvalidFile, message: format!("{at}: {}", m.message), hint: m.hint })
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
        return ("the nami daemon isn't running".into(), Some(DAEMON_START.into()));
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
    let code = code.unwrap_or_else(|| by_words(&format!("{e:#}")));
    (code, code.hint().map(str::to_string))
}

/// A code by an error's words alone: one that came through the daemon is only text.
pub fn by_words(text: &str) -> Code {
    let t = text.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if offline(text) || any(&["download", "http error", "status code 5", "certificate"]) && any(&["fail", "couldn't", "error"]) {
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
    [".nami:", ".nami.yaml:", ".nami.yml:"].iter().flat_map(|e| text.match_indices(e)).any(|(at, m)| text[at + m.len()..].chars().next().is_some_and(|c| c.is_ascii_digit()))
}

pub fn json_of(e: &anyhow::Error) -> serde_json::Value {
    let (code, hint) = classify(e);
    let message = crate::config::plain_message(&format!("{e:#}"));
    shape(code, &message, hint.as_deref())
}

pub fn shape(code: Code, message: &str, hint: Option<&str>) -> serde_json::Value {
    let mut inner = serde_json::json!({ "code": code.as_str(), "message": message });
    if let Some(h) = hint {
        inner["hint"] = serde_json::Value::String(h.to_string());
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
        assert_eq!(words, ["invalid_args", "not_found", "invalid_file", "needs_admin", "needs_input", "network", "conflict", "denied", "not_running", "unsupported", "failed"]);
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
    fn a_coded_error_says_its_code_through_context() {
        let (t, h) = plain("reading /home/ada/user.nami.yaml: No such file or directory (os error 2)", None);
        assert_eq!((t.as_str(), h), ("/home/ada/user.nami.yaml doesn't exist", None));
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
        let io = anyhow::Error::new(std::io::Error::new(std::io::ErrorKind::NotFound, "gone")).context("reading ~/user.nami.yaml");
        assert_eq!(classify(&io).0, Code::NotFound);
        let yaml = serde_yaml::from_str::<serde_yaml::Value>("a: [").unwrap_err();
        assert_eq!(classify(&anyhow::Error::new(yaml)).0, Code::InvalidFile);
        assert_eq!(classify(&anyhow::anyhow!("unknown package \"fooo\"; did you mean: foo")).0, Code::NotFound);
        assert_eq!(classify(&anyhow::anyhow!("Not changed: that needs an admin's password.")).0, Code::NeedsAdmin);
        assert_eq!(classify(&anyhow::anyhow!("Temporary failure in name resolution")).0, Code::Network);
        assert_eq!(classify(&anyhow::anyhow!("user.nami.yaml: unknown key `pakages`")).0, Code::InvalidFile);
        assert_eq!(classify(&anyhow::anyhow!("system.nami.yaml:12: true or false, not the text \"yes\"")).0, Code::InvalidFile);
        assert_eq!(classify(&anyhow::anyhow!("writing it erases it: run in a terminal to say yes, or pass --yes")).0, Code::NeedsInput);
        assert_eq!(classify(&anyhow::anyhow!("something odd")).0, Code::Failed);
    }

    #[test]
    fn exit_codes_go_with_the_codes() {
        assert_eq!(Code::Network.exit_code(), 75);
        assert_eq!(Code::NeedsAdmin.exit_code(), 77);
        assert_eq!(Code::InvalidArgs.exit_code(), 2);
        assert_eq!(Code::NotFound.exit_code(), 1);
    }

    #[test]
    fn json_is_asked_for_before_a_double_dash() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(wants_json(&args(&["nami", "list", "--json"])));
        assert!(!wants_json(&args(&["nami", "run", "--", "tool", "--json"])));
        assert!(!wants_json(&args(&["nami", "list"])));
    }
}
