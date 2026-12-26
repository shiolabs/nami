//! `nami home`: the settings files apps change, kept, undone or adopted.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::profile::Profiles;
use crate::store::Store;
use crate::cli::HomeCommand;
use crate::cmd::files::personal_config;
use crate::cmd::apply::edit_and_apply;
use crate::{config_edit, drift, home, style, yaml_text};

pub(crate) fn home_command(store: &Store, profiles: &Profiles, command: HomeCommand, config: Option<PathBuf>) -> Result<()> {
    let home_dir = PathBuf::from(std::env::var_os("HOME").context("HOME isn't set")?);
    let link_base = profiles.home_link_base();
    let drifted = home::drift(&home_dir, &link_base)?;
    // `~/x`, `/home/me/x` or `x`: relative to home.
    let rel_of = |f: &str| -> String {
        let p = std::path::Path::new(f);
        p.strip_prefix(&home_dir).map(|r| r.display().to_string()).unwrap_or_else(|_| f.trim_start_matches("~/").to_string())
    };
    let pick = |files: &[String]| -> Vec<&home::Drift> {
        drifted.iter().filter(|d| files.is_empty() || files.iter().any(|f| rel_of(f) == d.file)).collect()
    };
    match command {
        HomeCommand::Diff { json } => {
            if json {
                println!("{}", serde_json::to_string(&drifted)?);
            } else if drifted.is_empty() {
                println!("{}", style::out().line("✓ No changes: every editable settings file says what your spec says"));
            } else {
                let paint = style::out();
                for d in &drifted {
                    println!("{}", paint.bold(&format!("~/{}", d.file)));
                    if let Some(into) = &d.into {
                        println!("  {}", paint.changed(&format!("the app saved it as a file of its own: nami apply takes it into {into} and links it again")));
                    }
                    if d.whole {
                        println!("  {}", paint.changed("changed (plain text: `nami home keep` takes the whole file)"));
                    }
                    for c in &d.changes {
                        println!("  {} {}", paint.changed("~"), drift::describe(c));
                    }
                }
                println!("\n{}{}{}{}", paint.dim("Keep them in your spec: "), paint.accent("nami home keep"), paint.dim(" · Undo them: "), paint.accent("nami home undo <file>"));
            }
        }
        HomeCommand::Undo { files } => {
            anyhow::ensure!(!files.is_empty(), "name the file(s) to undo, e.g. nami home undo ~/.config/Code/User/settings.json");
            for f in &files {
                let rel = rel_of(f);
                let rel = rel.as_str();
                home::undo(&home_dir, &link_base, rel)?;
                println!("{}", style::out().line(&format!("✓ ~/{rel} is back to what your spec says")));
            }
        }
        HomeCommand::Adopt { files, dry_run, this_computer, all, yes, json } => {
            let file = config.or(profiles.managed_config()?).unwrap_or_else(personal_config);
            let rels: Vec<String> = if files.is_empty() {
                let found = candidates(&home_dir, &file);
                if json {
                    println!("{}", serde_json::to_string(&found)?);
                    return Ok(());
                }
                if !all || found.is_empty() {
                    show_candidates(&found, all);
                    return Ok(());
                }
                show_candidates(&found, true);
                if !dry_run && !yes && !ask(&format!("Keep these {} files in your setup?", found.len()))? {
                    println!("Nothing kept.");
                    return Ok(());
                }
                found.into_iter().map(|c| c.file).collect()
            } else {
                files.iter().map(|f| rel_of(f)).collect()
            };
            adopt(store, profiles, &home_dir, &link_base, &file, &rels, this_computer, dry_run)?;
        }
        HomeCommand::List { json } => list(&home_dir, &config.or(profiles.managed_config()?).unwrap_or_else(personal_config), json)?,
        HomeCommand::Move { dry_run } => {
            let file = config.or(profiles.managed_config()?).unwrap_or_else(personal_config);
            move_into_home(store, profiles, &home_dir, &file, dry_run)?;
        }
        HomeCommand::Keep { files } => {
            let todo = pick(&files);
            if todo.is_empty() {
                println!("{}", style::out().line("✓ Nothing to keep: no app changed its settings"));
                return Ok(());
            }
            // A file of your repo's that an app saved over its link: it goes into the repo's file.
            let (linked, todo): (Vec<&home::Drift>, Vec<&home::Drift>) = todo.into_iter().partition(|d| d.into.is_some());
            if !linked.is_empty() {
                let rels: Vec<String> = linked.iter().map(|d| d.file.clone()).collect();
                home::relink(&home_dir, &link_base, Some(&rels))?;
            }
            if todo.is_empty() {
                return Ok(());
            }
            let file = config.or(profiles.managed_config()?).unwrap_or_else(personal_config);
            let spec: serde_yaml::Value = yaml_text::from_str(&std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?)?;
            let mut ops = Vec::new();
            for d in todo {
                let (at, entry) = drift::spec_entry(&spec, &d.file)
                    .with_context(|| format!("{} doesn't set ~/{} (in `files`, or under a package)", file.display(), d.file))?;
                let wrapped = entry.as_mapping().is_some_and(|m| m.contains_key("content"));
                if d.whole {
                    let text = std::fs::read_to_string(home_dir.join(&d.file))?;
                    ops.push(config_edit::Op::Set { path: drift::spec_path(&at, wrapped, &[]), value: serde_yaml::Value::String(text) });
                }
                for c in &d.changes {
                    let path = drift::spec_path(&at, wrapped, &c.path);
                    ops.push(match &c.to {
                        None => config_edit::Op::Unset { path },
                        Some(v) => config_edit::Op::Set { path, value: drift::typed_like(v, c.from.as_ref()) },
                    });
                    println!("~/{}: {}", d.file, drift::describe(c));
                }
            }
            edit_and_apply(store, profiles, &file, &ops, false)?;
        }
    }
    Ok(())
}

