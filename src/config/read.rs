//! How a file's keys are read: old names and formats, a computer's file and a
//! package.nami into nami's own keys, names looked up in packages/, login screens.

use super::*;

thread_local! {
    static SAID: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    /// While `nami check` reads a file, which says notices as warnings.
    static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Each package folder's package.nami (as merge names it) -> the package whose
    /// programs its `setuid:` may name. None there for nami's own packages, which may name
    /// one of a package they list (other-linuxes-desktop's bin/fusermount, fuse's).
    pub(super) static SETUID_OWNER: std::cell::RefCell<std::collections::BTreeMap<String, String>> = Default::default();
}

/// A setuid wrapper as `os.wrappers` has it: `4755 <path>`, or `4755 <package>:<path>`, a path
/// in that package alone (one package never makes another's program setuid).
pub fn setuid_wrapper(owner: Option<&str>, path: &str) -> String {
    match owner {
        Some(o) => format!("4755 {o}:{path}"),
        None => format!("4755 {path}"),
    }
}

/// A wrapper's path and the package it must be in, if it says one: `sudo:bin/sudo`.
pub fn wrapper_owner(rel: &str) -> (Option<&str>, &str) {
    match rel.split_once(':') {
        Some((o, p)) if !o.is_empty() && !o.contains('/') => (Some(o), p),
        _ => (None, rel),
    }
}

pub fn deprecated(name: &str, what: &str) {
    note_once(&format!("{name}: {what} (the old way works until nami 1.0)"));
}

/// Said once a run, unless quiet.
pub fn note_once(line: &str) {
    if QUIET.with(|q| q.get()) {
        return;
    }
    if SAID.with(|s| s.borrow_mut().insert(line.to_string())) {
        crate::say!("{line}");
    }
}

pub(crate) fn quietly<T>(f: impl FnOnce() -> T) -> T {
    let was = QUIET.with(|q| q.replace(true));
    let out = f();
    QUIET.with(|q| q.set(was));
    out
}

