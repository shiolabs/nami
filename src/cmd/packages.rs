//! Apps: `nami install`, `remove`, `upgrade`, `list`, `search`, `info` and `versions`.

use std::path::PathBuf;

use anyhow::Result;

use crate::build::Builder;
use crate::index::Index;
use crate::profile::{Entry, Profiles};
use crate::store::Store;
use crate::cmd::files::{base_of, ensure_system_config, ensure_user_config, is_system_config, personal_config, system_config};
use crate::cmd::apply::{apply_config, edit_and_apply, finish, report, said_file};
use crate::{casks, community, config, config_edit, errors, flathub, foreign, index, new, ops, profile, query, show, store, style, tell};

/// Splits an install into (for everyone, for you). Yours unless it sets up the computer
/// (a service, files in /etc) or is nami-gui, which only everyone's can, or you asked for everyone.
pub(crate) fn install_split(packages: Vec<String>, system: bool) -> (Vec<String>, Vec<String>) {
    packages.into_iter().partition(|p| {
        let p = index::strip_nixpkgs(p);
        !flathub::is_flathub(p) && !crate::appstore::is_appstore(p) && (system || (new::sets_up_system(p) && !new::is_built_in(p)) || new::is_own_app(p))
    })
}

/// `nami install --user` and `nami remove --user`, as an agent runs them: only the person's own
/// user.nami changes, never the system's file through the daemon (where an admin's
/// install of docker would go, with no one asked). What's the system's is refused before
/// anything runs, with the `nami propose` that asks an administrator for it.
pub(crate) fn only_yours(root: &std::path::Path, command: &crate::cli::Command) -> Result<()> {
    use crate::cli::Command;
    let (theirs, op) = match command {
        Command::Install { packages, user: true, .. } => (install_split(packages.clone(), false).0, "add"),
        // An admin's removal of what their own file doesn't list goes to the system's apps.
        Command::Remove { packages, user: true, .. } if profile::is_admin() && !profile::is_root() => {
            let applied = Store::open_direct_readonly(root).ok().and_then(|s| Profiles::personal(&s).ok()?.managed_config().ok().flatten());
            let file = applied.unwrap_or_else(personal_config);
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let downloads = foreign::Places::here();
            let named: Vec<String> = packages.iter().filter(|p| !crate::bundle_app::is_entry(p) && foreign::find_installed(&downloads, p).is_none()).cloned().collect();
            (remove_split(named, &text, &base_of(&file)).0, "remove")
        }
        _ => return Ok(()),
    };
    if theirs.is_empty() {
        return Ok(());
    }
    Err(refused_for_user(&theirs, op))
}

fn refused_for_user(theirs: &[String], op: &str) -> anyhow::Error {
    let edits: Vec<serde_json::Value> = theirs.iter().map(|p| serde_json::json!({ op: { "path": ["packages"], "value": p } })).collect();
    let edit = if edits.len() == 1 { edits[0].to_string() } else { serde_json::Value::Array(edits).to_string() };
    let (names, one) = (crate::cmd::files::and_list(theirs), theirs.len() == 1);
    let message = if op == "add" {
        format!("{names} {} installed for everyone, in system.nami, which an administrator changes: {} up the computer (a service, files in /etc, a driver)", if one { "is" } else { "are" }, if one { "it sets" } else { "they set" })
    } else {
        format!("{names} {} in your user.nami: {} the system's, for everyone, in system.nami, which an administrator changes", if one { "isn't" } else { "aren't" }, if one { "it's one of" } else { "they're" })
    };
    errors::coded_hint(errors::Code::NeedsAdmin, message, format!("Ask an administrator for it: nami propose '{edit}' --reason \"<why, in a sentence>\""))
}

/// Splits a removal into (everyone's, yours): yours when your user.nami lists it or it's from Flathub.
pub(crate) fn remove_split(packages: Vec<String>, mine: &str, dir: &std::path::Path) -> (Vec<String>, Vec<String>) {
    packages.into_iter().partition(|p| !flathub::is_flathub(p) && !crate::appstore::is_appstore(p) && config::remove_package_in(mine, &config_name(p, dir), dir).is_empty() && !cask_listed(mine, p, dir))
}

/// On a Mac, whether `mine` lists `p` as the other name of the same cask (`cask:iterm2`, `iterm2`).
fn cask_listed(mine: &str, p: &str, dir: &std::path::Path) -> bool {
    let other = casks::token(p).map(String::from).unwrap_or_else(|| format!("{}{p}", casks::PREFIX));
    index::MAC && !config::remove_package_in(mine, &other, dir).is_empty()
}

/// How a package is named in a config at `config_dir`: catalog names as they
/// are, recipe paths relative to the config when they're inside it.
pub(crate) fn config_name(name: &str, config_dir: &std::path::Path) -> String {
    if !Builder::is_recipe(name) {
        return name.to_string();
    }
    let abs = std::fs::canonicalize(name).unwrap_or_else(|_| PathBuf::from(name));
    let dir = std::fs::canonicalize(config_dir).unwrap_or_else(|_| config_dir.to_path_buf());
    match abs.strip_prefix(&dir) {
        Ok(rel) => format!("./{}", rel.display()),
        Err(_) => abs.display().to_string(),
    }
}

pub(crate) fn upgrade_flathub(store: &Store) -> Result<()> {
    let profiles = Profiles::personal(store)?;
    if profiles.is_system() {
        return Ok(());
    }
    let Some(m) = profiles.current()? else { return Ok(()) };
    let ids = flathub::ids_of(&m.packages);
    if ids.is_empty() {
        return Ok(());
    }
    flathub::Flatpak::find()?.update()?;
    flathub::link_services();
    // The commits they're at now, in nami.lock, so an apply keeps them there (and into the keep).
    if let Some(file) = profiles.managed_config()? {
        crate::keep::set_current(crate::keep::of_file(&file).and_then(Result::ok));
        let lock_path = crate::lock::path_for(&file);
        if let Ok(mut l) = crate::lock::load(&lock_path) {
            let pins = flathub::pins_now(&ids);
            let mut moved = l.flathub.clone();
            moved.extend(pins);
            moved.retain(|i, _| ids.contains(i));
            if moved != l.flathub {
                l.flathub = moved;
                crate::lock::save(&lock_path, &l)?;
            }
        }
    }
    let fresh = flathub::entries(&ids);
    let packages: Vec<Entry> = m.packages.iter().map(|e| fresh.iter().find(|f| f.attr == e.attr).cloned().unwrap_or_else(|| e.clone())).collect();
    let before = profiles.current_generation();
    let after = profiles.commit_with(None, packages, None, None, None, None)?;
    report(&profiles, before, after)?;
    if after.is_some() {
        tell::set_intent(tell::Intent::Upgrade);
        finish(std::path::Path::new("Flathub"), &profiles);
    }
    Ok(())
}

/// What you have and what everyone has, to say where something's installed. On namiOS the
/// system's apps are system.nami's, not a profile's.
/// What `installed` means in search's and info's JSON, as in their text: installed for whoever
/// asks or for everyone, theirs first. An admin's own apps are theirs too.
fn installed_here(store: &Store, root: &std::path::Path, index: &Index) -> Vec<profile::Entry> {
    let (mine, everyone) = installed_lists(store, root, index);
    let theirs: Vec<profile::Entry> = everyone.into_iter().filter(|e| !mine.iter().any(|m| m.attr == e.attr)).collect();
    mine.into_iter().chain(theirs).collect()
}

/// The folders their programs are in, in that order.
fn installed_bins(store: &Store) -> Vec<std::path::PathBuf> {
    let mine = Profiles::personal(store).ok().filter(|p| !p.is_system());
    mine.iter().map(query::profile_bin).chain([query::profile_bin(&Profiles::system(store))]).collect()
}

fn installed_lists(store: &Store, root: &std::path::Path, index: &Index) -> (Vec<profile::Entry>, Vec<profile::Entry>) {
    let mut everyone = Profiles::system(store).current_packages().unwrap_or_default();
    if let Some((flat, roots)) = crate::nami_os::plugin().and_then(|os| os.current_system(root)) {
        for (name, _) in query::flat_packages(&flat) {
            let base = index::split_version(&name).0.to_string();
            // Its version: the system's store path of the same name as the catalog's.
            let pname = index.find(&base).map(|p| { let v = query::version_of(&p.name); p.name.strip_suffix(&format!("-{v}")).unwrap_or(&p.name).to_string() }).unwrap_or_else(|| base.clone());
            let name = roots
                .iter()
                .filter_map(|r| store::base_name(r).get(33..))
                .find(|n| n.strip_prefix(&pname).is_some_and(|rest| rest.starts_with('-') && rest[1..].starts_with(|c: char| c.is_ascii_digit())))
                .map_or_else(|| base.clone(), str::to_string);
            everyone.push(profile::Entry { attr: base, name, paths: Vec::new() });
        }
    }
    let user = std::env::var("USER").ok().filter(|u| !u.is_empty() && !u.contains('/') && !u.starts_with('.'));
    let mine = match user {
        Some(u) if !profile::is_root() => Profiles::user(store, &u).current_packages().unwrap_or_default(),
        _ => Vec::new(),
    };
    (mine, everyone)
}

fn installed_place(base: &str, installed: bool, mine: &[profile::Entry], everyone: &[profile::Entry]) -> show::Place {
    let has = |list: &[profile::Entry]| list.iter().any(|e| index::split_version(&e.attr).0 == base);
    match (has(mine), has(everyone)) {
        (true, true) => show::Place::Both,
        (true, false) => show::Place::Yours,
        (false, true) => show::Place::Everyones,
        (false, false) if installed => show::Place::Other,
        _ => show::Place::None,
    }
}

