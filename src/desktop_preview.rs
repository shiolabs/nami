//! `nami desktop preview`: a style, a theme, a component or edits to user.nami's look on the
//! desktop itself, for as long as the command runs. Nothing is written, and each save of the files
//! is shown. With `--ask` the desktop asks the person, and what they apply is turned on.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use crate::deploy::repo::Scratch;
use crate::desktop_use::{self, Thing};
use crate::errors::{Code, coded, coded_hint};

/// What of `namios` the desktop can show before it's written (its own list: desktop/settings.rs).
/// Nothing else is taken: a person can't see what else they'd apply.
const LOOKS: [&str; 6] = ["appearance", "bar", "dock", "widgets", "windows", "icons"];
/// How often the files are looked at.
const LOOK: Duration = Duration::from_millis(250);

pub struct Asked<'a> {
    pub what: &'a [PathBuf],
    pub edits: Option<&'a str>,
    pub ask: Option<&'a str>,
    pub json: bool,
}

/// The edits, each to something the desktop shows.
fn edits_of(text: &str) -> Result<Vec<Value>> {
    let bad = |why: String| coded_hint(Code::InvalidArgs, why, "--edits takes what `nami config json` does: '[{\"set\": {\"path\": [\"namios\", \"dock\", \"on\"], \"value\": true}}]'");
    let all: Value = serde_json::from_str(text).map_err(|e| bad(format!("the edits aren't JSON: {e}")))?;
    let list = match all {
        Value::Array(l) => l,
        one => vec![one],
    };
    for e in &list {
        let op = e.as_object().filter(|o| o.len() == 1).and_then(|o| o.values().next());
        let path: Vec<&str> = op.and_then(|b| b["path"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
        ensure!(!path.is_empty(), bad("an edit has no path".into()));
        ensure!(
            path[0] == "namios" && path.get(1).is_some_and(|k| LOOKS.contains(k)),
            coded_hint(Code::InvalidArgs, format!("{} can't be shown before it's applied.", path.join(".")), format!("A preview takes namios.{}. For anything else: nami config, then nami apply --user --plan.", LOOKS.join(", namios.")))
        );
    }
    Ok(list)
}

/// The edits in a few words, for the card: `look light`, `dock off`, `bar position bottom`.
fn said(edits: &[Value]) -> Vec<String> {
    edits.iter().filter_map(|e| {
        let (op, b) = e.as_object()?.iter().next()?;
        let mut path: Vec<&str> = b["path"].as_array()?.iter().skip(1).filter_map(Value::as_str).collect();
        if path.len() > 1 && path[0] == "appearance" {
            path.remove(0);
        }
        let value = match &b["value"] {
            Value::Bool(on) => {
                if path.last() == Some(&"on") {
                    path.pop();
                }
                if *on { "on".into() } else { "off".into() }
            }
            // (A file's path says nothing here.)
            Value::String(s) if !s.contains('/') => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let verb = if matches!(op.as_str(), "unset" | "remove") { "without " } else { "" };
        Some(format!("{verb}{} {value}", path.join(" ").replace('-', " ")).trim().to_string())
    }).collect()
}

fn me() -> Result<std::process::Command> {
    Ok(std::process::Command::new(std::env::current_exe()?))
}

/// user.nami with the edits made: on a copy, and checked as `nami check` does.
fn with(edits: &[Value]) -> Result<String> {
    let file = crate::config::user_file();
    let read = |e: std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Ok(String::new()) } else { Err(e) };
    let before = std::fs::read_to_string(crate::oldnames::find(&file)).or_else(read)?;
    let mut after = crate::convert::started(&file, &before);
    for e in edits {
        after = crate::config_edit::apply(&after, &crate::config_edit::Op::from_json(&e.to_string())?)?;
    }
    let dir = Scratch::new(&std::env::temp_dir(), "nami-preview")?;
    let problems = |text: &str| -> Result<Vec<Value>> {
        let copy = dir.path().join(file.file_name().unwrap_or("user.nami".as_ref()));
        std::fs::write(&copy, text)?;
        let out = me()?.arg("check").arg(&copy).arg("--base").arg(file.parent().unwrap_or(Path::new("/"))).arg("--json").output()?;
        Ok(serde_json::from_slice(&out.stdout).unwrap_or_default())
    };
    let errors: Vec<Value> = problems(&after)?.into_iter().filter(|p| p["severity"] == "error").collect();
    if !errors.is_empty() {
        // (What was wrong before isn't the edits'.)
        let was: Vec<Value> = problems(&before)?.into_iter().map(|p| p["message"].clone()).collect();
        if let Some(p) = errors.iter().find(|p| !was.contains(&p["message"])) {
            return Err(coded(Code::InvalidArgs, format!("With the edits, user.nami is wrong: {}", p["message"].as_str().unwrap_or_default())));
        }
    }
    Ok(after)
}

/// What's there to show, read from its files.
fn things(what: &[PathBuf]) -> Result<Vec<Thing>> {
    let mut all: Vec<Thing> = Vec::new();
    for at in what {
        for t in desktop_use::things(at)? {
            ensure!(all.iter().all(|o| o.kind != t.kind), coded(Code::InvalidArgs, format!("There are two {}s: the desktop shows one.", t.kind)));
            all.push(t);
        }
    }
    Ok(all)
}

/// The name it has in its file (`style "Warm paper"`), else its file's or folder's.
fn name(t: &Thing) -> String {
    let file = if t.kind == "component" { t.at.join("component.nami") } else { t.at.clone() };
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let named = text.lines().map(str::trim_start).find(|l| [t.kind, "design"].iter().any(|k| l.strip_prefix(k).is_some_and(|r| r.trim_start().starts_with('"'))));
    named.and_then(|l| l.split('"').nth(1)).filter(|n| !n.is_empty()).map_or_else(|| t.id.clone(), String::from)
}

fn request(things: &[Thing], user: Option<&str>, ask: Option<&Value>) -> Result<Value> {
    let mut r = json!({ "do": "draft", "user": user, "ask": ask });
    for t in things {
        match t.kind {
            "component" => {
                r["dir"] = json!(t.at);
                r["of"] = json!(t.id);
            }
            // (The desktop's word for a style.)
            "style" => r["design"] = std::fs::read_to_string(&t.at)?.into(),
            kind => r[kind] = std::fs::read_to_string(&t.at)?.into(),
        }
    }
    Ok(r)
}

/// When the files were last saved. A component's folder is looked through, but for its trial's data.
fn saved(things: &[Thing]) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    fn add(at: &Path, deep: usize, out: &mut Vec<(PathBuf, Option<SystemTime>, u64)>) {
        let Ok(m) = std::fs::metadata(at) else { return };
        if !m.is_dir() {
            return out.push((at.to_path_buf(), m.modified().ok(), m.len()));
        }
        for e in std::fs::read_dir(at).into_iter().flatten().flatten().filter(|e| deep > 0 && !e.file_name().to_string_lossy().starts_with('.')) {
            add(&e.path(), deep - 1, out);
        }
    }
    let mut out = Vec::new();
    things.iter().for_each(|t| add(&t.at, 4, &mut out));
    out.sort();
    out
}

/// Shows it; the connection holds it there.
fn show(request: &Value) -> Result<(BufReader<UnixStream>, bool)> {
    let mut stream = crate::desktop_ctl::connected()?;
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    stream.write_all(format!("{request}\n").as_bytes())?;
    let mut from = BufReader::new(stream);
    let mut line = String::new();
    let old = || coded_hint(Code::NotRunning, "This desktop can't show a preview: it's older than this nami.", "Log out and in again (or restart) after updating, so the desktop is new too.");
    from.read_line(&mut line).map_err(|_| old())?;
    ensure!(!line.is_empty(), old());
    let answer = crate::desktop_ctl::said(&line)?;
    ensure!(answer["shown"] == true, old());
    from.get_ref().set_read_timeout(Some(LOOK))?;
    Ok((from, answer["placed"] != false))
}

/// What the person applied: the files linked and turned on, as `nami desktop use` does, and the edits
/// in user.nami.
fn apply(things: &[Thing], edits: &[Value]) -> Result<Value> {
    let mut out = json!({ "answer": "apply" });
    if !things.is_empty() {
        out["used"] = desktop_use::turn(things, false, Duration::from_secs(20))?;
    }
    if !edits.is_empty() {
        let done = me()?.args(["config", "--user", "json"]).arg(Value::from(edits).to_string()).env("NAMI_NONINTERACTIVE", "1").output()?;
        ensure!(done.status.success(), coded(Code::Failed, format!("The edits weren't made: {}", String::from_utf8_lossy(&done.stderr).trim())));
        out["edits"] = edits.into();
    }
    Ok(out)
}

pub fn run(asked: Asked) -> Result<()> {
    let edits = match asked.edits {
        Some("-") => edits_of(&std::io::read_to_string(std::io::stdin())?)?,
        Some(t) => edits_of(t)?,
        None => Vec::new(),
    };
    let here = [PathBuf::from(".")];
    let what = if asked.what.is_empty() && edits.is_empty() { &here[..] } else { asked.what };
    let mut now = things(what)?;
    let user = (!edits.is_empty()).then(|| with(&edits)).transpose()?;
    let by = crate::agents::agent().map(|a| crate::ai_agents::known(a.trim_end_matches("-code")).map_or(a, |k| k.name.to_string()));
    let card = |now: &[Thing]| {
        asked.ask.map(|title| {
            let changes: Vec<String> = now.iter().map(|t| format!("{} {}", t.kind, name(t))).chain(said(&edits)).collect();
            json!({ "title": title, "by": by, "changes": changes })
        })
    };
    let mut seen = saved(&now);
    let (mut held, placed) = show(&request(&now, user.as_deref(), card(&now).as_ref())?)?;
    if !placed {
        let why = "The component isn't on the screen itself: it's an item in the bar, a widget or a page in Settings.";
        let hint = "`nami component preview --screenshot out.png` draws it, and `nami desktop use` turns it on.";
        ensure!(now.len() > 1 || user.is_some(), coded_hint(Code::Unsupported, why, hint));
        eprintln!("{why} {hint}");
    }
    let names: Vec<Value> = now.iter().map(|t| json!({ "kind": t.kind, "id": t.id })).collect();
    match (asked.json, asked.ask) {
        (true, _) => println!("{}", json!({ "shown": names, "edits": edits })),
        (_, Some(_)) => println!("✓ On the desktop, with Apply and Discard"),
        (_, None) => println!("✓ On the desktop · follows its files · Ctrl+C takes it away"),
    }
    std::io::stdout().flush()?;
    let mut line = String::new();
    loop {
        match held.read_line(&mut line) {
            Ok(0) => return Err(coded(Code::Failed, "The desktop ended the preview. Nothing was changed.")),
            Ok(_) if line.ends_with('\n') => {
                let answer = crate::desktop_ctl::said(&line)?;
                // (Gone before what's applied comes: else its end would undo that for a moment.)
                let applied = if answer["answer"] == "apply" { Some(apply(&now, &edits)?) } else { None };
                drop(held);
                match (&applied, asked.json) {
                    (Some(a), true) => println!("{a}"),
                    (None, true) => println!("{}", json!({ "answer": "discard" })),
                    (Some(a), false) => {
                        println!("✓ Applied");
                        desktop_use::words(&a["used"]).iter().for_each(|l| println!("{l}"));
                    }
                    (None, false) => println!("Discarded. Nothing was changed."),
                }
                std::io::stdout().flush()?;
                std::process::exit(if applied.is_some() { 0 } else { 1 });
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
        let is = saved(&now);
        if is == seen {
            continue;
        }
        seen = is;
        // (One that's wrong, or half saved, leaves the version before on the desktop.)
        let next = things(what).and_then(|t| Ok((show(&request(&t, user.as_deref(), card(&t).as_ref())?)?.0, t)));
        match next {
            Ok((stream, t)) => {
                (held, now) = (stream, t);
                line.clear();
            }
            Err(e) => eprintln!("{e:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_seen_can_be_asked_about() {
        let e = edits_of(r#"[{"set": {"path": ["namios", "dock", "on"], "value": true}}, {"unset": {"path": ["namios", "appearance", "accent"]}}]"#).unwrap();
        assert_eq!(said(&e), ["dock on", "without accent"]);
        let e = edits_of(r#"[{"set": {"path": ["namios", "appearance", "wallpaper"], "value": "/home/ada/a.jpg"}}, {"set": {"path": ["namios", "dock", "on"], "value": false}}, {"set": {"path": ["namios", "bar", "position"], "value": "bottom"}}]"#).unwrap();
        assert_eq!(said(&e), ["wallpaper", "dock off", "bar position bottom"]);
        assert_eq!(edits_of(r#"{"set": {"path": ["namios", "bar", "position"], "value": "bottom"}}"#).unwrap().len(), 1);
        for hidden in [
            r#"{"add": {"path": ["packages"], "value": "ripgrep"}}"#,
            r#"{"set": {"path": ["namios"], "value": {"dock": {"on": true}}}}"#,
            r#"{"set": {"path": ["namios", "components"], "value": ["x"]}}"#,
            r#"[{"set": {"path": ["namios", "dock", "on"], "value": true}}, {"set": {"path": ["environment", "EDITOR"], "value": "x"}}]"#,
            r#"{"set": {"value": 1}}"#,
            "on",
        ] {
            assert!(edits_of(hidden).is_err(), "{hidden}");
        }
    }

    #[test]
    fn a_save_is_seen_and_the_trials_data_is_not() {
        let dir = Scratch::new(&std::env::temp_dir(), "nami-preview-test").unwrap();
        let t = [Thing { kind: "component", id: "x".into(), at: dir.path().to_path_buf() }];
        std::fs::write(dir.path().join("component.nami"), "one").unwrap();
        let first = saved(&t);
        std::fs::create_dir(dir.path().join(".trial")).unwrap();
        std::fs::write(dir.path().join(".trial/data"), "x").unwrap();
        assert_eq!(saved(&t), first);
        std::fs::write(dir.path().join("component.nami"), "three").unwrap();
        assert_ne!(saved(&t), first);
    }

    #[test]
    fn a_style_goes_in_the_desktops_word() {
        let dir = Scratch::new(&std::env::temp_dir(), "nami-preview-test").unwrap();
        let at = dir.path().join("style.nami");
        std::fs::write(&at, "style \"A\" {\n}\n").unwrap();
        assert_eq!(name(&Thing { kind: "style", id: "a".into(), at: at.clone() }), "A");
        let r = request(&[Thing { kind: "style", id: "a".into(), at }], Some("user a {\n}\n"), None).unwrap();
        assert_eq!((r["do"].as_str(), r["design"].as_str(), r["user"].as_str()), (Some("draft"), Some("style \"A\" {\n}\n"), Some("user a {\n}\n")));
        assert!(r["ask"].is_null() && r["dir"].is_null());
    }
}
