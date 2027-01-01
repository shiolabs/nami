//! `packages:` and `services:` as written, and the edits that add and remove a package.

use super::*;

/// `- firefox: 150` is `firefox@150`: the newest 150.x the catalog has had.
pub(crate) fn versioned_packages(value: &mut Value, name: &str) -> anyhow::Result<()> {
    versioned_list(value.get_mut("packages"), name)
}

/// [`versioned_packages`] for any list. Read with [`crate::yaml_text`], so a version is
/// the text written: 3.10, not 3.1.
pub(crate) fn versioned_list(list: Option<&mut Value>, name: &str) -> anyhow::Result<()> {
    let Some(items) = list.and_then(Value::as_sequence_mut) else { return Ok(()) };
    ungroup(items, name)?;
    let bad =|| anyhow::anyhow!("{name}: packages: each is a name, or `name version`");
    for item in items.iter_mut() {
        if let Value::String(s) = item {
            *s = crate::index::strip_nixpkgs(s).to_string();
            continue;
        }
        let Some(m) = item.as_mapping() else { continue };
        let (k, v) = m.iter().next().filter(|_| m.len() == 1).ok_or_else(bad)?;
        let pkg = crate::index::strip_nixpkgs(k.as_str().ok_or_else(bad)?);
        let version = match v {
            Value::String(s) => s.clone(),
            // Made by nami, not read from a file.
            Value::Number(n) => n.to_string(),
            _ => anyhow::bail!("{name}: packages: {pkg}: the version is a number like 150 or 3.12.4"),
        };
        *item = Value::String(format!("{pkg}@{version}"));
    }
    Ok(())
}

/// The sources a `packages:` entry can name with a prefix, each without its `:`.
pub fn sources() -> Vec<&'static str> {
    let mut out = vec!["nixpkgs", "cask", "formula", "appstore", "flathub", "aur", "github"];
    out.extend(["gitlab", "forgejo", "conda"]);
    out.extend(crate::langs::Lang::ALL.iter().map(|l| l.prefix().trim_end_matches(':')));
    out
}

/// The source an entry names with its prefix: `cask` for `cask:ghostty`.
pub fn source_of(entry: &str) -> Option<&'static str> {
    sources().into_iter().find(|s| entry.strip_prefix(s).is_some_and(|r| r.starts_with(':')))
}

/// A group of one source's packages, as written: `- cask:` with a list under it. A version or
/// setup under a name is that package's own (`- go: 1.22`, `- go:` with settings): only a list
/// makes a group.
pub fn group_of(item: &Value) -> Option<(&str, &Vec<Value>)> {
    let (k, v) = item.as_mapping().filter(|m| m.len() == 1)?.iter().next()?;
    Some((k.as_str()?, v.as_sequence()?))
}

