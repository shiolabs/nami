//! A file merged with what it includes, and the flat view's keys.

use super::*;

/// [`load_with_layers`]'s value as `nami show` prints it, and the file with its own
/// sets before nami's package files.
pub(super) fn load_whole(text: &str, name: &str, base: &Path) -> anyhow::Result<(Value, Value, Vec<crate::layers::Used>)> {
    // A computer's own file says its name: what it lists is read for that one too.
    again_if_kept(|| match crate::lang::names_its_computer(text) {
        Some(f) => f.within(|| load_all(text, name, base)),
        None => load_all(text, name, base),
    })
}

/// `read`, again when it failed as a repo it had moved is to stay where it was
/// ([`crate::layers::kept`]): then for all that's from it.
pub(crate) fn again_if_kept<T>(read: impl Fn() -> anyhow::Result<T>) -> anyhow::Result<T> {
    loop {
        let kept = crate::layers::kept();
        let got = read();
        if got.is_ok() || crate::layers::kept() == kept {
            return got;
        }
    }
}

fn load_all(text: &str, name: &str, base: &Path) -> anyhow::Result<(Value, Value, Vec<crate::layers::Used>)> {
    let base = if base.as_os_str().is_empty() { Path::new(".") } else { base };
    let mut layers = crate::layers::Session::new(base);
    if crate::layers::mode() == crate::layers::Mode::Update {
        layers.elsewhere = elsewhere(text, name, base, false).layers;
    }
    let mark = crate::flat::mark();
    SET_ASIDE.with(|o| o.borrow_mut().clear());
    super::provides::set_aside(&[]);
    let mut value = load_in(text, name, &top_source(name, base), base, 0, &mut layers, None, Kind::Nami, None);
    // The desktop, login screen and kernel it picks: brought when nothing lists them, then the
    // others left out for them.
    let picked: Vec<(&str, Vec<String>)> = PICKED.with(|p| p.borrow().iter().map(|(k, v)| (*k, v.clone())).collect());
    // (Two kernels side by side are a clash until the one picked is known: read without one's others first.)
    if value.as_ref().map_or_else(|_| !picked.is_empty(), |(_, mine)| !picked.is_empty() && Scope::of(name, mine) == Scope::System) {
        let mut again = |value: &mut anyhow::Result<(Value, Value)>, out: &[String]| {
            crate::flat::forget(mark);
            FOLDERS.with(|f| f.borrow_mut().retain(|n, _| !out.contains(n)));
            *value = load_in(text, name, &top_source(name, base), base, 0, &mut layers, None, Kind::Nami, None);
        };
        let bring: Vec<String> = picked.iter().flat_map(|(part, names)| super::provides::to_bring(part, names, base)).collect();
        if !bring.is_empty() {
            BROUGHT.with(|b| *b.borrow_mut() = bring);
            again(&mut value, &[]);
        }
        let others: Vec<String> = picked.iter().flat_map(|(part, names)| super::provides::others(part, names)).collect();
        if !others.is_empty() {
            NOT_PICKED.with(|o| *o.borrow_mut() = others.iter().cloned().collect());
            SET_ASIDE.with(|o| *o.borrow_mut() = others.iter().cloned().collect());
            super::provides::set_aside(&others);
            again(&mut value, &others);
        }
    }
    // A package's `without:` leaves a whole package out too, once it's known: all but one the file
    // itself lists, which wants it.
    if let Ok((v, mine)) = value.as_ref().map(|(v, m)| (v, m)) {
        if Scope::of(name, mine) == Scope::System {
            let own: Vec<String> = names_in(mine, "packages").iter().map(|p| entry_name(p).to_string()).collect();
            let theirs: std::collections::BTreeSet<String> = names_in(v, "without").into_iter().filter(|w| is_package_file(w) && !own.contains(w)).collect();
            if !theirs.is_empty() {
                crate::flat::forget(mark);
                FOLDERS.with(|f| f.borrow_mut().retain(|n, _| !theirs.contains(n)));
                THEIR_WITHOUT.with(|t| *t.borrow_mut() = theirs);
                value = load_in(text, name, &top_source(name, base), base, 0, &mut layers, None, Kind::Nami, None);
            }
        }
    }
    // Once it's known which login screens are used, load again without the others.
    let unused = value.as_ref().ok().filter(|(_, mine)| Scope::of(name, mine) == Scope::System).map(|(v, mine)| unused_login_screens(v, mine)).unwrap_or_default();
    if !unused.is_empty() {
        crate::flat::forget(mark);
        FOLDERS.with(|f| f.borrow_mut().retain(|n, _| !unused.contains(n)));
        UNUSED.with(|u| *u.borrow_mut() = unused.into_iter().collect());
        value = load_in(text, name, &top_source(name, base), base, 0, &mut layers, None, Kind::Nami, None);
        UNUSED.with(|u| u.borrow_mut().clear());
        LISTED_UNUSED.with(|l| l.borrow_mut().clear());
    }
    // `- niri` alone was a whole small desktop until 0.40: it still is, for a computer that has no other
    // (and whose packages/ folder has the niri of now, not that one).
    let only_niri = |v: &Value, mine: &Value| Scope::of(name, mine) == Scope::System && names_in(mine, "packages").iter().any(|p| entry_name(p) == "niri") && names_in(v, "desktop").is_empty() && super::provides::providers("desktop").is_empty() && !super::read::folder_is_whole("niri");
    if crate::new::is_package("niri-desktop") && value.as_ref().is_ok_and(|(v, mine)| only_niri(v, mine)) {
        crate::flat::forget(mark);
        BROUGHT.with(|b| b.borrow_mut().push("niri-desktop".into()));
        value = load_in(text, name, &top_source(name, base), base, 0, &mut layers, None, Kind::Nami, None);
    }
    if value.is_ok() {
        for (part, names) in picked.iter().filter(|(part, _)| *part != "desktop") {
            if let Some(e) = super::provides::none_such(part, names) {
                value = Err(crate::errors::coded(crate::errors::Code::InvalidFile, format!("{name}: {e}")));
            }
        }
    }
    BROUGHT.with(|b| b.borrow_mut().clear());
    NOT_PICKED.with(|o| o.borrow_mut().clear());
    LISTED_UNUSED.with(|l| l.borrow_mut().clear());
    THEIR_WITHOUT.with(|t| t.borrow_mut().clear());
    let used = layers.finish();
    let (value, mine) = value?;
    let value = crate::wifi::expand(value, name)?;
    let mut mine = crate::wifi::expand(mine, name)?;
    let mut value = value;
    // A program's settings under its package, as the files they are.
    let imports = super::read::says_where_from(text, name, base);
    crate::package_settings::expand(&mut value, name, base, imports)?;
    crate::package_settings::expand(&mut mine, name, base, imports)?;
    // home/'s files of a program that isn't installed: linked once it is.
    let person = Scope::of(name, &mine) == Scope::User;
    let waiting = if person {
        let waiting = crate::dotfiles::leave_out_uninstalled(&mut value, base);
        crate::dotfiles::leave_out_uninstalled(&mut mine, base);
        waiting
    } else {
        Vec::new()
    };
    crate::dotfiles::set_waiting(waiting);
    // `{program.gopls}` in the files nami writes: the program's path in the profile.
    crate::home::program_paths(&mut value, person);
    crate::home::program_paths(&mut mine, person);
    let order: Vec<Value> = mine.as_mapping().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    let mut value = complete(value, name, &mine)?;
    if let Some(m) = value.as_mapping_mut() {
        let mut out = serde_yaml::Mapping::new();
        for k in order.iter().chain(m.keys().cloned().collect::<Vec<_>>().iter()) {
            if let Some(v) = m.get(k).filter(|_| !out.contains_key(k)) {
                out.insert(k.clone(), v.clone());
            }
        }
        *m = out;
    }
    Ok((value, mine, used))
}