/// Asks on the terminal; no terminal is a no.
fn ask(question: &str) -> Result<bool> {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        anyhow::bail!("{question} Say so with --yes (nothing here to answer)");
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(matches!(line.trim(), "y" | "Y" | "yes" | "Yes"))
}

/// What's worth keeping on this computer, for `file`'s setup.
fn candidates(home_dir: &Path, file: &Path) -> Vec<crate::dotfiles::Candidate> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let base = crate::cmd::files::base_of(file);
    let listed: Vec<String> = crate::config::load(file).map(|c| c.packages).unwrap_or_else(|_| crate::config::listed_packages(&text).into_iter().map(|(n, _)| n).collect());
    let spec: serde_yaml::Value = yaml_text::from_str(&text).unwrap_or_default();
    let kept = crate::home_keep::kept(file);
    crate::dotfiles::candidates(home_dir, &kept, &listed, &base).into_iter().filter(|c| drift::spec_entry(&spec, &c.file).is_none()).collect()
}

fn show_candidates(found: &[crate::dotfiles::Candidate], all: bool) {
    let paint = style::out();
    if found.is_empty() {
        println!("{}", paint.line("✓ Nothing more to keep: your settings files are in your setup, or nami found none"));
        return;
    }
    println!("{}", paint.bold("Worth keeping in your setup:"));
    for c in found {
        let what = match (c.kind, &c.package) {
            ("settings", Some(p)) => format!("{p}'s settings"),
            (_, Some(p)) => format!("{p}'s"),
            ("folder", None) => "in a program's folder".into(),
            _ => "a dotfile".into(),
        };
        let secret = if c.secrets.is_empty() { String::new() } else { format!(" · has a secret ({}): git only gets it sealed", c.secrets.join("; ")) };
        println!("  ~/{}  {}", c.file, paint.dim(&format!("{what}{secret}")));
    }
    if !all {
        println!("\n{}{}{}{}", paint.dim("Keep one: "), paint.accent("nami home adopt <file>"), paint.dim(" · Keep them all: "), paint.accent("nami home adopt --all"));
    }
}

