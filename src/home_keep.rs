//! Getting your files into home/ (see dotfiles.rs): `nami home adopt` (files and whole
//! folders, or what's worth keeping on this computer), an installed program's settings file
//! kept as soon as it writes one, an existing dotfiles repo or Stow folder (`nami import`),
//! and 0.26.3's `files/` with `source:` lines (`nami home move`).

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde_yaml::Value;

use crate::config_edit::Op;
use crate::dotfiles;
use crate::home;

/// One file going into home/.
#[derive(Debug, Clone, PartialEq)]
pub struct Keep {
    /// In your home, without `~/`.
    pub rel: String,
    /// Where it's read from: in your home, or in a dotfiles repo.
    pub from: PathBuf,
    /// Where it goes: `<home/>/<rel>`.
    pub to: PathBuf,
    /// The package whose program reads it, when nami knows it.
    pub package: Option<String>,
    /// home/ has it already, with the same bytes.
    pub there: bool,
    /// Secrets in it, as where they are.
    pub secrets: Vec<String>,
}

/// What keeping files does: the files, the nami file's edits and its text after, and what was
/// left out of folders (with why).
#[derive(Debug, Default)]
pub struct Plan {
    pub keeps: Vec<Keep>,
    pub ops: Vec<Op>,
    pub after: String,
    pub skipped: Vec<(String, String)>,
    /// Links into the repo being imported, taken away so nami's can go there.
    pub old_links: Vec<PathBuf>,
}

/// `p` relative to your home, through links: None outside it.
fn in_home(home_dir: &Path, p: &Path) -> bool {
    let home_real = home_dir.canonicalize().unwrap_or_else(|_| home_dir.to_path_buf());
    let real = p.ancestors().find_map(|a| a.canonicalize().ok().map(|r| r.join(p.strip_prefix(a).unwrap_or(Path::new(""))))).unwrap_or_else(|| p.to_path_buf());
    real.starts_with(&home_real) && !real.starts_with(home_real.join(".cache"))
}

/// Every home/ file your nami file and the set it builds on have, as paths in your home.
pub fn kept(file: &Path) -> Vec<String> {
    let (own, shared) = dotfiles::home_dirs(file);
    let mut out: Vec<String> = shared.iter().chain([&own]).flat_map(|d| dotfiles::files_in(d)).collect();
    out.sort();
    out.dedup();
    out
}

/// The text of a file, for finding secrets: empty when it isn't text.
fn text_of(p: &Path) -> String {
    std::fs::read(p).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
}

fn secrets_in(rel: &str, p: &Path) -> Vec<String> {
    crate::home_secrets::find(rel, &text_of(p)).iter().map(crate::home_secrets::Spot::said).collect()
}