/// The merged computer back in the keys files are written with, for the flat view. What
/// packages bring on nami's side is nobody's line, so it's left out.
pub(super) fn written_keys(merged: Value, sources: &[crate::flat::Source]) -> Value {
    let Value::Mapping(m) = merged else { return merged };
    let written = |path: &[&str]| -> Vec<Value> {
        let mut out = Vec::new();
        for s in sources.iter().map(|s| &s.own) {
            let v = path.iter().try_fold(s, |v, k| v.get(*k));
            for x in v.and_then(Value::as_sequence).into_iter().flatten() {
                if !out.contains(x) {
                    out.push(x.clone());
                }
            }
        }
        out
    };
    let mut out = serde_yaml::Mapping::new();
    let under = |out: &mut serde_yaml::Mapping, key: &str, k: Value, v: Value| {
        let e = out.entry(key.into()).or_insert_with(|| Value::Mapping(Default::default()));
        if let Some(e) = e.as_mapping_mut() {
            e.insert(k, v);
        }
    };
    let build_tools = m.get("build-tools").cloned();
    for (k, v) in m {
        match k.as_str().unwrap_or_default() {
            "checks" | "build-tools" | "distribution" | "desktop-roles" => {}
            "environment" => {
                out.insert("env".into(), v);
            }
            "desktop" => {
                let mine = written(&["desktop"]);
                let kept: Vec<Value> = v.as_sequence().into_iter().flatten().filter(|d| mine.contains(d)).cloned().collect();
                if !kept.is_empty() {
                    out.insert(k, Value::Sequence(kept));
                }
            }
            "mask" | "without" => {
                let e = out.entry("without".into()).or_insert_with(|| Value::Sequence(Vec::new()));
                if let Some(e) = e.as_sequence_mut() {
                    e.extend(v.as_sequence().into_iter().flatten().cloned());
                }
            }
            "login" => under(&mut out, "login", "all".into(), v),
            "login-services" => {
                for (p, rules) in v.as_mapping().cloned().unwrap_or_default() {
                    under(&mut out, "login", p, rules);
                }
            }
            "wrappers" => {
                let paths = v.as_sequence().into_iter().flatten().filter_map(Value::as_str).map(|w| Value::from(super::read::wrapper_owner(w.strip_prefix("4755 ").unwrap_or(w)).1)).collect();
                out.insert("setuid".into(), Value::Sequence(paths));
            }
            "early-boot" => under(&mut out, "boot", "microcode".into(), v),
            "kernel" | "initrd-programs" | "initrd-modules" | "kernel-options" => under(&mut out, "boot", k, v),
            "firmware" | "graphics" | "graphics-32bit" | "kernel-modules" => under(&mut out, "drivers", k, v),
            "units" => {
                for (unit, text) in v.as_mapping().cloned().unwrap_or_default() {
                    let unit = unit.as_str().unwrap_or_default();
                    let path = match unit.strip_prefix("user/") {
                        Some(u) => format!("/etc/systemd/user/{u}"),
                        None => format!("/etc/systemd/system/{unit}"),
                    };
                    under(&mut out, "files", path.into(), text);
                }
            }
            "build" => {
                for (path, script) in v.as_mapping().cloned().unwrap_or_default() {
                    let p = path.as_str().unwrap_or_default().to_string();
                    let tools: Vec<Value> = written(&["files", &p, "tools"]).into_iter().filter(|t| build_tools.as_ref().and_then(Value::as_sequence).is_some_and(|b| b.contains(t))).collect();
                    let mut file = serde_yaml::Mapping::new();
                    file.insert("script".into(), script);
                    if !tools.is_empty() {
                        file.insert("tools".into(), Value::Sequence(tools));
                    }
                    under(&mut out, "files", path, Value::Mapping(file));
                }
            }
            _ => match (out.get_mut(&k).and_then(Value::as_mapping_mut), v) {
                (Some(e), Value::Mapping(more)) => e.extend(more),
                (_, v) => {
                    out.insert(k, v);
                }
            },
        }
    }
    if let Some(Value::Mapping(only)) = out.remove("replace-in") {
        let list = out.entry("packages".into()).or_insert_with(|| Value::Sequence(Vec::new()));
        if let Some(list) = list.as_sequence_mut() {
            for (pkg, m) in only {
                let own = Value::Mapping(serde_yaml::Mapping::from_iter([("replace".into(), m)]));
                let item = Value::Mapping(serde_yaml::Mapping::from_iter([(pkg.clone(), own)]));
                match list.iter_mut().find(|i| **i == pkg) {
                    Some(at) => *at = item,
                    None => list.push(item),
                }
            }
        }
    }
    Value::Mapping(out)
}

pub(super) fn top_source(name: &str, base: &Path) -> String {
    let file = Path::new(name).file_name().map_or_else(|| name.into(), |f| f.to_os_string());
    absolute(base).join(file).display().to_string()
}

/// A file in a repo's layer: `github:alice/os/gaming.nami at 1a2b3c4d5e6f`.
fn repo_source(layers: &crate::layers::Session, root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file).display();
    match layers.used.iter().rev().find(|u| u.root == root) {
        Some(u) => format!("{}/{rel} at {}", u.key, &u.pin.rev[..u.pin.rev.len().min(12)]),
        None => file.display().to_string(),
    }
}

/// Recipe paths like `./tools/lint`, rewritten by `at`: an included file's recipes stay its own.
fn local_paths(value: &mut Value, at: &dyn Fn(&str) -> String) {
    let local = |p: &str| p.starts_with("./") || p.starts_with("../");
    let at = |p: &str| Value::String(at(p));
    for item in value.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
        if let Some(p) = item.as_str().filter(|p| local(p)) {
            *item = at(p);
        }
    }
    let fix = |m: &mut Value| {
        for v in m.as_mapping_mut().into_iter().flat_map(|m| m.values_mut()) {
            if let Some(p) = v.as_str().filter(|p| local(p)) {
                *v = at(p);
            }
        }
    };
    if let Some(r) = value.get_mut("replace") {
        fix(r);
    }
    for r in value.get_mut("replace-in").and_then(Value::as_mapping_mut).into_iter().flat_map(|m| m.values_mut()) {
        fix(r);
    }
    if let Some(m) = value.get_mut("services").and_then(Value::as_mapping_mut) {
        *m = std::mem::take(m).into_iter().map(|(k, v)| match k.as_str().filter(|k| local(k) && crate::up::is_file(k)) {
            Some(k) => (at(k), v),
            None => (k, v),
        }).collect();
    }
}