/// A key's name as `text` writes it at the top, old or `new`, to find its line.
pub(super) fn as_written(text: &str, new: &'static str) -> &'static str {
    let old = RENAMED_KEYS.iter().find(|(_, n)| *n == new).map(|(o, _)| *o);
    match old {
        Some(o) if text.lines().any(|l| l.strip_prefix(o).is_some_and(|r| r.starts_with(':'))) => o,
        _ => new,
    }
}

/// Takes out a file's own `format:`, which is for nami, and renames old keys, each said once.
pub fn modern(v: &mut Value, name: &str) -> anyhow::Result<()> {
    // tray's `trayos:` is `namios:`, silently until 1.0.
    crate::oldnames::keys(v);
    let Some(m) = v.as_mapping_mut() else { return Ok(()) };
    if let Some(f) = m.remove("format") {
        format_is_known(&f, name)?;
    }
    no_os_blocks(m, name)?;
    if !RENAMED_KEYS.iter().any(|(old, _)| m.contains_key(*old)) {
        return Ok(());
    }
    for (old, new) in RENAMED_KEYS {
        anyhow::ensure!(!(m.contains_key(*old) && m.contains_key(*new)), "{name}: {old}: and {new}: both say it, and {old} is now {new}: keep {new}");
    }
    *m = std::mem::take(m)
        .into_iter()
        .map(|(k, val)| match RENAMED_KEYS.iter().find(|(old, _)| k.as_str() == Some(old)) {
            Some((old, new)) => {
                deprecated(name, &format!("{old} is now {new}"));
                (Value::from(*new), val)
            }
            None => (k, val),
        })
        .collect();
    Ok(())
}

/// Where a file's `mac:` or `linux:` goes instead: nami files have no keys for one kind of
/// computer.
pub const PER_COMPUTER_HINT: &str = "per-computer entries go in a config repo, one folder per computer: https://namios.dev/docs/nami/config-repos#share-what-your-computers-have-in-common";

fn no_os_blocks(m: &serde_yaml::Mapping, name: &str) -> anyhow::Result<()> {
    match ["mac", "linux"].into_iter().find(|k| m.contains_key(*k)) {
        Some(k) => anyhow::bail!("{name}: {k}: isn't a key ({PER_COMPUTER_HINT})"),
        None => Ok(()),
    }
}

pub fn format_is_known(f: &Value, name: &str) -> anyhow::Result<()> {
    let n = f.as_u64().filter(|n| *n >= 1).ok_or_else(|| anyhow::anyhow!("{name}: format: is a whole number, 1 for now"))?;
    anyhow::ensure!(n <= FORMAT, "{name}: format: {n}: {NEWER_NAMI}");
    Ok(())
}

/// [`modern`] without notices, for a file read again elsewhere that says them there.
pub fn modern_quietly(v: &mut Value, name: &str) -> anyhow::Result<()> {
    quietly(|| modern(v, name))
}

/// A message in the file's words: keys as written (`users.ada`, not `os.users.ada`), and
/// serde's wording made plain (`true or false, not the text "yes"`).
pub fn plain_message(msg: &str) -> String {
    const INSIDE: &[(&str, &str)] = &[
        ("os.environment", "env"), ("os.settings", "settings"), ("os.", ""),
        ("home.shell", "shell"), ("home.env", "env"), ("home.files", "files"), ("home.aliases", "aliases"), ("home.login-shell", "login-shell"), ("home: ", ""),
        ("environment:", "env:"),
    ];
    let mut out = String::with_capacity(msg.len());
    let mut rest = msg;
    'outer: while !rest.is_empty() {
        let at_word = out.chars().last().is_none_or(|c| !(c.is_alphanumeric() || "._-/~@:".contains(c)));
        if at_word {
            for (from, to) in INSIDE {
                if let Some(after) = rest.strip_prefix(from) {
                    // A word that only starts so, like os.rs or homepage, stays.
                    let next = after.chars().next();
                    let key_follows = from.ends_with(['.', ':', ' ']) || next.is_none_or(|c| !(c.is_alphanumeric() || c == '-'));
                    if key_follows && !(from == &"os." && !after.starts_with(|c: char| c.is_ascii_lowercase())) {
                        out.push_str(to);
                        rest = after;
                        continue 'outer;
                    }
                }
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    serde_words(&out)
}

fn serde_words(msg: &str) -> String {
    let thing = |t: &str| -> String {
        let t = t.trim();
        if let Some(s) = t.strip_prefix("string ") {
            return format!("the text {s}");
        }
        for (p, w) in [("integer `", "the number "), ("floating point `", "the number "), ("boolean `", ""), ("character `", "the text ")] {
            if let Some(v) = t.strip_prefix(p) {
                return format!("{w}{}", v.trim_end_matches('`'));
            }
        }
        match t {
            "map" => "a map".into(),
            "sequence" => "a list".into(),
            "unit value" | "null" => "nothing".into(),
            other => other.to_string(),
        }
    };
    let wanted = |e: &str| -> String {
        let e = e.trim();
        match e {
            "a boolean" => "true or false".into(),
            "a string" | "a borrowed string" | "string" => "text".into(),
            "a sequence" => "a list".into(),
            "usize" | "u64" | "u32" | "u16" | "u8" | "i64" | "i32" | "an integer" | "a number" => "a whole number".into(),
            "a map" | "a YAML mapping" => "a map".into(),
            e if e.starts_with("struct ") || e.starts_with("a map of ") => "a map of settings".into(),
            e => e.to_string(),
        }
    };
    // YAML 1.2 reads yes, no, on and off as text.
    if let Some(at) = msg.find("invalid type: string \"").filter(|_| msg.contains("expected a boolean")) {
        let word = msg[at + "invalid type: string \"".len()..].split('"').next().unwrap_or("");
        if ["yes", "no", "on", "off", "y", "n"].contains(&word.to_ascii_lowercase().as_str()) {
            let yes = ["yes", "on", "y"].contains(&word.to_ascii_lowercase().as_str());
            return format!("{}true or false: write {yes} ({word} is text)", &msg[..at]);
        }
    }
    let (head, tail) = match msg.find("invalid type: ").or_else(|| msg.find("unknown field `")).or_else(|| msg.find("unknown variant `")).or_else(|| msg.find("missing field `")).or_else(|| msg.find("invalid value: ")) {
        Some(at) => (&msg[..at], &msg[at..]),
        None => return msg.to_string(),
    };
    // The message already says where; drop serde's position.
    let tail = tail.split(" at line ").next().unwrap_or(tail);
    let said = if let Some(r) = tail.strip_prefix("invalid type: ").or_else(|| tail.strip_prefix("invalid value: ")) {
        match r.split_once(", expected ") {
            Some((found, exp)) => format!("{}, not {}", wanted(exp), thing(found)),
            None => r.to_string(),
        }
    } else if let Some(r) = tail.strip_prefix("unknown field `") {
        format!("unknown key `{}`", r.split('`').next().unwrap_or(r))
    } else if let Some(r) = tail.strip_prefix("unknown variant `") {
        let (bad, exp) = r.split_once('`').unwrap_or((r, ""));
        let choices: Vec<&str> = exp.split('`').skip(1).step_by(2).collect();
        if choices.is_empty() { format!("{bad} isn't one nami knows") } else { format!("{bad} isn't one of {}", choices.join(", ")) }
    } else if let Some(r) = tail.strip_prefix("missing field `") {
        format!("{}: is needed", r.split('`').next().unwrap_or(r))
    } else {
        tail.to_string()
    };
    format!("{head}{said}")
}

fn likely_key(k: &str) -> Option<&'static str> {
    match k {
        "desktop-settings" | "gsettings" | "dconf" => Some("settings"),
        "allow-unfree" | "nonfree" | "non-free" => Some("unfree"),
        "shell-init" | "shell-rc" | "rc" => Some("shell"),
        "environment" | "variables" => Some("env"),
        _ => None,
    }
}

pub fn unknown_key_hint(close: Option<&str>) -> String {
    match close {
        Some(c) => format!("did you mean `{c}`? or this file needs a newer nami (nami self-update)"),
        None => "or this file needs a newer nami (nami self-update)".to_string(),
    }
}

pub(super) fn is_package_nami(name: &str) -> bool {
    Path::new(name).file_name().is_some_and(|f| crate::oldnames::is_named(f, "package.nami"))
}

/// What's not for a computer's file or a package.nami: old format keys, a package's keys
/// in a computer's file, and `desktop:` in a package, since listing a login screen makes one.
pub(super) fn check_keys(own: &Value, name: &str, scope: Scope) -> anyhow::Result<()> {
    if scope == Scope::User {
        return Ok(());
    }
    let Some(m) = own.as_mapping() else { return Ok(()) };
    anyhow::ensure!(!m.contains_key("distribution"), "{name}: `distribution` comes with a package that says so, `provides distribution` in its package.nami");
    anyhow::ensure!(!m.contains_key("desktop-roles"), "{name}: `desktop-roles` is what a desktop's packages say, `provides shell` and the like in their package.nami");
    for (k, now) in FORMER_KEYS {
        // (A computer's own file picks one by its package: provides.rs.)
        if *k == "kernel" && !is_package_nami(name) {
            continue;
        }
        anyhow::ensure!(!m.contains_key(*k), "{name}: {k}: is {now}");
    }
    if is_package_nami(name) {
        anyhow::ensure!(
            !m.contains_key("desktop"),
            "{name}: desktop: a package that lists a login screen (gdm, namios-greeter) is a desktop by itself; which desktops a computer has is `desktop` in its system.nami"
        );
    } else if let Some(k) = PACKAGE_KEYS.iter().find(|k| m.contains_key(**k)) {
        anyhow::bail!("{name}: {k}: is a package's, for the parts of Linux many packages add to: put it in a package.nami of your own (packages/<name>/package.nami) and list that");
    }
    Ok(())
}

/// A computer's file or a package.nami in nami's own keys ([`COMPUTER_KEYS`]). A package
/// also brings its checks.nami, and one that lists a login screen is a desktop.
pub(super) fn read_keys(mut own: Value, name: &str, base: &Path, scope: Scope) -> anyhow::Result<Value> {
    if scope == Scope::User {
        return Ok(own);
    }
    let package = is_package_nami(name);
    let Some(m) = own.as_mapping_mut() else { return Ok(own) };
    let mut put = serde_yaml::Mapping::new();
    // (The package it names says which kernel: provides.rs. Here the file's alone, without it.)
    if !package {
        m.remove("kernel");
    }
    if let Some(v) = m.remove("env") {
        put.insert("environment".into(), v);
    }
    if let Some(Value::Sequence(list)) = m.remove("without") {
        let (units, packages): (Vec<Value>, Vec<Value>) =
            list.into_iter().partition(|v| v.as_str().is_some_and(|n| crate::services::UNIT_TYPES.iter().any(|t| n.ends_with(t))));
        if !packages.is_empty() {
            put.insert("without".into(), Value::Sequence(packages));
        }
        if !units.is_empty() {
            put.insert("mask".into(), Value::Sequence(units));
        }
    }
    if let Some(v) = m.remove("login") {
        let Value::Mapping(login) = v else {
            anyhow::bail!("{name}: login: <program>: login, su or its rules; all: [lines every login gets]");
        };
        let mut services = serde_yaml::Mapping::new();
        for (k, v) in login {
            if k.as_str() == Some("all") {
                put.insert("login".into(), v);
            } else {
                services.insert(k, v);
            }
        }
        if !services.is_empty() {
            put.insert("login-services".into(), Value::Mapping(services));
        }
    }
    if let Some(v) = m.remove("setuid") {
        let paths: Vec<String> = serde_yaml::from_value(v).map_err(|_| anyhow::anyhow!("{name}: setuid: a list of paths in the packages, like bin/sudo"))?;
        let owner = SETUID_OWNER.with(|o| o.borrow().get(name).cloned());
        put.insert("wrappers".into(), Value::Sequence(paths.iter().map(|p| Value::from(setuid_wrapper(owner.as_deref(), p))).collect()));
    }
    if let Some(v) = m.remove("provides") {
        super::provides::check(&v, name)?;
        if let Some(set) = v.get("kernel").and_then(|k| k.get("package-set")) {
            put.insert("kernel".into(), set.clone());
        }
    }
    // Only nami doctor and nami check use it.
    if let Some(v) = m.remove("hardware") {
        crate::hardware::parse(&v, name)?;
    }
    let boot: &[(&str, &str)] = &[("kernel", "kernel"), ("microcode", "early-boot"), ("initrd-programs", "initrd-programs"), ("initrd-modules", "initrd-modules"), ("kernel-options", "kernel-options")];
    let drivers: &[(&str, &str)] = &[("firmware", "firmware"), ("graphics", "graphics"), ("graphics-32bit", "graphics-32bit"), ("kernel-modules", "kernel-modules")];
    for (key, parts) in [("boot", boot), ("drivers", drivers)] {
        let Some(v) = m.remove(key) else { continue };
        let Value::Mapping(given) = v else { anyhow::bail!("{name}: {key}: {}", parts.iter().map(|p| p.0).collect::<Vec<_>>().join(", ")) };
        for (k, v) in given {
            let inner = parts.iter().find(|p| k.as_str() == Some(p.0)).map(|p| p.1);
            let inner = inner.ok_or_else(|| anyhow::anyhow!("{name}: {key}: {}: one of {}", crate::secrets::key_text(&k), parts.iter().map(|p| p.0).collect::<Vec<_>>().join(", ")))?;
            if inner == "kernel-options" {
                kernel_options(name, &v)?;
            }
            put.insert(inner.into(), v);
        }
    }
    if package {
        if let Some(Value::Mapping(files)) = m.remove("files") {
            let (mut kept, mut units, mut built, mut tools) = (serde_yaml::Mapping::new(), serde_yaml::Mapping::new(), serde_yaml::Mapping::new(), Vec::new());
            for (k, v) in files {
                let path = k.as_str().unwrap_or_default().to_string();
                if let Some(unit) = path.strip_prefix("/etc/systemd/system/") {
                    units.insert(unit.into(), v);
                } else if let Some(unit) = path.strip_prefix("/etc/systemd/user/") {
                    units.insert(format!("user/{unit}").into(), v);
                } else if let Some(script) = v.get("script") {
                    for t in v.get("tools").and_then(Value::as_sequence).into_iter().flatten() {
                        if !tools.contains(t) {
                            tools.push(t.clone());
                        }
                    }
                    if let Some(extra) = v.as_mapping().and_then(|o| o.keys().filter_map(Value::as_str).find(|x| !["script", "tools"].contains(x))) {
                        anyhow::bail!("{name}: files: {path}: {extra}: a file made by a script has `script` and `tools`");
                    }
                    built.insert(k, script.clone());
                } else {
                    kept.insert(k, v);
                }
            }
            for (key, map) in [("files", kept), ("units", units), ("build", built)] {
                if !map.is_empty() {
                    put.insert(key.into(), Value::Mapping(map));
                }
            }
            if !tools.is_empty() {
                put.insert("build-tools".into(), Value::Sequence(tools));
            }
        }
        let found = crate::oldnames::find_in(base, "checks.nami");
        if let Ok(text) = std::fs::read_to_string(&found) {
            let file = found.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            let checks = match name.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/{file}"),
                None => file,
            };
            let mut value: Value = crate::lang::read(&text).map_err(|e| anyhow::anyhow!("{checks}: {e}"))?;
            // Its keys are checks' names: a number `format:` is its format, a check called format is a map.
            if let Some(m) = value.as_mapping_mut().filter(|m| m.get("format").is_some_and(Value::is_number)) {
                format_is_known(&m.remove("format").unwrap_or_default(), &checks)?;
            }
            if !value.is_null() {
                put.insert("checks".into(), value);
            }
        }
        // Someone's own package that lists a login screen is a desktop, its session on the login
        // screen, unless it lists a desktop too (with_login_screen): the way before `provides:`,
        // which nami's own say.
        if lists_login_screen(m) || LISTED_UNUSED.with(|l| l.borrow().contains(name)) {
            let me = base.canonicalize().ok().and_then(|d| d.file_name().map(|f| f.to_string_lossy().into_owned()));
            if let Some(me) = me.filter(|me| !crate::new::is_package(me)) {
                put.insert("desktop".into(), Value::Sequence(vec![Value::from(me)]));
            }
        }
    }
    for (k, v) in put {
        m.insert(k, v);
    }
    Ok(own)
}

pub(super) fn complete(value: Value, name: &str, mine: &Value) -> anyhow::Result<Value> {
    match Scope::of(name, mine) {
        Scope::System => with_login_screen(value, mine),
        Scope::User => Ok(value),
    }
}

/// A `packages:` entry's name: a folder's own name (../gdm is gdm), or the catalog name without a version.
pub fn entry_name(entry: &str) -> &str {
    let entry = entry.strip_prefix(OWN_PREFIX).or_else(|| entry.strip_prefix(CATALOG_PREFIX)).unwrap_or(entry);
    if crate::build::Builder::is_recipe(entry) {
        entry.trim_end_matches('/').rsplit('/').next().unwrap_or(entry)
    } else {
        crate::index::split_version(entry).0
    }
}

/// The value as a [`Config`] reads it: computer keys under `os:`, a person's under `home:`.
/// `mine` is the file before nami's package files added theirs, which is all a computer
/// nami didn't make gets.
pub(super) fn inside(mut value: Value, mine: &Value, name: &str) -> anyhow::Result<Value> {
    let own = mine.get("packages").and_then(Value::as_sequence).cloned().unwrap_or_default();
    let Some(m) = value.as_mapping_mut() else { return Ok(value) };
    let known: Vec<&str> = [TOP_KEYS, COMPUTER_KEYS, USER_KEYS].concat();
    for k in m.keys().filter_map(Value::as_str) {
        if !known.contains(&k) {
            anyhow::bail!("{name}: unknown key `{k}` ({})", unknown_key_hint(likely_key(k).or_else(|| closest(k, &known))));
        }
    }
    match Scope::of(name, mine) {
        Scope::System => {
            // (What it picks for a desktop's roles is worked out by now, or is said where it is.)
            for role in super::provides::ROLES.iter().filter(|r| mine.get(**r).is_none_or(Value::is_string)) {
                if m.get(*role).is_some_and(Value::is_string) {
                    m.shift_remove(*role);
                }
            }
            if let Some(k) = USER_KEYS.iter().find(|k| m.contains_key(**k)) {
                anyhow::bail!("{name}: {k}: is a person's, in their {USER_FILE}");
            }
            let mut os = serde_yaml::Mapping::new();
            for k in COMPUTER_KEYS.iter().filter(|k| **k != "wifi") {
                if let Some(v) = m.remove(*k) {
                    os.insert((*k).into(), v);
                }
            }
            if let Some(v) = m.remove("settings") {
                os.insert("settings".into(), v);
            }
            // `updates: manual` keeps the daily timer off, as `without:` would.
            if let Some(v) = os.remove("updates") {
                let on = updates_of(&Value::Mapping([("updates".into(), v)].into_iter().collect())).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
                if !on {
                    let mask = os.entry("mask".into()).or_insert_with(|| Value::Sequence(Vec::new()));
                    if let Some(list) = mask.as_sequence_mut().filter(|l| !l.iter().any(|u| u.as_str() == Some(UPDATE_TIMER))) {
                        list.push(UPDATE_TIMER.into());
                    }
                }
            }
            // The package files' /etc files; the file's own apply everywhere.
            if let Some(Value::Mapping(all)) = m.remove("files") {
                let theirs = mine.get("files").and_then(Value::as_mapping).cloned().unwrap_or_default();
                let added: serde_yaml::Mapping = all.into_iter().filter(|(k, v)| theirs.get(k) != Some(v)).collect();
                if !added.is_empty() {
                    os.insert("files".into(), Value::Mapping(added));
                }
                if !theirs.is_empty() {
                    m.insert("files".into(), Value::Mapping(theirs));
                }
            }
            // A unit the package files turn on starts where its [Install] says; `per-person: true` makes it each person's.
            let listed = mine.get("services").and_then(Value::as_mapping).cloned().unwrap_or_default();
            if let Some(services) = m.get_mut("services").and_then(Value::as_mapping_mut) {
                let (mut start, mut each) = (Vec::new(), Vec::new());
                services.retain(|k, v| {
                    let Some(unit) = k.as_str().filter(|n| crate::services::UNIT_TYPES.iter().any(|t| n.ends_with(t))) else { return true };
                    match v {
                        Value::Bool(true) if !listed.contains_key(k) => start.push(Value::from(unit)),
                        // (Its `macos:` is a Mac's, and each person's is namiOS's.)
                        Value::Mapping(o) if o.get("per-person") == Some(&Value::Bool(true)) && o.keys().all(|k| matches!(k.as_str(), Some("per-person" | "macos"))) => each.push(Value::from(unit)),
                        _ => return true,
                    }
                    false
                });
                for (key, list) in [("start", start), ("start-per-person", each)] {
                    if !list.is_empty() {
                        os.insert(key.into(), Value::Sequence(list));
                    }
                }
                let theirs: serde_yaml::Mapping = services.iter().filter(|(k, _)| !listed.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
                services.retain(|k, _| listed.contains_key(k));
                if !theirs.is_empty() {
                    os.insert("services".into(), Value::Mapping(theirs));
                }
            }
            if m.get("services").and_then(Value::as_mapping).is_some_and(|s| s.is_empty()) {
                m.remove("services");
            }
            if let Some(v) = m.remove("packages") {
                os.insert("packages".into(), v);
                m.insert("packages".into(), Value::Sequence(own));
            }
            m.insert("os".into(), Value::Mapping(os));
        }
        Scope::User => {
            if let Some(k) = COMPUTER_KEYS.iter().find(|k| m.contains_key(**k)) {
                anyhow::bail!("{name}: {k}: is the computer's, in system.nami");
            }
            // namiOS's desktop reads it from the file itself.
            m.remove("namios");
            let mut home = serde_yaml::Mapping::new();
            for k in USER_KEYS {
                if let Some(v) = m.remove(*k) {
                    home.insert((*k).into(), v);
                }
            }
            if let Some(files) = m.remove("files") {
                let mut mine = serde_yaml::Mapping::new();
                for (path, v) in files.as_mapping().cloned().unwrap_or_default() {
                    let p = path.as_str().unwrap_or_default();
                    let rel = p.strip_prefix("~/").ok_or_else(|| anyhow::anyhow!("{name}: files: {p}: a person's files are in their home, ~/...; the computer's are in system.nami"))?;
                    mine.insert(rel.into(), v);
                }
                home.insert("files".into(), Value::Mapping(mine));
            }
            if !home.is_empty() {
                m.insert("home".into(), Value::Mapping(home));
            }
        }
    }
    Ok(value)
}

/// The nearest `packages` folder going up from `base`, not past the top of a git repo.
pub fn packages_dir(base: &Path) -> Option<std::path::PathBuf> {
    let base = absolute(base);
    for d in base.ancestors() {
        if d.file_name().is_some_and(|n| n == PACKAGES_DIR) {
            return Some(d.to_path_buf());
        }
        if d.join(PACKAGES_DIR).is_dir() {
            return Some(d.join(PACKAGES_DIR));
        }
        if d.join(".git").exists() {
            break;
        }
    }
    None
}

/// A bare name in `packages:` is the catalog's package, set up by the folder of its name
/// in the nearest packages/ when there is one. Rewritten here into that folder's path, so
/// the rest of nami sees it written so. A package.nami's own name is the catalog's program.
/// One of nami's own packages no catalog program is called (`- sync`), with no folder of that
/// name in a packages/ folder, is its copy in the cache ([`crate::new::built_in_package`]).
pub(crate) fn resolve_names(value: &mut Value, base: &Path) {
    resolve_own(value, base, false);
    resolve_names_with(value, base, crate::sys::cache_home().as_deref());
}

/// Whether the file at `base` that `text` is of says where each name is from, by its imports: then
/// a folder that has the name too isn't it. (In YAML a name alone is the folder's. A package's
/// setup is read as YAML, so its file is asked; what nami generates imports nothing.)
pub(crate) fn says_where_from(text: &str, name: &str, base: &Path) -> bool {
    let says = |t: &str| crate::lang::is(t) && !t.starts_with(crate::lang::GENERATED);
    says(text) || is_package_nami(name) && crate::folder_rule::text_of(&crate::oldnames::find_in(base, "package.nami")).is_ok_and(|t| says(&t))
}

/// [`resolve_names`] for a file that isn't a package's, by its own `text`: what a file in nami's
/// language imports from nixpkgs or nami is theirs, whatever packages/ has. nami's own copied
/// there is still nami's. `parsed`: read by [`super::parse`], so nami's own say so (`nami:`).
pub(crate) fn resolve_names_of(text: &str, value: &mut Value, base: &Path, parsed: bool) {
    if !says_where_from(text, "", base) {
        return resolve_names(value, base);
    }
    if !parsed {
        for p in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
            if let Some(n) = p.as_str().filter(|n| is_bare_name(n) && own_copy(n, base).is_some()) {
                *p = Value::String(format!("{OWN_PREFIX}{n}"));
            }
        }
    }
    resolve_own(value, base, true);
    for p in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
        if let Some(n) = p.as_str().and_then(|n| n.strip_prefix(CATALOG_PREFIX)) {
            *p = Value::String(n.to_string());
        } else if let Some(d) = p.as_str().filter(|n| is_bare_name(n)).and_then(|n| Some(packages_dir(base)?.join(n))).filter(|d| crate::folder_rule::kept(d)) {
            *p = Value::String(super::merge::relative_to(&d, &absolute(base)));
        } else if let Some(d) = p.as_str().filter(|n| is_bare_name(n) && crate::new::is_built_in(n)).and_then(|n| own_package(n, base, true)) {
            *p = Value::String(d);
        }
    }
}