/// What keeping ~/`rels` (files or folders) in `to_dir` (a home/ folder) does, for the nami
/// file `file` with text `text`.
pub fn plan(home_dir: &Path, link_base: &Path, file: &Path, text: &str, rels: &[String], to_dir: &Path) -> Result<Plan> {
    let shown = |p: &Path| home::shown(home_dir, p);
    let base = crate::cmd::files::base_of(file);
    ensure!(
        in_home(home_dir, to_dir),
        "your nami file is in {}, outside your home, so a file kept next to it can't be linked into your home: keep your nami file in a folder of your home, like ~/.config/nami",
        base.display()
    );
    ensure!(dotfiles::writable(to_dir), "you can't write in {}, so nothing can be kept there", shown(to_dir));
    let to_real = to_dir.ancestors().find_map(|a| a.canonicalize().ok().map(|r| r.join(to_dir.strip_prefix(a).unwrap_or(Path::new(""))))).unwrap_or_else(|| to_dir.to_path_buf());
    let base_real = base.canonicalize().unwrap_or_else(|_| base.clone());
    let spec: Value = crate::yaml_text::from_str(text).unwrap_or_default();
    let (own, shared) = dotfiles::home_dirs(file);
    let homes: Vec<PathBuf> = [Some(own), shared, Some(to_dir.to_path_buf())].into_iter().flatten().filter_map(|d| d.canonicalize().ok()).collect();
    let mut p = Plan { after: text.to_string(), ..Default::default() };
    // Folders, as their files.
    let mut files: Vec<(String, bool)> = Vec::new();
    for rel in rels {
        let rel = home::check_rel(rel)?;
        let at = home_dir.join(&rel);
        let meta = at.symlink_metadata().map_err(|_| anyhow::anyhow!("~/{rel} isn't there"))?;
        ensure!(dotfiles::linkable(&rel), "~/{rel} is nami's own");
        ensure!(!at.canonicalize().is_ok_and(|r| r.starts_with(&base_real) || base_real.starts_with(&r) || r.starts_with(&to_real)), "~/{rel} is in the folder of your nami file, or holds it");
        if meta.is_dir() {
            let inside = dotfiles::files_in(&at);
            for r in inside {
                let full = format!("{rel}/{r}");
                match dotfiles::not_settings(home_dir, &full) {
                    Some(why) => p.skipped.push((full, why.to_string())),
                    None => files.push((full, false)),
                }
            }
        } else {
            files.push((rel, true));
        }
    }
    for (rel, named) in files {
        let at = home_dir.join(&rel);
        let meta = at.symlink_metadata()?;
        // nami's own link, to a file it wrote from settings under a package: that file is taken.
        let namis = std::fs::read_link(&at).is_ok_and(|l| crate::oldnames::same_place(&l, &link_base.join(&rel))) && at.is_file();
        let to = to_dir.join(&rel);
        // Linked from home/ already.
        if meta.file_type().is_symlink() && at.canonicalize().ok().is_some_and(|r| homes.iter().any(|h| r.starts_with(h))) {
            p.skipped.push((rel, "kept already".into()));
            continue;
        }
        if named {
            ensure!(!meta.file_type().is_symlink() || namis, "~/{rel} is a link already ({}): adopt takes a file or a folder", std::fs::read_link(&at).map(|t| t.display().to_string()).unwrap_or_default());
            ensure!(meta.is_file() || namis, "~/{rel} isn't a file or a folder");
        } else if meta.file_type().is_symlink() && !namis {
            p.skipped.push((rel, "a link".into()));
            continue;
        }
        if let Some((at_key, _)) = crate::drift::spec_entry(&spec, &rel)
            && !(namis && at_key.first().is_some_and(|k| k == "packages"))
        {
            bail!("{} sets ~/{rel} already (under {}): `nami home move` moves a file given by source: into home/", shown(file), at_key.join(" "));
        }
        ensure!(!p.keeps.iter().any(|m| m.rel == rel), "~/{rel} is named twice");
        let there = match std::fs::read(&to) {
            Ok(b) => {
                ensure!(std::fs::read(&at).ok().as_deref() == Some(b.as_slice()), "{} is there already, with other text: take it out first", shown(&to));
                true
            }
            Err(_) => false,
        };
        let package = dotfiles::listed_owner(text, &base, &rel).or_else(|| dotfiles::program_of(&rel));
        let secrets = secrets_in(&rel, &at);
        p.keeps.push(Keep { from: at, to, package, there, secrets, rel });
    }
    // Settings under the package that nami wrote the file from (the earlier way) go.
    for m in &p.keeps {
        let Some(pkg) = dotfiles::listed_owner(&p.after, &base, &m.rel) else { continue };
        let Some(decl) = crate::package_settings::lookup(&pkg, &base).ok().flatten() else { continue };
        // Listed by itself or in a group (`- nixpkgs:` listing `- zed-editor:`).
        for f in decl.files.iter().filter(|f| dotfiles::is_path(&f.path, &m.rel)) {
            let now: Value = crate::yaml_text::from_str(&p.after).unwrap_or_default();
            let Some(own) = crate::config::setups(&now).into_iter().find(|s| s.key == pkg) else { break };
            if own.setup.get(f.name.as_str()).is_none() {
                continue;
            }
            // With nothing else under it, it's listed by its name again, where it is.
            let op = match own.setup.len() {
                1 => Op::Replace { path: own.list.clone(), value: own.item(), with: Value::String(own.key.clone()) },
                _ => Op::Unset { path: [own.path(), vec![f.name.clone()]].concat() },
            };
            p.after = crate::config_edit::apply(&p.after, &op)?;
            p.ops.push(op);
        }
    }
    Ok(p)
}

