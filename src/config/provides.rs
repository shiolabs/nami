//! `provides:` in a package.nami: the parts of a computer a package can be, and what each
//! has to say to be one. A computer has one of each, picked by the name of a package that
//! provides it (`desktop: hyprland-desktop`, `login-screen: gdm`, `kernel: kernel-zen`): the
//! package comes by being picked, and the others that provide it are left out.

use super::*;

/// A part a computer has one of.
struct Interface {
    name: &'static str,
    /// What a package gives to be one: the key, and what it is. The first is what nami knows it
    /// by: a computer's file may name that too.
    needs: &'static [(&'static str, &'static str)],
    /// What the first never ends in.
    never: &'static [&'static str],
    /// What it may say besides.
    may: &'static [(&'static str, &'static str)],
}

const INTERFACES: &[Interface] = &[
    Interface {
        name: "desktop",
        needs: &[("session", "its session's name on the login screen, the <name> of its wayland-sessions/<name>.desktop"), ("lock-command", "the command that locks the screen")],
        never: &[".desktop"],
        may: &[],
    },
    Interface { name: "login-screen", needs: &[("service", "the systemd service that shows it, as greetd or gdm")], never: &[".service"], may: &[] },
    Interface { name: "kernel", needs: &[("package-set", "the catalog's packages for it, the <name> that has <name>.kernel, as linux_zen")], never: &[".kernel"], may: &[] },
    // (Not picked by name: whose computer it is comes with the packages, the nearest one's.)
    Interface {
        name: "distribution",
        needs: &[("id", "a short name for programs, in small letters, as os-release's ID"), ("name", "its name for people, on the boot menu and in Settings")],
        never: &[],
        may: &[("homepage", "its address, https://...")],
    },
];

/// The parts a computer's file picks by name.
pub(super) const PARTS: [&str; 3] = ["desktop", "login-screen", "kernel"];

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
            let hint = closest(&extra, &keys).map_or(format!("it has {}", keys.join(" and ")), |c| format!("did you mean {c}?"));
            anyhow::bail!("{name}: provides: {k}: {extra}: {hint}");
        }
        if i.name == "distribution" {
            let said = |k: &str| given.get(k).and_then(Value::as_str).unwrap_or_default();
            anyhow::ensure!(said("id").chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c)), "{name}: provides: {k}: id: {:?}: small letters, digits, - and _", said("id"));
            anyhow::ensure!(said("name").chars().count() <= 24 && !said("name").contains(|c: char| c.is_control() || "\"'\\\\$`".contains(c)), "{name}: provides: {k}: name: {:?}: at most 24 letters, without quotes", said("name"));
            anyhow::ensure!(given.get("homepage").is_none() || said("homepage").starts_with("https://") && !said("homepage").contains(|c: char| c.is_whitespace() || c.is_control() || "\"'\\\\$`".contains(c)), "{name}: provides: {k}: homepage: https://...");
        }
        let id = i.needs[0].0;
        if let Some(s) = given.get(id).and_then(Value::as_str) {
            let end = i.never.iter().find(|e| s.ends_with(**e));
            anyhow::ensure!(end.is_none() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)), "{name}: provides: {k}: {id}: {s:?}: a name, without {} or a path", i.never.join(" or "));
        }
    }
    Ok(())
}

/// The packages this file and what it lists have that provide `part`, and what each is known by:
/// a desktop's session, a login screen's service, a kernel's set.
pub(super) fn providers(part: &str) -> Vec<(String, String)> {
    let Some(i) = INTERFACES.iter().find(|i| i.name == part) else { return Vec::new() };
    let here = THIS_FILES.with(|t| t.borrow().clone());
    FOLDERS.with(|f| f.borrow().iter().filter(|(n, _)| here.contains(*n)).filter_map(|(n, m)| Some((n.clone(), said_by(n, m)?.get(part)?.get(i.needs[0].0)?.as_str()?.to_string()))).collect())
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
            [Some(p.clone()), own].into_iter().flatten().find(|name| {
                let mut v = Value::Mapping([("packages".into(), Value::Sequence(vec![Value::from(name.as_str())]))].into_iter().collect());
                resolve_names(&mut v, base);
                v["packages"][0].as_str().is_some_and(|r| r != name.as_str())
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
    there.iter().filter(|d| !is(d)).map(|(n, _)| n.clone()).collect()
}

/// What's picked and is none, said with what there is. (A desktop's is said by
/// [`super::computer::check`], with the ones that are desktops the way before.)
pub(super) fn none_such(part: &str, picked: &[String]) -> Option<String> {
    let there = providers(part);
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
        put("packages/hypr/package.nami", "provides:\n  desktop:\n    session: hyprland\n    lock-command: hyprlock\npackages:\n  - hyprland\n  - hyprlock\n".into());
        put("packages/ours/package.nami", "provides:\n  desktop:\n    session: ourshell\n    lock-command: lock\npackages:\n  - ../bar\n  - foot\n".into());
        put("packages/bar/package.nami", "packages:\n  - waybar\n".into());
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
            ("provides:\n  desktop:\n    session: x\n", "provides: desktop: lock-command: is missing"),
            ("provides:\n  desktop:\n", "session: is missing"),
            ("provides:\n  dekstop:\n    session: x\n", "did you mean desktop?"),
            ("provides:\n  desktop:\n    session: x\n    lock-command: y\n    lock-comand: z\n", "did you mean lock-command?"),
            ("provides:\n  desktop:\n    session: x.desktop\n    lock-command: y\n", "without .desktop or a path"),
            ("provides:\n  login-screen: {}\n", "provides: login-screen: service: is missing"),
            ("provides:\n  kernel:\n    package-set: linux_zen.kernel\n", "without .kernel or a path"),
            ("provides:\n  desktop:\n    session: x.y/z\n    lock-command: y\n", "without .desktop or a path"),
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
        std::fs::write(d.join("packages/acme/package.nami"), "packages:\n  - ../everything\nwithout:\n  - bar\n").unwrap();
        let c = os(&d, "hostname: x\npackages:\n  - acme\n");
        assert!(has(&c, "foot") && has(&c, "git") && !has(&c, "waybar") && !has(&c, "bar"), "{:?}", c.packages);
        assert!(has(&os(&d, "hostname: x\npackages:\n  - acme\n  - bar\n"), "waybar"), "the file lists it");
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