/// The packages a group lists, each as its own entry: `- cask: [ghostty]` is `- cask:ghostty`,
/// and `- nodejs: 22` under `- nixpkgs:` is `- nixpkgs:nodejs: 22`.
pub fn ungroup(items: &mut Vec<Value>, name: &str) -> anyhow::Result<()> {
    if !items.iter().any(|i| group_of(i).is_some()) {
        return Ok(());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in std::mem::take(items) {
        let Some((source, list)) = group_of(&item) else {
            out.push(item);
            continue;
        };
        let all = sources();
        anyhow::ensure!(all.contains(&source), "{name}: packages: {source}: `[ ]` after a name is a group of one source's packages, and {source} isn't a source: {}", all.join(", "));
        for i in list {
            out.push(grouped_entry(source, i, name)?);
        }
    }
    *items = out;
    Ok(())
}

fn grouped_entry(source: &str, item: &Value, name: &str) -> anyhow::Result<Value> {
    let entry = |n: &str| -> anyhow::Result<Value> {
        let alone = n.split_once(':').map_or(n, |(_, r)| r).trim_start_matches(['.', '/', '~']);
        anyhow::ensure!(!n.is_empty() && source_of(n).is_none() && !n.starts_with(['.', '/', '~']), "{name}: packages: {source}: {n}: under `{source}` each is a name alone, like `{alone}`");
        Ok(Value::String(format!("{source}:{n}")))
    };
    match item {
        Value::Mapping(m) if m.len() == 1 => {
            let (k, v) = m.iter().next().unwrap();
            let k = crate::yaml_text::scalar_text(k).ok_or_else(|| anyhow::anyhow!("{name}: packages: {source}: each is a name"))?;
            anyhow::ensure!(!v.is_sequence(), "{name}: packages: {source}: {k}: a group is a list of names, not of groups");
            Ok(Value::Mapping(serde_yaml::Mapping::from_iter([(entry(&k)?, v.clone())])))
        }
        Value::Mapping(_) | Value::Sequence(_) | Value::Null => anyhow::bail!("{name}: packages: {source}: each is a name, `name version`, or a name and its setup in `{{ }}`"),
        scalar => entry(&crate::yaml_text::scalar_text(scalar).unwrap_or_default()),
    }
}

/// `packages:` as written: `- ripgrep`, `- firefox: 150`, or `- git:` with that package's
/// files, settings, `service:`, `login-shell:` and `version:` under it. Read into the list
/// nami works with, what's under each moving to the file's own keys.
pub fn package_map(v: &mut Value, name: &str) -> anyhow::Result<()> {
    let Some(m) = v.as_mapping_mut() else { return Ok(()) };
    anyhow::ensure!(!m.contains_key("recipes"), "{name}: `recipes` is gone: import your own packages (`from ./packages import foo`)");
    service_list(m, name)?;
    service_files(m, name)?;
    anyhow::ensure!(!m.contains_key("login-shell"), "{name}: `login-shell` goes under its package: `zsh {{ login-shell true }}`");
    anyhow::ensure!(!m.contains_key(crate::package_settings::KEY), "{name}: {}: isn't a key: a program's settings file goes under its package: `zed-editor {{ ~/.config/zed/settings.json {{ source ./files/zed/settings.json }} }}`", crate::package_settings::KEY);
    anyhow::ensure!(!m.contains_key("replace-in"), "{name}: `replace-in` isn't a key: what's replaced in one package goes under it: `firefox {{ replace {{ libpng ./libpng-fix }} }}`");
    let items = match m.get("packages") {
        None => return Ok(()),
        Some(Value::Sequence(p)) => {
            let mut p = p.clone();
            ungroup(&mut p, name)?;
            p
        }
        Some(Value::Null) => Vec::new(),
        Some(_) => anyhow::bail!("{name}: `packages` has a name to a line (`firefox 150` for a version, `git {{ ... }}` with its setup)"),
    };
    let mut list = Vec::new();
    let put = |m: &mut serde_yaml::Mapping, key: &str, k: Value, v: Value, pkg: &str| -> anyhow::Result<()> {
        let at = m.entry(key.into()).or_insert_with(|| Value::Mapping(Default::default()));
        let at = at.as_mapping_mut().ok_or_else(|| anyhow::anyhow!("{name}: {key}: should be a map"))?;
        let shown = crate::secrets::key_text(&k);
        anyhow::ensure!(!at.contains_key(&k), "{name}: {key}: {shown} is given twice (also under packages: {pkg})");
        at.insert(k, v);
        Ok(())
    };
    for item in items {
        let (k, v) = match item {
            Value::String(s) => {
                list.push(Value::from(crate::index::strip_nixpkgs(&s)));
                continue;
            }
            Value::Mapping(one) if one.len() == 1 => one.into_iter().next().unwrap(),
            Value::Mapping(two) if two.contains_key("with") => {
                let python = two.keys().filter_map(Value::as_str).find(|k| *k != "with").unwrap_or("python3").to_string();
                anyhow::bail!("{name}: packages: {python}: `with` goes under it, with its version: `{python} {{ version 3.13 with {{ ... }} }}`")
            }
            _ => anyhow::bail!("{name}: packages: each is a name, `name version`, or a name and its setup in `{{ }}`"),
        };
        // `nixpkgs:git` is `git`.
        let pkg = crate::index::strip_nixpkgs(k.as_str().ok_or_else(|| anyhow::anyhow!("{name}: packages: each is a name"))?).to_string();
        let version = match v {
            Value::Null => None,
            Value::Mapping(own) => {
                let mut version = None;
                let mut with = None;
                for (key, val) in own {
                    let key_s = key.as_str().ok_or_else(|| anyhow::anyhow!("{name}: packages: {pkg}: each key is a name or a path"))?.to_string();
                    match key_s.as_str() {
                        "version" => version = Some(val),
                        "with" => with = Some(val),
                        // A bundle's trusted key is read where a version goes: `bundle:…@3F2A …`.
                        "key" if crate::bundle_app::is_entry(&pkg) => version = Some(val),
                        "replace" => put(m, "replace-in", Value::from(pkg.as_str()), val, &pkg)?,
                        "service" | "services" => anyhow::bail!("{name}: packages: {pkg}: services go under `services` (`{pkg}`), not under the package"),
                        "login-shell" => {
                            anyhow::ensure!(val == Value::Bool(true), "{name}: packages: {pkg}: `login-shell true` (or leave it out)");
                            anyhow::ensure!(!m.contains_key("login-shell"), "{name}: login-shell: given twice (also under packages: {pkg})");
                            m.insert("login-shell".into(), Value::from(pkg.as_str()));
                        }
                        p if p.starts_with("~/") || p.starts_with('/') => put(m, "files", key, val, &pkg)?,
                        // A relocatable schema comes with its path: `schema:/path/`.
                        s if s.contains('.') && (!s.contains('/') || s.contains(":/")) => put(m, "settings", key, val, &pkg)?,
                        // The program's own settings, as its package file declares them (src/package_settings.rs).
                        word if word.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => {
                            let at = m.entry(crate::package_settings::KEY.into()).or_insert_with(|| Value::Mapping(Default::default()));
                            let at = at.as_mapping_mut().ok_or_else(|| anyhow::anyhow!("{name}: packages: {pkg}: {word}: a program's settings go under its package"))?;
                            let own = at.entry(Value::from(pkg.as_str())).or_insert_with(|| Value::Mapping(Default::default()));
                            if let Some(own) = own.as_mapping_mut() {
                                anyhow::ensure!(!own.contains_key(&key), "{name}: packages: {pkg}: {word}: given twice");
                                own.insert(key, val);
                            }
                        }
                        other => anyhow::bail!("{name}: packages: {pkg}: {other}: under a package go its files (~/... or /etc/...), its desktop settings (by schema, like org.gnome.TextEditor), `login-shell`, `version`, `replace` or a Python's `with`"),
                    }
                }
                if let Some(with) = with {
                    let names: Vec<String> = match with {
                        Value::Sequence(items) => items.iter().map(|i| i.as_str().map(String::from).ok_or_else(|| anyhow::anyhow!("{name}: packages: {pkg}: `with` has its packages' names: `with {{ numpy requests }}`, each on its line"))).collect::<anyhow::Result<_>>()?,
                        Value::String(one) => vec![one],
                        Value::Null => Vec::new(),
                        _ => anyhow::bail!("{name}: packages: {pkg}: `with` has its packages' names: `with {{ numpy requests }}`, each on its line"),
                    };
                    let version = match &version {
                        Some(Value::String(v)) => Some(v.clone()),
                        Some(Value::Number(n)) => Some(n.to_string()),
                        Some(_) => anyhow::bail!("{name}: packages: {pkg}: the version is a number like 3.13"),
                        None => None,
                    };
                    if let Some(entry) = crate::python_env::entry(name, &pkg, version.as_deref(), &names)? {
                        list.push(Value::String(entry));
                        continue;
                    }
                }
                version
            }
            other => Some(other),
        };
        list.push(match version {
            None => Value::from(pkg),
            Some(v) => Value::Mapping(serde_yaml::Mapping::from_iter([(Value::from(pkg), v)])),
        });
    }
    m.insert("packages".into(), Value::Sequence(list));
    Ok(())
}

/// `services:` as a list like `packages:`, read as name -> setup, `true` when there's none.
fn service_list(m: &mut serde_yaml::Mapping, name: &str) -> anyhow::Result<()> {
    let items = match m.get("services") {
        None => return Ok(()),
        Some(Value::Sequence(items)) => items.clone(),
        Some(Value::Null) => Vec::new(),
        Some(_) => anyhow::bail!("{name}: `services` has a name to a line (`backup {{ ... }}` with its setup)"),
    };
    let mut out = serde_yaml::Mapping::new();
    for item in items {
        let (k, v) = match item {
            Value::String(s) => (Value::String(s), Value::Bool(true)),
            Value::Mapping(one) if one.len() == 1 => {
                let (k, v) = one.into_iter().next().unwrap();
                match v {
                    Value::Null => (k, Value::Bool(true)),
                    Value::Mapping(setup) => (k, Value::Mapping(setup)),
                    other => anyhow::bail!("{name}: services: {}: its setup goes in `{{ }}` (`run`, `environment`, its files...), not {}", crate::secrets::key_text(&k), show_value(&other)),
                }
            }
            _ => anyhow::bail!("{name}: services: each is a name, or a name and its setup in `{{ }}`"),
        };
        let shown = crate::secrets::key_text(&k);
        anyhow::ensure!(k.is_string(), "{name}: services: each is a name");
        anyhow::ensure!(!out.contains_key(&k), "{name}: services: {shown} is given twice");
        anyhow::ensure!(v.get("restart-on").is_none(), "{name}: services: {shown}: its own files go under it, and restart it (no `restart-on`)");
        out.insert(k, v);
    }
    m.insert("services".into(), Value::Mapping(out));
    Ok(())
}

/// A service's own files go to `files:`, and it restarts when nami changes one. An entry
/// with nothing else is on.
fn service_files(m: &mut serde_yaml::Mapping, name: &str) -> anyhow::Result<()> {
    let Some(Value::Mapping(services)) = m.get_mut("services") else { return Ok(()) };
    let mut moved = Vec::new();
    for (svc, entry) in services.iter_mut() {
        let Value::Mapping(e) = entry else { continue };
        let paths: Vec<Value> = e.keys().filter(|k| k.as_str().is_some_and(|p| p.starts_with('/') || p.starts_with("~/"))).cloned().collect();
        if paths.is_empty() {
            continue;
        }
        let svc_name = svc.as_str().unwrap_or_default().to_string();
        let mut restart = Vec::new();
        for p in paths {
            let content = e.remove(&p).unwrap();
            if p.as_str().is_some_and(|p| p.starts_with('/')) {
                restart.push(p.clone());
            }
            moved.push((svc_name.clone(), p, content));
        }
        if !restart.is_empty() {
            let at = e.entry("restart-on".into()).or_insert_with(|| Value::Sequence(Vec::new()));
            let list = at.as_sequence_mut().ok_or_else(|| anyhow::anyhow!("{name}: services: {svc_name}: restart-on: a list of paths"))?;
            for p in restart {
                if !list.contains(&p) {
                    list.push(p);
                }
            }
        }
    }
    if moved.is_empty() {
        return Ok(());
    }
    let files = m.entry("files".into()).or_insert_with(|| Value::Mapping(Default::default()));
    let files = files.as_mapping_mut().ok_or_else(|| anyhow::anyhow!("{name}: files: should be a map"))?;
    for (svc, path, content) in moved {
        let shown = crate::secrets::key_text(&path);
        anyhow::ensure!(!files.contains_key(&path), "{name}: files: {shown} is given twice (also under services: {svc})");
        files.insert(path, content);
    }
    Ok(())
}

/// The edit that adds `name` as `- firefox: 150`, in place of another version of it.
/// Written as given: `nixpkgs:ripgrep` stays so, and is the same package as `ripgrep`.
pub fn add_package(text: &str, name: &str) -> anyhow::Result<Vec<crate::config_edit::Op>> {
    use crate::config_edit::Op;
    let said = if crate::lang::is(text) { crate::new::from_nixpkgs(name) } else { name.to_string() };
    let given = said.as_str();
    let name = crate::index::strip_nixpkgs(given);
    let split = |n: &str| version_said(text, n);
    let (plain, version) = split(name);
    let plain = plain.as_str();
    let version = version.as_deref();
    let mut removes = Vec::new();
    let mut at = None;
    for (have, written, path) in listed_at(text) {
        if split(&have).0 != plain {
            continue;
        }
        if have == name {
            return Ok(Vec::new());
        }
        anyhow::ensure!(!written.as_mapping().and_then(|m| m.values().next()).is_some_and(Value::is_mapping), "{plain} has its own setup in the file: change its version: there");
        at.get_or_insert(path.clone());
        removes.push(Op::Remove { path, value: written });
    }
    // In place of the version it replaces, else in its source's group when the file has one.
    let at = at.or_else(|| group_path(text, given)).unwrap_or_else(|| vec!["packages".into()]);
    let in_group = at.last().is_some_and(|s| s.starts_with("- "));
    let written = match version {
        Some(v) => given.strip_suffix(v).and_then(|g| g.strip_suffix('@')).unwrap_or(plain),
        None => given,
    };
    let written = match source_of(written) {
        Some(_) if in_group => written.split_once(':').map_or(written, |(_, r)| r),
        _ => written,
    };
    let item = match version {
        None => Value::from(written),
        Some(v) => {
            let ver = serde_yaml::from_str::<Value>(v).ok().filter(|n| n.is_number() && n.as_f64().map(|f| f.to_string()) == Some(v.to_string())).unwrap_or_else(|| v.into());
            Value::Mapping(serde_yaml::Mapping::from_iter([(Value::from(written), ver)]))
        }
    };
    let add = Op::Add { path: at, value: item };
    // In a group the new one goes in first, so the group isn't left empty in between.
    Ok(if in_group { std::iter::once(add).chain(removes).collect() } else { removes.into_iter().chain([add]).collect() })
}

/// An entry's name and version: in nami's language one from npm and the like has it after the
/// name too, so another version takes the place of the one there.
fn version_said(text: &str, name: &str) -> (String, Option<String>) {
    let (n, v) = match crate::index::split_version(name) {
        (n, None) if n.contains(':') && crate::lang::is(text) => crate::lang::versioned(n).map_or((n, None), |(n, v)| (n, Some(v))),
        other => other,
    };
    (n.to_string(), v.map(String::from))
}

/// The group `- cask:` (in the file's own `packages:`) an entry with that prefix goes in.
fn group_path(text: &str, entry: &str) -> Option<Vec<String>> {
    let source = source_of(entry)?;
    let value: Value = crate::yaml_text::from_str(text).ok()?;
    let found = value.get("packages")?.as_sequence()?.iter().any(|i| group_of(i).is_some_and(|(s, _)| s == source));
    found.then(|| vec!["packages".into(), format!("- {source}")])
}

/// The edits that take package `name`, at any version, out of a file with what's under it.
pub fn remove_package(text: &str, name: &str) -> Vec<crate::config_edit::Op> {
    let name = crate::index::strip_nixpkgs(name);
    let plain = version_said(text, name).0;
    listed_at(text)
        .into_iter()
        .filter(|(have, _, _)| have == name || version_said(text, have).0 == plain)
        .map(|(_, written, path)| crate::config_edit::Op::Remove { path, value: written })
        .collect()
}

/// The folder a `packages:` entry is built from: a path, or a bare name with a folder of
/// its name in the nearest packages/, as [`resolve_names`] reads it.
fn package_folder(entry: &str, base: &Path) -> Option<PathBuf> {
    let dir = if crate::build::Builder::is_recipe(entry) {
        base.join(entry)
    } else if is_bare_name(entry) {
        packages_dir(base)?.join(entry)
    } else {
        return None;
    };
    crate::oldnames::is_file(&dir.join("package.nami")).then(|| dir.canonicalize().ok()).flatten()
}

/// Whether entry `have` is `name`: same name and version, or the same package folder by
/// path or name (`nami install nami-gui` where `./packages/nami-gui` is listed).
pub fn same_package(have: &str, name: &str, base: &Path) -> bool {
    let (have, name) = (crate::index::strip_nixpkgs(have), crate::index::strip_nixpkgs(name));
    let either = |a: &str, b: &str| crate::flake::imported(a).as_deref() == Some(b);
    have == name || either(have, name) || either(name, have) || package_folder(have, base).is_some_and(|f| package_folder(name, base).is_some_and(|g| f == g))
}

/// [`remove_package`] by name or path: `nami remove nami-gui` takes out `./packages/nami-gui`.
pub fn remove_package_in(text: &str, name: &str, base: &Path) -> Vec<crate::config_edit::Op> {
    let name = crate::index::strip_nixpkgs(name);
    let plain = version_said(text, name).0;
    let listed = listed_at(text);
    let by_name = |have: &str| version_said(text, have).0 == plain || same_package(have, name, base);
    // (orca alone is a repository's orca where no other package has the name.)
    let any = listed.iter().any(|(have, _, _)| by_name(have));
    listed
        .into_iter()
        .filter(|(have, _, _)| if any { by_name(have) } else { crate::flake::name_in_repo(have) == Some(name) })
        .map(|(_, written, path)| crate::config_edit::Op::Remove { path, value: written })
        .collect()
}

/// A file's own `packages:` entries: as nami reads each, and as written, to edit it.
pub fn listed_packages(text: &str) -> Vec<(String, Value)> {
    listed_at(text).into_iter().map(|(n, w, _)| (n, w)).collect()
}

/// [`listed_packages`], each with the list it's in: `packages`, a group there (`packages`,
/// `- cask`).
pub fn listed_at(text: &str) -> Vec<(String, Value, Vec<String>)> {
    let value: Value = crate::yaml_text::from_str(text).unwrap_or_default();
    listed_in(&value).into_iter().map(|(n, w, at)| (n, w.clone(), at)).collect()
}

/// [`listed_at`] for a file read already.
pub fn listed_in(value: &Value) -> Vec<(String, &Value, Vec<String>)> {
    let at = vec!["packages".to_string()];
    let mut out = Vec::new();
    for item in value.get("packages").and_then(Value::as_sequence).into_iter().flatten() {
        match group_of(item).filter(|(s, _)| sources().contains(s)) {
            Some((source, items)) => {
                let group = [at.clone(), vec![format!("- {source}")]].concat();
                for i in items {
                    if let Some(n) = grouped_entry(source, i, "").ok().as_ref().and_then(read_name) {
                        out.push((n, i, group.clone()));
                    }
                }
            }
            None => {
                if let Some(n) = read_name(item) {
                    out.push((n, item, at.clone()));
                }
            }
        }
    }
    out
}

/// A package written with its setup under it: `- fish:` with `login-shell: true` under it,
/// in `packages:` or in a group there (`- nixpkgs:` listing it).
pub struct Setup<'a> {
    /// As written: `fish`.
    pub key: String,
    /// The list it's in, as [`crate::config_edit`]'s paths go: `packages`, `- nixpkgs`.
    pub list: Vec<String>,
    pub setup: &'a serde_yaml::Mapping,
}