/// The folder in packages/ that is nami's own `name`, copied there by nami.
fn own_copy(name: &str, base: &Path) -> Option<std::path::PathBuf> {
    let name = crate::oldnames::package(name).unwrap_or(name);
    packages_dir(base).and_then(|d| crate::oldnames::package_folder(&d, name)).filter(|d| crate::new::is_own_copy(d, name) || crate::folder_rule::kept(d))
}

/// The names `text` imports from nixpkgs or nami, for any computer, while packages/ has another
/// folder of that name, which until 0.48 was taken instead: each with where an import finds that folder.
pub fn folders_not_meant(text: &str, base: &Path) -> Vec<(String, String)> {
    let Some(dir) = packages_dir(base).filter(|_| says_where_from(text, "", base)) else { return Vec::new() };
    let at = super::merge::relative_to(&dir, &absolute(base));
    let at = if at.starts_with('.') { at } else { format!("./{at}") };
    let mut out = Vec::new();
    packages_everywhere(&mut crate::lang::raw(text).unwrap_or_default(), &mut |name| {
        let n = imported_name(name);
        if is_bare_name(n) && !out.iter().any(|(o, _)| o == n) && crate::oldnames::is_file(&dir.join(n).join("package.nami")) && !crate::new::is_own_copy(&dir.join(n), n) {
            out.push((n.to_string(), at.clone()));
        }
        None
    });
    out
}