/// `source: ./x` anywhere in it, rewritten by `at`. `inside`: a folder from a repo, whose
/// sources stay in it (and the repo it's in): never an absolute path, `~`, or a way out with
/// `..` or a link.
fn local_sources(value: &mut Value, at: &dyn Fn(&str) -> String, inside: Option<(&Path, &Path)>, name: &str) -> anyhow::Result<()> {
    match value {
        Value::Mapping(m) => {
            for (k, v) in m.iter_mut() {
                match v {
                    Value::String(s) if k.as_str() == Some("source") => {
                        if let Some((dir, repo)) = inside {
                            *s = confined_source(s, at, dir, repo).map_err(|why| anyhow::anyhow!("{name}: source: {s}: {why}"))?;
                        } else if !s.starts_with('/') && !s.starts_with('~') {
                            *s = at(s);
                        }
                    }
                    _ => local_sources(v, at, inside, name)?,
                }
            }
        }
        Value::Sequence(l) => l.iter_mut().try_for_each(|v| local_sources(v, at, inside, name))?,
        Value::Tagged(t) => local_sources(&mut t.value, at, inside, name)?,
        _ => {}
    }
    Ok(())
}

/// A source in a folder from a repo, as a full path in it; Err says why it isn't one.
fn confined_source(s: &str, at: &dyn Fn(&str) -> String, dir: &Path, repo: &Path) -> Result<String, String> {
    const OWN: &str = "a package from a repo takes its files from its own folder";
    if s.starts_with('/') || s.starts_with('~') || s.split('/').any(|c| c == "..") {
        return Err(OWN.into());
    }
    let full = at(s);
    let dir = absolute(dir);
    if !Path::new(&full).starts_with(&dir) {
        return Err(OWN.into());
    }
    // A link in the repo could point anywhere: where it leads stays in the folder too, and the
    // folder, which may be one itself, in the repo.
    if let Ok(real) = Path::new(&full).canonicalize() {
        let there = dir.canonicalize().ok().zip(repo.canonicalize().ok()).is_some_and(|(d, r)| d.starts_with(r) && real.starts_with(d));
        if !there {
            return Err(format!("{OWN}, and it leads to {}", real.display()));
        }
    }
    Ok(full)
}

pub(crate) fn relative_to(path: &Path, from: &Path) -> String {
    let (p, f): (Vec<_>, Vec<_>) = (path.components().collect(), from.components().collect());
    let same = p.iter().zip(&f).take_while(|(a, b)| a == b).count();
    let mut out = std::path::PathBuf::new();
    for _ in same..f.len() {
        out.push("..");
    }
    out.extend(&p[same..]);
    let out = out.display().to_string();
    if out.starts_with("..") { out } else { format!("./{out}") }
}

