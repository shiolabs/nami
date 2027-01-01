//! `services:` on a Mac: each service is a launchd job. A person's (user.nami) are
//! LaunchAgents in ~/Library/LaunchAgents, run as them while they're logged in; the computer's
//! (system.nami) are LaunchDaemons in /Library/LaunchDaemons, run as root, or as `user:`.
//!
//! A service is first the systemd unit Linux would get (services.rs: your own unit, or a
//! package's with nami's drop-in), then that unit read the way launchd reads a job: ExecStart
//! becomes ProgramArguments, Environment EnvironmentVariables, Restart KeepAlive, a timer's
//! OnCalendar StartCalendarInterval. So an entry means the same on both, and what launchd has
//! no way to do (a socket that starts it, a command that stops it, a program that forks) is
//! said, and the service left out, not guessed at.
//!
//! Every job waits for /nix/store first (`/bin/wait4path`): at boot launchd may start it
//! before nami's volume is mounted. Then it makes its folders (StateDirectory= and the like),
//! each time, as systemd does: a Mac empties /var/run when it starts. A job that runs as
//! someone and has folders to make starts as root, makes them theirs, and becomes them with
//! `chroot -u <user> -g <group> /`; one without runs as them (UserName). Its output goes to
//! ~/Library/Logs/nami/<name>.log, or /Library/Logs/nami/<name>.log for the computer's.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::profile::Entry;
use crate::services::{self, Service, ServicesState, Target, Unit};
use crate::store::Store;

/// A service's job is `dev.namios.svc.<name>`, its file `<label>.plist`.
pub const PREFIX: &str = "dev.namios.svc.";
const MADE_BY: &str = "Made by nami";
/// Where a name a Mac's job runs by is looked up, after nami's: the PATH launchd gives jobs.
pub const MAC_PATH: &[&str] = &["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];

/// (A unit named whole, `syncthing.service`, is the service `syncthing`.)
pub fn label(service: &str) -> String {
    format!("{PREFIX}{}", service.strip_suffix(".service").unwrap_or(service))
}

/// What's made before a job starts, which launchd doesn't make: the folders systemd would
/// (StateDirectory= and the like), owned by whom it runs as, and its log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Prepare {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub log: String,
    /// Started at its times (`at:`), not when it's loaded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scheduled: bool,
}

/// Who the jobs are for, and how to find someone's home folder.
pub struct Ctx<'a> {
    pub user_units: bool,
    /// The person's own home and login, for their services (%h, %u).
    pub home: String,
    pub login: String,
    /// Someone's home folder and group, by their name; None: nobody of that name on this Mac.
    pub account: &'a dyn Fn(&str) -> Option<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum KeepAlive {
    #[default]
    No,
    Always,
    /// Started again unless it ended well (Restart=on-failure).
    OnFailure,
    /// Started again only when it ended well (Restart=on-success).
    OnSuccess,
}

/// One launchd job: what its plist says, and what's made for it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Job {
    pub label: String,
    pub description: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub dir: Option<String>,
    /// UserName, GroupName: whom launchd runs it as.
    pub user: Option<String>,
    pub group: Option<String>,
    /// Whom it becomes once its folders are made, starting as root: (user, group).
    pub becomes: Option<(String, String)>,
    pub keep_alive: KeepAlive,
    /// StartCalendarInterval's dictionaries, each its keys (Month, Day, Weekday, Hour, Minute).
    pub calendar: Vec<Vec<(&'static str, u32)>>,
    pub throttle: Option<u32>,
    pub exit_timeout: Option<u32>,
    pub nice: Option<i32>,
    pub umask: Option<u32>,
    pub log: String,
    pub dirs: Vec<String>,
    /// It runs as root where Linux makes a user up for it (DynamicUser=): said when it first starts.
    pub as_root: bool,
    /// Its systemd settings that change what it does and that a Mac has nothing for.
    pub left_out: Vec<String>,
}

impl Job {
    pub fn prepare(&self) -> Prepare {
        let (user, group) = match &self.becomes {
            Some((u, g)) => (Some(u.clone()), Some(g.clone())),
            None => (self.user.clone(), self.group.clone()),
        };
        Prepare { dirs: self.dirs.clone(), user, group, log: self.log.clone(), scheduled: !self.calendar.is_empty() }
    }
}

// ---------------------------------------------------------------------------------------------
// Reading a unit as systemd does.

/// A unit with its drop-ins, as systemd reads them: a later line wins, a key that repeats
/// adds up, and an empty one (`ExecStartPre=`) clears what came before.
#[derive(Default)]
struct UnitFile {
    keys: BTreeMap<(String, String), Vec<String>>,
}

impl UnitFile {
    fn read(texts: &[&str]) -> UnitFile {
        let mut u = UnitFile::default();
        for text in texts {
            let mut section = String::new();
            let mut lines = text.lines().peekable();
            while let Some(line) = lines.next() {
                let mut line = line.trim().to_string();
                if line.starts_with(['#', ';']) || line.is_empty() {
                    continue;
                }
                // A line ending in a backslash goes on.
                while line.ends_with('\\') {
                    line.pop();
                    line.push(' ');
                    match lines.next() {
                        Some(next) if next.trim_start().starts_with(['#', ';']) => {}
                        Some(next) => line.push_str(next.trim()),
                        None => break,
                    }
                }
                if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                    section = s.to_string();
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else { continue };
                let (k, v) = (k.trim().to_string(), v.trim().to_string());
                let values = u.keys.entry((section.clone(), k)).or_default();
                if v.is_empty() {
                    values.clear();
                } else {
                    values.push(v);
                }
            }
        }
        u
    }

    fn all(&self, section: &str, key: &str) -> &[String] {
        self.keys.get(&(section.to_string(), key.to_string())).map(Vec::as_slice).unwrap_or(&[])
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.all(section, key).last().map(String::as_str)
    }

    fn keys_of<'a>(&'a self, section: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.keys.iter().filter(move |((s, _), v)| s == section && !v.is_empty()).map(|((_, k), _)| k.as_str())
    }
}

fn yes(v: Option<&str>) -> bool {
    matches!(v.map(str::to_ascii_lowercase).as_deref(), Some("yes" | "true" | "1" | "on"))
}