/// `text` with those `names` imported from where [`folders_not_meant`] says, in its `on` blocks too.
pub fn folders_meant(text: &str, names: &[(String, String)]) -> anyhow::Result<String> {
    let mut v = crate::lang::raw(text).map_err(|e| anyhow::anyhow!("{e}"))?;
    packages_everywhere(&mut v, &mut |name| names.iter().find(|(n, _)| n == imported_name(name)).map(|(n, from)| format!("{from}/{n}")));
    crate::lang::put_raw(text, &v).map_err(|e| anyhow::anyhow!("{e}"))
}

/// `git` of `nixpkgs:git` and `nami:git`.
pub(crate) fn imported_name(listed: &str) -> &str {
    listed.strip_prefix(OWN_PREFIX).unwrap_or(crate::index::strip_nixpkgs(listed))
}

/// Each name a file ([`crate::lang::raw`]) lists in `packages`, its `on` blocks' too, renamed to what `f` gives.
fn packages_everywhere(v: &mut Value, f: &mut dyn FnMut(&str) -> Option<String>) {
    let Value::Mapping(m) = v else { return };
    for (k, v) in m.iter_mut() {
        match k.as_str() {
            Some("packages") => for p in v.as_sequence_mut().into_iter().flatten() {
                match p {
                    Value::String(s) => if let Some(new) = f(s) { *s = new },
                    Value::Mapping(m) if m.len() == 1 => {
                        let (k, v) = m.iter().next().map(|(k, v)| (k.clone(), v.clone())).unwrap_or_default();
                        if let Some(new) = k.as_str().and_then(&mut *f) { *m = [(new.into(), v)].into_iter().collect() }
                    }
                    _ => {}
                }
            },
            Some(on) if crate::lang::is_on(on) => packages_everywhere(v, f),
            _ => {}
        }
    }
}