pub(super) fn tidy(path: &Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

fn names_in(v: &Value, key: &str) -> Vec<String> {
    match v.get(key) {
        Some(Value::Sequence(l)) => l.iter().filter_map(Value::as_str).map(String::from).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// `desktop: ./desktops/mine` (or a repo's, by its address) lists that package and picks it by
/// its name; one picked by name alone that nothing lists is listed too, once that's known. As
/// `login-screen:` and `kernel:`.
pub(super) fn picks(own: &mut Value) {
    let by_place = |p: &str| crate::community::is_recipe_address(p) || crate::build::Builder::is_recipe(p) && !is_set_file(p);
    let mut bring: Vec<String> = Vec::new();
    for part in super::provides::PARTS {
        let written = names_in(own, part);
        if written.is_empty() {
            continue;
        }
        bring.extend(written.iter().filter(|p| by_place(p)).cloned());
        // (A repo's package goes by its folder's name, as a path's does.)
        let known_as = |p: &str| crate::community::folder_name(p).filter(|_| crate::community::is_recipe_address(p)).unwrap_or_else(|| entry_name(p).to_string());
        let named: Vec<String> = written.iter().map(|p| if by_place(p) { known_as(p.split_once('@').map_or(p, |(p, _)| p)) } else { p.clone() }).collect();
        let Some(m) = own.as_mapping_mut() else { return };
        match part {
            "desktop" => {
                m.insert(part.into(), Value::Sequence(named.iter().map(|n| Value::from(n.as_str())).collect()));
            }
            // The package it is says which kernel.
            // (A role is each desktop's, worked out from its packages.)
            "kernel" => {
                m.shift_remove(part);
            }
            role if super::provides::ROLES.contains(&role) => {
                m.shift_remove(role);
            }
            _ => {
                m.insert(part.into(), named[0].as_str().into());
            }
        }
        PICKED.with(|p| p.borrow_mut().insert(part, named));
    }
    bring.extend(BROUGHT.with(|b| b.borrow().clone()));
    if bring.is_empty() {
        return;
    }
    let Some(m) = own.as_mapping_mut() else { return };
    let list = m.entry("packages".into()).or_insert_with(|| Value::Sequence(Vec::new()));
    if let Some(list) = list.as_sequence_mut() {
        for b in bring {
            if !list.iter().any(|l| l.as_str() == Some(&b)) {
                list.push(b.into());
            }
        }
    }
}

/// A file's whole value with what it lists, and "mine": the same without what package
/// folders set up, which only a computer nami makes gets. Layers from repos are pinned
/// in `layers`; `repo` is the fetched repo the file is in. `scope` is the including
/// file's, since a set is part of it; None for the top file.
#[allow(clippy::too_many_arguments)]
pub(super) fn load_in(text: &str, name: &str, source: &str, base: &Path, depth: usize, layers: &mut crate::layers::Session, repo: Option<&Path>, kind: Kind, scope: Option<Scope>) -> anyhow::Result<(Value, Value)> {
    anyhow::ensure!(depth < 8, "{name}: includes go too deep (does a file include itself?)");
    if kind == Kind::Project && repo.is_some() {
        // A project's secrets are sealed for its own people, in its own file.
        anyhow::ensure!(
            crate::secrets::find(text).map_or(true, |f| f.is_empty()),
            "{name}: a layer from a repo can't bring secrets into a project (they'd be sealed for its author's people, not this project's): put them in the project's own file, under `environment`"
        );
    }
    let mut own = parse(text, name, kind)?;
    if own.is_null() {
        own = Value::Mapping(Default::default());
    }
    // How it writes its packages, for `nami show --flat`.
    let mut listed = match crate::flat::recording() {
        true => crate::flat::Listed::of(crate::yaml_text::from_str(text).ok().as_ref().and_then(|v| v.get("packages"))),
        false => Default::default(),
    };
    if depth == 0 {
        PICKED.with(|p| p.borrow_mut().clear());
    }
    if !is_package_nami(name) && kind == Kind::Nami {
        for part in ["kernel"].iter().chain(&super::provides::ROLES).filter(|p| **p == "kernel" || own.get(**p).is_some_and(Value::is_string)) {
            anyhow::ensure!(depth == 0 || own.get(*part).is_none(), "{name}: {part}: a computer's own file picks it");
        }
        if depth == 0 && (Scope::of(name, &own) == Scope::System || super::provides::ROLES.iter().all(|r| own.get(*r).is_none())) {
            picks(&mut own);
        }
    }
    versioned_packages(&mut own, name)?;
    // A package's bare names are the catalog's; the top file's and a set's look in packages/ first.
    let by_name = if is_package_nami(name) {
        super::read::resolve_package_names(&mut own, base, repo.is_some(), super::read::says_where_from(text, name, base))
    } else {
        resolve_names_of(text, &mut own, base, true);
        Vec::new()
    };
    old_outputs(&mut own, name);
    let scope = scope.unwrap_or_else(|| Scope::of(name, &own));
    if kind != Kind::Project {
        check_keys(&own, name, scope)?;
    }
    // The files of the home/ (a person's) or etc/ (the computer's) folder beside it.
    if kind == Kind::Nami && repo.is_none() && !is_package_nami(name) {
        crate::dotfiles::folder_entries(&mut own, base, scope == Scope::User);
    }
    if let Some(d) = own.get_mut("desktop").filter(|d| d.is_string()) {
        *d = Value::Sequence(vec![d.clone()]);
    }
    // Sets in its packages: what they bring goes underneath, as nami's package files do.
    let mut sets: Vec<String> = Vec::new();
    if let Some(list) = own.get_mut("packages").and_then(Value::as_sequence_mut) {
        list.retain(|p| match p.as_str().filter(|p| is_set_file(p)) {
            Some(set) => {
                sets.push(set.to_string());
                false
            }
            None => true,
        });
    }
    // A nami file in a package from a repo could bring anything, and the question before
    // installing the package says what packages do: it lists packages, each asked about with it.
    if let Some(set) = sets.first().filter(|_| repo.is_some() && is_package_nami(name)) {
        anyhow::bail!("{name}: lists {set}: a package from a repo lists packages, not nami files");
    }
    // A folder in the top file's `without:` is left out wherever it's listed.
    if depth == 0 {
        let mut names: std::collections::BTreeSet<String> = own.get("without").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        // (By the name it had, too: `without: namios-look`.)
        let now: Vec<String> = names.iter().filter_map(|n| crate::oldnames::package(n)).map(String::from).collect();
        names.extend(now);
        names.extend(UNUSED.with(|u| u.borrow().clone()));
        names.extend(NOT_PICKED.with(|o| o.borrow().clone()));
        names.extend(THEIR_WITHOUT.with(|t| t.borrow().clone()));
        LEFT_OUT.with(|l| *l.borrow_mut() = names);
    }
    if let Some(list) = own.get_mut("packages").and_then(Value::as_sequence_mut) {
        list.retain(|p| {
            let folder = p.as_str().filter(|p| crate::build::Builder::is_recipe(p) && !is_set_file(p)).and_then(|p| Path::new(p).file_name()).map(|f| f.to_string_lossy().into_owned());
            let out = folder.as_ref().is_some_and(|f| LEFT_OUT.with(|l| l.borrow().contains(f)));
            let not_picked = |f: &str| super::read::is_login_screen(f) && NOT_PICKED.with(|o| o.borrow().contains(f));
            if folder.is_some_and(|f| UNUSED.with(|u| u.borrow().contains(&f)) || not_picked(&f)) {
                LISTED_UNUSED.with(|l| l.borrow_mut().insert(name.to_string()));
            }
            !out
        });
    }
    // Package folders: their setup goes underneath, as a set's does. One that builds nothing
    // is the catalog's package of its name, set up.
    // A recipe folder in a repo (`github:ada/recipes/packages/fzf`, a community recipe) is one
    // of these too: its repo pinned as a layer's, it's built and set up from its files there.
    let mut folders: Vec<(String, std::path::PathBuf, String, Option<std::path::PathBuf>, bool)> = Vec::new();
    let mut own_setup = serde_yaml::Mapping::new();
    if depth == 0 {
        OWN_SETUP.with(|o| o.borrow_mut().clear());
        THIS_FILES.with(|t| t.borrow_mut().clear());
        CHAIN.with(|c| c.borrow_mut().clear());
        SET_UP.with(|s| s.borrow_mut().clear());
        NAMED.with(|s| s.borrow_mut().clear());
        SET_UP_HERE.with(|s| s.borrow_mut().clear());
        GROUPS.with(|s| s.borrow_mut().clear());
        FOLDER_OF.with(|s| s.borrow_mut().clear());
        COMPONENTS.with(|s| s.borrow_mut().clear());
    }
    if let Some(list) = own.get_mut("packages").and_then(Value::as_sequence_mut) {
        for p in list.iter_mut() {
            let remote = p.as_str().filter(|p| crate::community::is_recipe_address(p)).map(String::from);
            let mut from_repo = None;
            let named = p.as_str().is_some_and(|p| by_name.iter().any(|b| b == p));
            let (path, dir) = match &remote {
                Some(address) => {
                    if let Some(entry) = layers.not_a_folder(address).map_err(|e| anyhow::anyhow!("{name}: {address}: {e:#}"))? {
                        listed.written.push((entry.clone(), address.clone()));
                        *p = Value::String(entry);
                        continue;
                    }
                    let (root, file) = layers.fetch_recipe(address).map_err(|e| anyhow::anyhow!("{name}: {address}: {e:#}"))?;
                    if let Some(u) = layers.used.last_mut() {
                        u.include = address.clone();
                        crate::community::remember(address, file.parent().unwrap(), &u.pin.rev);
                    }
                    from_repo = Some(root);
                    (address.clone(), file.parent().unwrap().to_path_buf())
                }
                None => {
                    let Some(path) = p.as_str().filter(|p| crate::build::Builder::is_recipe(p) && !is_set_file(p)).map(String::from) else { continue };
                    let dir = base.join(&path);
                    // A package from a repo lists that repo's packages by path, never this computer's.
                    if let Some(r) = repo {
                        let inside = dir.canonicalize().ok().zip(r.canonicalize().ok()).is_none_or(|(d, r)| d.starts_with(r));
                        anyhow::ensure!(inside, "{name}: {path}: a package from a repo lists the packages of that repo by path, others by address");
                    }
                    (path, dir)
                }
            };
            let Ok(text) = crate::folder_rule::text_of(&crate::oldnames::find_in(&dir, "package.nami")) else {
                anyhow::ensure!(dir.is_file() && crate::oldnames::has_nami_extension(&dir), "{name}: no package at {path} (expected {})", dir.join("package.nami").display());
                continue;
            };
            let (build, setup) = crate::build::split_package(&text).map_err(|e| anyhow::anyhow!("{name}: {path}/package.nami: {e}"))?;
            let folder_name = dir.canonicalize().ok().and_then(|d| d.file_name().map(|f| f.to_string_lossy().into_owned()));
            // Whose programs its setuid: names: its own (the catalog's program it sets up, or
            // what it builds); a package of nami's own, here on disk, may name one it lists.
            let owner = match build.is_none() {
                true => crate::build::program_of(&text).or_else(|| crate::yaml_text::from_str(&text).ok().and_then(|v| v.get("name")?.as_str().map(String::from))).or(folder_name.clone()),
                false => folder_name.clone(),
            };
            let own = from_repo.is_none() && folder_name.as_deref().is_some_and(crate::new::is_package);
            let label = format!("{path}/package.nami");
            super::read::SETUID_OWNER.with(|o| match owner.filter(|_| !own) {
                Some(p) => o.borrow_mut().insert(label.clone(), crate::index::split_version(&p).0.to_string()),
                None => o.borrow_mut().remove(&label),
            });
            if build.is_none() {
                // The program: what `extends:` names (at its version: `syncthing@2.1`), else its name.
                let program = crate::build::program_of(&text);
                let own_name = crate::yaml_text::from_str(&text).ok().and_then(|v| v.get("name")?.as_str().map(String::from));
                let folder = dir.canonicalize().ok().and_then(|d| d.file_name().map(|f| f.to_string_lossy().into_owned()));
                // In a person's file, a folder that lists packages and names no program is those
                // packages, whatever the folder is called: `./dev/db` isn't the catalog's db.
                let lists = setup.get("packages").and_then(Value::as_sequence).is_some_and(|l| !l.is_empty());
                if scope == Scope::User && kind == Kind::Nami && remote.is_none() && !named && lists && program.is_none() && own_name.is_none() {
                    if let Some(f) = &folder {
                        crate::package_settings::remember(&[&path], f, &text);
                        // From the top file's folder, for a message to name.
                        let shown = if depth == 0 { path.clone() } else { relative_to(&absolute(&dir), &TOP.with(|t| t.borrow().clone())) };
                        GROUPS.with(|g| g.borrow_mut().insert(f.clone(), shown));
                    }
                    check_adds_only(&setup, name, &path)?;
                    folders.push((label, dir, serde_yaml::to_string(&Value::Mapping(setup))?, from_repo, named));
                    *p = Value::Null;
                    continue;
                }
                let pkg = program.clone().or(own_name).or(folder).ok_or_else(|| anyhow::anyhow!("{name}: {path}: which package? (name:)"))?;
                FOLDERS.with(|f| f.borrow_mut().insert(crate::index::split_version(&pkg).0.to_string(), setup.clone()));
                THIS_FILES.with(|t| t.borrow_mut().insert(crate::index::split_version(&pkg).0.to_string()));
                FOLDER_OF.with(|f| { f.borrow_mut().entry(crate::index::split_version(&pkg).0.to_string()).or_insert_with(|| (path.clone(), dir.clone())); });
                crate::package_settings::remember(&[&path, crate::index::split_version(&pkg).0], crate::index::split_version(&pkg).0, &text);
                if let Some(real) = dir.canonicalize().ok().filter(|_| !named) {
                    NAMED.with(|n| n.borrow_mut().insert(real, crate::index::split_version(&pkg).0.to_string()));
                }
                let plain = crate::index::split_version(&pkg).0.to_string();
                if crate::components::alone(&text) {
                    COMPONENTS.with(|p| p.borrow_mut().insert(plain.clone()));
                }
                if remote.is_some() {
                    listed.written.push((plain.clone(), path.clone()));
                }
                listed.folders.push(plain);
                *p = Value::String(pkg);
            } else if let Some(folder) = dir.canonicalize().ok().and_then(|d| d.file_name().map(|f| f.to_string_lossy().into_owned())) {
                // One that builds its program can still be a desktop, like niri.
                crate::package_settings::remember(&[&path, &folder], &folder, &text);
                THIS_FILES.with(|t| t.borrow_mut().insert(folder.clone()));
                FOLDERS.with(|f| f.borrow_mut().insert(folder, setup.clone()));
            }
            check_adds_only(&setup, name, &path)?;
            // Even with nothing to set up, its checks.nami comes along.
            folders.push((label, dir, serde_yaml::to_string(&Value::Mapping(setup))?, from_repo, named));
        }
        list.retain(|p| !p.is_null());
    }
    // How deep each package is listed, so for single values the nearer one wins.
    if depth == 0 {
        DEPTHS.with(|d| d.borrow_mut().clear());
    }
    for p in own.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str) {
        note_depth(crate::index::split_version(p).0, depth);
    }
    // A file builds on one set at most, so single values come down one line.
    if sets.len() > 1 {
        // Ask to list the others in one of your own, which you can change.
        let mine = sets.iter().position(|s| !crate::layers::is_remote(s)).unwrap_or(0);
        let others: Vec<&str> = sets.iter().enumerate().filter(|(i, _)| *i != mine).map(|(_, s)| s.as_str()).collect();
        anyhow::bail!("{name}: it builds on one file, not {}: list {} in {} instead", sets.join(" and "), others.join(", "), sets[mine]);
    }
    // An included file's paths become relative to the top file's folder, so `nami show
    // --flat` works as one file; a repo's are where it was fetched to.
    if depth == 0 {
        TOP.with(|t| *t.borrow_mut() = absolute(base));
    } else {
        let here = absolute(base);
        let top = TOP.with(|t| t.borrow().clone());
        let at = |p: &str| {
            let full = tidy(&here.join(p));
            if kind == Kind::Project || repo.is_some() { full.display().to_string() } else { relative_to(&full, &top) }
        };
        local_paths(&mut own, &at);
        if kind != Kind::Project {
            // A package folder from a repo (a community package) reads only its own folder;
            // a layer from a repo, only its repo.
            let inside = repo.map(|r| (if is_package_nami(name) { base } else { r }, r));
            local_sources(&mut own, &at, inside, name)?;
        }
    }
    let mut merged = Value::Mapping(Default::default());
    // What it lists sits side by side: none wins, so where two differ this file must say.
    let mut siblings: Vec<(String, Value)> = Vec::new();
    for (label, dir, text, from_repo, named) in &folders {
        let source = match from_repo {
            Some(root) => repo_source(layers, root, &dir.join("package.nami")),
            None => top_source(label, dir),
        };
        // How messages name it: from the top file's folder, or by its repo's address.
        let said = match (depth, from_repo, repo) {
            (0, _, _) | (_, Some(_), _) => label.clone(),
            (_, None, Some(_)) => format!("{}/package.nami", crate::community::joined(name.trim_end_matches("/package.nami"), label.trim_end_matches("/package.nami"))),
            (_, None, None) => {
                let (full, top) = (absolute(dir), TOP.with(|t| t.borrow().clone()));
                let shown = if full.starts_with(&top) { relative_to(&full, &top) } else { full.display().to_string() };
                format!("{shown}/package.nami")
            }
        };
        if let (None, Some(r)) = (from_repo, repo) {
            layers.listed_by_path(r, dir)?;
        }
        let repo = from_repo.as_deref().or(repo);
        // A package that lists itself in turn, through others, is refused: it would never end.
        let real = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        let chain: Vec<(std::path::PathBuf, String)> = CHAIN.with(|c| c.borrow().clone());
        if let Some(at) = chain.iter().position(|(d, _)| *d == real) {
            let names: Vec<String> = chain[at..].iter().map(|(_, n)| n.clone()).chain([chain[at].1.clone()]).collect();
            anyhow::bail!("{name}: {}: these packages list each other in a circle: {}; take one of them out of the list", said.trim_end_matches("/package.nami"), names.join(" → "));
        }
        let short = real.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| said.clone());
        CHAIN.with(|c| c.borrow_mut().push((real.clone(), short)));
        if depth == 0 {
            crate::blocked::reading(Some(label.trim_end_matches("/package.nami")).filter(|l| crate::community::is_recipe_address(l)));
        }
        let loaded = match scope {
            Scope::System => load_in(text, label, &source, dir, depth + 1, layers, repo, kind, Some(Scope::System)),
            Scope::User => load_in(text, label, &source, dir, depth + 1, layers, repo, kind, Some(Scope::User)).map(|(value, mine)| (personal_part(value, label), mine)),
        };
        CHAIN.with(|c| c.borrow_mut().pop());
        if depth == 0 {
            crate::blocked::reading(None);
        }
        let (mut value, its_own) = loaded?;
        // (A Mac's preferences are only the person's own yet: the question before an install
        // doesn't show a package's.)
        if crate::lang::Facts::now().system == "macos" && let Some(m) = value.as_mapping_mut() {
            m.remove("settings");
        }
        // A person's own folder, or one from a repo: all of its personal part applies, anywhere.
        if scope == Scope::User && !named
            && let Some(n) = NAMED.with(|n| n.borrow().get(&real).cloned()) {
                SET_UP_HERE.with(|s| s.borrow_mut().insert(n));
            }
        siblings.push((label.clone(), value.clone()));
        // A package folder (your own, or one from a repo you said yes to) sets up its files and
        // services on any Linux, as the file's own do, with the programs it lists (what its
        // services run). A package it lists by path or address brings all of its setup the
        // same way, each package once. nami's own packages, which list each other by name, and
        // the setup nami has for a catalog program, stay namiOS's.
        if scope == Scope::System && !on_nami_os() && !named && SET_UP.with(|s| s.borrow_mut().insert(real.clone())) {
            let mut its = serde_yaml::Mapping::new();
            for key in ["files", "services"] {
                // Its own, with what the packages it lists set up (its `mine` has both).
                if let Some(v) = its_own.get(key).filter(|v| v.as_mapping().is_some_and(|m| !m.is_empty())) {
                    its.insert(key.into(), v.clone());
                    if own_key(text, key) {
                        OWN_SETUP.with(|o| o.borrow_mut().push(format!("{said}: {key}")));
                    }
                }
            }
            if let Some(n) = NAMED.with(|n| n.borrow().get(&real).cloned()) {
                SET_UP_HERE.with(|s| s.borrow_mut().insert(n));
            }
            // The programs it lists, with those of the packages they list.
            let programs: Vec<Value> = its_own.get("packages").and_then(Value::as_sequence).into_iter().flatten().cloned().collect();
            if !its.is_empty() && !programs.is_empty() {
                its.insert("packages".into(), Value::Sequence(programs));
            }
            // Beside the other recipes' own: two that each run a service both do.
            if !its.is_empty() {
                let so_far = Value::Mapping(std::mem::take(&mut own_setup));
                if let Value::Mapping(m) = merge(so_far, Value::Mapping(its)).map_err(|e| anyhow::anyhow!("{name}: {label}: {e}"))? {
                    own_setup = m;
                }
            }
            // Groups and the other keys only namiOS sets up: said, left out.
            let left = only_nami_os_setup(text);
            if !left.is_empty() {
                OWN_SETUP.with(|o| o.borrow_mut().push(format!("{said}: {} (only on namiOS)", left.join(", "))));
            }
        }
        merged = merge(merged, value).map_err(|e| anyhow::anyhow!("{name}: {label}: {e}"))?;
    }
    let mut mine = Value::Mapping(Default::default());
    for set in &sets {
        let (value, theirs) = if crate::layers::is_remote(set) {
            let what = remote_set(set).unwrap_or_else(|| set.clone());
            let (root, file) = layers.fetch(&what).map_err(|e| anyhow::anyhow!("{name}: {set}: {e:#}"))?;
            if let Some(u) = layers.used.last_mut() {
                u.include = set.clone();
            }
            let text = std::fs::read_to_string(&file).map_err(|e| anyhow::anyhow!("{name}: {set}: {e}"))?;
            load_in(&text, set, &repo_source(layers, &root, &file), file.parent().unwrap_or(&root), depth + 1, layers, Some(&root), kind, Some(scope))?
        } else {
            // (Under either name: ./work.nami finds work.nami, and back.)
            let path = crate::oldnames::find(&base.join(set));
            if let Some(r) = repo {
                let inside = path.canonicalize().ok().zip(r.canonicalize().ok()).is_some_and(|(p, r)| p.starts_with(r));
                anyhow::ensure!(!set.starts_with('/') && inside, "{name}: {set}: a set from a repo lists files of that repo, or packages by name");
            }
            let text = crate::folder_rule::text_of(&path).map_err(|e| anyhow::anyhow!("{name}: {set}: {e}"))?;
            let source = match repo {
                Some(r) => repo_source(layers, r, &path),
                None => top_source(set, path.parent().unwrap_or(base)),
            };
            load_in(&text, set, &source, path.parent().unwrap_or(base), depth + 1, layers, repo, kind, Some(scope))?
        };
        siblings.push((set.clone(), value.clone()));
        merged = merge(merged, value).map_err(|e| anyhow::anyhow!("{name}: {set}: {e}"))?;
        mine = merge(mine, theirs).map_err(|e| anyhow::anyhow!("{name}: {set}: {e}"))?;
    }
    // Read into nami's own keys, as what it lists already is; `nami show --flat` shows it as written.
    let read = if kind == Kind::Project { own.clone() } else { read_keys(own.clone(), name, base, scope)? };
    let mut clashes = Vec::new();
    // Two kernels clash: a package sets the kernel, so the fix is to list only one.
    let mut kernels = false;
    for (i, (a_name, a)) in siblings.iter().enumerate() {
        for (b_name, b) in &siblings[i + 1..] {
            disagree(a, b, &mut Vec::new(), &mut |path, x, y| {
                if lookup_path(&read, path).is_none() {
                    let shown = if path == ["kernel"] { "boot.kernel".to_string() } else { path.join(".") };
                    kernels |= path == ["kernel"];
                    clashes.push(format!("{shown}: {a_name} says {}, {b_name} says {}", show_value(x), show_value(y)));
                }
            });
        }
    }
    // Two packages for one role of a desktop disagree over its files: the role is what to say.
    if !clashes.is_empty() {
        let names = |k: &str| -> Vec<String> { read.get(k).and_then(Value::as_sequence).into_iter().flatten().filter_map(Value::as_str).map(|p| super::read::entry_name(p).to_string()).collect() };
        if let Some(two) = super::provides::two_for_a_role(&names("packages"), &names("without")) {
            anyhow::bail!("{name}: {}: {two}", if own.get("desktop").is_some() { "desktop" } else { "packages" });
        }
    }
    let which = if kernels { super::provides::providers("kernel").first().map_or("list one kernel".to_string(), |(n, _)| format!("pick one in the computer's file: `kernel {n}`")) } else { format!("write it in {name}") };
    anyhow::ensure!(clashes.is_empty(), "{name}: what it lists disagrees, so it says which ({which}):\n  {}", clashes.join("\n  "));
    if crate::flat::recording() {
        // A package inside another the top file lists: that line (`namios-base`), for `from`.
        let via = CHAIN.with(|c| c.borrow().first().filter(|_| c.borrow().len() > 1).map(|(_, n)| n.clone()));
        crate::flat::record(source, &crate::wifi::expand(own.clone(), name).unwrap_or_else(|_| own.clone()), listed, via);
    }
    let mine = merge(mine, read.clone()).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
    let mine = if own_setup.is_empty() { mine } else { merge(mine, Value::Mapping(own_setup)).map_err(|e| anyhow::anyhow!("{name}: {e}"))? };
    Ok((merge(merged, read).map_err(|e| anyhow::anyhow!("{name}: {e}"))?, mine))
}

thread_local! {
    /// What the top file's own recipes set up off namiOS ("./packages/caddy/package.nami: services").
    static OWN_SETUP: std::cell::RefCell<Vec<String>> = Default::default();
    /// The package folders being read, outermost first, to refuse a circle.
    static CHAIN: std::cell::RefCell<Vec<(std::path::PathBuf, String)>> = Default::default();
    /// The package folders whose setup is taken off namiOS already: each once.
    static SET_UP: std::cell::RefCell<std::collections::BTreeSet<std::path::PathBuf>> = Default::default();
    /// A setup-only package folder -> the package name it's listed as.
    static NAMED: std::cell::RefCell<std::collections::BTreeMap<std::path::PathBuf, String>> = Default::default();
    /// A setup-only package folder's package name -> the folder as listed, and where it is.
    static FOLDER_OF: std::cell::RefCell<std::collections::BTreeMap<String, (String, std::path::PathBuf)>> = Default::default();
    /// The package names whose folder's setup applies off namiOS.
    static SET_UP_HERE: std::cell::RefCell<std::collections::BTreeSet<String>> = Default::default();
    /// A person's folders that are the packages they list: the folder's name -> as listed.
    static GROUPS: std::cell::RefCell<std::collections::BTreeMap<String, String>> = Default::default();
    static TOP: std::cell::RefCell<std::path::PathBuf> = Default::default();
    static DEPTHS: std::cell::RefCell<std::collections::HashMap<String, usize>> = Default::default();
}

/// Whether this is namiOS, for how files are read; tests say which they mean (namiOS unless
/// they say otherwise, as every test before this one was written).
#[cfg(not(test))]
fn on_nami_os() -> bool {
    crate::nami_os::here()
}

#[cfg(test)]
thread_local! {
    pub static TEST_ON_NAMI_OS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

#[cfg(test)]
fn on_nami_os() -> bool {
    TEST_ON_NAMI_OS.with(|c| c.get())
}

/// The setup the last file read takes from the packages it lists, off namiOS.
pub fn own_setup() -> Vec<String> {
    OWN_SETUP.with(|o| o.borrow().clone())
}

/// The package folder the last file read lists as `name` (one that sets up the catalog's
/// program): as listed (`./packages/hi`), and where it is.
pub fn folder_of(name: &str) -> Option<(String, std::path::PathBuf)> {
    FOLDER_OF.with(|f| f.borrow().get(crate::index::split_version(name).0).cloned())
}

/// Whether the last file read applies the setup of the package folder listed as `name`, off
/// namiOS: its services and files.
pub fn set_up_here(name: &str) -> bool {
    SET_UP_HERE.with(|s| s.borrow().contains(crate::index::split_version(name).0))
}

/// The folders of the last person's file read that are the packages they list, not a program of
/// the folder's name: that name, and the folder as listed.
pub fn groups() -> Vec<(String, String)> {
    GROUPS.with(|g| g.borrow().iter().map(|(n, p)| (n.clone(), p.clone())).collect())
}

fn check_adds_only(setup: &serde_yaml::Mapping, name: &str, path: &str) -> anyhow::Result<()> {
    if let Some(k) = setup.keys().filter_map(Value::as_str).find(|k| SINGLE_KEYS.contains(k)) {
        anyhow::bail!("{name}: {path}/package.nami: {k}: a package only adds; {k}: goes in the file that lists it");
    }
    Ok(())
}

/// The setup keys a package file has that only namiOS sets up: all but files:, services: and packages:.
fn only_nami_os_setup(text: &str) -> Vec<String> {
    let Ok((_, setup)) = crate::build::split_package(text) else { return Vec::new() };
    setup.iter()
        .filter(|(_, v)| !v.is_null() && v.as_mapping().is_none_or(|m| !m.is_empty()) && v.as_sequence().is_none_or(|l| !l.is_empty()))
        .filter_map(|(k, _)| k.as_str())
        .filter(|k| !["files", "services", "packages", "name", "format", crate::build::FORKED_FROM].contains(k))
        .map(String::from)
        .collect()
}

/// Whether the package file itself has `key`, not only the packages it lists.
fn own_key(text: &str, key: &str) -> bool {
    crate::build::split_package(text).is_ok_and(|(_, s)| s.get(key).is_some_and(|v| v.as_mapping().is_some_and(|m| !m.is_empty()) || v.as_sequence().is_some_and(|l| !l.is_empty())))
}


fn note_depth(name: &str, depth: usize) {
    DEPTHS.with(|d| {
        let mut d = d.borrow_mut();
        let at = d.entry(name.to_string()).or_insert(depth);
        *at = (*at).min(depth);
    });
}

pub(super) fn depth_of(name: &str) -> Option<usize> {
    DEPTHS.with(|d| d.borrow().get(name).copied())
}

/// Single values: only a computer's file, and the one file it builds on, say these.
pub const SINGLE_KEYS: &[&str] = &["hostname", "timezone", "language", "keyboard", "login-screen", "unfree", "history", "cleanup", "updates", "keep"];

/// Where two side-by-side files give one value differently. Lists add up, so never disagree.
fn disagree(a: &Value, b: &Value, path: &mut Vec<String>, found: &mut dyn FnMut(&[String], &Value, &Value)) {
    match (a, b) {
        (Value::Mapping(x), Value::Mapping(y)) => {
            for (k, va) in x {
                if let Some(vb) = y.get(k) {
                    path.push(crate::secrets::key_text(k));
                    disagree(va, vb, path, found);
                    path.pop();
                }
            }
        }
        (Value::Sequence(_), Value::Sequence(_)) => {}
        // Shell lines add up, as lists do.
        _ if is_shell_lines(path) => {}
        (x, y) if x != y => found(path, x, y),
        _ => {}
    }
}

/// `shell.<bash|zsh|fish>`: lines that add up, wherever they come from.
fn is_shell_lines(path: &[String]) -> bool {
    path.len() == 2 && path[0] == "shell"
}

/// `a`'s lines, then `b`'s (once, when they're the same).
fn join_lines(a: &str, b: &str) -> String {
    if a.trim_end() == b.trim_end() || a.trim().is_empty() {
        return b.to_string();
    }
    if b.trim().is_empty() {
        return a.to_string();
    }
    format!("{}\n{b}", a.trim_end_matches('\n'))
}

fn lookup_path<'v>(v: &'v Value, path: &[String]) -> Option<&'v Value> {
    path.iter().try_fold(v, |v, k| v.get(k.as_str()))
}