/// A unit name's escapes undone (%I, %P): `\x2d` is `-`, `-` is `/`.
fn unescape_name(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x'
            && let Some(v) = s.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            i += 4;
            continue;
        }
        out.push(if b[i] == b'-' { b'/' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// systemd's %-specifiers, from `spec`; one it can't say is a reason to leave the unit out.
fn specifiers(s: &str, spec: &dyn Fn(char) -> Option<String>) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some(x) => out.push_str(&spec(x).ok_or_else(|| format!("it uses %{x}, which nami can't say on a Mac"))?),
            None => return Err("a line ends in a lone %".into()),
        }
    }
    Ok(out)
}

/// A command line split as systemd splits ExecStart= and Environment=: quotes group, C escapes
/// (`\n`, `\"`, `\\`, `\x41`) are undone.
pub(crate) fn split_words(s: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            return Ok(words);
        }
        let mut word = String::new();
        let mut quote: Option<char> = None;
        while let Some(c) = chars.next() {
            match (c, quote) {
                ('\\', q) if q != Some('\'') => {
                    let e = chars.next().ok_or("a line ends in a lone backslash")?;
                    match e {
                        'n' => word.push('\n'),
                        't' => word.push('\t'),
                        'r' => word.push('\r'),
                        'a' => word.push('\x07'),
                        'b' => word.push('\x08'),
                        'f' => word.push('\x0c'),
                        'v' => word.push('\x0b'),
                        's' => word.push(' '),
                        'x' => {
                            let h: String = [chars.next(), chars.next()].into_iter().flatten().collect();
                            let v = u8::from_str_radix(&h, 16).map_err(|_| format!("\\x{h} isn't a character"))?;
                            word.push(v as char);
                        }
                        other => word.push(other),
                    }
                }
                ('"' | '\'', None) => quote = Some(c),
                (c, Some(q)) if c == q => quote = None,
                (c, None) if c.is_whitespace() => break,
                (c, _) => word.push(c),
            }
        }
        if let Some(q) = quote {
            return Err(format!("a {q} isn't closed"));
        }
        words.push(word);
    }
}