/// `nami search firefox@150`: whether the catalog has that version, when it was current, and how to get it.
fn search_version(index: &Index, base: &str, wanted: &str) -> Result<()> {
    let t = show::Term::out();
    let list = match index.versions(base) {
        Ok(l) => l,
        Err(_) if index.find(base).is_none() => {
            let close = config::typo_matches(index, base);
            print!("{}", show::not_a_package(&t, base, &close));
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let found = match index.get(&format!("{base}@{wanted}")) {
        Ok(p) => {
            let version = query::version_of(&p.name);
            // In its own history or a sibling's, like python312's 3.12.
            let said = |r: &show::Release, as_: Option<&str>| {
                let named = as_.map(|s| format!(", as {s}")).unwrap_or_default();
                match r.until {
                    None if as_.is_some() => format!("In the catalog now{named}."),
                    None => format!("The catalog's own version, {}.", show::span(r.from.as_deref(), None)),
                    Some(_) => format!("Current {}{named}.", show::span(r.from.as_deref(), r.until.as_deref())),
                }
            };
            let mut when = show::releases(&list).iter().find(|r| r.version == version).map(|r| said(r, None));
            if when.is_none() {
                for s in index.siblings(base) {
                    let Ok(sl) = index.versions(s) else { continue };
                    if let Some(r) = show::releases(&sl).iter().find(|r| r.version == version) {
                        when = Some(said(r, Some(s)));
                        break;
                    }
                }
            }
            show::Found::Yes { version, when: when.unwrap_or_else(|| "From an earlier catalog.".into()) }
        }
        Err(_) => show::Found::No { lines: show::lines(&show::releases(&list)).into_iter().map(|l| l.key).collect() },
    };
    print!("{}", show::version_search(&t, base, wanted, &found));
    Ok(())
}

/// python311 is 3.11.x, nodejs_22 22.x, go_1_26 1.26.x; go365 is another program.
fn version_named(suffix: &str, version: &str) -> bool {
    let named: String = suffix.chars().filter(char::is_ascii_digit).collect();
    let digits: String = version.chars().filter(char::is_ascii_digit).collect();
    !named.is_empty() && suffix.trim_start_matches('_').chars().all(|c| c.is_ascii_digit() || c == '_') && digits.starts_with(&named)
}

#[cfg(test)]
mod only_yours_tests {
    use crate::cli::Command;

    fn install(names: &[&str]) -> Command {
        Command::Install { packages: names.iter().map(|s| s.to_string()).collect(), system: false, user: true, json: false, yes: false, why: None }
    }

    #[test]
    fn install_user_refuses_what_sets_up_the_computer_and_says_the_proposal() {
        let root = std::path::Path::new("/nonexistent-nami-root");
        assert!(super::only_yours(root, &install(&["ripgrep", "flathub:org.gimp.GIMP"])).is_ok());
        let e = super::only_yours(root, &install(&["ripgrep", "docker"])).unwrap_err();
        let (code, hint) = crate::errors::classify(&e);
        assert_eq!(code, crate::errors::Code::NeedsAdmin);
        assert!(e.to_string().starts_with("docker is installed for everyone, in system.nami"), "{e}");
        assert_eq!(hint.unwrap(), r#"Ask an administrator for it: nami propose '{"add":{"path":["packages"],"value":"docker"}}' --reason "<why, in a sentence>""#);
        let e = super::only_yours(root, &install(&["docker", "tailscale"])).unwrap_err();
        assert!(crate::errors::classify(&e).1.unwrap().contains(r#"nami propose '[{"add":{"path":["packages"],"value":"docker"}},{"add":"#), "{e}");
        // Without --user, as before.
        let mut plain = install(&["docker"]);
        if let Command::Install { user, .. } = &mut plain {
            *user = false;
        }
        assert!(super::only_yours(root, &plain).is_ok());
    }
}

#[cfg(test)]
mod version_named_tests {
    #[test]
    fn names_match_their_versions() {
        assert!(super::version_named("311", "3.11.17"));
        assert!(super::version_named("_22", "22.23.3"));
        assert!(super::version_named("_1_26", "1.26.8"));
        assert!(!super::version_named("365", "2.0"));
        assert!(!super::version_named("-lts", "1.0"));
    }
}

pub(crate) fn versions(root: &std::path::Path, packages: Vec<String>, json: bool, all: bool) -> Result<()> {
    let store = Store::open_direct_readonly(&root)?;
    let index = Index::load(&store)?;
    let (mine, everyone) = installed_lists(&store, &root, &index);
    let t = show::Term::out();
    let mut all_json = serde_json::Map::new();
    for (n, a) in packages.iter().enumerate() {
        // Flathub keeps only its newest; so do Homebrew's casks.
        let cask = casks::is_cask(a) || (index::MAC && index.find(a).is_none() && casks::find(a).is_some());
        if flathub::is_flathub(a) || cask || crate::formulae::is_formula(a) || crate::appstore::is_appstore(a) {
            all_json.insert(a.clone(), serde_json::json!([]));
            if !json {
                let keeps = if cask {
                    "Homebrew's casks have"
                } else if crate::formulae::is_formula(a) {
                    "Homebrew's formulae have"
                } else if crate::appstore::is_appstore(a) {
                    "The App Store installs"
                } else {
                    "Flathub keeps"
                };
                println!("{}{a}: {keeps} only its newest version.", if n > 0 { "\n" } else { "" });
            }
            continue;
        }
        if crate::conda::is_conda(a) {
            let list = crate::conda::versions(&store, a)?;
            if json {
                all_json.insert(a.clone(), serde_json::json!(list.iter().map(|(v, d)| serde_json::json!({ "version": v, "date": d })).collect::<Vec<_>>()));
                continue;
            }
            println!("{}{a}", if n > 0 { "\n" } else { "" });
            let shown = if all { list.len() } else { 20 };
            for (v, d) in list.iter().take(shown) {
                println!("  {v}  {}", style::out().dim(d));
            }
            if list.len() > shown {
                println!("{}", style::out().dim(&format!("  and {} more: --all", list.len() - shown)));
            }
            continue;
        }
        let swift = crate::langs::parse(a).filter(|s| s.lang == crate::langs::Lang::Swift);
        if swift.is_some() || crate::releases::is_release(a) {
            // (A Swift package's are its tags, which have no day.)
            let list = match &swift {
                Some(s) => crate::langs::swift::versions(&store, s)?.into_iter().map(|(v, p)| (v, String::new(), p)).collect(),
                None => crate::releases::versions(a)?,
            };
            if json {
                all_json.insert(a.clone(), serde_json::json!(list.iter().map(|(v, d, p)| serde_json::json!({ "version": v, "date": d, "prerelease": p })).collect::<Vec<_>>()));
                continue;
            }
            println!("{}{a}", if n > 0 { "\n" } else { "" });
            let shown = if all { list.len() } else { 20 };
            for (v, d, p) in list.iter().take(shown) {
                println!("{}", format!("  {v}  {}{}", style::out().dim(d), if *p { "  prerelease" } else { "" }).trim_end());
            }
            if list.len() > shown {
                println!("{}", style::out().dim(&format!("  and {} more: --all", list.len() - shown)));
            }
            continue;
        }
        let base = index::split_version(a).0;
        let list = index.versions(base)?;
        // Versions kept under their own names: `nodejs: 20` finds nodejs_20's.
        let siblings: Vec<(String, String)> = index
            .siblings(base)
            .into_iter()
            .filter_map(|s| index.get(s).ok().map(|p| (s.to_string(), query::version_of(&p.name))))
            .collect();
        if !json {
            let installed = mine.iter().chain(&everyone).find(|e| index::split_version(&e.attr).0 == base).map(|e| query::version_of(&e.name));
            let v = show::Versions { attr: base, list: &list, installed, siblings: siblings.clone(), all };
            print!("{}{}", if n > 0 { "\n" } else { "" }, show::versions(&t, &v));
        }
        let mut entries: Vec<serde_json::Value> = list.iter().map(|v| serde_json::json!({ "version": v.0, "date": v.1, "nixpkgs": v.2 })).collect();
        for (s, version) in siblings.into_iter().filter(|(s, v)| version_named(s.strip_prefix(base).unwrap_or(s), v)) {
            entries.push(serde_json::json!({ "version": version, "date": "", "nixpkgs": "", "attr": s }));
        }
        all_json.insert(a.clone(), serde_json::json!(entries));
    }
    if json {
        println!("{}", serde_json::Value::Object(all_json));
    }
    Ok(())
}

pub(crate) fn info(root: &std::path::Path, packages: Vec<String>, json: bool, screenshots: bool, all: bool) -> Result<()> {
    let store = Store::open_direct_readonly(&root)?;
    let index = Index::load(&store)?;
    let installed = installed_here(&store, root, &index);
    // Everyone's, for a cask's icon: an app the computer has shows its own.
    let everyone = if index::MAC { Profiles::system(&store).current_packages().unwrap_or_default() } else { Vec::new() };
    let bins = installed_bins(&store);
    let mut items: Vec<query::Item> = Vec::new();
    for a in &packages {
        // An AUR package: the AUR's word on it, and in words what its PKGBUILD at its newest commit does.
        if let Some(n) = crate::aur::name_of(a) {
            let shown = if json {
                crate::aur::info(&store, &[n]).map(|v| items.extend(v.iter().map(|i| crate::aur::item(i, installed.iter().any(|e| e.attr == *a)))))
            } else {
                crate::aur::question(&store, Some(&index), a, None, &crate::aur::Known::default(), "", style::out()).map(|(text, _)| print!("{text}"))
            };
            if let Err(e) = shown {
                eprintln!("{e:#}");
            }
            continue;
        }
        // A tool from a language's registry: the registry's word on it, and how nami builds it.
        if crate::langs::is_lang(a) {
            match crate::langs::info(&store, a) {
                Ok(mut i) => {
                    i.installed = installed.iter().any(|e| e.attr == *a);
                    if json {
                        items.push(i);
                    } else {
                        print!("{}", crate::langs::shown(&i, style::out()));
                    }
                }
                Err(e) => eprintln!("{e:#}"),
            }
            continue;
        }
        // A package of conda-forge: what its newest is, and how much comes with it.
        if crate::conda::is_conda(a) {
            match crate::conda::info(&store, &index, a, style::out()) {
                Ok((mut i, text)) => {
                    i.installed = installed.iter().any(|e| e.attr == *a);
                    if json {
                        items.push(i);
                    } else {
                        print!("{text}");
                    }
                }
                Err(e) => eprintln!("{e:#}"),
            }
            continue;
        }
        // A repository's release: which file of it, and what it's verified by.
        if crate::releases::is_release(a) {
            match crate::releases::info(a, style::out()) {
                Ok((mut i, text)) => {
                    i.installed = installed.iter().any(|e| e.attr == *a);
                    if json {
                        items.push(i);
                    } else {
                        print!("{text}");
                    }
                }
                Err(e) => eprintln!("{e:#}"),
            }
            continue;
        }
        // Someone's repository's: what the community list has of it, else what's installed says.
        if crate::ops::is_remote(a) {
            let listed: Vec<String> = installed.iter().map(|e| e.attr.clone()).collect();
            let found = community::only(&store, Some(&index), "", &listed).into_iter().find(|i| community::without_ref(&i.attr) == community::without_ref(a) && !a.contains('#'));
            match found.or_else(|| query::from_repository(a, &installed, &bins)) {
                Some(i) => items.push(i),
                None if !json => eprintln!("{a} isn't installed. `nami install {a}` shows what it is before it asks."),
                None => {}
            }
            continue;
        }
        if let Some(id) = flathub::id(a) {
            items.extend(flathub::info(id));
            continue;
        }
        // An App Store app: Apple's word on it, by its name or id.
        if crate::appstore::is_appstore(a) {
            match crate::appstore::info(&crate::appstore::normal(a), &installed) {
                Ok(i) => items.push(i),
                Err(why) if !json => eprintln!("{a}: {why}"),
                Err(_) => {}
            }
            continue;
        }
        if let Some(n) = crate::formulae::name(a) {
            match crate::formulae::info(n, &installed) {
                Some(i) => items.push(i),
                None if !json => eprintln!("{n}{}", crate::formulae::NOT_A_FORMULA),
                None => {}
            }
            continue;
        }
        // A cask: `cask:<token>`, or a name nixpkgs has no ready-built Mac build of.
        let token = casks::token(a).or_else(|| (index::MAC && index.get(a).map_or(true, |p| !casks::ready_built(p))).then_some(a.as_str()));
        if let Some(item) = token.and_then(|t| casks::info(t, &installed, &everyone, Some(&index))) {
            items.push(item);
            continue;
        }
        if let Some(t) = casks::token(a) {
            let why = if index::MAC { format!("{t}{}", casks::NOT_A_CASK) } else { if t.contains('/') { format!("{a}: a cask from a tap; nami install {a} shows what it is before it asks") } else { format!("{t}{}", casks::NOT_A_CASK) } };
            if !json {
                eprintln!("{why}");
            }
            continue;
        }
        if let Some(spec) = crate::python_env::parse(a) {
            let pkg = index.get(&spec.python).ok();
            let name = installed.iter().find(|e| e.attr == *a).map(|e| e.name.clone()).or_else(|| pkg.map(|p| p.name.clone())).unwrap_or_default();
            let mut it = query::item(a, pkg, &name, &installed, &bins, Some(&index));
            it.description = Some(spec.about(&it.version));
            items.push(it);
            continue;
        }
        match index.get(a) {
            Ok(p) => items.push(query::item(a, Some(p), &p.name, &installed, &bins, Some(&index))),
            Err(e) if index::split_version(a).1.is_some() => eprintln!("{e:#}"),
            Err(_) if json => {}
            Err(_) => {
                let close = config::typo_matches(&index, a);
                eprint!("{}", show::not_a_package(&show::Term::err(), a, &close));
            }
        }
    }
    if screenshots {
        for i in &mut items {
            i.screenshots = query::fetch_screenshots(store.http(), &i.screenshots);
        }
    }
    crate::effects::add_to(&mut items);
    if json {
        // An app's page offers its other sources: Flathub's same app, a Mac's cask of its name.
        for i in items.iter_mut().filter(|i| i.app && i.source.is_none()) {
            flathub::add_also(i);
            if index::MAC && casks::find(&i.attr).is_some() {
                i.also.push(format!("{}{}", casks::PREFIX, i.attr));
            }
        }
        if let Some(same) = crate::same::load() {
            crate::same::add_to(&mut items, &same);
        }
        println!("{}", serde_json::to_string(&items)?);
    } else {
        let t = show::Term::out();
        let (mine, everyone) = installed_lists(&store, &root, &index);
        for (n, i) in items.iter().enumerate() {
            let base = index::split_version(&i.attr).0;
            let place = installed_place(base, i.installed, &mine, &everyone);
            // Fetched once; offline, it's left out.
            let history = i.source.is_none().then(|| index.versions(base).ok()).flatten().map(|l| show::history_summary(&l));
            let card = show::Card { item: i, place, history, all: all || screenshots };
            print!("{}{}", if n > 0 { "\n" } else { "" }, show::info(&t, &card));
        }
    }
    Ok(())
}

/// The files' packages, for "installed": the computer's, and your own, which an administrator
/// has too.
pub(crate) fn listed_in_files(profiles: &Profiles) -> Vec<String> {
    let mut listed = Vec::new();
    let own = Profiles::personal(profiles.store()).and_then(|p| p.managed_config()).ok().flatten();
    let mut files: Vec<PathBuf> = Vec::new();
    for f in profiles.managed_config().ok().flatten().into_iter().chain(own).chain([system_config()]) {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    for f in files {
        listed.extend(config::listed_packages(&std::fs::read_to_string(&f).unwrap_or_default()).into_iter().map(|(n, _)| n));
    }
    listed
}

/// `nami search --community`: people's recipes alone, every one without a term.
pub(crate) fn search_community(root: &std::path::Path, term: String, json: bool) -> Result<()> {
    let store = Store::open_direct_readonly(root)?;
    let profiles = Profiles::for_current_user(&store)?;
    let index = Index::load(&store).ok();
    let items = community::only(&store, index.as_ref(), &term, &listed_in_files(&profiles));
    if json {
        println!("{}", serde_json::to_string(&items)?);
    } else if items.is_empty() {
        println!("No community packages{}.", if term.trim().is_empty() { " here yet".to_string() } else { format!(" match “{}”", term.trim()) });
    } else {
        let listed = listed_in_files(&profiles);
        print!("{}", show::search(&show::Term::out(), &items, |i| listed.contains(&i.attr), term.trim(), 0));
    }
    Ok(())
}

pub(crate) fn search(root: &std::path::Path, term: String, all: bool, category: Option<String>, json: bool, with_flathub: bool, source: Option<String>) -> Result<()> {
    let with_flathub = with_flathub || source.as_deref() == Some("flathub");
    let store = Store::open_direct_readonly(&root)?;
    let profiles = Profiles::for_current_user(&store)?;
    let index = Index::load(&store)?;
    if let (base, Some(wanted)) = index::split_version(term.trim())
        && !json {
            return search_version(&index, base, wanted);
        }
    let (installed, bins) = (installed_here(&store, root, &index), installed_bins(&store));
    let (mut items, mut hidden) = query::search_counting(&index, &term, all, category.as_deref(), &installed, &bins, !json && !all)?;
    // No app by that name: it's probably a tool or library, so look there too.
    let widened = !all && items.is_empty();
    if widened {
        items = query::search(&index, &term, true, category.as_deref(), &installed, &bins)?;
        hidden = 0;
    }
    if with_flathub && category.is_none() {
        flathub::add_to_search(&mut items, &term, 20);
    }
    // (On Linux: asked for, or once a cask is installed.)
    let casks_too = index::MAC || source.as_deref() == Some("homebrew") || installed.iter().any(casks::is_cask_entry);
    if casks_too && category.is_none() {
        casks::add_to_search(&mut items, &term, 20, &index, &profiles.current_packages().unwrap_or_default(), &Profiles::system(&store).current_packages().unwrap_or_default());
    }
    // Homebrew's formulae where nixpkgs has no such program, then the App Store's apps.
    if category.is_none() {
        let asked = source.as_deref() == Some("homebrew");
        crate::formulae::add_to_search(&mut items, &term, if asked { 40 } else { 10 }, &index, &installed, asked);
    }
    if index::MAC && category.is_none() {
        crate::appstore::add_to_search(&mut items, &term, 10, &Profiles::personal(&store).and_then(|p| p.current_packages()).unwrap_or_default());
    }
    // People's recipes, after the catalog's: what their files list is installed.
    if category.is_none() {
        let listed = listed_in_files(&profiles);
        community::add_to_search(&store, Some(&index), &mut items, &term, 10, &listed);
    }
    // The AUR's, built here: asked for, or after the others in what's said on a terminal.
    let aur_asked = source.as_deref() == Some(crate::aur::SOURCE);
    if category.is_none() && (aur_asked || (!json && source.is_none())) && crate::aur::here().is_ok() {
        crate::aur::add_to_search(&store, &mut items, &term, if aur_asked { 40 } else { 5 }, &listed_in_files(&profiles), aur_asked);
    }
    // Languages' registries (PyPI, npm, crates.io, Go, RubyGems, NuGet, Hackage, LuaRocks): asked for, or on a terminal
    // each one's package of exactly that name.
    let lang_asked = source.as_deref().and_then(crate::langs::Lang::by_source).is_some();
    if category.is_none() && (lang_asked || (!json && source.is_none())) {
        crate::langs::add_to_search(&store, &mut items, &term, source.as_deref().filter(|_| lang_asked), &listed_in_files(&profiles), lang_asked);
    }
    // Repositories with releases: only when asked for.
    if let (None, Some(f)) = (&category, source.as_deref().and_then(crate::releases::Forge::by_source)) {
        match crate::releases::search(f, &term, 30) {
            Ok(mut found) => {
                let listed = listed_in_files(&profiles);
                found.iter_mut().for_each(|i| i.installed = listed.iter().any(|l| crate::releases::parse(l).is_some_and(|a| a.plain() == i.attr)));
                items.extend(found);
            }
            Err(e) => eprintln!("{}: {e:#}", f.called()),
        }
    }
    // conda-forge's: only when asked for (its index is a download of its own).
    if category.is_none() && source.as_deref() == Some(crate::conda::SOURCE) {
        match crate::conda::search(&store, &term, 30) {
            Ok(mut found) => {
                let listed = listed_in_files(&profiles);
                found.iter_mut().for_each(|i| i.installed = listed.iter().any(|l| crate::conda::parse(l).is_some_and(|a| i.attr.strip_prefix("conda:") == Some(a.name.as_str()))));
                items.extend(found);
            }
            Err(e) => eprintln!("conda: {e:#}"),
        }
    }
    crate::effects::add_to(&mut items);
    if let Some(src) = source.as_deref() {
        items.retain(|i| match src {
            "nixpkgs" => matches!(show::source_tag(i), "nixpkgs" | "nami"),
            "homebrew" => matches!(i.source.as_deref(), Some(casks::SOURCE | crate::formulae::SOURCE)),
            // (A community package's tag is github too.)
            other if crate::releases::Forge::by_source(other).is_some() => i.source.as_deref() == Some(other),
            other => i.source.as_deref() == Some(other) || show::source_tag(i) == other,
        });
    }
    if json {
        // The same program from more than one source, as namios.dev's search has it.
        if let Some(same) = crate::same::load() {
            crate::same::add_to(&mut items, &same);
        }
        println!("{}", serde_json::to_string(&items)?);
    } else {
        let t = show::Term::out();
        if items.is_empty() {
            let close = if term.trim().is_empty() { Vec::new() } else { config::typo_matches(&index, &term.trim().to_lowercase()) };
            print!("{}", show::nothing_found(&t, term.trim(), category.as_deref(), &close, with_flathub));
            return Ok(());
        }
        if widened && items.iter().any(|i| i.source.is_none()) {
            eprintln!("{}", style::err().dim("No apps match; these are command-line tools and libraries."));
        }
        let (mine, everyone) = installed_lists(&store, &root, &index);
        let has = |i: &query::Item| i.installed || installed_place(index::split_version(&i.attr).0, false, &mine, &everyone) != show::Place::None;
        print!("{}", show::search(&t, &items, has, term.trim(), hidden));
    }
    Ok(())
}

pub(crate) fn install(store: &Store, profiles: &Profiles, packages: Vec<String>) -> Result<()> {
    // A community package said yes to at a commit: listed by its address, pinned at that commit.
    let mut approved = Vec::new();
    let mut aur_approved: Vec<(String, String)> = Vec::new();
    let mut lang_approved: Vec<(String, String)> = Vec::new();
    let packages: Vec<String> = packages
        .into_iter()
        .map(|p| match community::split_approved(&p) {
            (a, Some(c)) => {
                approved.push((a.to_string(), c.to_string(), p.clone()));
                a.to_string()
            }
            // An AUR package said yes to at a commit: nami.lock gets that commit before the apply.
            _ if crate::aur::is_aur(&p) && crate::aur::split_approved(&p).1.is_some() => {
                let (a, c) = crate::aur::split_approved(&p);
                aur_approved.push((a.to_string(), c.unwrap_or_default().to_string()));
                a.to_string()
            }
            // A language's package said yes to at a version: nami.lock gets that version before the apply.
            _ if crate::langs::split_approved(&p).1.is_some() => {
                let (a, v) = crate::langs::split_approved(&p);
                lang_approved.push((a.to_string(), v.unwrap_or_default().to_string()));
                a.to_string()
            }
            // A flake's package said yes to at a commit: built at that commit, which nami.lock keeps.
            _ if crate::flake::split_approved(&p).1.is_some() => {
                let (a, c) = crate::flake::split_approved(&p);
                crate::flake::approve(a, c.unwrap_or_default());
                a.to_string()
            }
            // A tap's formula said yes to at a commit: poured at that commit, which nami.lock keeps.
            _ if crate::formulae::split_approved(&p).1.is_some() => {
                let (a, c) = crate::formulae::split_approved(&p);
                crate::formulae::approve(a, c.unwrap_or_default());
                a.to_string()
            }
            // An App Store app by its name is written as the name's slug (`appstore:final-cut-pro`).
            _ if crate::appstore::is_appstore(&p) => crate::appstore::normal(&p),
            // A tap's cask said yes to at a commit: set up at that commit, which nami.lock keeps.
            _ => match casks::split_approved(&p) {
                (a, Some(c)) => {
                    casks::approve(a, c);
                    a.to_string()
                }
                _ => p,
            },
        })
        .collect();
    // As written into the file (`nixpkgs:ripgrep` stays so), and as nami goes on with it.
    let written = packages;
    let packages: Vec<String> = written.iter().map(|p| index::strip_nixpkgs(p).to_string()).collect();
    packages.iter().filter(|p| crate::flake::may_be(p)).for_each(|p| crate::flake::give(p));
    for p in packages.iter().filter(|p| crate::releases::is_release(p)) {
        if let Some((message, hint)) = crate::releases::problem(p) {
            return Err(errors::coded_hint(errors::Code::InvalidFile, format!("{message}; nothing was changed"), hint));
        }
    }
    for p in packages.iter().filter(|p| crate::conda::is_conda(p)) {
        if let Some((message, hint)) = crate::conda::problem(p) {
            return Err(errors::coded_hint(errors::Code::InvalidFile, format!("{message}; nothing was changed"), hint));
        }
    }
    let managed = match profiles.managed_config()? {
        None if profiles.is_system() && profile::is_root() => Some(ensure_system_config(&profiles)?),
        None if !profiles.is_system() => Some(ensure_user_config(&profiles)?),
        m => m,
    };
    // system.nami by the name `nami apply` says, not its config repo folder.
    let managed = managed.map(|f| if is_system_config(&f) { system_config() } else { f });
    if let Some(file) = managed {
        let dir = base_of(&file);
        // On namiOS, what sets up the computer comes with its setup package, as Settings' add-ons do.
        if profiles.is_system() && crate::nami_os::here() {
            let setups: Vec<String> = packages.iter().filter(|p| new::sets_up_system(p)).cloned().collect();
            new::copy_packages(&dir, &setups)?;
        }
        // nami's own apps, which no catalog has: their recipe as this nami has it.
        if profiles.is_system() {
            for p in packages.iter().filter(|p| new::is_own_app(p)) {
                let shared = config::packages_dir(&dir).unwrap_or_else(|| dir.join(config::PACKAGES_DIR));
                new::write_package(&shared, p)?;
            }
        }
        // A cask nami can't install yet, like one with steps run as it's installed, isn't written into the file.
        if index::MAC || packages.iter().any(|p| casks::is_cask(p)) {
            let index = Index::load(&store).ok();
            for w in casks::want(&packages, index.as_ref(), |t| index::MAC && casks::known(t) == Some(true)) {
                if let Some(why) = casks::find(&w.token).and_then(|s| s.refusal.clone()) {
                    return Err(errors::coded_hint(errors::Code::Unsupported, format!("{}; nothing was changed", why.trim_end_matches('.')), "`nami search <word>` finds the apps nami can install."));
                }
            }
        }
        let text = crate::convert::started(&file, &std::fs::read_to_string(&file).unwrap_or_default());
        let listed = config::listed_packages(&text);
        let mut ops = Vec::new();
        for p in &written {
            let name = config_name(p, &dir);
            if !listed.iter().any(|(have, _)| config::same_package(have, &name, &dir)) {
                ops.extend(config::add_package(&text, &name)?);
            }
        }
        let lock = crate::lock::path_for(&file);
        let names: Vec<String> = listed.iter().map(|(n, _)| n.clone()).collect();
        // A community package's yes is to a commit: refused without one, unless the file has it, and
        // pinned before the file is read with it below, which would pin its repo's newest. An
        // install that then fails leaves no pin behind.
        let mut pins = Pins::of(&lock);
        for p in packages.iter().filter(|p| community::is_recipe_address(p) && !approved.iter().any(|(a, _, _)| a == *p)) {
            refuse_unshown_community(store, p, &names, &lock, profiles.is_system())?;
        }
        for (address, commit, whole) in &approved {
            let shown = community::show_at(store, address, profiles.is_system(), Some(commit), Some(&lock))?;
            if let Some(b) = &shown.blocked {
                return Err(crate::blocked::refusal(b));
            }
            // The other repos' packages it lists: at the commits they were shown at too, or none.
            if !shown.yes().eq_ignore_ascii_case(whole) {
                return Err(errors::coded_hint(errors::Code::NeedsInput, format!("a package that {address} lists changed since you were asked; nothing was changed"), format!("`nami install {address}` shows it as it is now.")));
            }
            crate::layers::pin_approved(&lock, address, commit)?;
            for (a, c) in shown.others() {
                crate::layers::pin_approved(&lock, a, c)?;
            }
        }
        // A name the catalog doesn't have isn't written into the file: an apply would leave it out and go on.
        if let Ok(index) = Index::load(&store) {
            let mut after = text.clone();
            for op in &ops {
                after = config_edit::apply(&after, op)?;
            }
            let tier = if profiles.is_system() { config::Tier::System } else { config::Tier::User };
            let before: Vec<String> = config::check_tier(&text, &dir, Some(&index), tier).into_iter().map(|d| d.message).collect();
            let new: Vec<config::Diagnostic> = config::check_tier(&after, &dir, Some(&index), tier).into_iter().filter(|d| !before.contains(&d.message)).collect();
            if let Some(d) = new.iter().find(|d| d.message.ends_with(" isn't in the catalog") || d.message.ends_with(casks::NOT_A_CASK) || d.message.ends_with(crate::formulae::NOT_A_FORMULA)) {
                let name = d.message.trim_end_matches(" isn't in the catalog").trim_end_matches(casks::NOT_A_CASK).trim_end_matches(crate::formulae::NOT_A_FORMULA);
                return Err(errors::coded_hint(errors::Code::NotFound, format!("{}; nothing was changed", d.message), d.hint.clone().unwrap_or_else(|| format!("`nami search {name}` looks for it."))));
            }
            if let Some(d) = new.iter().find(|d| d.severity == config::Severity::Error && d.message.contains("Homebrew's casks have only")) {
                return Err(errors::coded_hint(errors::Code::NotFound, format!("{}; nothing was changed", d.message), d.hint.clone().unwrap_or_else(|| "`nami info cask:<token>` says its newest version.".into())));
            }
        }
        // A flake's, given with `--yes` and no commit: refused the same way.
        for p in packages.iter().filter(|p| crate::flake::may_be(p) && crate::flake::approved(p).is_none() && !crate::flake::is_listed(&names, p)) {
            if let Some(a) = crate::flake::asked(store, p)? {
                eprint!("{}", a.said);
                return Err(crate::flake::refusal(p, &a, true));
            }
        }
        // `--yes aur:x` without the commit it was shown at (one the daemon was handed too):
        // refused before anything changes, unless the file has it at a commit already.
        for p in packages.iter().filter(|p| crate::aur::is_aur(p) && !aur_approved.iter().any(|(e, _)| e == *p)) {
            refuse_unshown_aur(store, p, &names, &lock, &file, profiles.is_system())?;
        }
        // (What nami.lock had for them: put back if the install fails, so a yes to something
        // that didn't install isn't left in it.)
        let aur_entries: Vec<String> = packages.iter().filter(|p| crate::aur::is_aur(p)).cloned().collect();
        let aur_before: Vec<(String, Option<crate::lock::Locked>)> = match aur_entries.is_empty() {
            true => Vec::new(),
            false => {
                let l = crate::lock::load(&lock)?;
                aur_entries.iter().map(|e| (e.clone(), l.packages.get(e).cloned())).collect()
            }
        };
        for (entry, commit) in &aur_approved {
            crate::aur::pin_approved(store, &lock, entry, commit)?;
        }
        for (entry, version) in &lang_approved {
            crate::langs::pin_approved(&lock, entry, version)?;
        }
        tell::set_intent(tell::Intent::Install { names: packages.clone(), file: said_file(&file, &profiles), written: !ops.is_empty() });
        let applied = edit_and_apply(&store, &profiles, &file, &ops, false);
        if applied.is_err()
            && !aur_before.is_empty()
            && let Ok(mut l) = crate::lock::load(&lock)
        {
            for (entry, had) in aur_before {
                match had {
                    Some(h) => l.packages.insert(entry, h),
                    None => l.packages.remove(&entry),
                };
            }
            let _ = crate::lock::save(&lock, &l);
        }
        pins.keep = applied.is_ok();
        drop(pins);
        return applied;
    }
    let before = profiles.current_generation();
    let index = Index::load(&store)?;
    tell::set_intent(tell::Intent::Install { names: packages.clone(), file: "your profile".into(), written: false });
    report(&profiles, before, ops::install(&store, &profiles, &index, &packages)?)?;
    finish(std::path::Path::new("your apps"), &profiles);
    Ok(())
}

pub(crate) fn remove(store: &Store, profiles: &Profiles, packages: Vec<String>) -> Result<()> {
    let packages: Vec<String> = packages.into_iter().map(|p| if crate::appstore::is_appstore(&p) { crate::appstore::normal(&p) } else { p }).collect();
    let managed = match profiles.managed_config()? {
        None if profiles.is_system() && profile::is_root() && system_config().exists() => Some(system_config()),
        m => m,
    };
    if let Some(file) = managed {
        let dir = base_of(&file);
        let text = std::fs::read_to_string(&file)?;
        let mut ops = Vec::new();
        for p in &packages {
            // `firefox` removes it at whatever version the file asks for.
            let name = config_name(p, &dir);
            let mut these = config::remove_package_in(&text, &name, &dir);
            // A cask may be listed as `cask:iterm2` or `iterm2`.
            if these.is_empty() && index::MAC {
                let other = casks::token(&name).map(String::from).unwrap_or_else(|| format!("{}{name}", casks::PREFIX));
                these = config::remove_package_in(&text, &other, &dir);
            }
            if let ([(on, line), ..], true) = (config::only_elsewhere(&text, &name).as_slice(), these.is_empty()) {
                return Err(errors::coded_hint(errors::Code::NotFound, format!("{name} isn't installed here: {} lists it on line {line}, in {on}, which isn't for this computer; nothing was changed", said_file(&file, &profiles)), "Take that line out of the file, or remove the package on a computer the block is for."));
            }
            if these.is_empty() {
                return Err(errors::coded_hint(errors::Code::NotFound, format!("{name} isn't installed: {} doesn't list it, so there's nothing to remove", said_file(&file, &profiles)), "`nami list` shows what's installed."));
            }
            ops.extend(these);
        }
        // What goes with them: their units, files, shell lines and groups, exactly.
        let system = profiles.is_system();
        for p in &packages {
            let name = config_name(p, &dir);
            let text = if community::is_recipe_address(&name) {
                crate::layers::pinned_folder(&crate::lock::path_for(&file), &name).and_then(|d| std::fs::read_to_string(crate::oldnames::find_in(&d, crate::build::RECIPE_FILE)).ok())
            } else if crate::build::Builder::is_recipe(&name) {
                std::fs::read_to_string(crate::oldnames::find_in(&dir.join(&name), crate::build::RECIPE_FILE)).ok()
            } else {
                None
            };
            let effects = match text {
                Some(t) => {
                    let scope = if system { crate::effects::Scope::System } else { crate::effects::Scope::User };
                    crate::effects::here(crate::effects::of_text(&t, scope, index::MAC), crate::nami_os::here(), !matches!(crate::services::backend(store.root()), crate::services::Backend::Unsupported(_)))
                }
                None => crate::effects::of_catalog(&name),
            };
            let gone: Vec<String> = effects.iter().filter_map(crate::effects::removed_line).collect();
            if !gone.is_empty() {
                eprintln!("{}", style::err().bold(&format!("Removing {} takes away:", community::folder_name(&name).unwrap_or_else(|| index::split_version(&name).0.to_string()))));
                for g in gone {
                    eprintln!("  {g}");
                }
            }
        }
        tell::set_intent(tell::Intent::Remove { names: packages.clone(), file: said_file(&file, &profiles) });
        return edit_and_apply(&store, &profiles, &file, &ops, false);
    }
    let before = profiles.current_generation();
    tell::set_intent(tell::Intent::Remove { names: packages.clone(), file: "your profile".into() });
    report(&profiles, before, ops::remove(&profiles, &Index::load(&store)?, &packages)?)?;
    finish(std::path::Path::new("your apps"), &profiles);
    Ok(())
}

pub(crate) fn upgrade(store: &Store, profiles: &Profiles, dry_run: bool, json: bool, only_flathub: bool) -> Result<()> {
    let before = profiles.current_generation();
    let index = Index::load(&store)?;
    // Homebrew's casks included, but not those that update themselves.
    let mut ups: Vec<query::Update> = if only_flathub { Vec::new() } else { ops::updates(&profiles, &index)? };
    // Flathub apps are each person's, never the computer's.
    if dry_run && !profiles.is_system() {
        let mine = profiles.current()?.map(|m| m.packages).unwrap_or_default();
        ups.extend(flathub::updates(&mine).into_iter().map(|(attr, from, to)| query::Update { attr, from, to }));
    }
    // AUR packages with another version there: their upgrade shows it and asks.
    if dry_run && !only_flathub {
        ups.extend(crate::aur::updates(store, &profiles.current_packages()?).into_iter().map(|(attr, from, to)| query::Update { attr, from, to }));
    }
    // Programs from repositories' releases with a newer one.
    if dry_run && !only_flathub {
        ups.extend(crate::releases::updates(&profiles.current_packages()?).into_iter().map(|(attr, from, to)| query::Update { attr, from, to }));
    }
    if dry_run && !only_flathub {
        ups.extend(crate::conda::updates(store, &profiles.current_packages()?).into_iter().map(|(attr, from, to)| query::Update { attr, from, to }));
    }
    if json && dry_run {
        println!("{}", serde_json::to_string(&ups)?);
        return Ok(());
    }
    if !dry_run {
        tell::set_intent(tell::Intent::Upgrade);
        if let Some(file) = profiles.managed_config()? {
            apply_config(&store, &profiles, &file, false, true)?;
            return upgrade_flathub(&store);
        }
    }
    let paint = style::out();
    if dry_run && ups.is_empty() {
        println!("{}", paint.line("✓ Everything is up to date"));
    } else if dry_run {
        println!("{}", paint.line("Updates"));
        for u in &ups {
            println!("{}", paint.line(&format!("  ~ {} {} → {}", u.attr, u.from, u.to)));
        }
        println!("{}", paint.line(&format!("Dry run · {} · nami upgrade", tell::count(ups.len(), "update", "updates"))));
    }
    if !dry_run {
        report(&profiles, before, ops::upgrade(&store, &profiles, &index)?)?;
        finish(std::path::Path::new("your apps"), &profiles);
        upgrade_flathub(&store)?;
    }
    Ok(())
}

/// What system.nami lists, where the computer has no profile of its own (namiOS, whose
/// whole system the file is).
fn listed_for_everyone(store: &Store, index: Option<&Index>) -> Vec<query::Item> {
    let file = Profiles::system(store).managed_config().ok().flatten().or_else(|| Some(system_config()).filter(|f| f.exists()));
    let listed = file.and_then(|f| config::load(&f).ok()).map(|c| c.packages).unwrap_or_default();
    listed
        .iter()
        .map(|p| {
            let pkg = index.and_then(|i| i.get(p).ok());
            let entry = profile::Entry { attr: p.clone(), name: pkg.map(|p| p.name.clone()).unwrap_or_default(), paths: Vec::new() };
            query::item(p, pkg, &entry.name, std::slice::from_ref(&entry), &[], index)
        })
        .collect()
}

pub(crate) fn list(store: &Store, profiles: &Profiles, json: bool) -> Result<()> {
    let index = Index::load(&store).ok();
    let items = query::list(index.as_ref(), &profiles)?;
    if json {
        // Both, as the text has them, each saying whose it is.
        let (mine, mut everyone) = if !profiles.is_system() {
            (items, query::list(index.as_ref(), &Profiles::system(store)).unwrap_or_default())
        } else if profile::is_root() {
            (Vec::new(), items)
        } else {
            (query::list(index.as_ref(), &Profiles::personal(store)?)?, items)
        };
        if everyone.is_empty() && !profile::is_root() {
            everyone = listed_for_everyone(store, index.as_ref());
        }
        let mut all = Vec::new();
        for (whose, list) in [("you", mine), ("everyone", everyone)] {
            for i in list {
                let mut v = serde_json::to_value(&i)?;
                v["for"] = whose.into();
                all.push(v);
            }
        }
        println!("{}", serde_json::Value::Array(all));
        return Ok(());
    }
    let row = |i: &query::Item| {
        let (name, pin) = index::split_version(&i.attr);
        show::Row { name: name.to_string(), pin: pin.map(String::from), version: i.version.clone(), about: show::about(i) }
    };
    let mut groups: Vec<(String, Vec<show::Row>)> = Vec::new();
    let mut flathub = Vec::new();
    let mut split = |items: Vec<query::Item>| -> Vec<show::Row> {
        let (fl, rest): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.source.as_deref() == Some("flathub") || flathub::is_flathub(&i.attr));
        flathub.extend(fl.iter().map(row));
        rest.iter().map(row).collect()
    };
    let mine_title = format!("Yours · {}", personal_config().file_name().map_or("user.nami".into(), |n| n.to_string_lossy().into_owned()));
    let computer = Profiles::system(&store);
    let (everyone_items, mine_items) = if profiles.is_system() {
        (items, if profile::is_root() { Vec::new() } else { query::list(index.as_ref(), &Profiles::personal(&store)?)? })
    } else {
        (query::list(index.as_ref(), &computer).unwrap_or_default(), items)
    };
    {
        let mut everyone = split(everyone_items);
        if everyone.is_empty() {
            everyone.extend(listed_for_everyone(store, index.as_ref()).iter().map(row));
        }
        groups.push(("System · system.nami".into(), everyone));
        if !profile::is_root() {
            let mine = split(mine_items);
            groups.push((mine_title, mine));
        }
    }
    groups.push(("Yours, from Flathub".into(), flathub));
    if !profile::is_root() {
        let downloads = foreign::records(&foreign::Places::here()).into_iter().map(|r| show::Row { name: r.name, pin: None, version: r.version, about: r.summary.unwrap_or(r.format) }).collect();
        groups.push(("Yours, downloaded · .deb, .rpm, AppImage".into(), downloads));
    }
    print!("{}", show::list(&show::Term::out(), &groups));
    Ok(())
}

/// Whether installing `p` asks first: a community package always, one with effects here too.
pub(crate) fn asks_first(p: &str) -> bool {
    // A cask from someone's tap, the first time: its tap's owner is trusted from then on.
    if casks::is_tap_entry(p) || crate::formulae::is_tap_entry(p) {
        return true;
    }
    // One of Homebrew's casks that runs steps as it's installed: they're shown, and a yes is to them.
    if index::MAC && api_cask_asks(p) {
        return true;
    }
    if crate::aur::is_aur(p) || (crate::flake::may_be(p) && crate::flake::split_approved(p).1.is_none()) {
        return true;
    }
    // Where the registry's code may run as it's built: a crate's build scripts, a gem's
    // extension, Template Haskell, a rock's Makefile (asked about only when the resolution has one).
    if crate::langs::lang_of(p).is_some_and(|l| l.may_ask()) {
        return true;
    }
    let p = index::strip_nixpkgs(community::split_approved(p).0);
    community::is_recipe_address(p) || (config::is_plain_entry(p) && !crate::effects::of_catalog(p).is_empty())
}

/// An AUR package, asked about before it's installed: what its PKGBUILD runs and fetches, what's
/// left out, and each AUR package and git commit it needs, at the commits that will be built;
/// No by default. Listed and in nami.lock already, nothing's asked (the apply asks about
/// anything new). Returns the entry to install, carrying what was said yes to.
fn confirm_aur(store: &Store, given: &str, listed: &[String], lock: &std::path::Path, file: &std::path::Path, system: bool, terminal: bool) -> Result<String> {
    confirm_aur_said(store, given, listed, lock, file, system, terminal, false)
}

/// `nami install --yes aur:x` with no `#approved=`: what it does, and the command that says yes
/// to exactly that, as without a terminal; nothing installs a PKGBUILD nobody was shown. One
/// already in the file at a commit in nami.lock goes on as it is.
fn refuse_unshown_aur(store: &Store, given: &str, listed: &[String], lock: &std::path::Path, file: &std::path::Path, system: bool) -> Result<()> {
    if !crate::aur::is_aur(given) || crate::aur::split_approved(given).1.is_some() {
        return Ok(());
    }
    confirm_aur_said(store, given, listed, lock, file, system, false, true).map(drop)
}

/// The repos nami.lock has pinned, put back as they were unless what needed others worked.
struct Pins {
    lock: PathBuf,
    were: Option<std::collections::BTreeMap<String, crate::layers::Pin>>,
    keep: bool,
}

impl Pins {
    fn of(lock: &std::path::Path) -> Pins {
        Pins { lock: lock.to_path_buf(), were: crate::lock::load(lock).ok().map(|l| l.layers), keep: false }
    }
}

impl Drop for Pins {
    fn drop(&mut self) {
        let Some(were) = self.were.take().filter(|_| !self.keep) else { return };
        if let Ok(mut l) = crate::lock::load(&self.lock)
            && l.layers != were
        {
            l.layers = were;
            let _ = crate::lock::save(&self.lock, &l);
        }
    }
}

/// A community package given with no `#approved=`: what it does, and the command that says yes
/// to exactly that. One already in the file whose repo is in nami.lock goes on at that commit.
fn refuse_unshown_community(store: &Store, given: &str, listed: &[String], lock: &std::path::Path, system: bool) -> Result<()> {
    let (p, carried) = community::split_approved(index::strip_nixpkgs(given));
    if !community::is_recipe_address(p) || carried.is_some() || (listed.iter().any(|l| l == p) && crate::layers::pinned_rev(lock, p).is_some()) {
        return Ok(());
    }
    let mut shown = community::show_at(store, p, system, None, Some(lock))?;
    shown.have = community::have(&shown, listed);
    if let Some(b) = &shown.blocked {
        return Err(crate::blocked::refusal(b));
    }
    eprint!("{}", community::said(&shown, style::err()));
    Err(community_refusal(p, &shown.yes(), true))
}

/// A community package not installed without a terminal (`yes`: `--yes` without the commit),
/// with the command that says yes to what was shown.
fn community_refusal(p: &str, approved: &str, yes: bool) -> anyhow::Error {
    let why = if yes { ": --yes needs the commit shown above" } else { "" };
    errors::coded_hint(errors::Code::NeedsInput, format!("{p} is a community package, from someone's repo{why}; nothing was changed"), format!("Read what it does above, then: nami install --yes {approved}"))
}

#[cfg(test)]
mod community_yes {
    use super::*;

    #[test]
    fn a_yes_alone_needs_the_commit_unless_its_listed_and_pinned() {
        let d = std::env::temp_dir().join(format!("nami-community-yes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let store = Store::open_direct(&d.join("root"), false).unwrap();
        let (lock, p) = (d.join("nami.lock"), "github:ada/p/packages/x");
        let c = "a".repeat(40);
        // (These two look nothing up: there's no network here to do it with.)
        refuse_unshown_community(&store, &community::approved(p, &c), &[], &lock, false).unwrap();
        refuse_unshown_community(&store, "ripgrep", &[], &lock, false).unwrap();
        crate::layers::pin_approved(&lock, p, &c).unwrap();
        refuse_unshown_community(&store, p, &[p.to_string()], &lock, false).unwrap();
        // Pins made for an install that didn't work go again.
        let more = |keep: bool| {
            let mut pins = Pins::of(&lock);
            crate::layers::pin_approved(&lock, "github:bob/q/packages/y", &c).unwrap();
            pins.keep = keep;
            drop(pins);
            crate::lock::load(&lock).unwrap().layers.len()
        };
        assert_eq!((more(false), more(true)), (1, 2));
        let e = community_refusal(p, &community::approved(p, &c), true);
        assert_eq!(e.to_string(), format!("{p} is a community package, from someone's repo: --yes needs the commit shown above; nothing was changed"));
        let v = errors::json_with_args(&e, &["install".into(), "--yes".into(), p.into()]);
        assert_eq!(v["error"]["reason"], "needs_approval");
        assert!(v["error"]["fix"]["command"].as_str().unwrap().contains(&format!("{p}#approved={c}")), "{v}");
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// The same, `nami install --yes` as typed: entries without the commit they were shown at
/// refused before anything else happens (the daemon, the store's lock).
pub(crate) fn refuse_unshown(root: &std::path::Path, packages: &[String], system: bool) -> Result<()> {
    let bare: Vec<&String> = packages.iter().filter(|p| crate::aur::is_aur(p) && crate::aur::split_approved(p).1.is_none()).collect();
    // A tap's cask without a yes to its file: refused if nami installs it by running that file.
    let casks: Vec<&String> = packages.iter().filter(|p| unshown_tap_cask(p) || (index::MAC && ((system && casks::is_tap_entry(p)) || api_cask(p)))).collect();
    let community: Vec<&String> = packages.iter().filter(|p| matches!(community::split_approved(index::strip_nixpkgs(p)), (a, None) if community::is_recipe_address(a))).collect();
    if bare.is_empty() && casks.is_empty() && community.is_empty() {
        return Ok(());
    }
    let (file, listed, lock) = asked_file(root, system);
    for p in casks {
        let entry = casks::split_approved(p).0;
        let l = crate::lock::load(&lock).ok();
        let locked = l.as_ref().and_then(|l| l.packages.get(entry)).and_then(casks::locked_file);
        let listed_here = listed.iter().any(|x| x == entry);
        if casks::is_tap_entry(p) {
            casks::refuse_unshown(p, listed_here, locked, system)?;
        } else {
            casks::refuse_unshown_api(p, listed_here, locked, system)?;
        }
    }
    if bare.is_empty() && community.is_empty() {
        return Ok(());
    }
    let store = Store::open_to_look(root)?;
    for p in community {
        refuse_unshown_community(&store, p, &listed, &lock, system)?;
    }
    for p in bare {
        refuse_unshown_aur(&store, p, &listed, &lock, &file, system)?;
    }
    Ok(())
}

/// One of Homebrew's own casks, by `cask:<token>` (it may run steps as it's installed).
fn api_cask(p: &str) -> bool {
    casks::is_cask(p) && !casks::is_tap_entry(p)
}

/// One of Homebrew's own casks that Homebrew's list says runs steps (or its file) as it's
/// installed, by `cask:<token>`.
fn api_cask_asks(p: &str) -> bool {
    api_cask(p) && casks::token(casks::split_approved(p).0).and_then(casks::find).is_some_and(|s| s.asks)
}

/// A tap's cask entry without a yes to a file (`#approved=<commit>-<digest>`).
fn unshown_tap_cask(p: &str) -> bool {
    casks::is_tap_entry(p) && casks::split_approved(p).1.and_then(casks::Said::parse).is_none_or(|s| s.file.is_none())
}

/// The file an install goes into, what it lists, and its nami.lock.
pub(crate) fn asked_file(root: &std::path::Path, system: bool) -> (PathBuf, Vec<String>, PathBuf) {
    let file = if system { system_config() } else { Store::open_direct_readonly(root).ok().and_then(|s| Profiles::personal(&s).ok()?.managed_config().ok().flatten()).unwrap_or_else(personal_config) };
    let listed: Vec<String> = config::listed_packages(&std::fs::read_to_string(&file).unwrap_or_default()).into_iter().map(|(n, _)| n).collect();
    let lock = crate::lock::path_for(&file);
    (file, listed, lock)
}

#[allow(clippy::too_many_arguments)]
fn confirm_aur_said(store: &Store, given: &str, listed: &[String], lock: &std::path::Path, file: &std::path::Path, system: bool, terminal: bool, yes: bool) -> Result<String> {
    use std::io::Write;
    let (p, carried) = crate::aur::split_approved(given);
    let l = crate::lock::load(lock).ok();
    let locked = l.as_ref().and_then(|l| l.packages.get(p));
    if carried.is_none() && listed.iter().any(|l| l == p) && locked.is_some_and(|e| e.rev.is_some()) {
        return Ok(given.to_string());
    }
    let pinned = carried.map(|c| c.split('-').next().unwrap_or(c).to_string()).or_else(|| locked.and_then(|e| e.rev.clone()));
    let known = match (l.as_ref(), locked) {
        (Some(l), Some(e)) => crate::aur::Known::of(l.downloads.get(p).map(Vec::as_slice).unwrap_or_default(), &e.inputs),
        _ => crate::aur::Known::default(),
    };
    let shown_file = if system { config::SYSTEM_FILE.to_string() } else { file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| config::USER_FILE.into()) };
    let index = Index::load(store).ok();
    let (text, approval) = crate::aur::question(store, index.as_ref(), p, pinned.as_deref(), &known, &shown_file, style::err())?;
    eprint!("{text}");
    let approved = approval.token();
    if !terminal {
        return Err(aur_refusal(p, &approved, yes));
    }
    eprint!("Build and install {} from the AUR? [y/N] ", crate::aur::name_of(p).unwrap_or(p));
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        anyhow::bail!("not installed; nothing was changed");
    }
    crate::aur::remember(&approval);
    Ok(approved)
}

/// An AUR package not installed without a terminal (`yes`: `--yes` without the commit), with
/// the command that says yes to what was shown (`approved`, `aur:x#approved=...`).
fn aur_refusal(p: &str, approved: &str, yes: bool) -> anyhow::Error {
    let why = if yes { ": --yes needs the commit shown above" } else { "" };
    errors::coded_hint(
        errors::Code::NeedsInput,
        format!("{p} is from the AUR, built here from someone's PKGBUILD{why}; nothing was changed"),
        format!("Read what it does above, then: nami install --yes {approved}"),
    )
}

#[cfg(test)]
mod aur_refusal_tests {
    #[test]
    fn bare_yes_is_refused_with_the_command_that_says_yes() {
        let approved = format!("aur:tmatrix#approved={}", "a".repeat(40));
        let e = super::aur_refusal("aur:tmatrix", &approved, true);
        assert!(e.to_string().contains("--yes needs the commit shown above; nothing was changed"), "{e}");
        // As data: the fix is the command typed, with the commit.
        let args: Vec<String> = ["install", "--yes", "--json", "aur:tmatrix"].map(String::from).to_vec();
        let v = crate::errors::json_with_args(&e, &args);
        assert_eq!(v["error"]["reason"], "needs_approval");
        let fix = v["error"]["fix"]["command"].as_str().unwrap_or_default();
        assert!(fix.starts_with("nami install --yes --json ") && fix.contains(&approved) && !fix.contains("aur:tmatrix "), "{fix}");
        assert_eq!(v["error"]["fix"]["approved"], approved.as_str());
        // Without --yes (no terminal): the same command, its own words.
        let e = super::aur_refusal("aur:tmatrix", &approved, false);
        assert!(!e.to_string().contains("--yes needs"));
        let fix = crate::errors::json_with_args(&e, &["install".into(), "aur:tmatrix".into()])["error"]["fix"]["command"].as_str().unwrap_or_default().to_string();
        assert!(fix.starts_with("nami install --yes ") && fix.contains(&approved), "{fix}");
    }

    #[test]
    fn only_aur_entries_without_a_commit_are_refused() {
        // A tap's or a community package's #approved= isn't the AUR's: left to their own question.
        let bare = |p: &str| crate::aur::is_aur(p) && crate::aur::split_approved(p).1.is_none();
        let commit = "b".repeat(40);
        assert!(bare("aur:yay"));
        assert!(!bare(&format!("aur:yay#approved={commit}")));
        assert!(!bare(&format!("aur:yay#approved={commit}-{}", "c".repeat(16))));
        assert!(!bare(&format!("github:ada/p/packages/x#approved={commit}")));
        assert!(!bare("ripgrep"));
        // A malformed one is no approval: refused as bare.
        assert!(bare("aur:yay#approved=main"));
    }

    #[test]
    fn a_taps_cask_without_a_yes_to_its_file_is_looked_at() {
        let (commit, digest) = ("b".repeat(40), "c".repeat(16));
        assert!(super::unshown_tap_cask("cask:nikitabobko/tap/aerospace"));
        assert!(super::unshown_tap_cask(&format!("cask:nikitabobko/tap/aerospace#approved={commit}")), "a commit alone: its file may run");
        assert!(!super::unshown_tap_cask(&format!("cask:nikitabobko/tap/aerospace#approved={commit}-{digest}")));
        assert!(!super::unshown_tap_cask("cask:rectangle"), "Homebrew's own casks are data");
        assert!(!super::unshown_tap_cask(&format!("aur:yay#approved={commit}-{digest}")));
    }
}

/// A language's package whose build runs the registry's code (a crate's build scripts, a gem's
/// native extension), asked about before it's installed: what runs, at the version that will
/// be built; No by default. One that runs nothing, or is listed already, isn't asked about.
/// Returns the entry to install, carrying the version said yes to.
fn confirm_lang(root: &std::path::Path, given: &str, listed: &[String], lock: &std::path::Path, file: &std::path::Path, system: bool, terminal: bool) -> Result<String> {
    use std::io::Write;
    let (p, carried) = crate::langs::split_approved(given);
    if listed.iter().any(|l| l == p) || carried.is_some() {
        return Ok(given.to_string());
    }
    let pinned = crate::lock::load(lock).ok().and_then(|l| l.packages.get(p).and_then(|e| e.rev.clone()));
    let shown_file = if system { config::SYSTEM_FILE.to_string() } else { file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| config::USER_FILE.into()) };
    // Resolving it runs the registry's tool from nixpkgs: a store that can get it (through the daemon).
    let store = Store::open(root)?;
    let index = Index::load(&store)?;
    let builder = crate::build::Builder::new(&store, &index);
    let Some((text, version)) = crate::langs::question(&builder, &index, p, pinned.as_deref(), &shown_file, style::err())? else {
        return Ok(given.to_string());
    };
    eprint!("{text}");
    let approved = crate::langs::approved(p, &version);
    if !terminal {
        return Err(errors::coded_hint(
            errors::Code::NeedsInput,
            format!("{p} is built here from its source, which runs code as it's built; nothing was changed"),
            format!("Read what it does above, then: nami install --yes {approved}"),
        ));
    }
    eprint!("Build and install {}? [y/N] ", crate::langs::parse(p).map(|s| s.name).unwrap_or_else(|| p.to_string()));
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        anyhow::bail!("not installed; nothing was changed");
    }
    Ok(approved)
}

/// A tap's cask, asked about before it's installed: what it is and does, read at the tap's
/// newest commit (or the one carried), and a yes, No by default. A tap the file already has a
/// cask from is trusted, so nothing's asked, unless nami installs this one by running its file:
/// that's shown whole and asked about every time, and the yes is to that file. Returns the
/// entry to install, carrying the commit (and the file's digest).
fn confirm_tap(given: &str, listed: &[String], system: bool, terminal: bool) -> Result<String> {
    use std::io::Write;
    let (p, carried) = casks::split_approved(given);
    let tap = casks::tap_of(p).unwrap_or_default();
    let trusted = listed.iter().any(|l| casks::tap_of(l).as_deref() == Some(tap.as_str()));
    let shown = casks::show_tap(p, carried.and_then(casks::Said::parse).map(|s| s.commit).as_deref(), system)?;
    if trusted && !shown.runs_code {
        return Ok(given.to_string());
    }
    eprint!("{}", shown.text);
    let approved = shown.approved;
    if !terminal {
        if shown.runs_code {
            return Err(casks::file_refusal(p, &approved, false));
        }
        return Err(errors::coded_hint(
            errors::Code::NeedsInput,
            format!("{p} is a cask from someone's tap ({tap}); nothing was changed"),
            format!("Read what it does above, then: nami install --yes {approved}"),
        ));
    }
    if shown.runs_code {
        eprint!("Run its file and install it? [y/N] ");
    } else {
        eprint!("Install it, and trust the tap {tap} from now on? [y/N] ");
    }
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        anyhow::bail!("not installed; nothing was changed");
    }
    Ok(approved)
}

/// One of Homebrew's casks that runs steps (or its file) as it's installed, asked about first:
/// what it is and does and the steps themselves, No by default. Returns the entry carrying the
/// yes to those steps.
fn confirm_api_cask(given: &str, system: bool, terminal: bool) -> Result<String> {
    use std::io::Write;
    let (p, _) = casks::split_approved(given);
    let Some(shown) = casks::show_api(p, system)? else { return Ok(given.to_string()) };
    eprint!("{}", shown.text);
    if !terminal {
        return Err(errors::coded_hint(
            errors::Code::NeedsInput,
            format!("{p} runs steps as it's installed; nothing was changed"),
            format!("Read them above, then: nami install --yes {}", shown.approved),
        ));
    }
    eprint!("Run {} and install it? [y/N] ", if shown.file.trim_start().starts_with("cask ") { "its file" } else { "its steps" });
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        anyhow::bail!("not installed; nothing was changed");
    }
    Ok(shown.approved)
}

/// A tap's formula, asked about before it's installed, as a tap's cask is: what it is and pours,
/// read at the tap's newest commit (or the one carried), No by default. A tap the file already has
/// a formula or cask from is trusted.
fn confirm_formula_tap(given: &str, listed: &[String], terminal: bool) -> Result<String> {
    use std::io::Write;
    use crate::formulae;
    let (p, carried) = formulae::split_approved(given);
    let tap = formulae::tap_of(p).unwrap_or_default();
    let trusted = listed.iter().any(|l| formulae::tap_of(l).as_deref() == Some(tap.as_str()) || casks::tap_of(l).as_deref() == Some(tap.as_str()));
    let shown = formulae::show_tap(p, carried.and_then(casks::Said::parse).map(|s| s.commit).as_deref())?;
    if trusted && !shown.runs {
        return Ok(given.to_string());
    }
    eprint!("{}", shown.text);
    let approved = shown.approved;
    if !terminal {
        let (what, read) = if shown.runs { ("that nami builds by running its file", "Read its file above") } else { ("", "Read what it pours above") };
        let what = if what.is_empty() { String::new() } else { format!(" {what}") };
        return Err(errors::coded_hint(errors::Code::NeedsInput, format!("{p} is a formula from someone's tap ({tap}){what}; nothing was changed"), format!("{read}, then: nami install --yes {approved}")));
    }
    if shown.runs {
        eprint!("Run its file and install it? [y/N] ");
    } else {
        eprint!("Install it, and trust the tap {tap} from now on? [y/N] ");
    }
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        anyhow::bail!("not installed; nothing was changed");
    }
    Ok(approved)
}

/// Before a package that does more than install its program goes in a file: what it does, and
/// a yes. A community package asks with No as the answer by default, and without a terminal
/// (or with --json) only --yes says it; one of nami's with effects asks with Yes by default,
/// and a script's install goes on after saying them. Once it's listed, it isn't asked again.
///
/// Returns the packages to install: a community package carries the commit that was shown
/// (community::approved), so the install sets up that commit and no other.
pub(crate) fn confirm_packages(root: &std::path::Path, packages: &[String], system: bool, json: bool) -> Result<Vec<String>> {
    use std::io::{IsTerminal, Write};
    let store = Store::open_to_look(root)?;
    let (file, listed, lock) = asked_file(root, system);
    let terminal = !json && std::io::stdin().is_terminal();
    let mut out = Vec::new();
    for given in packages {
        if casks::is_tap_entry(given) {
            if listed.iter().any(|l| l == casks::split_approved(given).0) {
                out.push(given.clone());
            } else {
                out.push(confirm_tap(given, &listed, system, terminal)?);
            }
            continue;
        }
        if index::MAC && api_cask_asks(given) {
            if listed.iter().any(|l| l == casks::split_approved(given).0) {
                out.push(given.clone());
            } else {
                out.push(confirm_api_cask(given, system, terminal)?);
            }
            continue;
        }
        if crate::formulae::is_tap_entry(given) {
            if listed.iter().any(|l| l == crate::formulae::split_approved(given).0) {
                out.push(given.clone());
            } else {
                out.push(confirm_formula_tap(given, &listed, terminal)?);
            }
            continue;
        }
        if crate::aur::is_aur(given) {
            out.push(confirm_aur(&store, given, &listed, &lock, &file, system, terminal)?);
            continue;
        }
        if crate::langs::is_lang(given) {
            out.push(confirm_lang(root, given, &listed, &lock, &file, system, terminal)?);
            continue;
        }
        if crate::flake::may_be(given) {
            let asked = if crate::flake::is_listed(&listed, given) || crate::flake::split_approved(given).1.is_some() { None } else { crate::flake::asked(&store, given)? };
            let Some(a) = asked else {
                out.push(given.clone());
                continue;
            };
            eprint!("{}", a.said);
            if !terminal {
                return Err(crate::flake::refusal(given, &a, false));
            }
            eprint!("Install {given}? [y/N] ");
            std::io::stderr().flush()?;
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            anyhow::ensure!(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"), "not installed; nothing was changed");
            out.push(format!("{given}#approved={}", a.commit));
            continue;
        }
        let (p, carried) = community::split_approved(given);
        let p = index::strip_nixpkgs(p);
        if !asks_first(p) || listed.iter().any(|l| index::split_version(l).0 == index::split_version(p).0) {
            out.push(given.clone());
            continue;
        }
        let community = community::is_recipe_address(p);
        // (At the commit said yes to, else the one its repo is pinned at next to the file.)
        let mut shown = if community { community::show_at(&store, p, system, carried, Some(&lock))? } else { community::show_catalog(&store, p, system)? };
        if community {
            shown.have = community::have(&shown, &listed);
            if let Some(b) = &shown.blocked {
                return Err(crate::blocked::refusal(b));
            }
        }
        out.push(if community { shown.yes() } else { given.clone() });
        eprint!("{}", community::said(&shown, style::err()));
        if !terminal {
            if community {
                return Err(community_refusal(p, &shown.yes(), false));
            }
            continue;
        }
        let name = community::folder_name(p).unwrap_or_else(|| index::split_version(p).0.to_string());
        if community {
            eprint!("Install {name} from {}? [y/N] ", shown.repo);
        } else {
            eprint!("Install {name}? [Y/n] ");
        }
        std::io::stderr().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        let a = answer.trim().to_lowercase();
        let yes = if community { matches!(a.as_str(), "y" | "yes") } else { !matches!(a.as_str(), "n" | "no") };
        if !yes {
            anyhow::bail!("not installed; nothing was changed");
        }
    }
    Ok(out)
}

/// Community packages in system.nami and your user.nami that the community list blocks, each with
/// the command that removes it: `nami update` and `nami doctor` say them.
pub(crate) fn blocked_here(root: &std::path::Path) -> Vec<(String, Option<String>)> {
    crate::blocked::ready();
    let files = [(asked_file(root, true).0, true), (asked_file(root, false).0, false)];
    files.iter().filter(|(f, system)| f.is_file() && (*system || !profile::is_root())).flat_map(|(f, system)| crate::blocked::in_file(f, *system).unwrap_or_default()).collect()
}

/// `nami adopt`: what's installed here from outside nami (crate::outside), said; the entries
/// that install it with nami, which the caller installs as `nami install` would; and the
/// commands that take the copies from outside away (`adopted`). With names, only those. The
/// lines go to stderr with --json, which prints only the outcome.
pub(crate) fn adopt(root: &std::path::Path, names: &[String], json: bool) -> Result<(Vec<String>, Vec<String>)> {
    let store = Store::open_direct_readonly(root)?;
    let index = Index::load(&store).ok();
    let mut found = crate::state::outside(&store, index.as_ref());
    for n in names {
        if !found.iter().any(|o| &o.name == n) {
            return Err(crate::errors::coded_hint(crate::errors::Code::NotFound, format!("{n} isn't a program from outside nami on this computer"), "nami state lists them."));
        }
    }
    if !names.is_empty() {
        found.retain(|o| names.contains(&o.name));
    }
    let paint = if json { style::err() } else { style::out() };
    let say = |l: &str| if json { eprintln!("{}", paint.line(l)) } else { println!("{}", paint.line(l)) };
    if found.is_empty() {
        say("✓ Nothing from outside nami · every program nami can see here is in a nami file");
        return Ok((Vec::new(), Vec::new()));
    }
    say("From outside nami");
    let mut entries: Vec<String> = Vec::new();
    for o in &found {
        let version = if o.version.is_empty() { String::new() } else { format!(" {}", o.version) };
        if o.entries.is_empty() {
            say(&format!("  {}{version} · {} · not in nami's sources, left as it is", o.name, o.by));
        } else {
            say(&format!("  {}{version} · {} → {}", o.name, o.by, o.entries.join(" ")));
            entries.extend(o.entries.iter().filter(|e| !entries.contains(e)).cloned().collect::<Vec<_>>());
        }
    }
    let remove = found.iter().filter(|o| !o.entries.is_empty()).map(|o| o.remove.clone()).collect();
    Ok((entries, remove))
}

/// After `nami adopt` installed them: the copies from outside are still there.
pub(crate) fn adopted(remove: &[String], json: bool) {
    let paint = if json { style::err() } else { style::out() };
    let say = |l: &str| if json { eprintln!("{}", paint.line(l)) } else { println!("{}", paint.line(l)) };
    say("The copies from outside are still there. To remove them:");
    for r in remove {
        say(&format!("  {r}"));
    }
}