pub(crate) fn resolve_names_with(value: &mut Value, base: &Path, cache: Option<&Path>) {
    let built_in = |n: &str| cache.and_then(|c| crate::new::built_in_package(n, c)).map(|d| Value::String(d.display().to_string()));
    let Some(dir) = packages_dir(base) else {
        for p in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
            if let Some(n) = p.as_str().and_then(|n| n.strip_prefix(CATALOG_PREFIX)) {
                *p = Value::String(n.to_string());
            } else if let Some(d) = p.as_str().filter(|n| is_bare_name(n)).and_then(built_in) {
                *p = d;
            }
        }
        return;
    };
    let here = absolute(base);
    let up = here.ancestors().position(|a| dir.starts_with(a)).unwrap_or(0);
    let meet = here.ancestors().nth(up).unwrap_or(&here).to_path_buf();
    let down = dir.strip_prefix(&meet).unwrap_or(Path::new("")).to_path_buf();
    let mut rel = if up == 0 { ".".to_string() } else { vec![".."; up].join("/") };
    if !down.as_os_str().is_empty() {
        rel = format!("{rel}/{}", down.display());
    }
    for p in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
        // `nixpkgs:niri` is nixpkgs' niri itself, never a folder.
        if let Some(n) = p.as_str().and_then(|n| n.strip_prefix(CATALOG_PREFIX)) {
            *p = Value::String(n.to_string());
            continue;
        }
        let Some(n) = p.as_str().filter(|n| is_bare_name(n)) else { continue };
        // tray's name for one of its own, like `- trayos`: the package it is now, when that's there.
        if let Some(now) = crate::oldnames::package(n).filter(|now| crate::oldnames::is_file(&dir.join(now).join("package.nami")) && !(n == "desktop" && dir.join(n).is_dir())) {
            *p = Value::String(format!("{rel}/{now}"));
        } else if crate::oldnames::is_file(&dir.join(n).join("package.nami")) && dir.join(n) != here {
            *p = Value::String(format!("{rel}/{n}"));
        } else if let Some(d) = built_in(n) {
            *p = d;
        }
    }
}