/// Copies each file of `p` into home/ (taking away links of an imported repo). On an error,
/// what was copied goes again. Returns the files made, for [`undo_copies`].
pub fn copy_in(p: &Plan) -> Result<Vec<PathBuf>> {
    let mut made = Vec::new();
    let done = (|| -> Result<()> {
        for k in p.keeps.iter().filter(|k| !k.there) {
            std::fs::create_dir_all(k.to.parent().unwrap()).with_context(|| format!("making {}", k.to.parent().unwrap().display()))?;
            made.push(k.to.clone());
            std::fs::copy(&k.from, &k.to).with_context(|| format!("copying {} to {}", k.from.display(), k.to.display()))?;
        }
        Ok(())
    })();
    if let Err(e) = done {
        undo_copies(&made);
        return Err(e);
    }
    for l in &p.old_links {
        if l.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            std::fs::remove_file(l)?;
        }
    }
    Ok(made)
}

pub fn undo_copies(made: &[PathBuf]) {
    for to in made {
        let _ = std::fs::remove_file(to);
    }
}

/// Said for a file with secrets in it: where they are, and that git never gets them plainly.
pub fn secrets_note(rel: &str, secrets: &[String]) -> Option<String> {
    if secrets.is_empty() {
        return None;
    }
    let what = if secrets.len() == 1 { "a secret".to_string() } else { format!("{} secrets", secrets.len()) };
    Some(format!("~/{rel} has {what} in it ({}): your file keeps it, and git only ever gets it sealed (nami sync, or a commit in your config repo)", secrets.join("; ")))
}

// ---------- an installed program's settings file, kept as it's written ----------

/// The settings files of programs in your setup (`listed`) that they've written as files of
/// their own, which nami doesn't keep yet: each moved into `to_dir` (home/) and linked on
/// this apply. Returns what moved.
pub fn auto_keep(home_dir: &Path, file: &Path, listed: &[String], to_dir: &Path) -> Result<Vec<String>> {
    if listed.is_empty() || !in_home(home_dir, to_dir) || !dotfiles::writable(to_dir) {
        return Ok(Vec::new());
    }
    let base = crate::cmd::files::base_of(file);
    let managed: Vec<String> = std::fs::read(home_dir.join(".local/state/nami/home-files.json"))
        .ok()
        .and_then(|d| serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&d).ok())
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let spec: Value = crate::yaml_text::from_str(&text).unwrap_or_default();
    let mut kept_now = kept(file);
    kept_now.extend(managed);
    let mut moved = Vec::new();
    for entry in listed {
        let Some(decl) = crate::package_settings::lookup(entry, &base).ok().flatten() else { continue };
        for f in &decl.files {
            let Some(rel) = f.path.strip_prefix("~/").filter(|p| !p.contains('*')) else { continue };
            let at = home_dir.join(rel);
            if kept_now.iter().any(|k| k == rel) || crate::drift::spec_entry(&spec, rel).is_some() || dotfiles::not_settings(home_dir, rel).is_some() || !dotfiles::linkable(rel) {
                continue;
            }
            let to = to_dir.join(rel);
            if to.symlink_metadata().is_ok() {
                continue;
            }
            std::fs::create_dir_all(to.parent().unwrap())?;
            // Moved, not copied: the link takes its place on this apply.
            if std::fs::rename(&at, &to).is_err() {
                std::fs::copy(&at, &to)?;
                std::fs::remove_file(&at)?;
            }
            let pkg = crate::config::entry_name(entry);
            crate::say!("kept {pkg}'s ~/{rel} in {}: it's linked from there now", home::shown(home_dir, &to));
            if let Some(n) = secrets_note(rel, &secrets_in(rel, &to)) {
                crate::say!("{n}");
                let _ = crate::home_secrets::recipients_ready(to_dir);
            }
            moved.push(rel.to_string());
        }
    }
    Ok(moved)
}