impl Setup<'_> {
    /// Its own path: `packages`, `- nixpkgs`, `- fish`.
    pub fn path(&self) -> Vec<String> {
        [self.list.clone(), vec![format!("- {}", self.key)]].concat()
    }

    /// The item as written, `{ fish: { login-shell: true } }`, to edit its list with.
    pub fn item(&self) -> Value {
        Value::Mapping(serde_yaml::Mapping::from_iter([(Value::from(self.key.as_str()), Value::Mapping(self.setup.clone()))]))
    }
}

/// Each package of a file (read already) that has its setup under it, grouped or not.
pub fn setups(value: &Value) -> Vec<Setup<'_>> {
    listed_in(value)
        .into_iter()
        .filter_map(|(_, written, list)| {
            let (k, v) = written.as_mapping().filter(|m| m.len() == 1)?.iter().next()?;
            Some(Setup { key: crate::yaml_text::scalar_text(k)?, list, setup: v.as_mapping()? })
        })
        .collect()
}

/// An entry's name as nami reads it: `firefox@150` for `- firefox: 150`.
fn read_name(item: &Value) -> Option<String> {
    let plain = match item {
        Value::Mapping(m) if m.len() == 1 => {
            let (k, v) = m.iter().next()?;
            match v {
                Value::Mapping(own) => match own.get("version") {
                    Some(ver) => Value::Mapping(serde_yaml::Mapping::from_iter([(k.clone(), ver.clone())])),
                    None => k.clone(),
                },
                Value::Null => k.clone(),
                _ => item.clone(),
            }
        }
        _ => item.clone(),
    };
    let mut list = Value::Sequence(vec![plain]);
    versioned_list(Some(&mut list), "").ok()?;
    Some(list.as_sequence()?.first()?.as_str()?.to_string())
}