/// `nami home adopt`: each file is copied into home/ (the shared one in a config repo, or this
/// computer's) and linked from where it was. Applying keeps your own as `<file>.nami-backup`,
/// and `nami undo` puts it back.
#[allow(clippy::too_many_arguments)]
fn adopt(store: &Store, profiles: &Profiles, home_dir: &Path, link_base: &Path, file: &Path, rels: &[String], this_computer: bool, dry_run: bool) -> Result<()> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let to_dir = crate::dotfiles::home_dir_for(file, this_computer);
    let plan = crate::home_keep::plan(home_dir, link_base, file, &text, rels, &to_dir)?;
    keep_files(store, profiles, home_dir, file, &text, &to_dir, plan, dry_run)
}

/// Copies a plan's files into home/, edits the nami file, applies; says what it does.
#[allow(clippy::too_many_arguments)]
fn keep_files(store: &Store, profiles: &Profiles, home_dir: &Path, file: &Path, text: &str, to_dir: &Path, plan: crate::home_keep::Plan, dry_run: bool) -> Result<()> {
    let paint = style::out();
    for k in &plan.keeps {
        let under = k.package.as_deref().map(|p| format!(" ({p}'s)")).unwrap_or_default();
        let verb = if dry_run { "would keep" } else { "keeping" };
        let there = if k.there { ", there already" } else { "" };
        println!("{verb} ~/{} in {}{under}{there}", k.rel, home::shown(home_dir, &k.to));
    }
    for l in &plan.old_links {
        println!("{} {} (a link into the folder imported)", if dry_run { "would take away" } else { "taking away" }, home::shown(home_dir, l));
    }
    for (rel, why) in &plan.skipped {
        println!("{}", paint.dim(&format!("left out ~/{rel}: {why}")));
    }
    for k in &plan.keeps {
        if let Some(n) = crate::home_keep::secrets_note(&k.rel, &k.secrets) {
            println!("{}", paint.changed(&n));
        }
    }
    if plan.keeps.is_empty() {
        println!("Nothing to keep.");
        return Ok(());
    }
    if dry_run {
        if text != plan.after {
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            print!("{}", crate::file_diff::unified(text, &plan.after, &format!("a/{name}"), &format!("b/{name}")));
        }
        println!("{}", paint.dim("Nothing changed (--dry-run)."));
        return Ok(());
    }
    let made = crate::home_keep::copy_in(&plan)?;
    if let Ok(true) = crate::home_secrets::guard_repo(to_dir) {
        println!("{}", paint.dim("This repo's git now seals the secrets in home/ and etc/ files as it takes them in."));
    }
    if plan.keeps.iter().any(|k| !k.secrets.is_empty())
        && let Err(e) = crate::home_secrets::recipients_ready(to_dir)
    {
        println!("{}", paint.changed(&format!("Who can open the secrets isn't set up ({e:#}); git can't take these files in until it is: `nami secret key`")));
    }
    let done = (|| -> Result<()> {
        if !file.exists() {
            std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
            std::fs::write(file, "")?;
        }
        edit_and_apply(store, profiles, file, &plan.ops, false)
    })();
    if let Err(e) = done {
        // Nothing kept after all: the copies go, and your files are where they were.
        crate::home_keep::undo_copies(&made);
        return Err(e);
    }
    let n = plan.keeps.len();
    let what = if n == 1 { format!("~/{}", plan.keeps[0].rel) } else { format!("{n} files") };
    println!("{}", paint.line(&format!("✓ {what} in your setup now, linked from {}", home::shown(home_dir, to_dir))));
    Ok(())
}

/// `nami import <dotfiles folder>`: its files into home/, linked, Stow's links replaced.
pub(crate) fn import_folder(store: &Store, profiles: &Profiles, src: &Path, file: &Path, this_computer: bool, dry_run: bool) -> Result<()> {
    let home_dir = PathBuf::from(std::env::var_os("HOME").context("HOME isn't set")?);
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let to_dir = crate::dotfiles::home_dir_for(file, this_computer);
    let plan = crate::home_keep::import_plan(&home_dir, src, &to_dir)?;
    keep_files(store, profiles, &home_dir, file, &text, &to_dir, plan, dry_run)
}

