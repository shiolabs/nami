//! `provides:` in a package.nami: the parts of a computer a package can be, and what each
//! has to say to be one. A computer has one of each, picked by the name of a package that
//! provides it (`desktop: hyprland-desktop`, `login-screen: gdm`, `kernel: kernel-zen`): the
//! package comes by being picked, and the others that provide it are left out.
//!
//! A desktop is made of four roles ([`ROLES`]), each filled by one package it is or lists. They're
//! counted for each desktop, not for the computer: it can have several desktops to pick from, and
//! the login screen runs in a compositor of its own.

use super::*;

/// A part a computer has one of.
struct Interface {
    name: &'static str,
    /// What it's known by, of what it needs: a computer's file may name that too.
    id: Option<&'static str>,
    /// What a package gives to be one: the key, and what it is.
    needs: &'static [(&'static str, &'static str)],
    /// What its id never ends in.
    never: &'static [&'static str],
    /// What it may say besides.
    may: &'static [(&'static str, &'static str)],
}

const INTERFACES: &[Interface] = &[
    // The packages it is or lists fill its roles; it's known by its compositor's session.
    Interface { name: "desktop", id: None, needs: &[], never: &[], may: &[] },
    Interface {
        name: "compositor",
        id: Some("session"),
        needs: &[("session", "its session's name on the login screen, the <name> of its wayland-sessions/<name>.desktop")],
        never: &[".desktop"],
        may: &[("unit", "the user unit its session starts, as niri.service: the shell starts with it")],
    },
    Interface {
        name: "shell",
        id: Some("service"),
        needs: &[("service", "the user service that runs the bar and launcher, as waybar; the compositor's own when that starts it")],
        never: &[".service"],
        may: &[],
    },
    Interface { name: "lock-screen", id: None, needs: &[("command", "the command that locks the screen")], never: &[], may: &[] },
    Interface { name: "notifications", id: None, needs: &[], never: &[], may: &[] },
    Interface { name: "login-screen", id: Some("service"), needs: &[("service", "the systemd service that shows it, as greetd or gdm")], never: &[".service"], may: &[] },
    Interface { name: "kernel", id: Some("package-set"), needs: &[("package-set", "the catalog's packages for it, the <name> that has <name>.kernel, as linux_zen")], never: &[".kernel"], may: &[] },
    // (Not picked by name: whose computer it is comes with the packages, the nearest one's.)
    Interface {
        name: "distribution",
        id: Some("id"),
        needs: &[("id", "a short name for programs, in small letters, as os-release's ID"), ("name", "its name for people, on the boot menu and in Settings")],
        never: &[],
        may: &[("homepage", "its address, https://...")],
    },
];

/// The parts a computer's file picks by name.
pub(super) const PARTS: [&str; 7] = ["desktop", "login-screen", "kernel", "compositor", "shell", "lock-screen", "notifications"];

/// What each desktop has exactly one of.
pub(super) const ROLES: [&str; 4] = ["compositor", "shell", "lock-screen", "notifications"];

/// A package's `provides:`, checked: every interface one nami has, everything it needs there.
pub(super) fn check(v: &Value, name: &str) -> anyhow::Result<()> {
    let names = || INTERFACES.iter().map(|i| i.name).collect::<Vec<_>>();
    let Value::Mapping(m) = v else { anyhow::bail!("{name}: provides: what the package can be, one of {}, and what that needs under it", names().join(", ")) };
    for (k, given) in m {
        let k = crate::secrets::key_text(k);
        let i = INTERFACES.iter().find(|i| i.name == k).ok_or_else(|| match closest(&k, &names()) {
            Some(c) => anyhow::anyhow!("{name}: provides: {k}: did you mean {c}?"),
            None => anyhow::anyhow!("{name}: provides: {k}: a package can be a {}", names().join(", ")),
        })?;
        let empty = serde_yaml::Mapping::new();
        let given = given.as_mapping().unwrap_or(&empty);
        if k == "desktop" && ["session", "lock-command"].iter().any(|o| given.contains_key(*o)) {
            anyhow::bail!("{name}: provides: desktop: its session and lock-command are roles of their own now, `compositor {{ session ... }}` and `lock-screen {{ command ... }}`: `nami migrate {name}` writes them");
        }
        for (need, what) in i.needs.iter().chain(i.may) {
            match given.get(*need) {
                None if i.may.iter().any(|m| m.0 == *need) => {}
                None => anyhow::bail!("{name}: provides: {k}: {need}: is missing: {what}"),
                Some(Value::String(s)) if !s.trim().is_empty() && !s.contains('\n') => {}
                Some(_) => anyhow::bail!("{name}: provides: {k}: {need}: {what}"),
            }
        }
        let keys: Vec<&str> = i.needs.iter().chain(i.may).map(|n| n.0).collect();
        if let Some(extra) = given.keys().map(crate::secrets::key_text).find(|g| !keys.contains(&g.as_str())) {
            let hint = closest(&extra, &keys).map_or(if keys.is_empty() { "it takes nothing more than its name".into() } else { format!("it has {}", keys.join(" and ")) }, |c| format!("did you mean {c}?"));
            anyhow::bail!("{name}: provides: {k}: {extra}: {hint}");
        }
        if i.name == "distribution" {
            let said = |k: &str| given.get(k).and_then(Value::as_str).unwrap_or_default();
            anyhow::ensure!(said("id").chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c)), "{name}: provides: {k}: id: {:?}: small letters, digits, - and _", said("id"));
            anyhow::ensure!(said("name").chars().count() <= 24 && !said("name").contains(|c: char| c.is_control() || "\"'\\\\$`".contains(c)), "{name}: provides: {k}: name: {:?}: at most 24 letters, without quotes", said("name"));
            anyhow::ensure!(given.get("homepage").is_none() || said("homepage").starts_with("https://") && !said("homepage").contains(|c: char| c.is_whitespace() || c.is_control() || "\"'\\\\$`".contains(c)), "{name}: provides: {k}: homepage: https://...");
        }
        if let Some((id, s)) = i.id.and_then(|id| Some((id, given.get(id)?.as_str()?))) {
            let end = i.never.iter().find(|e| s.ends_with(**e));
            anyhow::ensure!(end.is_none() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)), "{name}: provides: {k}: {id}: {s:?}: a name, without {} or a path", i.never.join(" or "));
        }
    }
    Ok(())
}