/// A package.nami's own `packages:`: a bare name is the catalog's package, even with a
/// folder of that name beside it; another package is named by its path (`../git`). nami's own
/// packages (the ones it ships, copied into a computer's packages/) list each other by name:
/// those are rewritten into the folder's path, as [`resolve_names`] does, and returned.
/// `from_repo`: a community package, read from its repo.
/// `imports`: its file says where each is from ([`says_where_from`]).
pub(crate) fn resolve_package_names(value: &mut Value, base: &Path, from_repo: bool, imports: bool) -> Vec<String> {
    let mut by_name = Vec::new();
    if from_repo {
        // (Nothing beside it is nami's: as this nami has it.)
        for p in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
            let own = p.as_str().and_then(|n| n.strip_prefix(OWN_PREFIX)).map(|n| crate::oldnames::package(n).unwrap_or(n)).filter(|n| crate::new::is_package(n));
            if let Some(d) = own.and_then(|n| crate::new::any_own_package(n, &crate::sys::cache_home()?)) {
                by_name.push(d.display().to_string());
                *p = Value::String(d.display().to_string());
            }
        }
    } else {
        let had: Vec<Option<usize>> = value.get("packages").and_then(Value::as_sequence).into_iter().flatten().enumerate().map(|(i, p)| p.as_str().filter(|n| n.starts_with(OWN_PREFIX)).map(|_| i)).collect();
        resolve_own(value, base, imports);
        by_name.extend(had.into_iter().flatten().filter_map(|i| value["packages"][i].as_str().filter(|p| !p.starts_with(OWN_PREFIX)).map(String::from)));
    }
    let dir = packages_dir(base);
    let here = absolute(base);
    let ours = !from_repo && here.file_name().and_then(|f| f.to_str()).is_some_and(|f| crate::new::is_package(&crate::oldnames::package(f).map(String::from).unwrap_or_else(|| f.to_string())));
    for p in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
        if let Some(n) = p.as_str().and_then(|n| n.strip_prefix(CATALOG_PREFIX)) {
            *p = Value::String(n.to_string());
            continue;
        }
        let (Some(dir), true) = (&dir, ours) else { continue };
        let Some(n) = p.as_str().filter(|n| is_bare_name(n)).map(String::from) else { continue };
        let now = crate::oldnames::package(&n).unwrap_or(&n).to_string();
        if let Some(folder) = crate::oldnames::package_folder(dir, &n).filter(|d| crate::new::is_package(&now) && *d != here) {
            let path = super::merge::relative_to(&folder, &here);
            by_name.push(path.clone());
            *p = Value::String(path);
        }
    }
    by_name
}

/// The names in a package.nami's `packages:` that are the catalog's while a folder of
/// that name is beside it: `nami check` says which path names the folder.
pub(crate) fn names_beside(text: &str, base: &Path) -> Vec<(String, String)> {
    let Ok(v) = crate::yaml_text::from_str(text) else { return Vec::new() };
    let Some(dir) = packages_dir(base) else { return Vec::new() };
    let here = absolute(base);
    let mut copy = v.clone();
    let by_name = resolve_package_names(&mut copy, base, false, says_where_from(text, "", base));
    v.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str)
        .filter(|n| is_bare_name(n) && crate::oldnames::is_file(&dir.join(n).join("package.nami")) && dir.join(n) != here)
        .map(|n| (n.to_string(), super::merge::relative_to(&dir.join(n), &here)))
        .filter(|(_, path)| !by_name.contains(path))
        .collect()
}

/// `nixpkgs:<name>`: the catalog's package alone, where a folder of that name would set up
/// more. niri's folder is the desktop; a login screen only wants the program.
pub const CATALOG_PREFIX: &str = "nixpkgs:";
/// `nami:<name>`: nami's own package, wherever the file is: the one in packages/ beside it, else
/// as this nami has it. (`from nami import base`, in someone's package.)
pub const OWN_PREFIX: &str = "nami:";

