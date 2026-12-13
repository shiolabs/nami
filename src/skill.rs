//! `nami skill`: nami's Agent Skill (skill/SKILL.md), which tells an AI agent how to use nami as
//! the person: look first, change only their user.nami.yaml, propose what's the computer's.
//! It's in the binary, so the skill an agent reads always matches the nami it runs.
//!
//! `nami skill install` writes it where Claude Code finds skills
//! (`~/.claude/skills/nami/SKILL.md`, `$CLAUDE_CONFIG_DIR/skills` when that's set), or into
//! another agent's skills folder (`--dir`). Only a skill nami wrote is replaced or removed:
//! one of the person's own named nami stays as it is. On namiOS every person has it, kept up
//! to date with each update (`keep_up_to_date`), unless they took it out (`nami skill remove`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const TEXT: &str = include_str!("skill/SKILL.md");
const VERSION_MARK: &str = "{{nami-version}}";
/// In the frontmatter of every skill nami wrote.
const OURS: &str = "generated-by: nami";

/// The skill, with this nami's version in it.
pub fn text() -> String {
    TEXT.replace(VERSION_MARK, env!("CARGO_PKG_VERSION"))
}

/// Claude Code's skills folder: $CLAUDE_CONFIG_DIR/skills, else ~/.claude/skills.
pub fn claude_dir() -> PathBuf {
    claude_dir_with(&home(), std::env::var_os("CLAUDE_CONFIG_DIR").as_deref())
}

fn claude_dir_with(home: &Path, config_dir: Option<&std::ffi::OsStr>) -> PathBuf {
    match config_dir.filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d).join("skills"),
        None => home.join(".claude/skills"),
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// Says that the person took the skill out, so namiOS's updates don't put it back.
fn removed_mark() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".local/state"));
    state.join("nami/skill-removed")
}

#[derive(Debug, PartialEq)]
pub enum Done {
    Written,
    Updated,
    Unchanged,
}

/// Writes the skill into `skills` (`<skills>/nami/SKILL.md`): what it did, and where.
pub fn install_into(skills: &Path) -> Result<(Done, PathBuf)> {
    let file = skills.join("nami/SKILL.md");
    let want = text();
    let done = match std::fs::read_to_string(&file) {
        Ok(have) if have == want => return Ok((Done::Unchanged, file)),
        Ok(have) if !is_ours(&have) => anyhow::bail!("{} is a skill of your own named nami: nami leaves it alone", file.display()),
        Ok(_) => Done::Updated,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Done::Written,
        Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
    };
    let dir = file.parent().expect("a folder");
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let part = dir.join(".SKILL.md.part");
    std::fs::write(&part, &want).with_context(|| format!("writing {}", part.display()))?;
    std::fs::rename(&part, &file).with_context(|| format!("writing {}", file.display()))?;
    Ok((done, file))
}