fn valid_var(k: &str) -> bool {
    k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// ExecStart='s variables, as systemd fills them: `$NAME` alone is its value split into words,
/// `${NAME}` its value anywhere, `$$` a dollar sign; an unset one is empty.
fn expand_vars(words: Vec<String>, env: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for w in words {
        if let Some(name) = w.strip_prefix('$').filter(|n| valid_var(n)) {
            out.extend(env.get(name).map(|v| v.split_whitespace().map(String::from).collect::<Vec<_>>()).unwrap_or_default());
            continue;
        }
        let mut s = String::new();
        let mut rest = w.as_str();
        while let Some(i) = rest.find('$') {
            s.push_str(&rest[..i]);
            let after = &rest[i + 1..];
            if let Some(a) = after.strip_prefix('$') {
                s.push('$');
                rest = a;
            } else if let Some((name, a)) = after.strip_prefix('{').and_then(|a| a.split_once('}')).filter(|(n, _)| valid_var(n)) {
                s.push_str(env.get(name).map(String::as_str).unwrap_or(""));
                rest = a;
            } else {
                s.push('$');
                rest = after;
            }
        }
        s.push_str(rest);
        out.push(s);
    }
    out
}

struct Exec {
    args: Vec<String>,
    ignore_failure: bool,
    privileged: bool,
}

/// One Exec*= line: its prefixes (`-` a failure doesn't count, `+`/`!` with full privileges,
/// `:` no variables), then its words.
fn exec_line(line: &str, env: &BTreeMap<String, String>) -> Result<Exec, String> {
    let line = line.trim();
    let n = line.find(|c: char| !"-@:+!|".contains(c)).unwrap_or(line.len());
    let (prefix, rest) = line.split_at(n);
    if prefix.contains('@') {
        return Err(format!("it gives its program another name (`{line}`), which launchd can't"));
    }
    if prefix.contains('|') {
        return Err(format!("it runs its command in a login shell (`{line}`)"));
    }
    let words = split_words(rest)?;
    let args = if prefix.contains(':') { words } else { expand_vars(words, env) };
    if args.is_empty() {
        return Err("its command is empty".into());
    }
    Ok(Exec { args, ignore_failure: prefix.contains('-'), privileged: prefix.contains(['+', '!']) })
}

fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-=:,@+%".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The job's ProgramArguments: /bin/sh waits for /nix/store, makes its folders (`becomes`'s
/// too), runs ExecStartPre='s commands, then becomes the program (as `becomes`), its
/// arguments as they are.
fn program(pre: &[Exec], main: &Exec, dirs: &[String], becomes: Option<&(String, String)>) -> Vec<String> {
    let mut script = "/bin/wait4path /nix/store".to_string();
    let folders = dirs.iter().map(|d| sh_quote(d)).collect::<Vec<_>>().join(" ");
    if !dirs.is_empty() {
        script += &format!(" && /bin/mkdir -p {folders}");
    }
    let mut as_them = String::new();
    if let Some((u, g)) = becomes {
        let (u, g) = (sh_quote(u), sh_quote(g));
        if !dirs.is_empty() {
            // -h: a link among them is changed itself, never what it points to.
            script += &format!(" && /usr/sbin/chown -h {u}:{g} {folders}");
        }
        as_them = format!("/usr/sbin/chroot -u {u} -g {g} / ");
    }
    for p in pre {
        let cmd = p.args.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ");
        // (`+` runs it as root.)
        let cmd = if p.privileged { cmd } else { format!("{as_them}{cmd}") };
        script += &if p.ignore_failure { format!(" && {{ {cmd} || true; }}") } else { format!(" && {cmd}") };
    }
    script += &format!(" && exec {as_them}\"$@\"");
    let mut args = vec!["/bin/sh".to_string(), "-c".to_string(), script, "sh".to_string()];
    args.extend(main.args.iter().cloned());
    args
}

/// Seconds from a systemd time span: `5`, `5s`, `1min`, `500ms` (at least a second), `2h`.
fn seconds(v: &str) -> Option<u32> {
    let v = v.trim();
    if v == "infinity" {
        return None;
    }
    let mut total = 0f64;
    for part in v.split_whitespace() {
        let n = part.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(part.len());
        let (num, unit) = part.split_at(n);
        let num: f64 = num.parse().ok()?;
        total += num * match unit {
            "" | "s" | "sec" | "second" | "seconds" => 1.0,
            "ms" | "msec" => 0.001,
            "us" | "usec" => 0.000_001,
            "m" | "min" | "minute" | "minutes" => 60.0,
            "h" | "hr" | "hour" | "hours" => 3600.0,
            "d" | "day" | "days" => 86400.0,
            _ => return None,
        };
    }
    Some((total.ceil() as u32).max(1))
}

/// Service keys a Mac has nothing for and that don't change what runs: limits, sandboxing,
/// ordering, how it's logged. Left out without a word.
const QUIET: &[&str] = &[
    "Protect", "Private", "Restrict", "Capability", "Ambient", "SystemCall", "Memory", "Lock", "Device", "ReadWrite", "ReadOnly",
    "Inaccessible", "ExecPaths", "NoExecPaths", "ExecReload", "ExecSearchPath", "Timeout", "Limit", "Kill", "CPU", "IO", "Tasks",
    "Standard", "Syslog", "OOM", "Notify", "Watchdog", "RemainAfterExit", "SuccessExitStatus", "RestartForceExitStatus",
    "RestartPreventExitStatus", "RestartMode", "RestartSteps", "RestartMaxDelaySec", "Slice", "Delegate", "NoNewPrivileges",
    "RemoveIPC", "ProcSubset", "KeyringMode", "Secure", "Personality", "SupplementaryGroups", "BindPaths", "BindReadOnlyPaths",
    "TemporaryFileSystem", "Mount", "RuntimeDirectoryMode", "RuntimeDirectoryPreserve", "StateDirectoryMode", "CacheDirectoryMode",
    "LogsDirectoryMode", "ConfigurationDirectoryMode", "UtmpIdentifier", "UtmpMode", "TTY", "IgnoreSIGPIPE", "GuessMainPID",
    "FileDescriptorStore", "BusName", "LogLevelMax", "LogExtraFields", "LogRateLimit", "LogFilterPatterns", "LogNamespace",
    "CoredumpFilter", "CoredumpReceive", "ManagedOOM", "PIDFile", "NetworkNamespacePath", "IPAddress", "IPAccounting", "Socket",
    "Startup", "AllowedCPUs", "AllowedMemoryNodes", "NUMA", "Hostname", "SetLoginEnvironment", "PAMName", "BPF",
    "RootDirectory", "RootImage", "ExtensionDirectories", "ExtensionImages", "MountAPIVFS", "MountFlags", "JoinsNamespaceOf",
    "SELinuxContext", "AppArmorProfile", "SmackProcessLabel", "NonBlocking", "OpenFile", "ReloadSignal", "SendSIGHUP",
    "SendSIGKILL", "FinalKillSignal", "ExitType",
];

/// What a Mac does with these, or why it can't run the unit.
const MAPPED: &[&str] = &[
    "Type", "ExecStart", "ExecStartPre", "Environment", "EnvironmentFile", "WorkingDirectory", "User", "Group", "DynamicUser",
    "Restart", "RestartSec", "Nice", "UMask", "TimeoutStopSec", "TimeoutSec", "StateDirectory", "CacheDirectory",
    "LogsDirectory", "RuntimeDirectory", "ConfigurationDirectory", "ExecStartPost", "ExecStop", "ExecStopPost",
    "ExecCondition", "Sockets", "PassEnvironment", "UnsetEnvironment",
];

/// A unit (and its drop-ins, and a timer's text) as a launchd job; Err says why a Mac can't
/// run it.
pub fn translate(unit_name: &str, service: &str, texts: &[&str], timer: Option<&str>, ctx: &Ctx) -> Result<Job, String> {
    let u = UnitFile::read(texts);
    let stem = unit_name.rsplit_once('.').map_or(unit_name, |(s, _)| s);
    let (prefix, instance) = match stem.split_once('@') {
        Some((p, i)) => (p.to_string(), Some(i.to_string())),
        None => (stem.to_string(), None),
    };
    let (state, cache, logs, runtime, config) = if ctx.user_units {
        let h = &ctx.home;
        (format!("{h}/.local/state"), format!("{h}/.cache"), format!("{h}/.local/state/log"), format!("{h}/Library/Caches/nami/run"), format!("{h}/.config"))
    } else {
        ("/var/lib".into(), "/var/cache".into(), "/var/log".into(), "/var/run".into(), "/etc".into())
    };
    let roots = (state.clone(), cache.clone(), logs.clone(), runtime.clone(), config.clone());
    let base = move |c: char| -> Option<String> {
        Some(match c {
            'n' => unit_name.to_string(),
            'N' => stem.to_string(),
            'p' => prefix.clone(),
            'P' => unescape_name(&prefix),
            'i' => instance.clone().unwrap_or_default(),
            'I' => unescape_name(instance.as_deref().unwrap_or("")),
            'j' => prefix.rsplit('-').next().unwrap_or(&prefix).to_string(),
            'S' => roots.0.clone(),
            'C' => roots.1.clone(),
            'L' => roots.2.clone(),
            't' => roots.3.clone(),
            'E' => roots.4.clone(),
            'T' => "/tmp".into(),
            'V' => "/var/tmp".into(),
            _ => return None,
        })
    };
    // Who it runs as: a person's are theirs; the computer's are root's, or User='s.
    let user = match (ctx.user_units, u.get("Service", "User")) {
        (false, Some(v)) => Some(specifiers(v, &base)?).filter(|n| n != "root" && n != "0"),
        _ => None,
    };
    let group = match (ctx.user_units, u.get("Service", "Group")) {
        (false, Some(v)) => Some(specifiers(v, &base)?).filter(|g| g != "root" && g != "wheel" && g != "0"),
        _ => None,
    };
    let as_root = !ctx.user_units && user.is_none() && yes(u.get("Service", "DynamicUser"));
    let (home, gid) = match &user {
        Some(n) => (ctx.account)(n).ok_or_else(|| format!("it runs as {n}, and this Mac has nobody of that name"))?,
        None if ctx.user_units => (ctx.home.clone(), "0".to_string()),
        None => ("/var/root".into(), "0".to_string()),
    };
    let login = user.clone().unwrap_or_else(|| if ctx.user_units { ctx.login.clone() } else { "root".into() });
    let spec = |c: char| -> Option<String> {
        match c {
            'h' => Some(home.clone()),
            'u' => Some(login.clone()),
            _ => base(c),
        }
    };
    let sp = |v: &str| specifiers(v, &spec);

    match u.get("Service", "Type").unwrap_or("simple") {
        "simple" | "exec" | "notify" | "notify-reload" | "idle" | "dbus" | "oneshot" => {}
        "forking" => return Err("it goes into the background by itself (Type=forking), and launchd can't follow a program that does".into()),
        other => return Err(format!("launchd has nothing like Type={other}")),
    }
    let oneshot = u.get("Service", "Type") == Some("oneshot");
    for (key, why) in [
        ("ExecStartPost", "it runs a command after it starts (ExecStartPost=)"),
        ("ExecStop", "it has its own command to stop it (ExecStop=), and launchd stops a job with a signal"),
        ("ExecStopPost", "it runs a command after it stops (ExecStopPost=)"),
        ("ExecCondition", "it checks a condition before it starts (ExecCondition=)"),
        ("Sockets", "a socket starts it (Sockets=), and launchd can't take over systemd's sockets"),
    ] {
        if !u.all("Service", key).is_empty() {
            return Err(why.into());
        }
    }
    let starts = u.all("Service", "ExecStart");
    match starts.len() {
        0 => return Err("its unit has no ExecStart=".into()),
        1 => {}
        n => return Err(format!("it runs {n} commands one after another (ExecStart= {n} times)")),
    }
    for f in u.all("Service", "EnvironmentFile") {
        let f = sp(f)?;
        let (optional, path) = match f.strip_prefix('-') {
            Some(p) => (true, p.to_string()),
            None => (false, f.clone()),
        };
        if optional && !Path::new(&path).exists() {
            continue;
        }
        return Err(format!("it reads settings from {path} (EnvironmentFile=), which launchd can't"));
    }

    let mut env = BTreeMap::new();
    for line in u.all("Service", "Environment") {
        for w in split_words(&sp(line)?)? {
            if let Some((k, v)) = w.split_once('=') {
                env.insert(k.to_string(), v.to_string());
            }
        }
    }
    if let Some(n) = &user {
        for (k, v) in [("HOME", home.clone()), ("USER", n.clone()), ("LOGNAME", n.clone())] {
            env.entry(k.to_string()).or_insert(v);
        }
    }
    let mut dirs = Vec::new();
    // (The tests' jobs are the same on Linux.)
    let certs = if cfg!(test) { Some("/etc/ssl/cert.pem") } else { crate::runtime::mac_certs() };
    if let Some(certs) = certs {
        env.entry("NIX_SSL_CERT_FILE".into()).or_insert_with(|| certs.into());
    }
    for (key, var, root) in [("StateDirectory", "STATE_DIRECTORY", &state), ("CacheDirectory", "CACHE_DIRECTORY", &cache), ("LogsDirectory", "LOGS_DIRECTORY", &logs), ("RuntimeDirectory", "RUNTIME_DIRECTORY", &runtime), ("ConfigurationDirectory", "CONFIGURATION_DIRECTORY", &config)] {
        let mut these = Vec::new();
        for line in u.all("Service", key) {
            for w in split_words(&sp(line)?)? {
                let d = w.split(':').next().unwrap_or(&w).trim_matches('/').to_string();
                if d.is_empty() || d.split('/').any(|c| c == ".." || c == ".") {
                    return Err(format!("{key}={w}: not a folder's name"));
                }
                these.push(format!("{root}/{d}"));
            }
        }
        if !these.is_empty() {
            env.entry(var.to_string()).or_insert_with(|| these.join(":"));
            dirs.extend(these);
        }
    }

    // A person's units also have their manager's HOME and USER to fill in; launchd gives a
    // LaunchAgent the same.
    let mut vars = env.clone();
    if ctx.user_units {
        for (k, v) in [("HOME", &ctx.home), ("USER", &ctx.login), ("LOGNAME", &ctx.login)] {
            vars.entry(k.to_string()).or_insert_with(|| v.clone());
        }
    }
    let main = exec_line(&sp(&starts[0])?, &vars)?;
    let mut pre = Vec::new();
    for line in u.all("Service", "ExecStartPre") {
        pre.push(exec_line(&sp(line)?, &vars)?);
    }
    // Someone's job with folders to make, or something to run as root first: it starts as root.
    let (user, group, becomes) = match user {
        Some(u) if !dirs.is_empty() || pre.iter().any(|p| p.privileged) => {
            let g = group.unwrap_or(gid);
            (None, None, Some((u, g)))
        }
        u => (u, group, None),
    };
    let dir = match u.get("Service", "WorkingDirectory") {
        Some(d) => {
            let d = sp(d)?;
            let d = d.strip_prefix('-').unwrap_or(&d).to_string();
            Some(if d == "~" { home.clone() } else { d })
        }
        None => None,
    };
    let calendar = match timer {
        None => Vec::new(),
        Some(t) => {
            let tu = UnitFile::read(&[t]);
            if let Some(k) = tu.keys_of("Timer").find(|k| k.starts_with("On") && *k != "OnCalendar") {
                return Err(format!("its timer starts it with {k}=, and nami makes a Mac's schedules from OnCalendar= (at:) alone"));
            }
            let mut all = Vec::new();
            for when in tu.all("Timer", "OnCalendar") {
                all.extend(calendar(when)?);
            }
            if all.is_empty() {
                return Err("its timer has no OnCalendar=".into());
            }
            all
        }
    };
    let keep_alive = if oneshot || timer.is_some() {
        KeepAlive::No
    } else {
        match u.get("Service", "Restart").unwrap_or("no") {
            "always" => KeepAlive::Always,
            "on-success" => KeepAlive::OnSuccess,
            "on-failure" | "on-abnormal" | "on-abort" | "on-watchdog" => KeepAlive::OnFailure,
            _ => KeepAlive::No,
        }
    };
    let left_out: Vec<String> = u
        .keys_of("Service")
        .filter(|k| !MAPPED.contains(k) && !QUIET.iter().any(|q| k.starts_with(q)))
        .map(|k| format!("{k}="))
        .collect();
    let logs_dir = if ctx.user_units { format!("{}/Library/Logs/nami", ctx.home) } else { "/Library/Logs/nami".into() };
    Ok(Job {
        label: label(service),
        description: u.get("Unit", "Description").map(sp).transpose()?,
        args: program(&pre, &main, &dirs, becomes.as_ref()),
        env,
        dir,
        user,
        group,
        becomes,
        keep_alive,
        calendar,
        throttle: u.get("Service", "RestartSec").and_then(seconds),
        exit_timeout: u.get("Service", "TimeoutStopSec").or(u.get("Service", "TimeoutSec")).and_then(seconds),
        nice: u.get("Service", "Nice").and_then(|n| n.parse().ok()),
        umask: u.get("Service", "UMask").and_then(|m| u32::from_str_radix(m, 8).ok()).map(|m| m & 0o777),
        log: format!("{logs_dir}/{}.log", service.strip_suffix(".service").unwrap_or(service)),
        dirs,
        as_root,
        left_out,
    })
}

// ---------------------------------------------------------------------------------------------
// OnCalendar= as StartCalendarInterval.

const WEEKDAYS: &[&str] = &["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

fn not_launchd(expr: &str, why: &str) -> String {
    format!("its schedule {expr:?} {why}; on a Mac `at` takes minutely, hourly, daily, weekly, monthly, yearly, or times like \"Mon..Fri 18:00\", \"*-*-* 04:00\" or \"*-*-01 03:30\"")
}

/// One field's values (`*` is None, any): numbers, lists `1,15`, ranges `1..5`, steps `0/15`.
fn field(spec: &str, lo: u32, hi: u32, expr: &str) -> Result<Option<Vec<u32>>, String> {
    if spec == "*" {
        return Ok(None);
    }
    let mut out = Vec::new();
    for item in spec.split(',') {
        let num = |s: &str| -> Result<u32, String> {
            let n: u32 = s.parse().map_err(|_| not_launchd(expr, &format!("has {s:?}, which isn't a number")))?;
            if n < lo || n > hi {
                return Err(not_launchd(expr, &format!("has {n}, outside {lo} to {hi}")));
            }
            Ok(n)
        };
        if let Some((from, step)) = item.split_once('/') {
            let from = if from == "*" { lo } else { num(from)? };
            let step: u32 = step.parse().ok().filter(|s| *s > 0).ok_or_else(|| not_launchd(expr, &format!("has the step {step:?}")))?;
            out.extend((from..=hi).step_by(step as usize));
        } else if let Some((a, b)) = item.split_once("..") {
            let (a, b) = (num(a)?, num(b)?);
            if a > b {
                return Err(not_launchd(expr, &format!("has the range {item}, which goes backwards")));
            }
            out.extend(a..=b);
        } else {
            out.push(num(item)?);
        }
    }
    out.sort();
    out.dedup();
    Ok(Some(out))
}

/// systemd's OnCalendar= (`at:`) as StartCalendarInterval's dictionaries, for what launchd
/// can say: no seconds, years or time zones, and not both a weekday and a day of the month
/// (launchd takes either of them, systemd both).
pub fn calendar(expr: &str) -> Result<Vec<Vec<(&'static str, u32)>>, String> {
    let full = match expr.trim().to_ascii_lowercase().as_str() {
        "minutely" => "*-*-* *:*:00".to_string(),
        "hourly" => "*-*-* *:00:00".into(),
        "daily" => "*-*-* 00:00:00".into(),
        "weekly" => "Mon *-*-* 00:00:00".into(),
        "monthly" => "*-*-01 00:00:00".into(),
        "yearly" | "annually" => "*-01-01 00:00:00".into(),
        "quarterly" => "*-01,04,07,10-01 00:00:00".into(),
        "semiannually" => "*-01,07-01 00:00:00".into(),
        _ => expr.trim().to_string(),
    };
    let mut tokens: Vec<&str> = full.split_whitespace().collect();
    let mut weekday = None;
    if tokens.first().is_some_and(|t| t.starts_with(|c: char| c.is_ascii_alphabetic())) {
        let mut days = Vec::new();
        for item in tokens.remove(0).split(',') {
            let day = |d: &str| -> Result<u32, String> {
                let d = d.to_ascii_lowercase();
                WEEKDAYS.iter().position(|w| d.starts_with(w) && w.len() <= d.len()).map(|i| i as u32 + 1).ok_or_else(|| not_launchd(expr, &format!("has {d:?}, which isn't a weekday")))
            };
            match item.split_once("..") {
                Some((a, b)) => {
                    let (a, b) = (day(a)?, day(b)?);
                    if a > b {
                        return Err(not_launchd(expr, "has a weekday range that goes backwards"));
                    }
                    days.extend(a..=b);
                }
                None => days.push(day(item)?),
            }
        }
        // launchd's Sunday is 0 (or 7).
        let mut days: Vec<u32> = days.into_iter().map(|d| d % 7).collect();
        days.sort();
        days.dedup();
        weekday = Some(days);
    }
    let (mut month, mut day) = (None, None);
    let mut time = ("0", "0", Some("0"));
    let mut had_time = false;
    for t in tokens {
        if t.contains(':') && !had_time {
            let parts: Vec<&str> = t.split(':').collect();
            time = match parts.as_slice() {
                [h, m] => (h, m, None),
                [h, m, s] => (h, m, Some(s)),
                _ => return Err(not_launchd(expr, "has a time that isn't hours:minutes")),
            };
            had_time = true;
        } else if t.contains('-') && month.is_none() && day.is_none() && !had_time {
            let parts: Vec<&str> = t.split('-').collect();
            let (y, m, d) = match parts.as_slice() {
                [y, m, d] => (*y, *m, *d),
                [m, d] => ("*", *m, *d),
                _ => return Err(not_launchd(expr, "has a date that isn't year-month-day")),
            };
            if y != "*" {
                return Err(not_launchd(expr, "names a year"));
            }
            if d.contains('~') {
                return Err(not_launchd(expr, "counts days from the end of the month"));
            }
            month = Some(field(m, 1, 12, expr)?);
            day = Some(field(d, 1, 31, expr)?);
        } else {
            return Err(not_launchd(expr, &format!("has {t:?} (a time zone?)")));
        }
    }
    let (month, day) = (month.flatten(), day.flatten());
    if let Some(s) = time.2
        && field(s, 0, 59, expr)? != Some(vec![0]) {
        return Err(not_launchd(expr, "has seconds, and launchd starts jobs on the minute"));
    }
    let hour = field(time.0, 0, 23, expr)?;
    let minute = field(time.1, 0, 59, expr)?;
    if weekday.is_some() && day.is_some() {
        return Err(not_launchd(expr, "has both a weekday and a day of the month, and launchd would take either"));
    }
    let lists: [(&'static str, Option<Vec<u32>>); 5] = [("Month", month), ("Day", day), ("Weekday", weekday), ("Hour", hour), ("Minute", minute)];
    let mut out: Vec<Vec<(&'static str, u32)>> = vec![Vec::new()];
    for (key, values) in lists {
        let Some(values) = values else { continue };
        out = out.into_iter().flat_map(|d| values.iter().map(move |v| d.iter().copied().chain([(key, *v)]).collect::<Vec<_>>())).collect();
        if out.len() > 500 {
            return Err(not_launchd(expr, "is more than 500 times, too many for launchd"));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// The plist.

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// An XML comment can't have `--` in it, nor end in `-`.
fn comment(s: &str) -> String {
    let mut s = s.replace("--", "- -").replace('\n', " ");
    if s.ends_with('-') {
        s.push(' ');
    }
    s
}

pub fn plist(job: &Job, source: &str, service: &str) -> String {
    let mut p = String::new();
    p += "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
    p += "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n";
    p += &format!("<!-- {MADE_BY} from {} (services.{}); changes here are replaced on the next apply. -->\n", comment(source), comment(service));
    if let Some(d) = &job.description {
        p += &format!("<!-- {} -->\n", comment(d));
    }
    p += "<plist version=\"1.0\">\n<dict>\n";
    let key = |p: &mut String, k: &str| *p += &format!("  <key>{k}</key>\n");
    let string = |p: &mut String, k: &str, v: &str| *p += &format!("  <key>{k}</key>\n  <string>{}</string>\n", xml(v));
    let int = |p: &mut String, k: &str, v: i64| *p += &format!("  <key>{k}</key>\n  <integer>{v}</integer>\n");
    let boolean = |p: &mut String, k: &str, v: bool| *p += &format!("  <key>{k}</key>\n  <{v}/>\n");
    string(&mut p, "Label", &job.label);
    key(&mut p, "ProgramArguments");
    p += "  <array>\n";
    for a in &job.args {
        p += &format!("    <string>{}</string>\n", xml(a));
    }
    p += "  </array>\n";
    if !job.env.is_empty() {
        key(&mut p, "EnvironmentVariables");
        p += "  <dict>\n";
        for (k, v) in &job.env {
            p += &format!("    <key>{}</key>\n    <string>{}</string>\n", xml(k), xml(v));
        }
        p += "  </dict>\n";
    }
    if let Some(d) = &job.dir {
        string(&mut p, "WorkingDirectory", d);
    }
    if let Some(u) = &job.user {
        string(&mut p, "UserName", u);
    }
    if let Some(g) = &job.group {
        string(&mut p, "GroupName", g);
    }
    if job.calendar.is_empty() {
        boolean(&mut p, "RunAtLoad", true);
    } else {
        key(&mut p, "StartCalendarInterval");
        p += "  <array>\n";
        for d in &job.calendar {
            if d.is_empty() {
                p += "    <dict/>\n";
                continue;
            }
            p += "    <dict>\n";
            for (k, v) in d {
                p += &format!("      <key>{k}</key>\n      <integer>{v}</integer>\n");
            }
            p += "    </dict>\n";
        }
        p += "  </array>\n";
    }
    match job.keep_alive {
        KeepAlive::No => {}
        KeepAlive::Always => boolean(&mut p, "KeepAlive", true),
        KeepAlive::OnFailure | KeepAlive::OnSuccess => {
            key(&mut p, "KeepAlive");
            p += &format!("  <dict>\n    <key>SuccessfulExit</key>\n    <{}/>\n  </dict>\n", job.keep_alive == KeepAlive::OnSuccess);
        }
    }
    if let Some(t) = job.throttle {
        int(&mut p, "ThrottleInterval", t.into());
    }
    if let Some(t) = job.exit_timeout {
        int(&mut p, "ExitTimeOut", t.into());
    }
    if let Some(n) = job.nice {
        int(&mut p, "Nice", n.into());
    }
    if let Some(m) = job.umask {
        int(&mut p, "Umask", m.into());
    }
    string(&mut p, "StandardOutPath", &job.log);
    string(&mut p, "StandardErrorPath", &job.log);
    p += "</dict>\n</plist>\n";
    p
}

// ---------------------------------------------------------------------------------------------
// From the nami file's entries.

/// Your own service (`run:` or `script:`) as a job: the unit Linux gets, read for launchd.
/// `exec` is its command made absolute, or services::script_exec's line.
pub fn custom_job(s: &Service, exec: &str, source: &str, ctx: &Ctx) -> Result<Job, String> {
    if s.has_socket() {
        return Err("a socket starts it (systemd { Socket }), and launchd can't take over systemd's sockets".into());
    }
    let unit = services::custom_unit(s, exec, ctx.user_units, source);
    let timer = services::timer_unit(s, source);
    translate(&format!("{}.service", s.name), &s.name, &[&unit], timer.as_deref(), ctx)
}

/// A package's unit with nami's drop-in, as a job.
pub fn package_job(found: &[(String, String, String)], s: &Service, source: &str, ctx: &Ctx) -> Result<Job, String> {
    let mut service = None;
    let mut timer = None;
    for (file, name, text) in found {
        match name.rsplit('.').next().unwrap_or("") {
            "service" => service = Some((file, name, text)),
            "timer" => timer = Some(text.as_str()),
            "socket" => return Err(format!("its socket ({name}) starts it, and launchd can't take over systemd's sockets")),
            "path" => return Err(format!("a path unit ({name}) starts it when a file changes, which nami doesn't do on a Mac")),
            kind => return Err(format!("{name} is a {kind} unit, and a Mac's launchd runs services")),
        }
    }
    let Some((file, name, text)) = service else {
        return Err("it has no .service unit".into());
    };
    if text.lines().map(str::trim).filter(|l| l.starts_with("Exec")).any(|l| l.contains("@out@") || l.contains("@bin@")) {
        return Err(format!("{file} still has a build placeholder"));
    }
    let dropin = services::dropin(s, ctx.user_units, source);
    let mut texts = vec![text.as_str()];
    if let Some(d) = &dropin {
        texts.push(d);
    }
    translate(name, &s.name, &texts, timer, ctx)
}

/// What building gives: the jobs' files in the store, as services.rs's units, and what to say.
pub struct Built {
    pub state: ServicesState,
    /// Services a Mac can't run, and why: said each apply.
    pub left_out: Vec<String>,
    /// Said when a job first starts: (its label, the line).
    pub first: Vec<(String, String)>,
}

pub fn build(store: &Store, services_list: &[Service], packages: &[Entry], user_units: bool, source: &str) -> Result<Built> {
    let home = std::env::var("HOME").unwrap_or_default();
    let login = crate::sys::account_by_uid(crate::sys::euid()).map(|a| a.name).or_else(|| std::env::var("USER").ok()).unwrap_or_default();
    // The group by its name: chown and chroot -g take nobody's group (-2) by name, not as 4294967294.
    let account = |n: &str| crate::sys::account_by_name(n).map(|a| (a.home.display().to_string(), crate::sys::group_name(a.gid).unwrap_or_else(|| a.gid.to_string())));
    let ctx = Ctx { user_units, home, login, account: &account };
    let mut dirs: Vec<String> = packages.iter().flat_map(|e| e.paths.iter().flat_map(|p| [format!("{p}/bin"), format!("{p}/sbin")])).collect();
    if user_units {
        dirs.push(format!("/{}/profiles/default/bin", crate::migrate::VAR));
    }
    dirs.extend(MAC_PATH.iter().map(|d| d.to_string()));
    let mut files = BTreeMap::new();
    let mut units = Vec::new();
    let mut left_out = Vec::new();
    let mut first = Vec::new();
    for s in services_list {
        services::check_tier(s, user_units)?;
        let job = if s.is_custom() {
            // (A package a Mac hasn't got ready-built is left out, and so is what runs it.)
            let exec = match (&s.run, &s.script) {
                (Some(run), _) => services::resolve_exec(store.root(), run, &dirs).map_err(|e| e.to_string()),
                (_, Some(script)) => Ok(services::script_exec(script)),
                _ => unreachable!(),
            };
            exec.and_then(|exec| custom_job(s, &exec, source, &ctx))
        } else {
            match services::package_units(store, s, packages, user_units) {
                Ok(found) => package_job(&found, s, source, &ctx),
                Err(e) => Err(e.to_string().trim_start_matches(&format!("services.{}: ", s.name)).to_string()),
            }
        };
        let job = match job {
            Ok(j) => j,
            Err(why) => {
                let hint = if s.is_custom() { "" } else { "; give it a command for Macs under it, as `macos { run ... }`" };
                left_out.push(format!("services.{}: left out on this Mac: {why}{hint}", s.name));
                continue;
            }
        };
        if !job.left_out.is_empty() {
            left_out.push(format!("services.{}: on a Mac, nami leaves out {} (launchd has nothing like it)", s.name, job.left_out.join(", ")));
        }
        if job.as_root {
            first.push((job.label.clone(), format!("services.{}: runs as root on a Mac, which has no made-up users for services; give it `user:` to run it as someone else", s.name)));
        }
        let file = format!("{}.plist", job.label);
        let mut own = Vec::new();
        // Off: not installed, so launchd doesn't load it at boot or login.
        if s.enable {
            files.insert(file.clone(), plist(&job, source, &s.name));
            own.push(file);
        }
        anyhow::ensure!(!units.iter().any(|u: &Unit| u.name == job.label), "services.{}: {} is made twice", s.name, job.label);
        units.push(Unit { name: job.label.clone(), service: s.name.clone(), files: own, hash: String::new(), enable: s.enable, install: Vec::new(), restart_on: s.restart_on.clone(), mac: Some(job.prepare()), adds: false });
    }
    Ok(Built { state: services::store_units(store, files, units, user_units)?, left_out, first })
}

// ---------------------------------------------------------------------------------------------
// launchd itself.

fn domain(target: &Target) -> String {
    if target.user { format!("gui/{}", crate::sys::euid()) } else { "system".into() }
}

fn launchctl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("/bin/launchctl").args(args).stdin(Stdio::null()).output().map_err(|e| format!("couldn't run launchctl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(text);
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.is_empty() { text.trim().to_string() } else { err })
}

fn loaded(target: &Target, label: &str) -> bool {
    launchctl(&["print", &format!("{}/{label}", domain(target))]).is_ok()
}

/// Out of launchd. `bootout` can return while the job is still quitting, and launchd takes no job
/// of that label until it has: waited for, as long as launchd gives it before killing it.
fn stop(target: &Target, label: &str) -> Result<(), String> {
    let said = launchctl(&["bootout", &format!("{}/{label}", domain(target))]);
    if gone(|| loaded(target, label), GOING_FOR) {
        return Ok(());
    }
    Err(said.err().unwrap_or_else(|| format!("it's still quitting after {} s", GOING_FOR.as_secs())))
}

/// launchd's ExitTimeOut is 20 s when a job doesn't say; a little more.
const GOING_FOR: std::time::Duration = std::time::Duration::from_secs(25);

fn gone(loaded: impl Fn() -> bool, within: std::time::Duration) -> bool {
    let since = std::time::Instant::now();
    while loaded() {
        if since.elapsed() >= within {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100).min(within));
    }
    true
}

fn ids(user: Option<&str>, group: Option<&str>) -> (Option<u32>, Option<u32>) {
    let account = user.and_then(crate::sys::account_by_name);
    let gid = group.and_then(crate::sys::group_id).or(account.as_ref().map(|a| a.gid));
    (account.map(|a| a.uid), gid)
}

/// The folder at `path`, made where missing (0755), opened one part at a time without
/// following a link: a folder a service's user owns is theirs to fill with links, and root
/// must not make or give away something else through one. Only a link root made, in a folder
/// only root can change (/var is /private/var on a Mac), is followed.
fn open_dir_unfollowed(path: &Path) -> std::io::Result<std::fs::File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let bad = |what: String| std::io::Error::other(what);
    if !path.is_absolute() {
        return Err(bad(format!("{} isn't a full path", path.display())));
    }
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let mut dir = fs::File::open("/")?;
    let mut at = std::path::PathBuf::from("/");
    for c in path.components().skip(1) {
        let std::path::Component::Normal(name) = c else { return Err(bad(format!("{}: not a folder's name", path.display()))) };
        let cname = CString::new(name.as_bytes()).map_err(|_| bad(format!("{}: not a folder's name", path.display())))?;
        let next = at.join(name);
        // SAFETY: a valid descriptor and C string; the stat buffer is ours.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatat(dir.as_raw_fd(), cname.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e);
            }
            // SAFETY: as above.
            if unsafe { libc::mkdirat(dir.as_raw_fd(), cname.as_ptr(), 0o755) } != 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        } else if st.st_mode & libc::S_IFMT == libc::S_IFLNK {
            let parent = dir.metadata()?;
            if st.st_uid != 0 || parent.uid() != 0 || parent.mode() & 0o022 != 0 {
                return Err(bad(format!("{} is a link: nami leaves it alone", next.display())));
            }
            let real = fs::canonicalize(&next)?;
            dir = {
                use std::os::unix::fs::OpenOptionsExt;
                fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC).open(&real)?
            };
            at = real;
            continue;
        }
        // SAFETY: as above; the new descriptor is ours to own.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), cname.as_ptr(), flags) };
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            return Err(if e.raw_os_error() == Some(libc::ELOOP) { bad(format!("{} is a link: nami leaves it alone", next.display())) } else { e });
        }
        dir = unsafe { fs::File::from_raw_fd(fd) };
        at = next;
    }
    Ok(dir)
}

/// The log file at `path`, made if missing, never through a link.
fn open_log_unfollowed(path: &Path) -> std::io::Result<std::fs::File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return Err(std::io::Error::other(format!("{}: not a file's name", path.display()))) };
    let dir = open_dir_unfollowed(parent)?;
    let cname = CString::new(name.as_bytes()).map_err(|_| std::io::Error::other("not a file's name"))?;
    // SAFETY: a valid descriptor and C string; the new descriptor is ours to own.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), cname.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC, 0o644 as libc::c_uint) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let f = unsafe { fs::File::from_raw_fd(fd) };
    if !f.metadata()?.is_file() {
        return Err(std::io::Error::other(format!("{} isn't a plain file", path.display())));
    }
    Ok(f)
}