/// Where nami's own package that `entry` says (`nami:hello`) is, as this nami has it.
pub fn own_build(entry: &str) -> Option<String> {
    let name = entry.strip_prefix(OWN_PREFIX)?;
    Some(crate::new::any_own_package(name, &crate::sys::cache_home()?).filter(|_| crate::new::is_package(name))?.display().to_string())
}

/// Where nami's own `name` is, for a file at `base`: a path to its folder. `imports`: only nami's own
/// in packages/ is taken from there, never another folder of the name.
fn own_package(name: &str, base: &Path, imports: bool) -> Option<String> {
    let name = crate::oldnames::package(name).unwrap_or(name);
    if !crate::new::is_package(name) {
        return None;
    }
    let there = if imports { own_copy(name, base) } else { packages_dir(base).and_then(|d| crate::oldnames::package_folder(&d, name)) };
    match there {
        Some(d) => Some(super::merge::relative_to(&d, &absolute(base))),
        None => crate::new::any_own_package(name, &crate::sys::cache_home()?).map(|d| d.display().to_string()),
    }
}

fn resolve_own(value: &mut Value, base: &Path, imports: bool) {
    for p in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
        if let Some(at) = p.as_str().and_then(|n| n.strip_prefix(OWN_PREFIX)).and_then(|n| own_package(n, base, imports)) {
            *p = Value::String(at);
        }
    }
}

pub(crate) fn is_bare_name(n: &str) -> bool {
    !n.is_empty() && !n.contains(['/', ':', '@']) && !crate::oldnames::ends_with_extension(n)
}

/// The computer's packages in listed order, each set's in its place: base's come first,
/// since earlier files win in sw/, and the file's own last.
fn in_listed_order(value: &mut Value, mine: &Value) {
    // Only what's in the list: a folder's own names are as it wrote them.
    fn expand(list: &[String], all: &[String], out: &mut Vec<String>, seen: &mut std::collections::HashSet<String>) {
        for name in list {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(setup) = FOLDERS.with(|f| f.borrow().get(crate::index::split_version(name).0).cloned()) {
                let theirs: Vec<String> = setup.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).map(|p| entry_name(p).to_string()).collect();
                expand(&theirs, all, out, seen);
            }
            if all.contains(name) {
                out.push(name.clone());
            }
        }
    }
    let Some(list) = value.get("packages").and_then(Value::as_sequence) else { return };
    let all: Vec<String> = list.iter().filter_map(Value::as_str).map(String::from).collect();
    let top: Vec<String> = mine.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let mut out = Vec::new();
    expand(&top, &all, &mut out, &mut Default::default());
    for p in all {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    value.as_mapping_mut().map(|m| m.insert("packages".into(), Value::Sequence(out.into_iter().map(Value::from).collect())));
}

/// One login screen per computer: the file's, else the one listed nearest, like
/// namios-greeter before niri's gdm. Two as near: say which.
fn with_login_screen(mut value: Value, mine: &Value) -> anyhow::Result<Value> {
    in_listed_order(&mut value, mine);
    // A package that lists a login screen and a desktop, like namios, only picks the login screen.
    let desktops = folder_desktops();
    let picks_only = |d: &str| FOLDERS.with(|f| f.borrow().iter().any(|(n, m)| n == d && lists_login_screen(m))) && !desktops.iter().any(|x| x == d);
    if let Some(list) = value.get_mut("desktop").and_then(Value::as_sequence_mut) {
        list.retain(|d| !d.as_str().is_some_and(picks_only));
    }
    let texts = |v: &Value, k: &str| -> Vec<String> { v.get(k).and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).map(|p| entry_name(p).to_string()).collect() };
    let all = texts(&value, "desktop");
    let sessions = super::provides::sessions(all.clone(), &texts(mine, "desktop"), &texts(mine, "packages"));
    // In the flat view, a session is of the file that lists the package providing it.
    for (package, session) in super::provides::providers("desktop").iter().filter(|(_, s)| sessions.contains(s)) {
        if let Some(who) = crate::flat::lister(package) {
            let mark = crate::flat::mark();
            let own = Value::Mapping([("desktop".into(), Value::Sequence(vec![session.as_str().into()]))].into_iter().collect());
            crate::flat::record(&who, &own, Default::default(), None);
            crate::flat::to_front(mark);
        }
    }
    if let (Some(who), Some(m)) = (super::provides::distribution()?, value.as_mapping_mut()) {
        m.insert("distribution".into(), who);
    }
    let roles = super::provides::roles(&sessions, &texts(mine, "packages"), &texts(mine, "without")).map_err(|e| anyhow::anyhow!("{}: {e}", if mine.get("desktop").is_some() { "desktop" } else { "packages" }))?;
    if let Some(m) = value.as_mapping_mut().filter(|_| roles.as_mapping().is_some_and(|r| !r.is_empty())) {
        m.insert("desktop-roles".into(), roles);
    }
    if let Some(m) = value.as_mapping_mut().filter(|_| sessions != all) {
        m.insert("desktop".into(), sessions.into_iter().map(Value::from).collect::<Vec<_>>().into());
    }
    // Picked by the package's name, it's known by its service.
    if let Some(picked) = value.get("login-screen").and_then(Value::as_str).map(String::from) {
        if let Some(m) = value.as_mapping_mut() {
            m.insert("login-screen".into(), super::provides::known_by("login-screen", &picked).into());
        }
        return Ok(value);
    }
    let found = listed_login_screens(&value);
    if let Some((d, p, dm)) = found.first() {
        let d = *d;
        let (p, dm) = (p.clone(), dm.clone());
        let tied: Vec<&str> = found.iter().filter(|f| f.0 == d).map(|f| f.1.as_str()).collect();
        anyhow::ensure!(tied.len() == 1, "two login screens are listed as near ({}): say which: `login-screen {}`", tied.join(", "), tied[0]);
        // In the flat view, it's the file that lists that login screen.
        if let Some(who) = crate::flat::lister(&p) {
            let mark = crate::flat::mark();
            crate::flat::record(&who, &serde_yaml::from_str(&format!("login-screen: {dm}")).unwrap_or_default(), Default::default(), None);
            crate::flat::to_front(mark);
        }
        if let Some(m) = value.as_mapping_mut() {
            m.insert("login-screen".into(), Value::from(dm));
        }
    }
    Ok(value)
}