// ---------- 0.26.3's files/ and source: lines ----------

/// One `source:` entry that moves into home/.
#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub rel: String,
    /// Where it is now, a file or a folder.
    pub from: PathBuf,
    pub to: PathBuf,
    /// The entry's place in the nami file.
    pub at: Vec<String>,
}

/// Each `~/<path>: { source: ./... }` of the nami file's own whose file is in its folder:
/// what `nami home move` does with it, and the file's text after (the lines gone).
pub fn move_plan(file: &Path, text: &str) -> Result<(Vec<Move>, String)> {
    let base = crate::cmd::files::base_of(file);
    let base_real = base.canonicalize().unwrap_or_else(|_| base.clone());
    let spec: Value = crate::yaml_text::from_str(text).unwrap_or_default();
    let to_dir = base.join(dotfiles::HOME);
    let mut entries: Vec<(Vec<String>, String, String)> = Vec::new();
    let mut take = |at: Vec<String>, key: &Value, v: &Value| {
        let (Some(k), Some(src)) = (key.as_str(), v.as_mapping().filter(|m| m.len() == 1).and_then(|m| m.get("source")).and_then(Value::as_str)) else { return };
        if let Some(rel) = k.strip_prefix("~/") {
            entries.push((at, rel.to_string(), src.to_string()));
        }
    };
    if let Some(files) = spec.get("files").and_then(Value::as_mapping) {
        for (k, v) in files {
            take(vec!["files".into(), k.as_str().unwrap_or_default().into()], k, v);
        }
    }
    // Under a package, listed by itself or in a group (`- nixpkgs:` listing `- fish:`).
    let setups = crate::config::setups(&spec);
    for s in &setups {
        for (k, v) in s.setup {
            take([s.path(), vec![k.as_str().unwrap_or_default().into()]].concat(), k, v);
        }
    }
    let mut moves = Vec::new();
    let mut after = text.to_string();
    let mut emptied: Vec<Vec<String>> = Vec::new();
    for (at, rel, src) in entries {
        let rel = home::check_rel(&rel)?;
        let from = base.join(&src);
        let Ok(real) = from.canonicalize() else { continue };
        // Only the repo's own files, and not what's in home/ already under its own name.
        if !real.starts_with(&base_real) || real.starts_with(base_real.join(dotfiles::HOME)) || !dotfiles::linkable(&rel) {
            continue;
        }
        let to = to_dir.join(&rel);
        ensure!(to.symlink_metadata().is_err(), "~/{rel}: {} is there already, so ./{src} can't move there", to.display());
        moves.push(Move { rel, from, to, at });
    }
    // A package whose setup is only what moves is listed by its name again, where it is; else
    // each line goes.
    for m in &moves {
        let Some(s) = setups.iter().find(|s| m.at.len() == s.list.len() + 2 && m.at.starts_with(&s.path())) else {
            after = crate::config_edit::apply(&after, &Op::Unset { path: m.at.clone() })?;
            continue;
        };
        let item_path = s.path();
        if emptied.contains(&item_path) {
            continue;
        }
        let all_move = s.setup.keys().all(|k| moves.iter().any(|o| o.at.len() == item_path.len() + 1 && o.at.starts_with(&item_path) && o.at.last().map(String::as_str) == k.as_str()));
        if all_move {
            after = crate::config_edit::apply(&after, &Op::Replace { path: s.list.clone(), value: s.item(), with: Value::String(s.key.clone()) })?;
            emptied.push(item_path);
        } else {
            after = crate::config_edit::apply(&after, &Op::Unset { path: m.at.clone() })?;
        }
    }
    Ok((moves, after))
}

