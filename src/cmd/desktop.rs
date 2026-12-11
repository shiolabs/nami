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
        HomeCommand::Adopt { files, dry_run } => {
            anyhow::ensure!(!files.is_empty(), "name the file(s), e.g. nami home adopt ~/.config/zed/settings.json");
            let file = config.or(profiles.managed_config()?).unwrap_or_else(personal_config);
            let rels: Vec<String> = files.iter().map(|f| rel_of(f)).collect();
            adopt(store, profiles, &home_dir, &link_base, &file, &rels, dry_run)?;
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
                    .with_context(|| format!("{} doesn't set ~/{} (in files:, or under a package)", file.display(), d.file))?;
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

/// One file `nami home adopt` moves into the repo.
#[derive(Debug, PartialEq)]
struct Move {
    /// In your home.
    rel: String,
    /// In the repo, `files/...`.
    repo: String,
    /// The package it goes under, as listed.
    package: Option<String>,
    /// The repo has this file with the same text already.
    there: bool,
}

/// What adopting `rels` does: the files it moves into `base` (the nami file's folder), the
/// edits to the nami file, and its new text.
fn adopt_plan(home_dir: &Path, link_base: &Path, base: &Path, file: &Path, text: &str, rels: &[String]) -> Result<(Vec<Move>, Vec<config_edit::Op>, String)> {
    let shown = |p: &Path| home::shown(home_dir, p);
    let home_real = home_dir.canonicalize().unwrap_or_else(|_| home_dir.to_path_buf());
    // Where the folder is, or would be, through any link.
    let base_real = base.ancestors().find_map(|a| a.canonicalize().ok().map(|r| r.join(base.strip_prefix(a).unwrap_or(Path::new(""))))).unwrap_or_else(|| base.to_path_buf());
    anyhow::ensure!(
        base_real.starts_with(&home_real) && !base_real.starts_with(home_real.join(".cache")),
        "your nami file is in {}, outside your home, so a file kept next to it can't be linked into your home: keep your nami file in a folder of your home, like ~/.config/nami",
        base.display()
    );
    anyhow::ensure!(
        crate::dotfiles::writable(&base.join(crate::dotfiles::DIR)),
        "you can't write in {}, the folder of your nami file, so nothing can move there: adopt moves each file into its files/ folder",
        shown(base)
    );
    let spec: serde_yaml::Value = yaml_text::from_str(text).unwrap_or_default();
    let (mut moves, mut taken): (Vec<Move>, Vec<String>) = (Vec::new(), Vec::new());
    for rel in rels {
        let rel = home::check_rel(rel)?;
        let at = home_dir.join(&rel);
        let meta = at.symlink_metadata().map_err(|_| anyhow::anyhow!("~/{rel} isn't there"))?;
        // nami's own link, to a file it wrote from settings under a package: that file is taken.
        let namis = std::fs::read_link(&at).is_ok_and(|l| crate::oldnames::same_place(&l, &link_base.join(&rel))) && at.is_file();
        anyhow::ensure!(!meta.file_type().is_symlink() || namis, "~/{rel} is a link already ({}): adopt takes a file or a folder", std::fs::read_link(&at).map(|t| t.display().to_string()).unwrap_or_default());
        anyhow::ensure!(meta.is_file() || meta.is_dir() || namis, "~/{rel} isn't a file or a folder");
        anyhow::ensure!(!at.canonicalize().is_ok_and(|r| r.starts_with(&base_real) || base_real.starts_with(&r)), "~/{rel} is in the folder of your nami file, or holds it");
        anyhow::ensure!(drift::spec_entry(&spec, &rel).is_none(), "{} sets ~/{rel} already", shown(file));
        anyhow::ensure!(!moves.iter().any(|m| m.rel == rel), "~/{rel} is named twice");
        let same = if at.is_file() { std::fs::read(&at).ok() } else { None };
        let repo = crate::dotfiles::place(base, &rel, same.as_deref(), &mut taken);
        let there = base.join(&repo).exists();
        let package = crate::dotfiles::listed_owner(text, base, &rel);
        moves.push(Move { rel, repo, package, there });
    }
    // Settings under the package that nami wrote the file from (the earlier way) go.
    let (mut ops, mut now, mut done) = (Vec::new(), text.to_string(), Vec::new());
    for m in &moves {
        let Some(pkg) = &m.package else { continue };
        let Some(decl) = crate::package_settings::lookup(pkg, base).ok().flatten() else { continue };
        let own = crate::config::listed_packages(&now).into_iter().find_map(|(_, w)| w.get(pkg.as_str()).cloned());
        for f in decl.files.iter().filter(|f| crate::dotfiles::is_path(&f.path, &m.rel)) {
            if own.as_ref().and_then(|o| o.get(f.name.as_str())).is_some() {
                let op = config_edit::Op::Unset { path: vec!["packages".into(), format!("- {pkg}"), f.name.clone()] };
                now = config_edit::apply(&now, &op)?;
                ops.push(op);
            }
        }
    }
    // Each package's files together, in the order named.
    for m in &moves {
        if done.contains(&&m.package) {
            continue;
        }
        done.push(&m.package);
        let entries: Vec<(String, serde_yaml::Value)> = moves.iter().filter(|o| o.package == m.package).map(|o| (format!("~/{}", o.rel), crate::dotfiles::source(&o.repo))).collect();
        for op in crate::dotfiles::entry_ops(&now, m.package.as_deref(), &entries)? {
            now = config_edit::apply(&now, &op)?;
            ops.push(op);
        }
    }
    Ok((moves, ops, now))
}

/// `nami home adopt`: each file is copied into the config repo, next to the nami file, and
/// linked from where it was. Applying keeps your own as `<file>.nami-backup`, and `nami undo`
/// puts it back.
fn adopt(store: &Store, profiles: &Profiles, home_dir: &Path, link_base: &Path, file: &Path, rels: &[String], dry_run: bool) -> Result<()> {
    let base = crate::cmd::files::base_of(file);
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let (moves, ops, after) = adopt_plan(home_dir, link_base, &base, file, &text, rels)?;
    let paint = style::out();
    for m in &moves {
        let under = m.package.as_deref().map(|p| format!(" (under {})", crate::config::entry_name(p))).unwrap_or_default();
        let verb = if dry_run { "would move" } else { "moving" };
        println!("{verb} ~/{} to {}, linked from where it was{under}", m.rel, home::shown(home_dir, &base.join(&m.repo)));
    }
    if dry_run {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        print!("{}", crate::file_diff::unified(&text, &after, &format!("a/{name}"), &format!("b/{name}")));
        println!("{}", paint.dim("Nothing changed (--dry-run)."));
        return Ok(());
    }
    let mut made = Vec::new();
    let done = (|| -> Result<()> {
        for m in moves.iter().filter(|m| !m.there) {
            let to = base.join(&m.repo);
            let dir = to.parent().unwrap_or(&base);
            std::fs::create_dir_all(dir).with_context(|| format!("making {}", home::shown(home_dir, dir)))?;
            made.push(to.clone());
            let from = home_dir.join(&m.rel);
            // A file through nami's own link is copied as its text.
            let copied: Result<()> = if from.is_dir() { home::copy_tree(&from, &to) } else { std::fs::copy(&from, &to).map(|_| ()).map_err(Into::into) };
            copied.with_context(|| format!("copying ~/{} to {}", m.rel, home::shown(home_dir, &to)))?;
        }
        if !file.exists() {
            std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
            std::fs::write(file, "")?;
        }
        edit_and_apply(store, profiles, file, &ops, false)
    })();
    if let Err(e) = done {
        // Nothing moved after all: the copies go, and your files are where they were.
        for to in &made {
            let _ = if to.is_dir() { std::fs::remove_dir_all(to) } else { std::fs::remove_file(to) };
        }
        return Err(e);
    }
    for m in &moves {
        println!("{}", paint.line(&format!("✓ ~/{} is {} in your repo now", m.rel, m.repo)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-adopt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    #[test]
    fn adopting_moves_files_into_the_repo() {
        let home = tmp("move");
        let generation = home.join("gen");
        let base = home.join(".config/nami");
        for d in [".config/zed", ".config/nvim", ".config/nami"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".config/zed/settings.json"), "{ \"vim_mode\": true }\n").unwrap();
        std::fs::write(home.join(".config/zed/keymap.json"), "[]\n").unwrap();
        std::fs::write(home.join(".vimrc"), "set number\n").unwrap();
        let file = base.join("user.nami.yaml");
        let text = "packages:\n  - zed-editor\n  - jq\n";
        let rels = [".config/zed/settings.json", "~/.config/zed/keymap.json", ".vimrc", ".config/nvim"].map(|r| r.trim_start_matches("~/").to_string());
        let (moves, ops, after) = adopt_plan(&home, &generation, &base, &file, text, &rels).unwrap();
        let repos: Vec<(&str, Option<&str>)> = moves.iter().map(|m| (m.repo.as_str(), m.package.as_deref())).collect();
        assert_eq!(repos, [("files/zed/settings.json", Some("zed-editor")), ("files/zed/keymap.json", Some("zed-editor")), ("files/vimrc", None), ("files/nvim", None)]);
        assert_eq!(
            after,
            "packages:\n  - jq\n  - zed-editor:\n      ~/.config/zed/settings.json:\n        source: ./files/zed/settings.json\n      ~/.config/zed/keymap.json:\n        source: ./files/zed/keymap.json\nfiles:\n  ~/.vimrc:\n    source: ./files/vimrc\n  ~/.config/nvim:\n    source: ./files/nvim\n"
        );
        // The edits make the same text from the file as it is.
        assert_eq!(ops.iter().fold(text.to_string(), |t: String, op| config_edit::apply(&t, op).unwrap()), after);
        // A taken name gets a number.
        std::fs::create_dir_all(base.join("files/zed")).unwrap();
        std::fs::write(base.join("files/zed/settings.json"), "{}").unwrap();
        let (moves, _, _) = adopt_plan(&home, &generation, &base, &file, text, &rels[..1]).unwrap();
        assert_eq!(moves[0].repo, "files/zed/settings-2.json");
        // What it refuses, plainly.
        let no = |text: &str, rel: &str| adopt_plan(&home, &generation, &base, &file, text, &[rel.to_string()]).unwrap_err().to_string();
        assert!(no(text, ".config/nope.json").contains("isn't there"));
        assert!(no(&after, ".vimrc").contains("sets ~/.vimrc already"), "{}", no(&after, ".vimrc"));
        assert!(no(text, ".config/nami").contains("in the folder of your nami file"));
        std::os::unix::fs::symlink("/x", home.join(".linked")).unwrap();
        assert!(no(text, ".linked").contains("a link already"));
        // A nami file outside your home: no link can reach its files.
        let e = adopt_plan(&home, &generation, Path::new("/etc/nami"), Path::new("/etc/nami/system.nami.yaml"), "", &[".vimrc".into()]).unwrap_err().to_string();
        assert!(e.contains("outside your home"), "{e}");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_folder_you_cant_write_in_is_said() {
        if crate::profile::is_root() {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let home = tmp("ro");
        let generation = home.join("gen");
        let base = home.join("repo");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(home.join(".vimrc"), "x").unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o555)).unwrap();
        let e = adopt_plan(&home, &generation, &base, &base.join("user.nami.yaml"), "", &[".vimrc".into()]).unwrap_err().to_string();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(e.contains("you can't write in"), "{e}");
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A file nami wrote from settings under its package (0.25's way) becomes the repo's file,
    /// and those settings go from the nami file.
    #[test]
    fn a_file_from_settings_under_a_package_is_adopted() {
        let home = tmp("old");
        let (generation, base) = (home.join("gen"), home.join(".config/nami"));
        for d in [generation.join(".config/helix"), home.join(".config/helix"), base.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(generation.join(".config/helix/config.toml"), "theme = \"onedark\"\n").unwrap();
        std::os::unix::fs::symlink(generation.join(".config/helix/config.toml"), home.join(".config/helix/config.toml")).unwrap();
        let text = "packages:\n  - helix:\n      settings:\n        theme: onedark\n      languages:\n        language: []\n";
        let (moves, _, after) = adopt_plan(&home, &generation, &base, &base.join("user.nami.yaml"), text, &[".config/helix/config.toml".into()]).unwrap();
        assert_eq!(moves[0].repo, "files/helix/config.toml");
        assert_eq!(after, "packages:\n  - helix:\n      languages:\n        language: []\n      ~/.config/helix/config.toml:\n        source: ./files/helix/config.toml\n");
        // Someone else's link is still refused.
        std::os::unix::fs::symlink("/elsewhere", home.join(".config/helix/languages.toml")).unwrap();
        assert!(adopt_plan(&home, &generation, &base, &base.join("user.nami.yaml"), text, &[".config/helix/languages.toml".into()]).is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
