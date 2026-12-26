//! `nami report`: tell nami's makers something's wrong, with the version, system, `nami doctor`,
//! recent history and the nami files, every secret left out. It's all shown before it's sent.

use std::io::{BufRead, Write};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::store::Store;

#[derive(Serialize)]
pub struct Report {
    pub message: String,
    pub version: String,
    pub system: String,
    pub doctor: String,
    pub history: String,
    pub files: Vec<(String, String)>,
}

/// A `!secret` value, or a password's (its hash too: `password:`), in a line or as a block
/// after it: `<secret>` instead.
pub fn without_secrets(text: &str) -> String {
    if crate::lang::is(text) {
        return without_secrets_in_language(text);
    }
    let mut out = Vec::new();
    let mut block: Option<usize> = None;
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        if let Some(i) = block {
            if line.trim().is_empty() || indent > i {
                continue;
            }
            block = None;
        }
        let at = line.find("!secret").or_else(|| password_value_at(line));
        match at {
            Some(at) => {
                let rest = line[at..].strip_prefix("!secret").unwrap_or(&line[at..]).trim();
                if rest.is_empty() || rest.starts_with('|') || rest.starts_with('>') {
                    block = Some(indent);
                }
                out.push(format!("{}<secret>", &line[..at]));
            }
            None => out.push(line.to_string()),
        }
    }
    out.join("\n")
}

/// The same in nami's language: `secret "..."` and any `password "..."`. By the line, not read
/// as the language: a file with a mistake in it is what reports are about, and hides its own too.
fn without_secrets_in_language(text: &str) -> String {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if inside {
            inside = !line.trim_start().starts_with('`');
            continue;
        }
        let Some(at) = secret_at(line) else {
            out.push(line.to_string());
            continue;
        };
        let rest = &line[at..];
        inside = rest.matches('`').count() == 1;
        out.push(format!("{}<secret>", &line[..at]));
    }
    out.join("\n")
}

/// Where a line's secret starts: at the word `secret`, or after a name ending in password, with
/// text (or the start of one) after it. In doubt it's a secret: a name `secret` too.
fn secret_at(line: &str) -> Option<usize> {
    let mut words = Vec::new();
    let mut start = None;
    for (i, c) in line.char_indices().chain([(line.len(), ' ')]) {
        match (c.is_whitespace() || c == '"' || c == '`', start) {
            (true, Some(s)) => {
                words.push((s, i));
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    words.into_iter().find_map(|(s, e)| {
        let after = &line[e..];
        let value = e + (after.len() - after.trim_start().len());
        match &line[s..e] {
            _ if after.trim().is_empty() || after.trim_start().starts_with('{') => None,
            "secret" if after.trim_start().starts_with(['"', '`']) => Some(s),
            w if w.to_ascii_lowercase().ends_with("password") => Some(value),
            _ => None,
        }
    })
}

/// Where the value starts in a line `password: ...` (any key ending in password, in a list
/// too); None for other lines.
fn password_value_at(line: &str) -> Option<usize> {
    let (key, _) = line.split_once(':')?;
    let key = key.trim().trim_start_matches("- ").trim().trim_matches(['"', '\'']);
    if !key.to_ascii_lowercase().ends_with("password") || key.contains(' ') {
        return None;
    }
    let colon = line.find(':')? + 1;
    Some(colon + (line.len() - colon - line[colon..].trim_start().len()).min(1))
}

fn nami(args: &[&str]) -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| "nami".into());
    match std::process::Command::new(exe).args(args).output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            s.trim_end().to_string()
        }
        Err(e) => format!("couldn't run nami {}: {e}", args.join(" ")),
    }
}

fn system() -> String {
    let root = std::path::PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into()));
    let release = std::fs::read_to_string(root.join("etc/os-release")).unwrap_or_default();
    let pretty = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string());
    format!("{} ({})", pretty.unwrap_or_else(|| "unknown Linux".into()), std::env::consts::ARCH)
}

pub fn gather(message: String, files: bool) -> Report {
    let mut found = Vec::new();
    if files {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        for path in [crate::config::system_file(), crate::config::user_file()] {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let shown = path.strip_prefix(&home).map(|r| format!("~/{}", r.display())).unwrap_or_else(|_| path.display().to_string());
                found.push((shown, without_secrets(&text)));
            }
        }
    }
    let last = |h: String| h.lines().rev().take(10).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    let history = format!("{}\n\nThe system's (nami history --system):\n{}", last(nami(&["history"])), last(nami(&["history", "--system"])));
    Report { message, version: env!("CARGO_PKG_VERSION").into(), system: system(), doctor: nami(&["doctor"]), history, files: found }
}