/// Moves each file (a folder: its files) into home/. Folders left empty go.
pub fn do_moves(moves: &[Move]) -> Result<()> {
    for m in moves {
        std::fs::create_dir_all(m.to.parent().unwrap())?;
        std::fs::rename(&m.from, &m.to).or_else(|_| home::copy_tree(&m.from, &m.to).and_then(|_| if m.from.is_dir() { Ok(std::fs::remove_dir_all(&m.from)?) } else { Ok(std::fs::remove_file(&m.from)?) }))?;
        // files/ and its folders, once empty.
        for dir in m.from.ancestors().skip(1).take(6) {
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
    Ok(())
}

// ---------- an existing dotfiles repo, or a Stow folder ----------

/// What's at the top of a dotfiles repo that isn't a dotfile.
const REPO_FILES: &[&str] = &[".git", ".github", ".gitignore", ".gitmodules", ".stow-local-ignore", ".stowrc", ".editorconfig", ".pre-commit-config.yaml", ".DS_Store"];

fn repo_file(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    REPO_FILES.contains(&name)
        || low.starts_with("readme")
        || low.starts_with("license")
        || low.starts_with("licence")
        || low.starts_with("install")
        || low.starts_with("bootstrap")
        || low.starts_with("setup")
        || low == "makefile"
        || low == "justfile"
        || low.ends_with(".md")
        || low.ends_with(".nix")
        || low == "flake.lock"
        || crate::oldnames::has_nami_extension(Path::new(name))
}

/// The files of a dotfiles folder as paths in your home: `src`'s own when it mirrors a home (a
/// Stow package: `.zshrc`, `.config/nvim/init.lua`), each package's of a Stow folder
/// (`zsh/.zshrc`, `nvim/.config/nvim/init.lua`), else each with a dot in front (rcm's way:
/// `zshrc` is `.zshrc`, `config/nvim` is `.config/nvim`). Returns (home path, file) and what's
/// left out.
pub fn folder_files(src: &Path) -> Result<(Vec<(String, PathBuf)>, Vec<(String, String)>)> {
    let top: Vec<(String, bool)> = std::fs::read_dir(src)
        .with_context(|| format!("reading {}", src.display()))?
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().symlink_metadata().is_ok_and(|m| m.is_dir())))
        .filter(|(n, _)| !repo_file(n))
        .collect();
    ensure!(!top.is_empty(), "{} has no dotfiles in it", src.display());
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut skipped = Vec::new();
    let mut add = |rel: String, file: PathBuf, out: &mut Vec<(String, PathBuf)>| -> Result<()> {
        if !dotfiles::linkable(&rel) {
            skipped.push((rel, "nami's own".into()));
            return Ok(());
        }
        if file.metadata().is_ok_and(|m| m.len() > 1024 * 1024) {
            skipped.push((rel, "large".into()));
            return Ok(());
        }
        if let Some((_, other)) = out.iter().find(|(r, _)| *r == rel) {
            bail!("~/{rel} is in {} and in {}: keep one", other.display(), file.display());
        }
        out.push((rel, file));
        Ok(())
    };
    let mirror = top.iter().any(|(n, _)| n.starts_with('.'));
    let stow = !mirror && top.iter().all(|(_, d)| *d) && top.iter().all(|(n, _)| std::fs::read_dir(src.join(n)).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with('.')));
    if mirror || stow {
        let roots: Vec<PathBuf> = if mirror { vec![src.to_path_buf()] } else { top.iter().map(|(n, _)| src.join(n)).collect() };
        for root in roots {
            for rel in dotfiles::files_in(&root) {
                let first = rel.split('/').next().unwrap_or_default();
                if root == src && repo_file(first) {
                    continue;
                }
                add(rel.clone(), root.join(&rel), &mut out)?;
            }
        }
    } else {
        for (name, _) in &top {
            let at = src.join(name);
            let rels = if at.is_dir() { dotfiles::files_in(&at).into_iter().map(|r| (format!(".{name}/{r}"), at.join(r))).collect() } else { vec![(format!(".{name}"), at)] };
            for (rel, file) in rels {
                add(rel, file, &mut out)?;
            }
        }
    }
    out.sort();
    Ok((out, skipped))
}