/// The packages this file and what it lists have that provide `part`, and what each is known by:
/// a desktop's session (its own name when it has no compositor), a login screen's service, a
/// kernel's set.
pub(super) fn providers(part: &str) -> Vec<(String, String)> {
    let Some(i) = INTERFACES.iter().find(|i| i.name == part) else { return Vec::new() };
    let given = given(part);
    given
        .iter()
        .map(|(n, v)| {
            let id = match part {
                "desktop" => filled(n, "compositor", &[]).first().and_then(|(_, c)| c.get("session")?.as_str().map(String::from)),
                _ => i.id.and_then(|id| v.get(id)?.as_str().map(String::from)),
            };
            (n.clone(), id.unwrap_or_else(|| n.clone()))
        })
        .collect()
}

/// The packages here that provide `part`, with what each says of it.
fn given(part: &str) -> Vec<(String, Value)> {
    let here = THIS_FILES.with(|t| t.borrow().clone());
    FOLDERS.with(|f| f.borrow().iter().filter(|(n, _)| here.contains(*n)).filter_map(|(n, m)| Some((n.clone(), said_by(n, m)?.get(part)?.clone()))).collect())
}

/// `desktop` and every package it lists, and those list, but the ones `excluded`.
fn brings(desktop: &str, excluded: &[String]) -> std::collections::BTreeSet<String> {
    let mut all = std::collections::BTreeSet::new();
    let mut next = vec![desktop.to_string()];
    FOLDERS.with(|f| {
        let folders = f.borrow();
        while let Some(n) = next.pop() {
            if let Some(m) = folders.get(&n).filter(|_| !excluded.contains(&n) && all.insert(n.clone())) {
                next.extend(m.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(|p| p.as_str().or_else(|| p.as_mapping()?.keys().next()?.as_str())).map(|p| entry_name(p).to_string()));
            }
        }
    });
    all
}

/// The packages that fill `role` in `desktop`: itself, or one it brings.
fn filled(desktop: &str, role: &str, excluded: &[String]) -> Vec<(String, Value)> {
    let all = brings(desktop, excluded);
    given(role).into_iter().filter(|(n, _)| all.contains(n)).collect()
}

/// A desktop's roles, or what's wrong with them. `listed`: what the computer's own file lists, that
/// is part of every desktop it has; `excluded`: what it leaves out.
fn roles_of(desktop: &str, listed: &[String], excluded: &[String]) -> Result<Value, String> {
    let mut out = serde_yaml::Mapping::new();
    out.insert("package".into(), desktop.into());
    let mut was = serde_yaml::Mapping::new();
    for role in ROLES {
        let i = INTERFACES.iter().find(|i| i.name == role).expect("a role is an interface");
        let mut by = filled(desktop, role, excluded);
        // (One that's a desktop itself is another desktop's.)
        let desktops: Vec<String> = given("desktop").into_iter().map(|(n, _)| n).collect();
        by.extend(given(role).into_iter().filter(|(n, _)| listed.contains(n) && !excluded.contains(n) && !desktops.contains(n) && !brings(desktop, excluded).contains(n)));
        let what = role.replace('-', " ");
        match by.as_slice() {
            [(package, said)] => {
                let mut one = said.as_mapping().cloned().unwrap_or_default();
                one.insert("package".into(), package.as_str().into());
                out.insert(role.into(), one.into());
                if let Some(gone) = ASIDE_SAID.with(|a| a.borrow().iter().find(|(n, v)| *n != package && v.get(role).is_some() && v.get("desktop").is_none()).map(|(n, _)| n.clone())) {
                    was.insert(role.into(), gone.into());
                }
            }
            [] => {
                // (It went with another role's pick, a package being whole.)
                if let Some((gone, of, pick)) = went_with(role) {
                    return Err(format!("{desktop} has no {what}: {gone} was its {what} too, and `{of} {pick}` leaves {gone} out: pick another, `{role} <package>`"));
                }
                let needs: String = i.needs.iter().map(|(k, _)| format!(" {{ {k} ... }}")).collect();
                return Err(format!("{desktop} has no {what}: nothing it lists provides one: list a package in it that does, or write `{role}{needs}` in its `provides`"));
            }
            [(a, _), (b, _), ..] => {
                let whose = |p: &str| if listed.iter().any(|l| l == p) { "listed here".to_string() } else if p == desktop { "the desktop itself".into() } else { format!("{desktop} brings it") };
                // (Nor can one that is the desktop itself.)
                if a == desktop || b == desktop {
                    let other = if a == desktop { b } else { a };
                    return Err(format!("{desktop} is its own {what}, and {other} ({}) is another: take {other} out, or pick a desktop that lists its {what} as a package", whose(other)));
                }
                // (The one the file itself lists is the likelier wanted.)
                let keep = if listed.contains(a) && !listed.contains(b) { a } else { b };
                return Err(format!("{desktop} has two packages for its {what}, {a} ({}) and {b} ({}): pick one, as with `desktop {desktop} {{ {role} {keep} }}`", whose(a), whose(b)));
            }
        }
    }
    if !was.is_empty() {
        out.insert("was".into(), was.into());
    }
    Ok(out.into())
}

/// The package that filled `role` and was left out for another role's pick: it, that role, and
/// what's picked for it.
fn went_with(role: &str) -> Option<(String, String, String)> {
    let gone = SET_ASIDE.with(|s| s.borrow().clone());
    PICKED.with(|p| {
        let picked = p.borrow();
        gone.iter().find_map(|g| {
            let says = said_by(g, &serde_yaml::Mapping::new()).or_else(|| ASIDE_SAID.with(|a| a.borrow().get(g).cloned()))?;
            says.get(role)?;
            let of = ROLES.iter().find(|r| **r != role && picked.contains_key(**r) && says.get(**r).is_some())?;
            Some((g.clone(), of.to_string(), picked[of].first()?.clone()))
        })
    })
}

thread_local! {
    /// What each package left out for a pick says it provides, once it's gone from [`FOLDERS`].
    static ASIDE_SAID: std::cell::RefCell<std::collections::BTreeMap<String, Value>> = Default::default();
}