pub fn show(r: &Report) -> String {
    let mut s = format!("What happened:\n{}\n\nnami {} on {}\n\nnami doctor:\n{}\n\nThe last changes (nami history):\n{}\n", r.message.trim_end(), r.version, r.system, r.doctor, r.history);
    for (path, text) in &r.files {
        s.push_str(&format!("\n{path}:\n{}\n", text.trim_end()));
    }
    s
}

pub fn ask_message() -> Result<String> {
    if !crate::errors::may_ask() {
        return Err(crate::errors::needs_input("nami report asks what happened", "--message \"...\""));
    }
    println!("What happened? What you did, what you expected, what happened instead. (End with an empty line.)");
    let mut lines = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            break;
        }
        lines.push(line);
    }
    let message = lines.join("\n");
    if message.trim().is_empty() {
        bail!("nothing said, so nothing sent");
    }
    Ok(message)
}

pub fn confirm() -> Result<bool> {
    if !crate::errors::may_ask() {
        return Err(crate::errors::needs_input("nami report asks before sending", "--yes to send it"));
    }
    print!("Send it? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// Send it; returns the report's number.
pub fn send(store: &Store, r: &Report) -> Result<String> {
    let url = format!("{}/report", crate::selfupdate::base(store)?);
    let body = serde_json::to_string(r)?;
    let reply = match store.http().post(&url).set("content-type", "application/json").send_string(&body) {
        Ok(reply) => reply.into_string().context("reading the answer")?,
        Err(crate::net::Error::Status(code, reply)) => bail!("{url} said {code}: {}", reply.into_string().unwrap_or_default().trim()),
        Err(e) => return Err(e).with_context(|| format!("sending to {url}")),
    };
    let v: serde_json::Value = serde_json::from_str(&reply).with_context(|| format!("{url} answered {reply:?}"))?;
    v.get("id").and_then(|i| i.as_str()).map(String::from).with_context(|| format!("{url} answered {reply:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_left_out_in_the_language() {
        let text = "system x {\n\tenvironment {\n\t\tKEY secret \"hunter2\"  // mine\n\t\tOTHER \"1\"\n\t}\n\tfiles {\n\t\t/etc/a secret `\n\t\t\tline hunter2\n\n\t\t\tmore hunter2\n\t\t\t`\n\t\t/etc/b \"shown\"\n\t}\n\tusers {\n\t\tada { password \"$6$hunter2\" }\n\t\tbob {\n\t\t\thashed-password `$y$hunter2`\n\t\t\tshell zsh\n\t\t}\n\t}\n}\n";
        let said = without_secrets(text);
        assert!(!said.contains("hunter2"), "{said}");
        assert!(said.contains("\t\tKEY <secret>\n\t\tOTHER \"1\"") && said.contains("/etc/a <secret>\n\t\t/etc/b \"shown\"") && said.contains("ada { password <secret>") && said.contains("shell zsh"), "{said}");
        // One with a mistake in it: hidden all the same.
        let broken = "system x {\n\tenvironment {\n\t\tKEY secret \"hunter2\n\t\tA secret `hunter2`\n";
        assert!(!without_secrets(broken).contains("hunter2"));
    }

    #[test]
    fn secrets_left_out() {
        let text = "env:\n  KEY: !secret \"YWdl\"\n  OTHER: 1\nfiles:\n  a: !secret |\n    line one\n    line two\n  b: 2\n";
        assert_eq!(without_secrets(text), "env:\n  KEY: <secret>\n  OTHER: 1\nfiles:\n  a: <secret>\n  b: 2");
        let users = "users:\n  ada:\n    password: $6$salt$hash\n    hashed_password: \"$y$j9T$x\"\n    shell: zsh\n  - password: |\n      $6$abc\n  bob: { admin: true }\n";
        let said = without_secrets(users);
        assert!(!said.contains('$'), "{said}");
        assert!(said.contains("    password: <secret>") && said.contains("    hashed_password: <secret>") && said.contains("shell: zsh") && said.contains("bob:"), "{said}");
    }
}