/// `nami home list`: each file home/ links, from which folder, and what it waits for.
fn list(home_dir: &Path, file: &Path, json: bool) -> Result<()> {
    let (own, shared) = crate::dotfiles::home_dirs(file);
    let base = crate::cmd::files::base_of(file);
    let listed: Vec<String> = crate::config::load(file).map(|c| c.packages).unwrap_or_default();
    let waiting = crate::dotfiles::waiting();
    let mut rows = Vec::new();
    for (dir, is_shared) in shared.iter().map(|d| (d, true)).chain([(&own, false)]) {
        for rel in crate::dotfiles::files_in(dir) {
            if !crate::dotfiles::linkable(&rel) {
                continue;
            }
            // The computer's own wins over the shared one.
            let over = is_shared && own.join(&rel).symlink_metadata().is_ok();
            let package = crate::dotfiles::owner(&rel, &listed, &base);
            let wait = waiting.iter().find(|(r, _)| r.strip_prefix("~/") == Some(rel.as_str())).map(|(_, p)| p.clone());
            let text = std::fs::read(dir.join(&rel)).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
            let secrets: Vec<String> = crate::home_secrets::find(&rel, &text).iter().map(crate::home_secrets::Spot::said).collect();
            rows.push(serde_json::json!({
                "file": rel, "from": dir.join(&rel).display().to_string(), "shared": is_shared, "overridden": over,
                "package": package, "waiting": wait, "secrets": secrets,
            }));
        }
    }
    if json {
        let found = candidates(home_dir, file);
        println!("{}", serde_json::json!({ "home": own.display().to_string(), "shared": shared.map(|s| s.display().to_string()), "files": rows, "candidates": found }));
        return Ok(());
    }
    let paint = style::out();
    if rows.is_empty() {
        println!("Nothing in {} yet: `nami home adopt` lists what's worth keeping.", home::shown(home_dir, &own));
        return Ok(());
    }
    for r in &rows {
        let mut notes = Vec::new();
        if let Some(p) = r["package"].as_str() {
            notes.push(format!("{p}'s"));
        }
        if r["shared"] == true {
            notes.push("shared".into());
        }
        if r["overridden"] == true {
            notes.push("this computer's own is linked instead".into());
        }
        if let Some(p) = r["waiting"].as_str() {
            notes.push(format!("linked once {p} is installed"));
        }
        if r["secrets"].as_array().is_some_and(|s| !s.is_empty()) {
            notes.push("has a secret: git only gets it sealed".into());
        }
        println!("~/{}  {}", r["file"].as_str().unwrap_or_default(), paint.dim(&notes.join(" · ")));
    }
    Ok(())
}

/// `nami home move`: files given by `source:` lines move into home/, the lines go.
fn move_into_home(store: &Store, profiles: &Profiles, home_dir: &Path, file: &Path, dry_run: bool) -> Result<()> {
    let text = std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let (moves, after) = crate::home_keep::move_plan(file, &text)?;
    let paint = style::out();
    if moves.is_empty() {
        println!("{}", paint.line("✓ Nothing to move: no source: line gives a file of your repo"));
        return Ok(());
    }
    for m in &moves {
        println!("{} {} to {}", if dry_run { "would move" } else { "moving" }, home::shown(home_dir, &m.from), home::shown(home_dir, &m.to));
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    print!("{}", crate::file_diff::unified(&text, &after, &format!("a/{name}"), &format!("b/{name}")));
    if dry_run {
        println!("{}", paint.dim("Nothing changed (--dry-run)."));
        return Ok(());
    }
    crate::home_keep::do_moves(&moves)?;
    std::fs::write(file, &after)?;
    if let Err(e) = crate::cmd::apply::apply_config(store, profiles, file, false, false) {
        // Back as they were.
        for m in &moves {
            let _ = std::fs::create_dir_all(m.from.parent().unwrap());
            let _ = std::fs::rename(&m.to, &m.from);
        }
        std::fs::write(file, &text)?;
        return Err(e);
    }
    println!("{}", paint.line(&format!("✓ {} moved into home/, linked as before", moves.len())));
    Ok(())
}