/// Before `out` goes: what they provided, for [`went_with`].
pub(super) fn set_aside(out: &[String]) {
    let said = FOLDERS.with(|f| out.iter().filter_map(|n| Some((n.clone(), said_by(n, f.borrow().get(n)?)?))).collect());
    ASIDE_SAID.with(|a| *a.borrow_mut() = said);
}

/// A desktop here that has two packages for one of its roles, said.
pub(super) fn two_for_a_role(listed: &[String], excluded: &[String]) -> Option<String> {
    given("desktop").iter().filter_map(|(d, _)| roles_of(d, listed, excluded).err()).find(|e| e.contains(" has two packages for its "))
}

/// The roles of each desktop on the login screen, by its session, for what's built from them.
pub(super) fn roles(sessions: &[String], listed: &[String], excluded: &[String]) -> Result<Value, String> {
    let there = providers("desktop");
    let mut out = serde_yaml::Mapping::new();
    for s in sessions {
        // (One that's a desktop by listing a login screen says nothing of its roles.)
        let mut of = there.iter().filter(|(_, id)| id == s).map(|(n, _)| n);
        let Some(desktop) = of.next() else { continue };
        if let Some(other) = of.next() {
            return Err(format!("{desktop} and {other} both start the session {s}, and the login screen can't tell them apart: pick one, `desktop {desktop}`"));
        }
        out.insert(s.as_str().into(), roles_of(desktop, listed, excluded)?);
    }
    Ok(out.into())
}

/// What the package folder `name` says it provides. One of nami's own from before packages said so
/// (a packages/ folder someone keeps in git): what nami's says now.
fn said_by(name: &str, folder: &serde_yaml::Mapping) -> Option<Value> {
    folder.get("provides").cloned().or_else(|| {
        let now = crate::oldnames::package(name).unwrap_or(name);
        crate::lang::read::<Value>(crate::new::package_text(now)?).ok()?.get("provides").cloned()
    })
}

/// Whose computer it is: what the package nearest the computer's file says that provides a
/// distribution. One built on another's packages (namiOS's) is its own, being nearer.
pub(super) fn distribution() -> anyhow::Result<Option<Value>> {
    let mut found: Vec<(usize, String)> = providers("distribution").into_iter().map(|(n, _)| (super::merge::depth_of(&n).unwrap_or(usize::MAX), n)).collect();
    found.sort();
    let Some((depth, package)) = found.first() else { return Ok(None) };
    let as_near: Vec<&str> = found.iter().filter(|f| f.0 == *depth).map(|f| f.1.as_str()).collect();
    anyhow::ensure!(as_near.len() == 1, "two distributions are listed as near ({}): a computer is one of them", as_near.join(", "));
    Ok(FOLDERS.with(|f| said_by(package, f.borrow().get(package)?)?.get("distribution").cloned()))
}

/// What a picked name is known by: its package's session, service or set; else the name itself.
pub(super) fn known_by(part: &str, picked: &str) -> String {
    providers(part).into_iter().find(|(n, _)| n == picked).map_or_else(|| picked.to_string(), |(_, id)| id)
}

/// The packages a computer's file picks for `part` by name that nothing lists yet.
pub(super) fn to_bring(part: &str, picked: &[String], base: &Path) -> Vec<String> {
    let read = THIS_FILES.with(|t| t.borrow().clone());
    // (A package that lists a login screen is a desktop too: the way before `provides:`.)
    let here: Vec<String> = if part == "desktop" { folder_desktops().into_iter().filter(|d| read.contains(d)).collect() } else { Vec::new() };
    let there = providers(part);
    picked
        .iter()
        .filter(|p| !here.contains(p) && !there.iter().any(|(n, id)| n == *p || id == *p))
        .filter_map(|p| {
            // Only a package folder can be one: a program's name alone (firefox) is said to be none.
            // nami's own is there without a folder here.
            let own = crate::new::is_package(p).then(|| format!("{OWN_PREFIX}{p}"));
            // (Said as nami's, the file decides whether a folder of the name is it: `resolve_names_of`.)
            own.or_else(|| Some(p.clone())).and_then(|name| {
                let mut v = Value::Mapping([("packages".into(), Value::Sequence(vec![Value::from(name.as_str())]))].into_iter().collect());
                resolve_names(&mut v, base);
                let at = v["packages"][0].as_str().filter(|r| *r != name)?.to_string();
                Some(if name.starts_with(OWN_PREFIX) { name } else { at })
            })
        })
        .collect()
}

/// The other packages that provide `part`, when the file picks one that does: left out, with all
/// they bring. Picked by the package's name it's that one alone; by what it's known by, every one
/// known by that.
pub(super) fn others(part: &str, picked: &[String]) -> Vec<String> {
    let there = providers(part);
    let named = |p: &String| there.iter().any(|(n, _)| n == p);
    let is = |(n, id): &&(String, String)| picked.iter().any(|p| p == n || !named(p) && p == id);
    // (A login screen by its service, `login-screen: greetd`: read.rs's unused_login_screens, which
    // keeps one the file lists itself.)
    if !there.iter().any(|d| is(&d)) || part == "login-screen" && !picked.iter().any(named) {
        return Vec::new();
    }
    // (A desktop that fills a role itself stays: it's said, by `roles_of`.)
    let desktops: Vec<String> = if ROLES.contains(&part) { given("desktop").into_iter().map(|(n, _)| n).collect() } else { Vec::new() };
    there.iter().filter(|d| !is(d) && !desktops.contains(&d.0)).map(|(n, _)| n.clone()).collect()
}

/// What's picked and is none, said with what there is. (A desktop's is said by
/// [`super::computer::check`], with the ones that are desktops the way before.)
pub(super) fn none_such(part: &str, picked: &[String]) -> Option<String> {
    let there = providers(part);
    if ROLES.contains(&part) {
        // (One left out for the desktop picked is a desktop too.)
        let aside = ASIDE_SAID.with(|a| a.borrow().iter().filter(|(_, v)| v.get("desktop").is_some()).map(|(n, v)| (n.clone(), v.clone())).collect::<Vec<_>>());
        if let Some((d, _)) = given("desktop").into_iter().chain(aside).find(|(d, _)| picked.contains(d)) {
            return Some(format!("{part}: {d} is a whole desktop: write `desktop {d}`"));
        }
    }
    let bad = picked.iter().find(|p| !there.iter().any(|(n, id)| n == *p || id == *p))?;
    let names: Vec<&str> = there.iter().map(|(n, _)| n.as_str()).collect();
    let hint = match names.as_slice() {
        [] => format!("a package is one by its `provides {part}`"),
        l => format!("listed here: {}", l.join(", ")),
    };
    Some(format!("{part}: no {} {bad} ({hint})", part.replace('-', " ")))
}

