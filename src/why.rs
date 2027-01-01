//! `nami why <package|file|service>`: which line of which nami file puts it there, through the
//! package folders and sets that list it, and the change that added it: when, and by whom.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Serialize;

use crate::agents::By;
use crate::profile::{Manifest, Profiles};

/// Which files to look in.
pub struct Look {
    pub system: bool,
    pub user: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Line {
    pub file: String,
    pub line: usize,
    pub text: String,
    /// The `on` block it's in: `on macos`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// That block is for other computers than this one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Found {
    /// `package`, `service` or `file`.
    pub kind: &'static str,
    /// The line that names it; none when only history has it.
    #[serde(flatten)]
    pub at: Option<Line>,
    /// The lines that list the file it's in, nearest first: `- ./packages/dev` in user.nami.
    pub via: Vec<Line>,
    /// The change that added it, in the history of the profile the file is for.
    pub change: Option<ChangeAt>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ChangeAt {
    pub generation: u64,
    pub created: u64,
    /// `user` or `system`.
    pub history: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
}

/// What's asked about: a file (`~/.gitconfig`, `/etc/hosts`), else a package or a service.
fn is_file(what: &str) -> bool {
    what.starts_with("~/") || what.starts_with('/')
}

/// A name as nami reads it, without its version: `nodejs` for `nixpkgs:nodejs@22`.
fn plain(name: &str) -> &str {
    crate::index::split_version(crate::index::strip_nixpkgs(name)).0
}

fn names_it(entry: &str, what: &str) -> bool {
    let (e, w) = (plain(entry), plain(what));
    if e == w {
        return true;
    }
    // One of a repository's, by its import's address, the flake's, or its name alone.
    if crate::flake::imported(e).as_deref() == Some(w) || crate::flake::imported(w).as_deref() == Some(e) || crate::flake::name_in_repo(e) == Some(w) {
        return true;
    }
    // A package folder by its folder's name; `ghostty` for `cask:ghostty`.
    let folder = e.starts_with("./") || e.starts_with("../") || e.starts_with('/') || e.starts_with('~');
    if folder {
        return e.trim_end_matches('/').rsplit('/').next() == Some(w);
    }
    // (And bat for github:sharkdp/bat, by its repository's name; swiftformat for a Swift package's.)
    !w.contains(':') && (e.split_once(':').is_some_and(|(_, rest)| rest == w) || crate::releases::parse(e).is_some_and(|a| a.name() == w || a.repo == w) || crate::langs::parse(e).is_some_and(|s| s.short().eq_ignore_ascii_case(w)))
}

/// A line without its comment.
fn uncommented(line: &str) -> &str {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match (c, quote) {
            ('"' | '\'', None) => quote = Some(c),
            (q, Some(open)) if q == open => quote = None,
            ('#', None) if i == 0 || line[..i].ends_with(' ') => return line[..i].trim_end(),
            _ => {}
        }
    }
    line.trim_end()
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    s.strip_prefix('"').and_then(|r| r.strip_suffix('"')).or_else(|| s.strip_prefix('\'').and_then(|r| r.strip_suffix('\''))).unwrap_or(s)
}

/// A list item's name: `fish` for `- fish:`, `nodejs` for `- nodejs: 22`, `cask:ghostty`.
fn item_name(rest: &str) -> &str {
    let rest = rest.trim();
    let name = match rest.strip_suffix(':') {
        Some(n) => n,
        None => rest.split_once(": ").map_or(rest, |(n, _)| n),
    };
    unquote(name)
}

/// A key's name: `~/.gitconfig` for `~/.gitconfig: { source: ... }`.
fn key_name(line: &str) -> Option<&str> {
    let t = line.trim_start().trim_start_matches("- ");
    let key = t.strip_suffix(':').or_else(|| t.split_once(": ").map(|(k, _)| k))?;
    Some(unquote(key))
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Each `packages:` item of a file's text, as nami reads its name, with its line and its
/// text: grouped ones (`- cask:` with a list under it) with their source.
pub fn package_lines(text: &str) -> Vec<(String, usize, String)> {
    items_under(text, "packages", true)
}

/// Each item of the list (or key of the map) under `section:` at the top, or under a package
/// (a package.nami's own), with its line. `groups`: a source's list is its packages.
fn items_under(text: &str, section: &str, groups: bool) -> Vec<(String, usize, String)> {
    if crate::lang::is(text) {
        let lines: Vec<&str> = text.lines().collect();
        return crate::lang::places(text)
            .unwrap_or_default()
            .into_iter()
            .filter(|(p, _, _)| p.len() == 2 && p[0] == section)
            .map(|(p, line, _)| {
                let name = p[1].strip_prefix("- ").unwrap_or(&p[1]);
                // (A folder by its path: what it lists is looked in.)
                let name = if crate::build::Builder::is_recipe(name) { name } else { crate::config::entry_name(name) };
                (crate::index::strip_nixpkgs(name).to_string(), line, lines[line - 1].split(" //").next().unwrap_or_default().trim().to_string())
            })
            .collect();
    }
    let mut out = Vec::new();
    let mut inside = false;
    let mut first: Option<usize> = None;
    // A group: its line's indent, its source, its items' indent.
    let mut group: Option<(usize, String, Option<usize>)> = None;
    for (i, raw) in text.lines().enumerate() {
        let line = uncommented(raw);
        if line.trim().is_empty() {
            continue;
        }
        let d = indent(line);
        if d == 0 {
            inside = key_name(line) == Some(section) && !line.starts_with("- ");
            first = None;
            group = None;
            // `services: [a, b]` on one line.
            if inside && let Some((_, rest)) = line.split_once(": ") && rest.trim().starts_with('[') {
                for name in rest.trim().trim_start_matches('[').trim_end_matches(']').split(',') {
                    let name = unquote(name);
                    if !name.is_empty() {
                        out.push((name.to_string(), i + 1, line.trim().to_string()));
                    }
                }
            }
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((gd, _, _)) = &group
            && d <= *gd
        {
            group = None;
        }
        let item = line.trim_start().strip_prefix("- ");
        if let Some((_, source, items)) = group.as_mut() {
            if let Some(rest) = item {
                let at = *items.get_or_insert(d);
                if d == at {
                    out.push((format!("{source}:{}", item_name(rest)), i + 1, line.trim().to_string()));
                }
            }
            continue;
        }
        let at = *first.get_or_insert(d);
        if d != at {
            continue;
        }
        match item {
            Some(rest) => {
                let name = item_name(rest);
                if groups && rest.trim().ends_with(':') && crate::config::sources().contains(&name) {
                    group = Some((d, name.to_string(), None));
                    continue;
                }
                out.push((crate::index::strip_nixpkgs(name).to_string(), i + 1, line.trim().to_string()));
            }
            // A map's keys: `services:` with `syncthing:` under it.
            None => {
                if let Some(k) = key_name(line) {
                    out.push((k.to_string(), i + 1, line.trim().to_string()));
                }
            }
        }
    }
    out
}

/// The packages a file lists with `service: true` (or a service's setup) under them.
fn packages_with_a_service(text: &str) -> Vec<(String, usize, String)> {
    if crate::lang::is(text) {
        let with: Vec<usize> = crate::lang::places(text).unwrap_or_default().iter().filter(|(p, _, _)| p.len() == 3 && p[0] == "packages" && p[2] == "service").map(|(_, l, _)| *l).collect();
        let of = |line: usize| crate::lang::places(text).unwrap_or_default().into_iter().any(|(p, from, to)| p.len() == 2 && p[0] == "packages" && from == line && with.iter().any(|l| (from..=to).contains(l)));
        return package_lines(text).into_iter().filter(|(_, l, _)| of(*l)).collect();
    }
    let lines: Vec<&str> = text.lines().collect();
    package_lines(text)
        .into_iter()
        .filter(|(_, at, _)| {
            let d = indent(lines[at - 1]);
            lines[*at..].iter().map(|l| uncommented(l)).filter(|l| !l.trim().is_empty()).take_while(|l| indent(l) > d).any(|l| key_name(l) == Some("service"))
        })
        .collect()
}

/// The file a `packages:` path entry is: a package folder's package.nami, or a set's file.
fn listed_file(entry: &str, dir: &Path) -> Option<PathBuf> {
    let p = plain(entry);
    let local = p.starts_with("./") || p.starts_with("../") || p.starts_with('/');
    if !local {
        return None;
    }
    let path = dir.join(p);
    let file = if path.is_dir() { crate::oldnames::find_in(&path, crate::build::RECIPE_FILE) } else { crate::oldnames::find(&path) };
    file.is_file().then_some(file)
}

/// The lines of `file` (and of the files it lists, each once) that put `what` there. Each is
/// with the lines listing its file, nearest first.
pub fn lines_in(file: &Path, what: &str, shown: &dyn Fn(&Path) -> String) -> Vec<(&'static str, Line, Vec<Line>)> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    walk(file, what, shown, &mut Vec::new(), &mut seen, &mut out, 0);
    out
}

fn walk(file: &Path, what: &str, shown: &dyn Fn(&Path) -> String, via: &mut Vec<Line>, seen: &mut Vec<PathBuf>, out: &mut Vec<(&'static str, Line, Vec<Line>)>, depth: usize) {
    let canon = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    if depth > 8 || seen.contains(&canon) {
        return;
    }
    seen.push(canon);
    let Ok(text) = std::fs::read_to_string(file) else { return };
    let name = shown(file);
    let at = |line: usize, said: String| {
        let on = crate::lang::on_at(&text, line);
        Line { file: name.clone(), line, text: said, elsewhere: on.as_ref().is_some_and(|(_, holds)| !holds), on: on.map(|(on, _)| on) }
    };
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut nearest_first = via.clone();
    nearest_first.reverse();
    if is_file(what) {
        let rel = what.strip_prefix("~/");
        if crate::lang::is(&text) {
            let lines: Vec<&str> = text.lines().collect();
            let theirs = crate::lang::places_elsewhere(&text).into_iter().map(|(_, p, l)| (p, l));
            for (path, line) in crate::lang::places(&text).unwrap_or_default().into_iter().map(|(p, l, _)| (p, l)).chain(theirs) {
                let Some(k) = path.last().filter(|_| path.len() > 1) else { continue };
                if k == what || rel.is_some_and(|r| k == r || k.strip_prefix("~/") == Some(r)) {
                    out.push(("file", at(line, lines[line - 1].split(" //").next().unwrap_or_default().trim().to_string()), nearest_first.clone()));
                }
            }
        }
        for (i, l) in text.lines().enumerate().filter(|_| !crate::lang::is(&text)) {
            let l = uncommented(l);
            if let Some(k) = key_name(l)
                && (k == what || rel.is_some_and(|r| k == r || k.strip_prefix("~/") == Some(r)))
            {
                out.push(("file", at(i + 1, l.trim().to_string()), nearest_first.clone()));
            }
        }
    } else {
        let lines: Vec<&str> = text.lines().collect();
        // (What's for other computers is said too, and that it is.)
        for (_, p, line) in crate::lang::places_elsewhere(&text) {
            let [list, n] = p.as_slice() else { continue };
            let n = n.strip_prefix("- ").unwrap_or(n);
            let kind = match list.as_str() {
                "packages" if names_it(crate::index::strip_nixpkgs(crate::config::entry_name(n)), what) => "package",
                "services" if plain(n) == what || plain(n).strip_suffix(".service") == Some(what) => "service",
                _ => continue,
            };
            out.push((kind, at(line, lines[line - 1].split(" //").next().unwrap_or_default().trim().to_string()), nearest_first.clone()));
        }
        let packages = package_lines(&text);
        for (entry, line, t) in &packages {
            if names_it(entry, what) {
                out.push(("package", at(*line, t.clone()), nearest_first.clone()));
            }
        }
        let unit = |n: &str| n == what || n.strip_suffix(".service") == Some(what) || what.strip_suffix(".service") == Some(n);
        for (entry, line, t) in items_under(&text, "services", false).into_iter().chain(packages_with_a_service(&text)) {
            if unit(plain(&entry)) {
                out.push(("service", at(line, t), nearest_first.clone()));
            }
        }
    }
    // The package folders and sets it lists, theirs in turn.
    for (entry, line, t) in package_lines(&text) {
        if let Some(listed) = listed_file(&entry, dir) {
            via.push(at(line, t));
            walk(&listed, what, shown, via, seen, out, depth + 1);
            via.pop();
        }
    }
}

/// Whether a change has it in place.
fn has(m: &Manifest, what: &str, kind: &str) -> bool {
    match kind {
        "file" => match what.strip_prefix("~/") {
            Some(rel) => m.home.as_ref().is_some_and(|h| h.files.iter().any(|f| f == rel) || h.secret_files.iter().any(|f| f.rel == rel)),
            None => m.etc.as_ref().is_some_and(|e| e.files.iter().any(|f| f.path == what || format!("/etc/{}", f.path.trim_start_matches('/')) == what)),
        },
        "service" => m.services.as_ref().is_some_and(|s| s.units.iter().any(|u| u.name == what || u.service == what || u.name == format!("{what}.service"))),
        _ => m.packages.iter().any(|e| names_it(&e.attr, what)),
    }
}

/// The change that added it, as the history now goes: the oldest of the changes in use back
/// from the current one that all have it.
pub fn added_in(profiles: &Profiles, what: &str, kind: &str) -> Option<(u64, Manifest)> {
    let gens = profiles.generations().ok()?;
    let mut g = profiles.current_generation()?;
    let mut found = None;
    for _ in 0..gens.len() + 1 {
        let Ok(m) = profiles.manifest(g) else { break };
        if !has(&m, what, kind) {
            break;
        }
        let before = m.from.or_else(|| gens.iter().copied().filter(|x| *x < g).max());
        found = Some((g, m));
        match before {
            Some(b) if b != g => g = b,
            _ => break,
        }
    }
    found
}

/// A file as shown: by its path from the folder of the file looked in, else its own.
fn shown_from(top: &Path) -> impl Fn(&Path) -> String {
    let base = top.parent().and_then(|d| std::fs::canonicalize(d).ok());
    move |p: &Path| {
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        match &base {
            Some(b) if canon.starts_with(b) => canon.strip_prefix(b).unwrap_or(&canon).display().to_string(),
            _ => p.display().to_string(),
        }
    }
}

/// Everything `nami why` says of `what`, from `file` and the history of `profiles`.
pub fn answer(file: &Path, profiles: Option<&Profiles>, what: &str, history: &'static str) -> Vec<Found> {
    let shown = shown_from(file);
    let mut out: Vec<Found> = lines_in(file, what, &shown).into_iter().map(|(kind, at, via)| Found { kind, at: Some(at), via, change: None }).collect();
    // A file in home/ (or /etc's etc/) next to it: linked to the same path.
    if let Some(rel) = what.strip_prefix("~/").filter(|_| history == "user") {
        let (own, shared) = crate::dotfiles::home_dirs(file);
        for dir in [Some(own), shared].into_iter().flatten() {
            if dir.join(rel).symlink_metadata().is_ok() {
                out.push(Found { kind: "file", at: Some(Line { file: shown(&dir.join(rel)), line: 0, text: format!("{}/{rel}", crate::dotfiles::HOME), on: None, elsewhere: false }), via: Vec::new(), change: None });
            }
        }
    }
    if let Some(rel) = what.strip_prefix("/etc/").filter(|_| history == "system") {
        let dir = file.parent().unwrap_or(Path::new("/")).join(crate::dotfiles::ETC);
        if dir.join(rel).symlink_metadata().is_ok() {
            out.push(Found { kind: "file", at: Some(Line { file: shown(&dir.join(rel)), line: 0, text: format!("{}/{rel}", crate::dotfiles::ETC), on: None, elsewhere: false }), via: Vec::new(), change: None });
        }
    }
    let Some(profiles) = profiles else { return out };
    let kinds: Vec<&'static str> = if out.is_empty() {
        if is_file(what) { vec!["file"] } else { vec!["package", "service"] }
    } else {
        let mut k: Vec<&'static str> = out.iter().map(|f| f.kind).collect();
        k.dedup();
        k
    };
    for kind in kinds {
        let change = added_in(profiles, what, kind).map(|(generation, m)| ChangeAt { generation, created: m.created, history, by: m.by });
        let Some(change) = change else { continue };
        let mut any = false;
        for f in out.iter_mut().filter(|f| f.kind == kind && !f.at.as_ref().is_some_and(|a| a.elsewhere)) {
            f.change = Some(change.clone());
            any = true;
        }
        if !any {
            out.push(Found { kind, at: None, via: Vec::new(), change: Some(change) });
        }
    }
    out
}

fn said(f: &Found, now: u64) -> String {
    let p = crate::style::out();
    let mut s = String::new();
    if let Some(at) = &f.at {
        let place = if at.line == 0 { at.file.clone() } else { format!("{}:{}", at.file, at.line) };
        s += &format!("  {}  {}\n", p.bold(&place), at.text);
        if let Some(on) = &at.on {
            s += &format!("    {}\n", p.dim(&format!("in {on}{}", if at.elsewhere { ", which isn't for this computer" } else { "" })));
        }
        if at.line == 0 {
            s += &format!("    {}\n", p.dim("each file in home/ is linked to the same path"));
        }
    }
    for v in &f.via {
        s += &format!("    {} {}:{}  {}\n", p.dim("listed by"), v.file, v.line, v.text);
    }
    if let Some(c) = &f.change {
        let mut parts = vec![format!("added by change {}", c.generation), crate::tell::ago(c.created, now)];
        if let Some(by) = c.by.as_ref().map(By::words).filter(|w| !w.is_empty()) {
            parts.push(by);
        }
        s += &format!("  {}\n", p.dim(&parts.join(" · ")));
    }
    s
}

pub fn command(root: &Path, what: &str, look: Look, json: bool) -> Result<()> {
    let store = crate::store::Store::open_direct_readonly(root).ok();
    let mut found = Vec::new();
    let mut looked = Vec::new();
    if look.user && !crate::profile::is_root() {
        let file = crate::cmd::files::personal_config();
        let profiles = store.as_ref().and_then(|s| Profiles::personal(s).ok());
        if file.is_file() || profiles.is_some() {
            looked.push(file.display().to_string());
            found.extend(answer(&file, profiles.as_ref(), what, "user"));
        }
    }
    if look.system {
        let file = crate::cmd::files::system_config();
        let profiles = store.as_ref().map(Profiles::system);
        looked.push(file.display().to_string());
        found.extend(answer(&file, profiles.as_ref(), what, "system"));
    }
    if found.is_empty() {
        return Err(crate::errors::coded_hint(
            crate::errors::Code::NotFound,
            format!("{what}: no nami file puts it there, and no change added it (looked in {})", crate::tell::and_list(&looked)),
            if is_file(what) { "nami links the files of home/ and those under `files`; `nami home list` lists them.".to_string() } else { "`nami list` lists what's installed.".to_string() },
        ));
    }
    if json {
        println!("{}", serde_json::json!({ "what": what, "found": found }));
        return Ok(());
    }
    let now = crate::tell::now();
    let mut out = format!("{}\n", crate::style::out().bold(what));
    for f in &found {
        out += &said(f, now);
    }
    print!("{out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-why-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn shown(top: &Path) -> impl Fn(&Path) -> String {
        shown_from(top)
    }

    #[test]
    fn what_is_for_another_computer_is_said() {
        let d = tmp("on");
        let (here, there) = if crate::index::MAC { ("macos", "linux") } else { ("linux", "macos") };
        let f = d.join("user.nami");
        write(&f, &format!("from nixpkgs import {{\n\tjq\n\tfd\n}}\n\nuser ada {{\n\ton {here} {{\n\t\tpackages {{\n\t\t\tjq\n\t\t}}\n\t}}\n\ton {there} {{\n\t\tpackages {{\n\t\t\tfd\n\t\t}}\n\t}}\n}}\n"));
        for (name, line, on, elsewhere) in [("jq", 9, here, false), ("fd", 14, there, true)] {
            let l = lines_in(&f, name, &shown(&f));
            assert_eq!(l.len(), 1, "{l:?}");
            assert_eq!(l[0].1, Line { file: "user.nami".into(), line, text: name.into(), on: Some(format!("on {on}")), elsewhere });
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_package_by_its_line() {
        let d = tmp("plain");
        let f = d.join("user.nami");
        write(&f, "# mine\npackages:\n  - htop\n  - ripgrep  # for search\n  - nodejs: 22\n  - nixpkgs:jq\nenv:\n  RIPGREP_CONFIG_PATH: x\n");
        let l = lines_in(&f, "ripgrep", &shown(&f));
        assert_eq!(l, [("package", Line { file: "user.nami".into(), line: 4, text: "- ripgrep".into(), on: None, elsewhere: false }, vec![])]);
        assert_eq!(lines_in(&f, "nodejs", &shown(&f))[0].1.line, 5);
        assert_eq!(lines_in(&f, "nodejs@22", &shown(&f))[0].1.line, 5);
        assert_eq!(lines_in(&f, "jq", &shown(&f))[0].1.line, 6);
        assert!(lines_in(&f, "rip", &shown(&f)).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn grouped_sources() {
        let d = tmp("grouped");
        let f = d.join("user.nami");
        write(&f, "packages:\n  - cask:\n      - visual-studio-code\n      - ghostty\n  - nixpkgs:\n      - ripgrep\n      - fish:\n          login-shell: true\n  - npm:\n    - prettier\n  - jq\n");
        let line = |w: &str| lines_in(&f, w, &shown(&f)).into_iter().map(|(_, l, _)| (l.line, l.text)).collect::<Vec<_>>();
        assert_eq!(line("ghostty"), [(4, "- ghostty".to_string())]);
        assert_eq!(line("cask:ghostty"), [(4, "- ghostty".to_string())]);
        assert_eq!(line("ripgrep"), [(6, "- ripgrep".to_string())]);
        assert_eq!(line("fish"), [(7, "- fish:".to_string())]);
        assert_eq!(line("npm:prettier"), [(10, "- prettier".to_string())]);
        assert_eq!(line("jq"), [(11, "- jq".to_string())]);
        // A group's name is no package; a package's setup isn't one either.
        assert!(line("cask").is_empty() && line("login-shell").is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn nested_package_folders_say_who_lists_them() {
        let d = tmp("nested");
        let f = d.join("user.nami");
        write(&f, "packages:\n  - htop\n  - ./packages/dev\n  - ./work.nami\n");
        write(&d.join("packages/dev/package.nami"), "packages:\n  - ./../tools\n  - cargo\n");
        write(&d.join("packages/tools/package.nami"), "packages:\n  - nixpkgs:\n      - ripgrep\n");
        write(&d.join("work.nami"), "packages:\n  - ripgrep\n  - ./packages/dev\n");
        let l = lines_in(&f, "ripgrep", &shown(&f));
        assert_eq!(l.len(), 2, "{l:#?}");
        assert_eq!(l[0].1, Line { file: "packages/tools/package.nami".into(), line: 3, text: "- ripgrep".into(), on: None, elsewhere: false });
        assert_eq!(l[0].2, [
            Line { file: "packages/dev/package.nami".into(), line: 2, text: "- ./../tools".into(), on: None, elsewhere: false },
            Line { file: "user.nami".into(), line: 3, text: "- ./packages/dev".into(), on: None, elsewhere: false },
        ]);
        assert_eq!(l[1].1, Line { file: "work.nami".into(), line: 2, text: "- ripgrep".into(), on: None, elsewhere: false });
        assert_eq!(l[1].2, [Line { file: "user.nami".into(), line: 4, text: "- ./work.nami".into(), on: None, elsewhere: false }]);
        // A folder is the package of its name.
        let dev = lines_in(&f, "dev", &shown(&f));
        assert_eq!((dev[0].1.line, dev[0].1.file.as_str()), (3, "user.nami"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The same in nami's language: a folder by its import, a set by its path.
    #[test]
    fn nested_package_folders_in_the_language() {
        let d = tmp("nested-lang");
        let f = d.join("user.nami");
        write(&f, "from nixpkgs import htop\nfrom ./packages import dev\n\nuser ada {\n\tpackages {\n\t\thtop\n\t\tdev\n\t\t./work.nami\n\t}\n}\n");
        write(&d.join("packages/dev/package.nami"), "from nixpkgs import jq\nfrom .. import tools\n\npackage dev {\n\tpackages {\n\t\tjq\n\t\ttools\n\t}\n}\n");
        write(&d.join("packages/tools/package.nami"), "from nixpkgs import ripgrep\n\npackage tools {\n\tpackages {\n\t\tripgrep\n\t}\n}\n");
        write(&d.join("work.nami"), "from nixpkgs import ripgrep\n\nsetup work {\n\tpackages {\n\t\tripgrep\n\t}\n}\n");
        let found = |w: &str| lines_in(&f, w, &shown(&f)).into_iter().map(|(_, l, via)| (format!("{}:{} {}", l.file, l.line, l.text), via.into_iter().map(|v| format!("{}:{} {}", v.file, v.line, v.text)).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(found("jq"), [("packages/dev/package.nami:6 jq".to_string(), vec!["user.nami:7 dev".to_string()])]);
        assert_eq!(found("ripgrep"), [
            ("packages/tools/package.nami:5 ripgrep".to_string(), vec!["packages/dev/package.nami:7 tools".to_string(), "user.nami:7 dev".to_string()]),
            ("work.nami:5 ripgrep".to_string(), vec!["user.nami:8 ./work.nami".to_string()]),
        ]);
        assert_eq!(found("dev")[0].0, "user.nami:7 dev");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn services_and_files() {
        let d = tmp("services");
        let f = d.join("system.nami");
        write(&f, "packages:\n  - syncthing:\n      service: true\n  - docker\nservices:\n  - docker.socket\n  - caddy:\n      enable: false\nfiles:\n  /etc/motd: hello\n");
        let line = |w: &str| lines_in(&f, w, &shown(&f)).into_iter().map(|(k, l, _)| (k, l.line)).collect::<Vec<_>>();
        assert_eq!(line("docker.socket"), [("service", 6)]);
        assert_eq!(line("caddy"), [("service", 7)]);
        assert_eq!(line("caddy.service"), [("service", 7)]);
        assert_eq!(line("syncthing"), [("package", 2), ("service", 2)]);
        assert_eq!(line("/etc/motd"), [("file", 10)]);
        let u = d.join("user.nami");
        write(&u, "services: [syncthing]\npackages:\n  - zed-editor:\n      ~/.config/zed/settings.json: { source: ./files/zed.json }\n");
        let line = |w: &str| lines_in(&u, w, &shown(&u)).into_iter().map(|(k, l, _)| (k, l.line)).collect::<Vec<_>>();
        assert_eq!(line("syncthing"), [("service", 1)]);
        assert_eq!(line("~/.config/zed/settings.json"), [("file", 4)]);
        // home/ next to the file.
        write(&d.join("home/.gitconfig"), "[user]\n");
        let a = answer(&u, None, "~/.gitconfig", "user");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].at.as_ref().unwrap().text, "home/.gitconfig");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_change_that_added_it_and_who() {
        let d = tmp("history");
        let store_root = d.join("root");
        std::fs::create_dir_all(store_root.join("nix/var/nami/profiles")).unwrap();
        let store = crate::store::Store::open_direct_readonly(&store_root).unwrap();
        let profiles = Profiles::system(&store);
        let e = |a: &str| crate::profile::Entry { attr: a.into(), name: a.into(), paths: Vec::new() };
        let by = |agent: Option<&str>| Some(By { agent: agent.map(String::from), person: Some("ada".into()), session: agent.map(|_| "s-1".to_string()), why: None, deploy: None });
        let dir = store.var_dir().join("profiles");
        std::fs::create_dir_all(&dir).unwrap();
        for (g, packages, from, who) in [(1u64, vec!["htop"], None, by(None)), (2, vec!["htop", "ripgrep"], Some(1), by(Some("test"))), (3, vec!["htop", "ripgrep", "cask:ghostty"], Some(2), None)] {
            let m = Manifest { generation: g, created: 100 * g, packages: packages.into_iter().map(e).collect(), runtime: Vec::new(), caches: Vec::new(), graphics: false, home: None, services: None, etc: None, config: None, start: false, from, by: who };
            std::fs::write(dir.join(format!("default-{g}.json")), serde_json::to_vec(&m).unwrap()).unwrap();
            std::fs::create_dir_all(dir.join(format!("default-{g}"))).unwrap();
        }
        std::os::unix::fs::symlink("default-3", dir.join("default")).unwrap();
        let (g, m) = added_in(&profiles, "ripgrep", "package").unwrap();
        assert_eq!((g, m.by.unwrap().agent.as_deref()), (2, Some("test")));
        assert_eq!(added_in(&profiles, "htop", "package").unwrap().0, 1);
        // Older changes say nobody.
        assert_eq!(added_in(&profiles, "ghostty", "package").map(|(g, m)| (g, m.by)), Some((3, None)));
        assert!(added_in(&profiles, "gimp", "package").is_none());
        // From the file and the history together.
        let f = d.join("system.nami");
        write(&f, "packages:\n  - htop\n  - ripgrep\n");
        let a = answer(&f, Some(&profiles), "ripgrep", "system");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].change.as_ref().map(|c| (c.generation, c.created)), Some((2, 200)));
        let j = serde_json::to_value(&a[0]).unwrap();
        assert_eq!(j["file"], "system.nami");
        assert_eq!(j["line"], 3);
        assert_eq!(j["change"]["by"]["agent"], "test");
        assert_eq!(j["change"]["by"]["session"], "s-1");
        // Only history has it: said so.
        let only = answer(&f, Some(&profiles), "ghostty", "system");
        assert_eq!((only[0].at.is_none(), only[0].change.as_ref().map(|c| c.generation)), (true, Some(3)));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