/// The login screens a computer's packages list, as (depth, package, display manager), nearest first.
fn listed_login_screens(value: &Value) -> Vec<(usize, String, String)> {
    let listed: Vec<&str> = value.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).collect();
    let mut found: Vec<(usize, String, String)> = super::provides::providers("login-screen")
        .into_iter()
        .filter(|(p, _)| listed.iter().any(|l| entry_name(l) == p))
        .map(|(p, dm)| (depth_of(&p).unwrap_or(usize::MAX), p, dm))
        .collect();
    found.sort();
    found
}

/// The login screens a computer's sets bring but don't use, like niri's GDM under namiOS's
/// own: left out with all they set up. One the file lists itself stays.
pub(super) fn unused_login_screens(value: &Value, mine: &Value) -> Vec<String> {
    let found = listed_login_screens(value);
    let own: Vec<&str> = mine.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).map(entry_name).collect();
    // (The others are left out already when it's picked by its package: provides.rs.)
    let picked = match value.get("login-screen").and_then(Value::as_str) {
        Some(dm) => super::provides::known_by("login-screen", dm),
        None => match found.as_slice() {
            [] => return Vec::new(),
            [(d, _, dm), rest @ ..] if !rest.iter().any(|r| r.0 == *d && r.2 != *dm) => dm.clone(),
            // Two as near: with_login_screen asks which.
            _ => return Vec::new(),
        },
    };
    found.iter().filter(|(_, p, dm)| *dm != picked && !own.contains(&p.as_str()) && is_package_file(p)).map(|(_, p, _)| p.to_string()).collect()
}

/// `boot: kernel-options:`, one word each. Where the system and its disk are is nami's own.
fn kernel_options(name: &str, v: &Value) -> anyhow::Result<()> {
    let given: Vec<String> = serde_yaml::from_value(v.clone()).map_err(|_| anyhow::anyhow!("{name}: boot: kernel-options: a list, like [pcie_aspm=off, quiet]"))?;
    for o in &given {
        anyhow::ensure!(!o.is_empty() && !o.contains(char::is_whitespace) && !o.contains('"'), "{name}: boot: kernel-options: {o:?}: one option each, without spaces or quotes");
        let key = o.split('=').next().unwrap_or_default();
        anyhow::ensure!(!key.starts_with("nami.") && !key.starts_with("tray.") && !["root", "init"].contains(&key), "{name}: boot: kernel-options: {o}: nami sets where the system and its disk are");
    }
    Ok(())
}

/// A package folder in a person's file: its packages and their part of its setup. The
/// computer's part comes when system.nami lists it.
pub(super) fn personal_part(mut value: Value, label: &str) -> Value {
    let Some(m) = value.as_mapping_mut() else { return value };
    let mut left: Vec<String> = Vec::new();
    if let Some(Value::Mapping(files)) = m.get_mut("files") {
        let theirs: Vec<Value> = files.keys().filter(|k| !k.as_str().is_some_and(|p| p.starts_with("~/"))).cloned().collect();
        for k in theirs {
            files.remove(&k);
            left.push(k.as_str().unwrap_or_default().to_string());
        }
        if files.is_empty() {
            m.remove("files");
        }
    }
    // Only each person's services: the computer's stay behind.
    if let Some(services) = m.get("services").cloned() {
        let entries: Vec<(Value, Value)> = match services {
            Value::Sequence(list) => list.into_iter().map(|e| match e {
                Value::Mapping(one) => one.into_iter().next().unwrap_or((Value::Null, Value::Null)),
                name => (name, Value::Null),
            }).collect(),
            Value::Mapping(map) => map.into_iter().collect(),
            _ => Vec::new(),
        };
        let mut theirs = Vec::new();
        for (name, v) in entries {
            if v.get("per-person").and_then(Value::as_bool) == Some(true) {
                // Its other settings (`macos:`) stay with it.
                let mut rest = v.as_mapping().cloned().unwrap_or_default();
                rest.remove("per-person");
                theirs.push((name, if rest.is_empty() { Value::Bool(true) } else { Value::Mapping(rest) }));
            } else {
                left.push(name.as_str().unwrap_or_default().to_string());
            }
        }
        if theirs.is_empty() {
            m.remove("services");
        } else {
            m.insert("services".into(), Value::Mapping(theirs.into_iter().collect()));
        }
    }
    let keys: Vec<Value> = m.keys().filter(|k| k.as_str().is_some_and(|k| COMPUTER_KEYS.contains(&k) || PACKAGE_KEYS.contains(&k))).cloned().collect();
    for k in keys {
        m.remove(&k);
        left.push(format!("{}:", k.as_str().unwrap_or_default()));
    }
    if !left.is_empty() {
        let folder = Path::new(label).parent().and_then(|p| p.file_name()).map_or_else(|| label.to_string(), |f| f.to_string_lossy().into_owned());
        crate::say!("{folder}: {} {} the computer's, set up when system.nami lists {folder}", left.join(", "), if left.len() == 1 { "is" } else { "are" });
    }
    value
}

/// The login screens a package is a desktop by listing: the way before `provides: desktop:`.
const LOGIN_SCREENS: [&str; 2] = ["gdm", "namios-greeter"];

pub(super) fn is_login_screen(package: &str) -> bool {
    LOGIN_SCREENS.contains(&package)
}

pub fn folder_desktops() -> Vec<String> {
    let names = |m: &serde_yaml::Mapping| -> Vec<String> { m.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).map(|p| entry_name(p).to_string()).collect() };
    FOLDERS.with(|f| {
        let screens: Vec<(String, Vec<String>)> = f.borrow().iter().filter(|(n, m)| lists_login_screen(m) && !crate::new::is_package(n)).map(|(n, m)| (n.clone(), names(m))).collect();
        // One that lists a desktop too only picks the login screen; niri listing niri is itself.
        screens.iter().filter(|(n, listed)| !listed.iter().any(|l| l != n && screens.iter().any(|(s, _)| s == l))).map(|(n, _)| n.clone()).collect()
    })
}

/// Whether the package folder `name` here brings a login screen itself.
pub(super) fn folder_is_whole(name: &str) -> bool {
    FOLDERS.with(|f| f.borrow().get(name).is_some_and(lists_login_screen))
}

fn lists_login_screen(m: &serde_yaml::Mapping) -> bool {
    m.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).any(|p| is_login_screen(entry_name(p)))
}