/// The sessions on the login screen, the first everyone's: what the file picks; else what its
/// packages provide. A package that's a desktop by listing a login screen counts beside those only
/// when the file lists or picks it.
pub(super) fn sessions(all: Vec<String>, picked: &[String], listed: &[String]) -> Vec<String> {
    let there = providers("desktop");
    if there.is_empty() {
        return all;
    }
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    let by_provider = picked.iter().any(|p| there.iter().any(|(n, s)| n == p || s == p));
    picked.iter().for_each(|p| add(known_by("desktop", p)));
    if !by_provider {
        there.iter().for_each(|(_, s)| add(s.clone()));
        all.into_iter().filter(|d| listed.contains(d) && !there.iter().any(|(n, _)| n == d)).for_each(&mut add);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A computer's folder with desktops of its own in packages/, and namiOS's when it's here.
    fn at(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("nami-provides-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let put = |f: &str, t: String| {
            let f = d.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        };
        put("packages/hypr/package.nami", "provides:\n  desktop: {}\n  compositor:\n    session: hyprland\n  shell:\n    service: waybar\n  lock-screen:\n    command: hyprlock\n  notifications: {}\npackages:\n  - hyprland\n  - hyprlock\n".into());
        put("packages/ours/package.nami", "provides:\n  desktop: {}\n  compositor:\n    session: ourshell\npackages:\n  - ../bar\n  - foot\n".into());
        put("packages/bar/package.nami", "provides:\n  shell:\n    service: bar\n  lock-screen:\n    command: bar lock\n  notifications: {}\npackages:\n  - waybar\n".into());
        put("packages/everything/package.nami", "packages:\n  - ../ours\n  - git\n".into());
        d
    }
    fn os(d: &Path, text: &str) -> crate::config::computer::Os {
        load_text(text, "system.nami", d).unwrap_or_else(|e| panic!("{text}{e:#}")).os.unwrap()
    }
    fn has(os: &crate::config::computer::Os, p: &str) -> bool {
        os.packages.iter().any(|x| entry_name(x) == p)
    }

    #[test]
    fn a_desktop_is_one_line() {
        let d = at("one-line");
        // What the packages bring, with nothing picked.
        let c = os(&d, "hostname: x\npackages:\n  - everything\n");
        assert_eq!(c.desktop, ["ourshell"]);
        assert!(has(&c, "waybar") && has(&c, "git"));
        // Picked by its name alone: it comes, and the other goes with what it brought, no more.
        for text in ["hostname: x\npackages:\n  - everything\ndesktop: hypr\n", "hostname: x\npackages:\n  - everything\n  - ours\n  - hypr\ndesktop: hypr\n", "hostname: x\npackages:\n  - everything\ndesktop: ./packages/hypr\n", "from ./packages import {\n\teverything\n\thypr\n}\nsystem x {\n\tpackages {\n\t\teverything\n\t}\n\tdesktop hypr\n}\n", "from ./packages import {\n\thypr\n\teverything\n}\nsystem x {\n\tpackages {\n\t\teverything\n\t}\n\tdesktop hypr\n}\n"] {
            let c = os(&d, text);
            assert_eq!(c.desktop, ["hyprland"], "{text}");
            assert!(has(&c, "hyprland") && has(&c, "hyprlock") && has(&c, "git"), "{text}{:?}", c.packages);
            assert!(!has(&c, "waybar") && !has(&c, "foot") && !has(&c, "ours"), "{text}{:?}", c.packages);
            assert!(crate::config::computer::check(&c).is_empty(), "{:?}", crate::config::computer::check(&c));
            let flat = flat_text(text, "system.nami", &d).unwrap();
            assert!(flat.contains("hyprland  # system.nami"), "{flat}");
        }
        // Both, the first everyone's; by the session's name too.
        let c = os(&d, "hostname: x\npackages:\n  - everything\ndesktop:\n  - hypr\n  - ours\n");
        assert_eq!(c.desktop, ["hyprland", "ourshell"]);
        assert!(has(&c, "waybar") && has(&c, "hyprlock"));
        assert_eq!(os(&d, "hostname: x\npackages:\n  - everything\ndesktop: ourshell\n").desktop, ["ourshell"]);
        // Nothing's left over for the next file read.
        assert!(has(&os(&d, "hostname: x\npackages:\n  - everything\n"), "waybar"));
        // Listed and not picked: `nami check` doesn't look for it in the catalog.
        std::fs::create_dir_all(d.join("nix/var/nami")).unwrap();
        std::fs::write(d.join("nix/var/nami/index.json"), "{\"htop\":{\"name\":\"htop-1\",\"outputs\":{\"out\":\"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-htop-1\"}}}").unwrap();
        let index = crate::index::Index::load(&crate::store::Store::open_direct_readonly(&d).unwrap()).unwrap();
        let text = "from ./packages import {\n\thypr\n\tours\n}\n\nsystem x {\n\tdesktop hypr\n\tpackages {\n\t\tours\n\t}\n}\n";
        let got: Vec<String> = crate::config::check(text, "system.nami", &d, Some(&index)).into_iter().map(|d| d.message).filter(|m| m.contains("ours")).collect();
        assert!(got.is_empty(), "{got:?}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn what_isnt_one_is_said() {
        let d = at("said");
        let says = |text: &str| crate::config::check(text, "system.nami", &d, None).into_iter().map(|d| (d.line, d.message)).collect::<Vec<_>>();
        for (text, line, want) in [
            ("hostname: x\npackages:\n  - everything\ndesktop: firefox\n", 4, "no desktop firefox"),
            ("hostname: x\npackages:\n  - firefox\ndesktop: firefox\n", 4, "no desktop firefox"),
            ("hostname: x\ndesktop: nirri\n", 2, "no desktop nirri"),
        ] {
            let got = says(text);
            assert!(got.iter().any(|(l, m)| *l == line && m.contains(want)), "{text}{got:?}");
        }
        assert!(says("hostname: x\npackages:\n  - everything\ndesktop: hypr\n").is_empty(), "{:?}", says("hostname: x\npackages:\n  - everything\ndesktop: hypr\n"));
        for (p, want) in [
            ("provides:\n  desktop:\n    session: x\n    lock-command: y\n", "are roles of their own now"),
            ("provides:\n  compositor: {}\n", "provides: compositor: session: is missing"),
            ("provides:\n  lock-screen:\n", "command: is missing"),
            ("provides:\n  dekstop: {}\n", "did you mean desktop?"),
            ("provides:\n  notifications:\n    service: x\n", "it takes nothing more than its name"),
            ("provides:\n  compositor:\n    session: x\n    untt: z\n", "did you mean unit?"),
            ("provides:\n  shell:\n    service: bar.service\n", "without .service or a path"),
            ("provides:\n  compositor:\n    session: x.desktop\n", "without .desktop or a path"),
            ("provides:\n  login-screen: {}\n", "provides: login-screen: service: is missing"),
            ("provides:\n  kernel:\n    package-set: linux_zen.kernel\n", "without .kernel or a path"),
            ("provides:\n  compositor:\n    session: x.y/z\n", "without .desktop or a path"),
            ("provides: desktop\n", "what the package can be"),
        ] {
            std::fs::write(d.join("packages/hypr/package.nami"), p).unwrap();
            let e = format!("{:#}", load_text("hostname: x\npackages:\n  - hypr\n", "system.nami", &d).unwrap_err());
            assert!(e.contains(want), "{p}{e}");
        }
        let e = format!("{:#}", load_text("hostname: x\nprovides:\n  desktop: {}\n", "system.nami", &d).unwrap_err());
        assert!(e.contains("is a package's"), "{e}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// Another package's shell on namiOS's niri, by the package in namios/examples: ours goes, and
    /// what isn't the shell stays.
    #[test]
    fn dux_in_place_of_namios_shell() {
        if !crate::config::tests::namios_examples() {
            return;
        }
        let d = at("dux");
        let dux = concat!(env!("CARGO_MANIFEST_DIR"), "/../namios/examples/dux-desktop/package.nami");
        for (p, from) in [("dux-desktop", dux), ("dux", concat!(env!("CARGO_MANIFEST_DIR"), "/../namios/examples/dux/package.nami"))] {
            std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
            std::fs::copy(from, d.join("packages").join(p).join("package.nami")).unwrap();
        }
        // Only the shell picked, on namiOS's desktop: the same computer, but for its name and wallpapers.
        let shell = "from nami import {\n\tnamios-base\n\tnamios-desktop\n}\nfrom ./packages import dux\n\nsystem x {\n\tpackages {\n\t\tnamios-base\n\t}\n\tdesktop namios-desktop {\n\t\tshell dux\n\t}\n}\n";
        let said = crate::config::check(shell, "system.nami", &d, None);
        assert!(said.is_empty(), "{said:?}");
        let c = os(&d, shell);
        let r = &c.roles["niri"];
        assert_eq!((r.package.as_str(), r.compositor.package.as_str(), r.shell.package.as_str(), r.lock_screen.package.as_str(), r.notifications.package.as_str()), ("namios-desktop", "namios-niri", "dux", "dux", "dux"));
        assert_eq!(c.replaced(), ["compositor     namios-niri", "shell          dux (was namios-shell)", "lock-screen    dux (was namios-shell)", "notifications  dux (was namios-shell)"]);
        assert!(has(&c, "dux-shell") && has(&c, "nautilus") && !has(&c, "cliphist") && c.files.get("/etc/systemd/user/namios-shell.service").is_none());
        let text = "from nami import {\n\tnamios-base\n\tnamios-desktop\n}\nfrom ./packages import dux-desktop\n\nsystem x {\n\tpackages {\n\t\tnamios-base\n\t\tnamios-desktop\n\t}\n\tdesktop dux-desktop\n}\n";
        let said = crate::config::check(text, "system.nami", &d, None);
        assert!(said.is_empty(), "{said:?}");
        let c = os(&d, text);
        let r = &c.roles["niri"];
        assert_eq!((r.package.as_str(), r.compositor.package.as_str(), r.shell.package.as_str(), r.shell.service.as_str()), ("dux-desktop", "namios-niri", "dux", "dms"));
        assert_eq!((c.desktop.clone(), c.login_screen.as_deref()), (vec!["niri".to_string()], Some("greetd")));
        for p in ["dux-shell", "nautilus", "gnome-keyring", "swayidle", "wlsunset", "nami-gui", "ghostty"] {
            assert!(has(&c, p), "no {p}");
        }
        for p in ["cliphist", "namios-shell", "wf-recorder"] {
            assert!(!has(&c, p), "{p} is still there");
        }
        let file = |p: &str| c.files.get(p).map(|v| v.as_str().unwrap_or_default().to_string());
        let (niri, shell) = (file("/etc/niri/config.kdl").unwrap(), file("/etc/niri/shell.kdl").unwrap());
        assert!(shell.contains("\"spotlight\"") && !shell.contains("nami-desktop"), "{shell}");
        // Only what any desktop here has: its lock, Settings and the browser.
        assert!(niri.lines().filter(|l| l.contains("nami-desktop\"")).all(|l| ["\"lock\"", "\"settings\"", "\"browser\""].iter().any(|w| l.contains(w))) && !niri.contains("hold-at-start"), "{niri}");
        assert!(file("/etc/systemd/user/namios-shell.service").is_none() && file("/etc/niri/shell-mac.kdl").is_some_and(|m| m.contains("Mod+Alt+A") && !m.contains("nami-desktop")));
        // Beside ours, it's said.
        let e = crate::config::check(&text.replace("\tdesktop dux-desktop\n", "\tdesktop namios-desktop\n").replace("\t\tnamios-desktop\n\t}", "\t\tnamios-desktop\n\t\tdux-desktop\n\t}"), "system.nami", &d, None);
        assert!(e.is_empty(), "one that's a desktop itself is left out, as ever: {e:?}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// namiOS's own desktop, in four roles by three packages.
    #[test]
    fn namios_fills_its_roles() {
        if !crate::config::tests::namios_examples() {
            return;
        }
        let d = at("namios-roles");
        let ex = crate::config::tests::ex;
        let c = os(&d, &format!("hostname: x\npackages:\n  - {}\n  - {}\n", ex("namios-base"), ex("namios-desktop")));
        let r = &c.roles["niri"];
        assert_eq!([&r.package, &r.compositor.package, &r.shell.package, &r.shell.service, &r.lock_screen.package, &r.lock_screen.command, &r.notifications.package], ["namios-desktop", "namios-niri", "namios-shell", "namios-shell", "namios-shell", "nami-desktop lock", "namios-shell"]);
        assert_eq!(r.compositor.unit.as_deref(), Some("niri.service"));
        std::fs::remove_dir_all(&d).ok();
    }

    /// Each role once in every desktop, said before anything's installed.
    #[test]
    fn a_repos_package_fills_a_role_by_its_name() {
        // (Read as the file is before the repo is fetched: what's picked is the folder's name.)
        for at in ["github:ada/nami-packages/packages/dux", "github:ada/nami-packages/packages/dux@1a2b3c4d5e6f", "./packages/dux"] {
            let mut own: Value = serde_yaml::from_str(&format!("desktop: namios-desktop\nshell: \"{at}\"\n")).unwrap();
            crate::config::merge::picks(&mut own);
            assert_eq!(crate::config::PICKED.with(|p| p.borrow()["shell"].clone()), ["dux"], "{at}");
            assert_eq!(own["packages"][0].as_str(), Some(at));
            assert!(own.get("shell").is_none());
            crate::config::PICKED.with(|p| p.borrow_mut().clear());
        }
    }

    #[test]
    fn a_role_is_filled_once() {
        let d = at("roles");
        let put = |f: &str, t: &str| {
            std::fs::create_dir_all(d.join("packages").join(f)).unwrap();
            std::fs::write(d.join("packages").join(f).join("package.nami"), t).unwrap();
        };
        put("dux", "provides:\n  shell:\n    service: dms\n  lock-screen:\n    command: dms ipc call lock lock\n  notifications: {}\npackages:\n  - dux-shell\n");
        put("toasts", "provides:\n  notifications: {}\npackages:\n  - mako\n");
        put("mini", "provides:\n  desktop: {}\n  compositor:\n    session: mini\npackages:\n  - sway\n");
        put("dux-mini", "provides:\n  desktop: {}\npackages:\n  - ../mini-wm\n  - ../dux\n");
        put("mini-wm", "provides:\n  compositor:\n    session: mini\n    unit: mini.service\npackages:\n  - sway\n");
        let says = |text: &str| crate::config::check(text, "system.nami", &d, None).into_iter().map(|d| (d.line, d.message)).collect::<Vec<_>>();
        let sys = |body: &str| format!("from ./packages import {{\n{}}}\n\nsystem x {{\n{body}}}\n", ["ours", "bar", "dux", "toasts", "mini", "hypr", "dux-mini"].iter().filter(|p| body.split_whitespace().any(|w| w == **p)).map(|p| format!("\t{p}\n")).collect::<String>());
        // One package per role, from wherever the desktop has it.
        let c = os(&d, &sys("\tdesktop dux-mini\n"));
        let r = &c.roles["mini"];
        assert_eq!((r.package.as_str(), r.compositor.package.as_str(), r.shell.package.as_str(), r.shell.service.as_str(), r.lock_screen.command.as_str(), r.notifications.package.as_str()), ("dux-mini", "mini-wm", "dux", "dms", "dms ipc call lock lock", "dux"));
        assert_eq!(r.compositor.unit.as_deref(), Some("mini.service"));
        // Two: both named, and what to write.
        let text = sys("\tdesktop ours\n\tpackages {\n\t\tdux\n\t}\n");
        let got = says(&text);
        let line = text.lines().position(|l| l == "\tdesktop ours").unwrap() + 1;
        assert_eq!(got, [(line, "desktop: ours has two packages for its shell, bar (ours brings it) and dux (listed here): pick one, as with `desktop ours { shell dux }`".to_string())]);
        assert_eq!(os(&d, &sys("\tdesktop ours\n\tpackages {\n\t\tdux\n\t}\n\texclude {\n\t\tbar\n\t}\n")).roles["ourshell"].shell.package, "dux", "what it says to write works");
        let got = says(&sys("\tdesktop dux-mini\n\tpackages {\n\t\ttoasts\n\t}\n"));
        assert!(got.len() == 1 && got[0].1.contains("two packages for its notifications, dux (dux-mini brings it) and toasts (listed here)"), "{got:?}");
        // Though their files disagree too.
        put("ours-look", "provides:\n  shell:\n    service: look\nfiles:\n  /etc/shell.conf: a\n");
        put("other-look", "provides:\n  desktop: {}\n  compositor:\n    session: look\n  lock-screen:\n    command: x\n  notifications: {}\npackages:\n  - ../ours-look\n");
        put("their-look", "provides:\n  shell:\n    service: their\nfiles:\n  /etc/shell.conf: b\n");
        let text = "from ./packages import {\n\tother-look\n\ttheir-look\n}\n\nsystem x {\n\tdesktop other-look\n\tpackages {\n\t\ttheir-look\n\t}\n}\n";
        assert_eq!(says(text), [(7, "desktop: other-look has two packages for its shell, ours-look (other-look brings it) and their-look (listed here): pick one, as with `desktop other-look { shell their-look }`".to_string())]);
        // None.
        let got = says(&sys("\tdesktop mini\n"));
        assert_eq!(got, [(6, "desktop: mini has no shell: nothing it lists provides one: list a package in it that does, or write `shell { service ... }` in its `provides`".to_string())]);
        // One the file doesn't pick, brought by its packages: on their line.
        let got = says(&sys("\tpackages {\n\t\tmini\n\t}\n"));
        assert!(got.len() == 1 && got[0].0 == 7 && got[0].1.contains("mini has no shell"), "{got:?}");
        // Several desktops have theirs each; two of one session are one too many.
        assert_eq!(os(&d, &sys("\tdesktop {\n\t\thypr\n\t\tours\n\t}\n")).roles.keys().collect::<Vec<_>>(), ["hyprland", "ourshell"]);
        put("mini", "provides:\n  desktop: {}\n  compositor:\n    session: mini\n  shell:\n    service: x\n  lock-screen:\n    command: y\n  notifications: {}\n");
        let got = says(&sys("\tdesktop {\n\t\tdux-mini\n\t\tmini\n\t}\n"));
        assert!(got.len() == 1 && got[0].1.contains("dux-mini and mini both start the session mini"), "{got:?}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// `shell dux`: a role picked in the computer's file, in place of the desktop's own.
    #[test]
    fn a_role_is_picked() {
        let d = at("picks");
        let put = |f: &str, t: &str| {
            std::fs::create_dir_all(d.join("packages").join(f)).unwrap();
            std::fs::write(d.join("packages").join(f).join("package.nami"), t).unwrap();
        };
        put("dux", "provides:\n  shell:\n    service: dms\n  lock-screen:\n    command: dms lock\n  notifications: {}\npackages:\n  - dux-shell\n");
        put("toasts", "provides:\n  notifications: {}\npackages:\n  - mako\n");
        put("parts", "provides:\n  desktop: {}\n  compositor:\n    session: parts\npackages:\n  - ../panel\n  - ../locker\n  - ../toasts\n");
        put("panel", "provides:\n  shell:\n    service: panel\npackages:\n  - waybar\n");
        put("locker", "provides:\n  lock-screen:\n    command: swaylock\npackages:\n  - swaylock\n");
        put("dunst", "provides:\n  notifications: {}\npackages:\n  - dunst-program\n");
        let sys = |names: &str, body: &str| format!("from ./packages import {{\n{}}}\n\nsystem x {{\n{body}}}\n", names.split(' ').map(|p| format!("\t{p}\n")).collect::<String>());
        let says = |text: &str| crate::config::check(text, "system.nami", &d, None).into_iter().map(|d| (d.line, d.message)).collect::<Vec<_>>();
        // It comes by being picked, and the desktop's own goes with what it brought.
        let text = sys("ours dux", "\tdesktop ours\n\tshell dux\n");
        assert!(says(&text).is_empty(), "{:?}", says(&text));
        let c = os(&d, &text);
        let r = &c.roles["ourshell"];
        assert_eq!((r.package.as_str(), r.shell.package.as_str(), r.lock_screen.package.as_str(), r.notifications.package.as_str()), ("ours", "dux", "dux", "dux"));
        assert!(has(&c, "dux-shell") && has(&c, "foot") && !has(&c, "waybar"), "{:?}", c.packages);
        // Listed as well, and in YAML.
        assert_eq!(os(&d, &sys("ours dux", "\tdesktop ours\n\tshell dux\n\tpackages {\n\t\tdux\n\t}\n")).roles["ourshell"].shell.package, "dux");
        assert_eq!(os(&d, "hostname: x\ndesktop: ours\nshell: dux\n").roles["ourshell"].shell.package, "dux");
        // One role alone: the rest stay.
        let c = os(&d, &sys("parts dunst", "\tdesktop parts\n\tnotifications dunst\n"));
        let r = &c.roles["parts"];
        assert_eq!((r.shell.package.as_str(), r.lock_screen.package.as_str(), r.notifications.package.as_str()), ("panel", "locker", "dunst"));
        assert!(!has(&c, "mako") && has(&c, "waybar"));
        // One that leaves another role unfilled.
        let text = sys("ours panel", "\tdesktop ours\n\tshell panel\n");
        assert_eq!(says(&text), [(7, "desktop: ours has no lock screen: bar was its lock screen too, and `shell panel` leaves bar out: pick another, `lock-screen <package>`".to_string())]);
        assert!(says(&sys("ours panel locker toasts", "\tdesktop ours\n\tshell panel\n\tlock-screen locker\n\tnotifications toasts\n")).is_empty(), "what it says to write works");
        // One that's none, a whole desktop, and a desktop that is its own.
        assert!(says(&sys("ours toasts", "\tdesktop ours\n\tshell toasts\n"))[0].1.contains("shell: no shell toasts (listed here: bar)"));
        let got = says(&sys("ours hypr", "\tdesktop ours\n\tshell hypr\n"));
        assert!(got.len() == 1 && got[0].1.contains("hypr is a whole desktop: write `desktop hypr`"), "{got:?}");
        let got = says(&sys("hypr panel", "\tdesktop hypr\n\tshell panel\n"));
        assert!(got.len() == 1 && got[0].1.contains("hypr is its own shell, and panel (listed here) is another"), "{got:?}");
        // A person's shell is their lines, as ever; a set doesn't pick.
        assert!(load_text("user ada {\n\tshell {\n\t\tzsh \"a\"\n\t}\n}\n", "user.nami", &d).is_ok());
        assert!(load_text("shell: dux\n", "user.nami", &d).is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    /// namiOS with someone else's desktop: the login screen and Settings stay, its shell goes.
    #[test]
    fn namios_with_another_picked() {
        if !crate::config::tests::namios_examples() {
            return;
        }
        let d = at("namios");
        let ex = crate::config::tests::ex;
        let c = os(&d, &format!("hostname: x\npackages:\n  - {}\n  - {}\n  - firefox\n", ex("namios-base"), ex("namios-desktop")));
        assert_eq!(c.desktop, ["niri"]);
        assert!(has(&c, "namios-shell") || c.files.keys().any(|k| k.as_str() == Some("/etc/niri/config.kdl")));
        for list in [vec!["namios-base", "namios-desktop"], vec!["namios"]] {
            let list: String = list.iter().map(|p| format!("  - {}\n", ex(p))).collect();
            let c = os(&d, &format!("hostname: x\npackages:\n{list}  - firefox\ndesktop: hypr\n"));
            assert_eq!((c.desktop.clone(), c.login_screen.as_deref()), (vec!["hyprland".to_string()], Some("greetd")));
            for p in ["hyprland", "hyprlock", "firefox", "nami-gui", "systemd"] {
                assert!(has(&c, p), "no {p}: {:?}", c.packages);
            }
            for p in ["swayidle", "evolution-ews", "gdm", "gnome-shell"] {
                assert!(!has(&c, p), "{p} is still there");
            }
            assert!(!c.files.keys().any(|k| k.as_str() == Some("/etc/niri/config.kdl")));
        }
        std::fs::remove_dir_all(&d).ok();
    }

    /// A package leaves out what others it's with bring, but not what the file itself lists.
    #[test]
    fn a_package_leaves_out_a_whole_one() {
        let d = at("leaves-out");
        std::fs::create_dir_all(d.join("packages/acme")).unwrap();
        std::fs::write(d.join("packages/acme/package.nami"), "provides:\n  shell:\n    service: foot\n  lock-screen:\n    command: foot lock\n  notifications: {}\npackages:\n  - ../everything\nwithout:\n  - bar\n").unwrap();
        // (With a shell of its own in the bar's place, or the desktop would have none.)
        let c = os(&d, "hostname: x\npackages:\n  - acme\n");
        assert!(has(&c, "foot") && has(&c, "git") && !has(&c, "waybar") && !has(&c, "bar"), "{:?}", c.packages);
        // Listed by the file, it's there again.
        std::fs::write(d.join("packages/acme/package.nami"), "packages:\n  - ../everything\nwithout:\n  - bar\n").unwrap();
        assert!(has(&os(&d, "hostname: x\npackages:\n  - acme\n  - bar\n"), "waybar"));
        assert!(has(&os(&d, "hostname: x\npackages:\n  - everything\n"), "waybar"));
        std::fs::remove_dir_all(&d).ok();
    }

    /// A distribution of someone's own, on nami's packages or on namiOS's: it's theirs.
    #[test]
    fn a_distribution_says_who_it_is() {
        let d = at("distribution");
        let put = |f: &str, t: &str| {
            std::fs::create_dir_all(d.join("packages").join(f)).unwrap();
            std::fs::write(d.join("packages").join(f).join("package.nami"), t).unwrap();
        };
        put("acme-os", "provides:\n  distribution:\n    id: acme\n    name: Acme OS\n    homepage: https://acme.example\npackages:\n  - ../parent-os\n  - ../hypr\n");
        put("parent-os", "provides:\n  distribution:\n    id: parent\n    name: ParentOS\npackages:\n  - git\n");
        let who = |text: &str| os(&d, text).distribution.map(|w| (w.id, w.name, w.homepage));
        assert_eq!(who("hostname: x\npackages:\n  - acme-os\n"), Some(("acme".into(), "Acme OS".into(), Some("https://acme.example".into()))));
        assert_eq!(who("hostname: x\npackages:\n  - parent-os\n"), Some(("parent".into(), "ParentOS".into(), None)));
        assert_eq!(who("hostname: x\npackages:\n  - git\n"), None);
        let e = load_text("hostname: x\npackages:\n  - acme-os\n  - parent-os\n", "system.nami", &d).unwrap_err().to_string();
        assert!(e.contains("two distributions"), "{e}");
        let e = load_text("hostname: x\ndistribution:\n  id: x\n", "system.nami", &d).unwrap_err().to_string();
        assert!(e.contains("`provides distribution`"), "{e}");
        for (bad, why) in [("id: acme", "name: is missing"), ("id: Acme OS\n    name: Acme", "small letters"), ("id: acme\n    name: 'Acme \"OS\"'", "without quotes"), ("id: acme\n    name: Acme\n    homepage: acme.example", "https://")] {
            put("acme-os", &format!("provides:\n  distribution:\n    {bad}\n"));
            let e = load_text("hostname: x\npackages:\n  - acme-os\n", "system.nami", &d).unwrap_err().to_string();
            assert!(e.contains(why), "{bad}: {e}");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    /// The login screen and the kernel are picked as the desktop is.
    #[test]
    fn a_login_screen_and_a_kernel_are_one_line_too() {
        let d = at("others");
        let put = |f: &str, t: &str| {
            std::fs::create_dir_all(d.join("packages").join(f)).unwrap();
            std::fs::write(d.join("packages").join(f).join("package.nami"), t).unwrap();
        };
        put("tui", "provides:\n  login-screen:\n    service: greetd\npackages:\n  - tuigreet\n");
        put("fancy", "provides:\n  login-screen:\n    service: greetd\npackages:\n  - regreet\n");
        put("fast", "provides:\n  kernel:\n    package-set: linux_zen\npackages:\n  - scx\n");
        put("steady", "provides:\n  kernel:\n    package-set: linux_lts\n");
        put("all", "packages:\n  - ../ours\n  - ../fancy\n  - ../steady\n");
        let c = os(&d, "hostname: x\npackages:\n  - all\n");
        assert_eq!((c.login_screen.as_deref(), c.kernel.as_deref()), (Some("greetd"), Some("linux_lts")));
        let c = os(&d, "hostname: x\npackages:\n  - all\nlogin-screen: tui\nkernel: fast\n");
        assert_eq!((c.login_screen.as_deref(), c.kernel.as_deref()), (Some("greetd"), Some("linux_zen")));
        assert!(has(&c, "tuigreet") && !has(&c, "regreet") && has(&c, "scx") && has(&c, "waybar"), "{:?}", c.packages);
        let c = os(&d, "from ./packages import {\n\ttui\n\tfast\n\tall\n}\nsystem x {\n\tpackages {\n\t\tall\n\t}\n\tlogin-screen tui\n\tkernel fast\n}\n");
        assert_eq!((c.login_screen.as_deref(), c.kernel.as_deref()), (Some("greetd"), Some("linux_zen")));
        let flat = flat_text("hostname: x\npackages:\n  - all\nkernel: fast\n", "system.nami", &d).unwrap();
        assert!(flat.contains("kernel: linux_zen"), "{flat}");
        // Two listed: the file picks.
        let e = load_text("hostname: x\npackages:\n  - fast\n  - steady\n", "system.nami", &d).unwrap_err().to_string();
        assert!(e.contains("`kernel fast`"), "{e}");
        assert_eq!(os(&d, "hostname: x\npackages:\n  - fast\n  - steady\nkernel: steady\n").kernel.as_deref(), Some("linux_lts"));
        for (text, line, want) in [("hostname: x\npackages:\n  - all\nkernel: ferst\n", 4, "no kernel ferst"), ("hostname: x\nlogin-screen: git\npackages:\n  - all\n", 2, "no login screen git")] {
            let got = crate::config::check(text, "system.nami", &d, None).into_iter().map(|d| (d.line, d.message)).collect::<Vec<_>>();
            assert!(got.iter().any(|(l, m)| *l == line && m.contains(want)), "{text}{got:?}");
        }
        std::fs::remove_dir_all(&d).ok();
    }
}