/// Takes the skill out of `skills`, if nami wrote it: where it was, or None when it wasn't there.
pub fn remove_from(skills: &Path) -> Result<Option<PathBuf>> {
    let file = skills.join("nami/SKILL.md");
    match std::fs::read_to_string(&file) {
        Ok(have) if !is_ours(&have) => anyhow::bail!("{} is a skill of your own named nami: nami leaves it alone", file.display()),
        Ok(_) => {
            std::fs::remove_file(&file).with_context(|| format!("removing {}", file.display()))?;
            // (The folder too, when nothing else of theirs is in it.)
            let _ = std::fs::remove_dir(skills.join("nami"));
            Ok(Some(file))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", file.display())),
    }
}

fn is_ours(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("---\n") else { return false };
    rest.split("\n---").next().is_some_and(|front| front.lines().any(|l| l.trim() == OURS))
}

/// `nami skill install`.
pub fn install(dir: Option<PathBuf>) -> Result<()> {
    let mine = dir.is_none();
    let skills = dir.unwrap_or_else(claude_dir);
    let (done, file) = install_into(&skills)?;
    if mine {
        // Asked for: namiOS's updates keep it from now on.
        let _ = std::fs::remove_file(removed_mark());
    }
    let said = match done {
        Done::Written => "installed",
        Done::Updated => "updated",
        Done::Unchanged => "up to date",
    };
    println!("{}", crate::style::out().line(&format!("✓ nami's skill {said}: {}", file.display())));
    if mine {
        eprintln!("Claude Code reads it when it starts; other agents can take `nami skill show`, or `nami skill install --dir <their skills folder>`.");
    }
    Ok(())
}

/// `nami skill remove`.
pub fn remove(dir: Option<PathBuf>) -> Result<()> {
    let mine = dir.is_none();
    let skills = dir.unwrap_or_else(claude_dir);
    let gone = remove_from(&skills)?;
    if mine {
        let mark = removed_mark();
        if let Some(d) = mark.parent() {
            std::fs::create_dir_all(d).with_context(|| format!("making {}", d.display()))?;
        }
        std::fs::write(&mark, "").with_context(|| format!("writing {}", mark.display()))?;
    }
    match gone {
        Some(f) => println!("{}", crate::style::out().line(&format!("✓ nami's skill removed: {}", f.display()))),
        None => println!("nami's skill isn't in {}", skills.display()),
    }
    Ok(())
}

/// namiOS, as each person at each update and start: Claude Code's copy of the skill written or
/// brought up to this nami's, unless they took it out. Quiet; a problem is only said.
#[cfg_attr(not(namios), allow(dead_code))]
pub fn keep_up_to_date() {
    if removed_mark().exists() {
        return;
    }
    if let Err(e) = install_into(&claude_dir()) {
        eprintln!("nami's skill for Claude Code: {e:#}");
    }
}

/// What `nami mcp` says now.
pub fn mcp_is_gone() -> anyhow::Error {
    crate::errors::coded_hint(
        crate::errors::Code::InvalidArgs,
        "nami mcp is gone: agents use nami's skill now, which tells them how to run nami as you",
        "`nami skill install` installs it for Claude Code; `nami skill show` prints it for other agents. Then remove the old server: `claude mcp remove nami`.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-skill-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_skill_is_an_agent_skill_named_nami_with_this_version() {
        let t = text();
        let front = t.strip_prefix("---\n").unwrap().split("\n---\n").next().unwrap();
        let yaml: serde_yaml::Value = serde_yaml::from_str(front).unwrap();
        assert_eq!(yaml["name"], "nami");
        let about = yaml["description"].as_str().unwrap();
        assert!(about.len() <= 1024 && about.contains("user.nami.yaml") && about.contains("propose"), "{about}");
        assert_eq!(yaml["metadata"]["nami-version"].as_str(), Some(env!("CARGO_PKG_VERSION")));
        assert!(is_ours(&t) && !t.contains(VERSION_MARK));
        // What it tells an agent.
        for said in ["NAMI_NONINTERACTIVE=1", "NAMI_AGENT=", "NAMI_AGENT_SESSION", "--why", "nami why", "needs_person", "nami propose", "--reason", "--by Claude", "nami install --user", "nami undo --user", "needs_admin", "nami proposals show"] {
            assert!(t.contains(said), "{said}");
        }
        assert!(!t.contains("nami mcp"));
    }

    #[test]
    fn every_command_line_in_the_skill_parses() {
        // (clap's parser for all of nami's commands takes more stack than a test's.)
        std::thread::Builder::new().stack_size(64 << 20).spawn(each_command_line_parses).unwrap().join().unwrap();
    }

    fn each_command_line_parses() {
        use clap::Parser;
        let t = text();
        let mut seen = 0;
        let mut in_code = false;
        let mut lines = t.lines();
        while let Some(line) = lines.next() {
            if line.starts_with("```") {
                in_code = !in_code;
                continue;
            }
            let line = line.trim().strip_prefix("NAMI_NONINTERACTIVE=1 ").unwrap_or(line.trim());
            if !in_code || !line.starts_with("nami ") {
                continue;
            }
            // Joined with what continues it (a proposal's list, a `\`).
            let mut whole = line.split("  #").next().unwrap().trim().to_string();
            while whole.ends_with('\\') || shell_words(&whole).1 {
                whole = format!("{} {}", whole.trim_end_matches('\\').trim_end(), lines.next().unwrap().trim());
            }
            let whole = whole.replace("\"$(nami config path)\"", "user.nami.yaml");
            let words = shell_words(&whole).0;
            if let Err(e) = crate::cli::Cli::try_parse_from(&words) {
                panic!("{whole}: {e}");
            }
            seen += 1;
        }
        assert!(seen > 30, "{seen}");
    }

    /// Words as sh splits them, for the skill's lines: '…' and "…" quoted; and whether a quote
    /// is still open at the end.
    fn shell_words(line: &str) -> (Vec<String>, bool) {
        let (mut words, mut word, mut quote, mut any) = (Vec::new(), String::new(), None, false);
        for c in line.chars() {
            match (quote, c) {
                (None, '\'' | '"') => { quote = Some(c); any = true; }
                (Some(q), c) if c == q => quote = None,
                (None, ' ') => {
                    if any { words.push(std::mem::take(&mut word)); any = false; }
                }
                (_, c) => { word.push(c); any = true; }
            }
        }
        if any {
            words.push(word);
        }
        (words, quote.is_some())
    }

    #[test]
    fn installed_once_then_kept_up_to_date_and_never_over_a_skill_of_their_own() {
        let d = temp("install");
        let (done, file) = install_into(&d).unwrap();
        assert_eq!((done, file.clone()), (Done::Written, d.join("nami/SKILL.md")));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text());
        assert_eq!(install_into(&d).unwrap().0, Done::Unchanged);
        // An older nami's: brought up to this one's.
        std::fs::write(&file, text().replace(env!("CARGO_PKG_VERSION"), "0.1.0")).unwrap();
        assert_eq!(install_into(&d).unwrap().0, Done::Updated);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text());
        assert!(!d.join("nami/.SKILL.md.part").exists());
        // Taken out: the file and its folder.
        assert_eq!(remove_from(&d).unwrap(), Some(file.clone()));
        assert!(!d.join("nami").exists());
        assert_eq!(remove_from(&d).unwrap(), None);
        // Their own skill named nami: neither replaced nor removed.
        std::fs::create_dir_all(d.join("nami")).unwrap();
        std::fs::write(&file, "---\nname: nami\ndescription: mine\n---\nMine.\n").unwrap();
        assert!(install_into(&d).unwrap_err().to_string().contains("of your own"));
        assert!(remove_from(&d).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "---\nname: nami\ndescription: mine\n---\nMine.\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn claude_codes_folder() {
        assert_eq!(claude_dir_with(Path::new("/home/ada"), None), Path::new("/home/ada/.claude/skills"));
        assert_eq!(claude_dir_with(Path::new("/home/ada"), Some("".as_ref())), Path::new("/home/ada/.claude/skills"));
        assert_eq!(claude_dir_with(Path::new("/home/ada"), Some("/home/ada/.config/claude".as_ref())), Path::new("/home/ada/.config/claude/skills"));
    }

    #[test]
    fn nami_mcp_says_what_to_do_now() {
        let e = mcp_is_gone();
        assert_eq!(crate::errors::classify(&e).0, crate::errors::Code::InvalidArgs);
        let (text, hint) = crate::errors::plain(&format!("{e:#}"), crate::errors::classify(&e).1);
        assert!(text.contains("nami mcp is gone"), "{text}");
        assert!(hint.unwrap().contains("nami skill install"));
    }
}