/// The folders and log a job needs, there and its user's.
fn prepare(p: &Prepare) -> Result<(), String> {
    let (uid, gid) = ids(p.user.as_deref(), p.group.as_deref());
    let own = |f: &fs::File, path: &Path| -> Result<(), String> {
        if uid.is_some() || gid.is_some() {
            std::os::unix::fs::fchown(f, uid, gid).map_err(|e| format!("giving {} to its user: {e}", path.display()))?;
        }
        Ok(())
    };
    for d in &p.dirs {
        let made = !Path::new(d).exists();
        let f = open_dir_unfollowed(Path::new(d)).map_err(|e| format!("making {d}: {e}"))?;
        if made || uid.is_some() {
            own(&f, Path::new(d))?;
        }
    }
    let log = Path::new(&p.log);
    let f = open_log_unfollowed(log).map_err(|e| format!("making {}: {e}", log.display()))?;
    own(&f, log)?;
    Ok(())
}

fn start(target: &Target, label: &str, unit: Option<&Unit>) -> Result<(), String> {
    if let Some(p) = unit.and_then(|u| u.mac.as_ref()) {
        prepare(p)?;
    }
    let file = target.dir.join(format!("{label}.plist"));
    let file = file.to_string_lossy();
    let d = domain(target);
    if loaded(target, label) {
        stop(target, label)?;
    }
    // Just booted out, launchd may not take it again for a moment.
    let mut last = String::new();
    for _ in 0..20 {
        match launchctl(&["bootstrap", &d, &file]) {
            Ok(_) => return Ok(()),
            Err(e) => last = e,
        }
        if loaded(target, label) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err(last)
}

/// Stop, start or restart jobs, as services::Activation asks. A restart for a file of its
/// own (`because`) is a kickstart; for its own change, its plist is loaded again.
pub fn run(target: &Target, verb: &str, labels: &[String], new: &[&Unit], because: &BTreeMap<String, String>) {
    for l in labels {
        let unit = new.iter().copied().find(|u| u.name == *l);
        let done = match verb {
            "stop" => stop(target, l),
            "start" => start(target, l, unit),
            "restart" if because.contains_key(l) => {
                // A scheduled one reads it at its next run.
                if unit.and_then(|u| u.mac.as_ref()).is_some_and(|p| p.scheduled) {
                    Ok(())
                } else {
                    launchctl(&["kickstart", "-k", &format!("{}/{l}", domain(target))]).map(|_| ())
                }
            }
            "restart" => stop(target, l).and_then(|_| start(target, l, unit)),
            _ => Ok(()),
        };
        if let Err(e) = done {
            let log = unit.and_then(|u| u.mac.as_ref()).map(|p| format!(", and its log {}", p.log)).unwrap_or_default();
            let later = if target.user { " (your services start when you log in on the Mac's screen)" } else { "" };
            crate::say!("warning: couldn't {verb} {l}: {e}{later} (see `launchctl print {}/{l}`{log})", domain(target));
        }
    }
}

/// A job's state as `nami status` says a unit's: active (running, or waiting for its time),
/// failed (its last run ended badly), inactive.
pub fn state(target: &Target, label: &str) -> String {
    let Ok(out) = launchctl(&["print", &format!("{}/{label}", domain(target))]) else { return "inactive".into() };
    state_of(&out).into()
}

fn state_of(print: &str) -> &'static str {
    let field = |k: &str| print.lines().map(str::trim).find_map(|l| l.strip_prefix(k).and_then(|r| r.trim_start().strip_prefix('=')).map(str::trim));
    if field("state") == Some("running") {
        return "active";
    }
    if field("last exit code").is_some_and(|c| c != "0" && !c.starts_with("(never")) {
        return "failed";
    }
    if print.contains("calendarinterval") || print.contains("StartCalendarInterval") {
        return "active";
    }
    "inactive"
}

/// `restarts:` of a computer's file, on a Mac: the service nami runs by that name, if it's running.
pub fn restart_named(unit: &str) -> Result<String, String> {
    let name = unit.strip_suffix(".service").unwrap_or(unit);
    let target = format!("system/{}", label(name));
    if launchctl(&["print", &target]).is_err() {
        return Err(format!("{unit} isn't one of nami's services on this Mac"));
    }
    launchctl(&["kickstart", "-k", &target]).map(|_| format!("launchctl kickstart -k {target}"))
}

#[cfg(test)]
mod tests;