/// What importing the dotfiles folder `src` into `to_dir` does: each file copied in, and the
/// links into `src` in your home (Stow's) taken away so nami's go there.
pub fn import_plan(home_dir: &Path, src: &Path, to_dir: &Path) -> Result<Plan> {
    ensure!(in_home(home_dir, to_dir), "your nami file is outside your home, so a file kept next to it can't be linked into your home");
    let src_real = src.canonicalize().with_context(|| format!("{} isn't there", src.display()))?;
    let to_real = to_dir.ancestors().find_map(|a| a.canonicalize().ok().map(|r| r.join(to_dir.strip_prefix(a).unwrap_or(Path::new(""))))).unwrap_or_else(|| to_dir.to_path_buf());
    ensure!(!to_real.starts_with(&src_real) && !src_real.starts_with(&to_real), "{} is your setup's own folder", src.display());
    let (files, skipped) = folder_files(&src_real)?;
    let mut p = Plan { skipped, ..Default::default() };
    for (rel, from) in files {
        let to = to_dir.join(&rel);
        let there = match std::fs::read(&to) {
            Ok(b) => {
                ensure!(std::fs::read(&from).ok().as_deref() == Some(b.as_slice()), "{} is there already, with other text: take it out first", home::shown(home_dir, &to));
                true
            }
            Err(_) => false,
        };
        // Links into the repo, on the way to ~/<rel>: a file's own, or a folder's (Stow folds).
        let mut at = home_dir.to_path_buf();
        for part in rel.split('/') {
            at.push(part);
            if std::fs::read_link(&at).is_ok() && at.canonicalize().is_ok_and(|r| r.starts_with(&src_real)) {
                if !p.old_links.contains(&at) {
                    p.old_links.push(at.clone());
                }
                break;
            }
        }
        let secrets = secrets_in(&rel, &from);
        let package = dotfiles::program_of(&rel);
        p.keeps.push(Keep { rel, from, to, package, there, secrets });
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-keep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn adopting_files_and_folders() {
        let home = tmp("adopt");
        let (generation, base) = (home.join("gen"), home.join(".config/nami"));
        let file = base.join("user.nami.yaml");
        write(&file, "packages:\n  - zed-editor\n");
        write(&home.join(".config/zed/settings.json"), "{ \"vim_mode\": true }\n");
        write(&home.join(".gitconfig"), "[user]\n\tname = Ada\n");
        write(&home.join(".config/fish/config.fish"), "set -gx GITHUB_TOKEN gh\x70_abcdefghijklmnopqrstuvwxyz0123456789\n");
        write(&home.join(".config/fish/functions/ll.fish"), "function ll; ls -l; end\n");
        write(&home.join(".config/fish/fish_history"), "- cmd: ls\n");
        let text = std::fs::read_to_string(&file).unwrap();
        let rels: Vec<String> = [".config/zed/settings.json", ".gitconfig", ".config/fish"].map(String::from).to_vec();
        let p = plan(&home, &generation, &file, &text, &rels, &base.join("home")).unwrap();
        let got: Vec<(&str, Option<&str>)> = p.keeps.iter().map(|k| (k.rel.as_str(), k.package.as_deref())).collect();
        assert_eq!(got, [(".config/zed/settings.json", Some("zed-editor")), (".gitconfig", None), (".config/fish/config.fish", None), (".config/fish/functions/ll.fish", None)]);
        assert_eq!(p.skipped, [(".config/fish/fish_history".to_string(), "an app's state (cache, history, logs)".to_string())]);
        assert_eq!(p.keeps[2].secrets, ["GITHUB_TOKEN, line 1"]);
        // No source: lines: the YAML stays as it is.
        assert!(p.ops.is_empty() && p.after == text);
        let made = copy_in(&p).unwrap();
        assert_eq!(std::fs::read_to_string(base.join("home/.config/zed/settings.json")).unwrap(), "{ \"vim_mode\": true }\n");
        assert_eq!(made.len(), 4);
        // Again: there already, the same.
        let again = plan(&home, &generation, &file, &text, &rels[..1], &base.join("home")).unwrap();
        assert!(again.keeps[0].there);
        // Other text there: refused.
        write(&home.join(".config/zed/settings.json"), "{}\n");
        assert!(plan(&home, &generation, &file, &text, &rels[..1], &base.join("home")).unwrap_err().to_string().contains("with other text"));
        // nami's own, and the setup's own folder: refused.
        assert!(plan(&home, &generation, &file, &text, &[".config/nami".into()], &base.join("home")).is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn source_lines_move_into_home() {
        let home = tmp("move");
        let base = home.join(".config/nami");
        let file = base.join("user.nami.yaml");
        let text = "packages:\n  - jq\n  - zed-editor:\n      ~/.config/zed/settings.json:\n        source: ./files/zed/settings.json\nfiles:\n  ~/.vimrc:\n    source: ./files/vimrc\n  ~/.config/nvim:\n    source: ./dotfiles/nvim\n  ~/.inputrc: |\n    set editing-mode vi\n";
        write(&file, text);
        write(&base.join("files/zed/settings.json"), "{}\n");
        write(&base.join("files/vimrc"), "set number\n");
        write(&base.join("dotfiles/nvim/init.lua"), "-- mine\n");
        let (moves, after) = move_plan(&file, text).unwrap();
        let got: Vec<&str> = moves.iter().map(|m| m.rel.as_str()).collect();
        assert_eq!(got, [".vimrc", ".config/nvim", ".config/zed/settings.json"]);
        assert_eq!(after, "packages:\n  - jq\n  - zed-editor\nfiles:\n  ~/.inputrc: |\n    set editing-mode vi\n");
        do_moves(&moves).unwrap();
        assert_eq!(std::fs::read_to_string(base.join("home/.vimrc")).unwrap(), "set number\n");
        assert_eq!(std::fs::read_to_string(base.join("home/.config/nvim/init.lua")).unwrap(), "-- mine\n");
        assert_eq!(std::fs::read_to_string(base.join("home/.config/zed/settings.json")).unwrap(), "{}\n");
        assert!(!base.join("files").exists() && !base.join("dotfiles").exists(), "emptied folders go");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn adopting_a_file_nami_wrote_from_settings_in_a_group() {
        let home = tmp("adopt-group");
        let (generation, base) = (home.join("gen"), home.join(".config/nami"));
        let file = base.join("user.nami.yaml");
        // The earlier way: settings under the package, nami's link to the file it wrote.
        write(&generation.join(".config/zed/settings.json"), "{ \"vim_mode\": true }\n");
        std::fs::create_dir_all(home.join(".config/zed")).unwrap();
        std::os::unix::fs::symlink(generation.join(".config/zed/settings.json"), home.join(".config/zed/settings.json")).unwrap();
        let rels = [".config/zed/settings.json".to_string()];
        for (text, after) in [
            (
                "packages:\n  - nixpkgs:\n      - jq\n      - zed-editor:  # mine\n          settings:\n            vim_mode: true\n",
                "packages:\n  - nixpkgs:\n      - jq\n      - zed-editor  # mine\n",
            ),
            (
                "packages:\n  - nixpkgs:\n      - zed-editor:\n          settings:\n            vim_mode: true\n          version: '0.150'\n      - jq\n",
                "packages:\n  - nixpkgs:\n      - zed-editor:\n          version: '0.150'\n      - jq\n",
            ),
        ] {
            let p = plan(&home, &generation, &file, text, &rels, &base.join("home")).unwrap();
            assert_eq!(p.keeps[0].package.as_deref(), Some("zed-editor"));
            assert_eq!(p.after, after);
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn source_lines_in_a_group_move_into_home() {
        let home = tmp("move-group");
        let base = home.join(".config/nami");
        let file = base.join("user.nami.yaml");
        // fish has only what moves; zed-editor keeps its other setup.
        let text = "packages:\n  - cask:\n      - ghostty\n  - nixpkgs:\n      - ripgrep\n      # my shell\n      - fish:  # mine\n          ~/.config/fish/config.fish:\n            source: ./files/config.fish\n      - zed-editor:\n          ~/.config/zed/keymap.json:\n            source: ./files/keymap.json\n          version: '0.150'\n";
        write(&file, text);
        write(&base.join("files/config.fish"), "set -g fish_greeting\n");
        write(&base.join("files/keymap.json"), "[]\n");
        let (moves, after) = move_plan(&file, text).unwrap();
        let got: Vec<&str> = moves.iter().map(|m| m.rel.as_str()).collect();
        assert_eq!(got, [".config/fish/config.fish", ".config/zed/keymap.json"]);
        assert_eq!(moves[0].at, ["packages", "- nixpkgs", "- fish", "~/.config/fish/config.fish"]);
        assert_eq!(after, "packages:\n  - cask:\n      - ghostty\n  - nixpkgs:\n      - ripgrep\n      # my shell\n      - fish  # mine\n      - zed-editor:\n          version: '0.150'\n");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_dotfiles_repo_or_stow_folder() {
        let home = tmp("import");
        // A Stow folder: a package per program, each a piece of a home.
        let stow = home.join("dotfiles");
        write(&stow.join("README.md"), "mine\n");
        write(&stow.join("zsh/.zshrc"), "export EDITOR=nvim\n");
        write(&stow.join("nvim/.config/nvim/init.lua"), "-- mine\n");
        write(&stow.join("git/.gitconfig"), "[user]\n\tname = Ada\n");
        let (files, _) = folder_files(&stow).unwrap();
        let rels: Vec<&str> = files.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(rels, [".config/nvim/init.lua", ".gitconfig", ".zshrc"]);
        // Stow's links: a file's, and a folded folder's.
        std::os::unix::fs::symlink(stow.join("zsh/.zshrc"), home.join(".zshrc")).unwrap();
        std::fs::create_dir_all(home.join(".config")).unwrap();
        std::os::unix::fs::symlink(stow.join("nvim/.config/nvim"), home.join(".config/nvim")).unwrap();
        let to = home.join(".config/nami/home");
        let p = import_plan(&home, &stow, &to).unwrap();
        assert_eq!(p.old_links, [home.join(".config/nvim"), home.join(".zshrc")]);
        copy_in(&p).unwrap();
        assert!(home.join(".zshrc").symlink_metadata().is_err() && home.join(".config/nvim").symlink_metadata().is_err());
        assert_eq!(std::fs::read_to_string(to.join(".config/nvim/init.lua")).unwrap(), "-- mine\n");
        // A home's mirror.
        let mirror = home.join("mirror");
        write(&mirror.join(".tmux.conf"), "set -g mouse on\n");
        write(&mirror.join("install.sh"), "stow */\n");
        let (files, _) = folder_files(&mirror).unwrap();
        assert_eq!(files.iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>(), [".tmux.conf"]);
        // rcm's way: no dots.
        let rcm = home.join("rcm");
        write(&rcm.join("vimrc"), "set number\n");
        write(&rcm.join("config/kitty/kitty.conf"), "font_size 12\n");
        let (files, _) = folder_files(&rcm).unwrap();
        assert_eq!(files.iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>(), [".config/kitty/kitty.conf", ".vimrc"]);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_programs_file_is_kept_as_it_writes_one() {
        let home = tmp("auto");
        let base = home.join(".config/nami");
        let file = base.join("user.nami.yaml");
        write(&file, "packages:\n  - helix\n  - jq\n");
        write(&home.join(".config/helix/config.toml"), "theme = \"onedark\"\n");
        write(&home.join(".config/zed/settings.json"), "{}\n");
        let moved = auto_keep(&home, &file, &["helix".into(), "jq".into()], &base.join("home")).unwrap();
        assert_eq!(moved, [".config/helix/config.toml"]);
        assert_eq!(std::fs::read_to_string(base.join("home/.config/helix/config.toml")).unwrap(), "theme = \"onedark\"\n");
        assert!(home.join(".config/helix/config.toml").symlink_metadata().is_err(), "moved: the link takes its place");
        // Zed isn't in the setup: its file stays where it is.
        assert!(home.join(".config/zed/settings.json").is_file());
        // Kept already: nothing more.
        write(&home.join(".config/helix/config.toml"), "theme = \"x\"\n");
        assert!(auto_keep(&home, &file, &["helix".into()], &base.join("home")).unwrap().is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