pub(super) fn show_value(v: &Value) -> String {
    match v {
        Value::String(s) if !s.contains('\n') => s.clone(),
        Value::String(_) => "a text".into(),
        v if crate::secrets::written(v).is_some() => "a secret".into(),
        Value::Tagged(_) => "a secret".into(),
        other => serde_yaml::to_string(other).map(|t| t.trim().replace('\n', " ")).unwrap_or_default(),
    }
}

/// `over` on top of `under`: maps key by key, lists joined with `over`'s first and no
/// duplicates, anything else `over`'s. A list against a single value is a mistake. For
/// one file in `files:` given with options in one and plainly in the other, the plain
/// value is its content: contents merge, options stay.
pub(crate) fn merge(under: Value, over: Value) -> anyhow::Result<Value> {
    merge_at(under, over, &mut Vec::new())
}

pub(crate) fn merge_files(under: serde_yaml::Mapping, over: serde_yaml::Mapping) -> anyhow::Result<serde_yaml::Mapping> {
    match merge_at(Value::Mapping(under), Value::Mapping(over), &mut vec!["files".into()])? {
        Value::Mapping(m) => Ok(m),
        _ => unreachable!("two maps merge into a map"),
    }
}

fn merge_at(under: Value, over: Value, at: &mut Vec<String>) -> anyhow::Result<Value> {
    Ok(match (under, over) {
        (Value::Mapping(mut a), Value::Mapping(b)) => {
            let files = *at == ["files"] || *at == ["os", "files"];
            for (k, v) in b {
                at.push(crate::secrets::key_text(&k));
                let merged = match a.get_mut(&k).map(std::mem::take) {
                    // A setting's value is one value, even a list: yours replaces it.
                    Some(Value::Mapping(mut old)) if k.as_str() == Some("settings") => {
                        for (schema, keys) in v.as_mapping().cloned().unwrap_or_default() {
                            let mut both = old.remove(&schema).and_then(|o| o.as_mapping().cloned()).unwrap_or_default();
                            both.extend(keys.as_mapping().cloned().unwrap_or_default());
                            old.insert(schema, Value::Mapping(both));
                        }
                        Value::Mapping(old)
                    }
                    Some(old) if files && (crate::etc::is_options_value(&old) || crate::etc::is_options_value(&v)) => {
                        let (mut old, v) = (crate::etc::as_options(old), crate::etc::as_options(v));
                        // A `source:` replaces a `content:`, and the other way round.
                        for (mine, theirs) in [("content", "source"), ("source", "content")] {
                            if v.get(mine).is_some() {
                                old.as_mapping_mut().map(|o| o.remove(theirs));
                            }
                        }
                        merge_at(old, v, at)?
                    }
                    Some(old) => merge_at(old, v, at)?,
                    None => v,
                };
                at.pop();
                a.insert(k, merged);
            }
            Value::Mapping(a)
        }
        // Shell lines: each package's, then this file's own, all of them run.
        (Value::String(a), Value::String(b)) if is_shell_lines(at) => Value::String(join_lines(&a, &b)),
        // The computer's packages: the files underneath first, since earlier entries win in sw/.
        (Value::Sequence(mut a), Value::Sequence(b)) if *at == ["packages"] => {
            for v in b {
                if !a.contains(&v) {
                    a.push(v);
                }
            }
            Value::Sequence(a)
        }
        (Value::Sequence(a), Value::Sequence(mut b)) => {
            for v in a {
                if !b.contains(&v) {
                    b.push(v);
                }
            }
            Value::Sequence(b)
        }
        (Value::Sequence(_), Value::String(_) | Value::Number(_) | Value::Bool(_)) | (Value::String(_) | Value::Number(_) | Value::Bool(_), Value::Sequence(_)) => {
            anyhow::bail!("{}: a list in one file, a single value in another: write it as a list, like [x]", at.join("."))
        }
        (_, b) => b,
    })
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn a_package_from_a_repo_takes_files_from_its_own_folder() {
        let dir = std::env::temp_dir().join(format!("nami-merge-source-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo/packages/p/conf")).unwrap();
        std::fs::write(dir.join("repo/packages/p/conf/a.conf"), "a").unwrap();
        std::fs::write(dir.join("repo/secret"), "s").unwrap();
        std::os::unix::fs::symlink("/etc/hostname", dir.join("repo/packages/p/link")).unwrap();
        let folder = absolute(&dir.join("repo/packages/p"));
        let repo = dir.join("repo");
        let at = |p: &str| tidy(&folder.join(p)).display().to_string();
        let mut v: Value = serde_yaml::from_str("files:\n  /etc/a.conf: { source: ./conf/a.conf }\n").unwrap();
        local_sources(&mut v, &at, Some((&folder, &repo)), "p/package.nami").unwrap();
        assert_eq!(v["files"]["/etc/a.conf"]["source"].as_str().unwrap(), folder.join("conf/a.conf").display().to_string());
        for bad in ["/etc/shadow", "~/.ssh/id_ed25519", "../../secret", "conf/../../../secret", "./link"] {
            let mut v: Value = serde_yaml::from_str(&format!("files:\n  /etc/x: {{ source: \"{bad}\" }}\n")).unwrap();
            let e = local_sources(&mut v, &at, Some((&folder, &repo)), "p/package.nami").map(|_| String::new()).unwrap_or_else(|e| e.to_string());
            assert!(e.contains("takes its files from its own folder") || (bad == "./link" && !Path::new("/etc/hostname").exists()), "{bad}: {e}");
        }
        // The folder itself a link out of the repo: nothing in it is the package's.
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::write(dir.join("home/key"), "k").unwrap();
        std::os::unix::fs::symlink(dir.join("home"), dir.join("repo/packages/q")).unwrap();
        let q = absolute(&dir.join("repo/packages/q"));
        let mut v: Value = serde_yaml::from_str("files:\n  /etc/x: { source: ./key }\n").unwrap();
        assert!(local_sources(&mut v, &|p: &str| tidy(&q.join(p)).display().to_string(), Some((&q, &repo)), "q/package.nami").is_err());
        // The way to the repo may have one (/home on some computers): that's fine.
        std::os::unix::fs::symlink(dir.join("repo"), dir.join("way")).unwrap();
        let w = absolute(&dir.join("way/packages/p"));
        let mut v: Value = serde_yaml::from_str("files:\n  /etc/x: { source: ./conf/a.conf }\n").unwrap();
        local_sources(&mut v, &|p: &str| tidy(&w.join(p)).display().to_string(), Some((&w, &dir.join("way"))), "p/package.nami").unwrap();
        // Your own files: as they were.
        let mut v: Value = serde_yaml::from_str("files:\n  /etc/x: { source: /etc/hosts }\n").unwrap();
        local_sources(&mut v, &at, None, "system.nami").unwrap();
        assert_eq!(v["files"]["/etc/x"]["source"].as_str(), Some("/etc/hosts"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
