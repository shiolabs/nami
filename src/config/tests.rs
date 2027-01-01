/// NAMI_DUMP_CONFIGS="a.nami b.nami" NAMI_DUMP_OUT=dir cargo test dump_configs -- --ignored
/// writes each computer file as nami reads it, to compare before and after a format change.
#[test]
fn keys_only_a_computer_nami_made_acts_on() {
    assert_eq!(only_on_nami_os("hostname: pc\npackages: [ripgrep]\nenv: { A: b }\nusers: { ada: {} }\nwifi: {}\n").as_deref(), Some("hostname:, env: and users:"));
    assert_eq!(only_on_nami_os("settings: {}\n").as_deref(), Some("settings:"));
    assert_eq!(only_on_nami_os("packages: [ripgrep]\nfiles: {}\nservices: []\n"), None);
}

/// On another distribution, `nami check` flags each key and set only namiOS acts on.
#[test]
fn what_another_distro_keeps_its_own() {
    let said = |text: &str, distro: Option<&str>| not_on_this_distro(text, distro, None).into_iter().map(|d| (d.line, d.severity, d.message)).collect::<Vec<_>>();
    let d = said("packages: [ripgrep]\nhostname: pc\nusers:\n  ada: {}\ntimezone: Europe/Copenhagen\nwifi: {}\nenv: { A: b }\n", Some("Ubuntu"));
    assert_eq!(
        d,
        [
            (2, Severity::Warning, "`hostname` only works on namiOS. Ubuntu keeps its own computer name.".to_string()),
            (3, Severity::Warning, "`users` only works on namiOS. Ubuntu keeps its own users.".to_string()),
            (5, Severity::Warning, "`timezone` only works on namiOS. Ubuntu keeps its own time zone.".to_string()),
            (7, Severity::Warning, "`environment` only works on namiOS. Ubuntu keeps its own environment variables.".to_string()),
        ]
    );
    assert_eq!(said("keyboard: de\n", None)[0].2, "`keyboard` only works on namiOS. This distribution keeps its own keyboard layout.");
    assert!(said("packages: [ripgrep]\nfiles: {}\nservices: []\n", Some("Fedora Linux")).is_empty());

    let tmp = std::env::temp_dir().join(format!("nami-distro-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("nix/var/nami")).unwrap();
    std::fs::create_dir_all(tmp.join("packages/desk")).unwrap();
    std::fs::write(tmp.join("packages/desk/package.nami"), "packages: [htop]\n").unwrap();
    std::fs::write(tmp.join("nix/var/nami/index.json"), "{\"htop\":{\"name\":\"htop-1\",\"outputs\":{\"out\":\"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-htop-1\"}}}").unwrap();
    let store = crate::store::Store::open_direct_readonly(&tmp).unwrap();
    let index = crate::index::Index::load(&store).unwrap();
    let text = "packages:\n  - htop\n  - desk\n";
    load_text(text, SYSTEM_FILE, &tmp).unwrap();
    let d: Vec<_> = not_on_this_distro(text, Some("Ubuntu"), Some(&index)).into_iter().map(|d| (d.line, d.message, d.hint)).collect();
    assert_eq!(d, [(3, "desk is a set for namiOS; left out here".to_string(), Some("Ubuntu keeps its own system".to_string()))]);
    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
#[ignore]
fn dump_configs() {
    let out = std::path::PathBuf::from(std::env::var("NAMI_DUMP_OUT").expect("NAMI_DUMP_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    for f in std::env::var("NAMI_DUMP_CONFIGS").expect("NAMI_DUMP_CONFIGS").split_whitespace() {
        let name = f.replace('/', "_");
        let text = match load(Path::new(f)) {
            Ok(c) => format!("{c:#?}\n"),
            Err(e) => format!("error: {e:#}\n"),
        };
        std::fs::write(out.join(name), text).unwrap();
    }
}
/// Shell lines from package folders and the file's own all run: they add up, as lists do.
#[test]
fn shell_lines_add_up() {
    let d = std::env::temp_dir().join(format!("nami-shell-lines-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (p, text) in [("zoxide", "shell:\n  bash: eval \"$(zoxide init bash)\"\n  zsh: eval \"$(zoxide init zsh)\"\n"), ("fzf", "shell:\n  bash: eval \"$(fzf --bash)\"\n")] {
        std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
        std::fs::write(d.join("packages").join(p).join("package.nami"), text).unwrap();
    }
    let c = load_text("packages:\n  - ./packages/zoxide\n  - ./packages/fzf\nshell:\n  bash: |\n    echo mine\n", USER_FILE, &d).unwrap();
    let shell = c.home.unwrap().shell;
    assert_eq!(shell["bash"], "eval \"$(zoxide init bash)\"\neval \"$(fzf --bash)\"\necho mine\n");
    assert_eq!(shell["zsh"], "eval \"$(zoxide init zsh)\"");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A package folder of your own; one that builds nothing is the catalog's package, set up.
#[test]
fn own_package_folders() {
    let d = std::env::temp_dir().join(format!("nami-own-packages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for p in ["packages/mytool", "packages/htop"] {
        std::fs::create_dir_all(d.join(p)).unwrap();
    }
    std::fs::write(d.join("packages/mytool/package.nami"), "name: mytool\ninstall: mkdir $out\nservices:\n  - mytool:\n      run: mytool serve\n      /etc/mytool.conf: x\n").unwrap();
    std::fs::write(d.join("packages/htop/package.nami"), "files:\n  /etc/htoprc: y\n").unwrap();
    let c = load_text("packages:\n  - ./packages/mytool\n  - ./packages/htop\nhostname: x\n", SYSTEM_FILE, &d).unwrap();
    assert!(c.packages.contains(&"./packages/mytool".to_string()) && c.packages.contains(&"htop".to_string()), "{:?}", c.packages);
    let os = c.os.as_ref().unwrap();
    assert_eq!(os.files["/etc/htoprc"], Value::from("y"));
    assert_eq!(os.files["/etc/mytool.conf"], Value::from("x"));
    assert_eq!(os.services["mytool"]["run"], Value::from("mytool serve"));
    assert!(c.files.is_empty() && c.services.is_empty(), "{:?} {:?}", c.files, c.services);
    let e = load_text("recipes: ./packages\n", USER_FILE, &d).unwrap_err().to_string();
    assert!(e.contains("`recipes` is gone: import your own packages"), "{e}");
    std::fs::remove_dir_all(&d).unwrap();
}

// Off namiOS, a package the file lists sets up its services and files there too, as the
// file's own, with all a package it lists by path sets up in turn; its groups are namiOS's.
#[test]
fn own_recipes_set_up_off_namios() {
    let d = std::env::temp_dir().join(format!("nami-own-recipes-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for p in ["packages/greeter", "packages/helper"] {
        std::fs::create_dir_all(d.join(p)).unwrap();
    }
    std::fs::write(d.join("packages/greeter/package.nami"), "name: greeter\ninstall: mkdir $out\npackages:\n  - ../helper\n  - postgresql\nservices:\n  - greeter:\n      run: greeter serve\nfiles:\n  /etc/greeter.conf: hi\ngroups:\n  greeter: admins\n").unwrap();
    std::fs::write(d.join("packages/helper/package.nami"), "name: helper\ninstall: mkdir $out\nfiles:\n  /etc/helper.conf: deep\n").unwrap();
    std::fs::create_dir_all(d.join("packages/db")).unwrap();
    std::fs::write(d.join("packages/db/package.nami"), "packages:\n  - redis\nservices:\n  - db:\n      run: redis-server\n").unwrap();
    let text = "packages:\n  - ./packages/greeter\n  - ./packages/db\n";
    super::merge::TEST_ON_NAMI_OS.with(|c| c.set(false));
    let off = load_text(text, SYSTEM_FILE, &d);
    let said = own_setup();
    super::merge::TEST_ON_NAMI_OS.with(|c| c.set(true));
    let off = off.unwrap();
    assert_eq!(off.services["greeter"]["run"], Value::from("greeter serve"), "{:?}", off.services);
    assert_eq!(off.files["/etc/greeter.conf"], Value::from("hi"));
    assert_eq!(off.files["/etc/helper.conf"], Value::from("deep"), "what a package lists by path sets up too: {:?}", off.files);
    // Two packages' services, side by side; the programs they list come along, the one it builds too.
    assert_eq!(off.services["db"]["run"], Value::from("redis-server"), "{:?}", off.services);
    for p in ["postgresql", "redis", "./packages/helper"] {
        assert!(off.packages.iter().any(|x| x == p), "{p} isn't installed with the package that lists it: {:?}", off.packages);
    }
    assert_eq!(said, [
        "./packages/helper/package.nami: files".to_string(),
        "./packages/greeter/package.nami: files".into(),
        "./packages/greeter/package.nami: services".into(),
        "./packages/greeter/package.nami: groups (only on namiOS)".into(),
        "./packages/db/package.nami: services".into(),
    ]);
    // On namiOS, as before: the computer's, all of it.
    let on = load_text(text, SYSTEM_FILE, &d).unwrap();
    assert!(on.files.is_empty() && on.services.is_empty());
    assert_eq!(on.os.as_ref().unwrap().files["/etc/greeter.conf"], Value::from("hi"));
    assert_eq!(on.os.as_ref().unwrap().files["/etc/helper.conf"], Value::from("deep"));
    std::fs::remove_dir_all(&d).unwrap();
}

/// A stack: a package that only lists two service packages by path. Listed once, off namiOS,
/// both services run, each package's setup taken once (two list the same), and nothing is
/// said to be left out of the stack itself.
#[test]
fn a_stack_of_packages_sets_up_each() {
    let d = std::env::temp_dir().join(format!("nami-stack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for p in ["stack", "web", "api", "common"] {
        std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
    }
    std::fs::write(d.join("packages/stack/package.nami"), "packages:\n  - ../web\n  - ../api\n").unwrap();
    std::fs::write(d.join("packages/web/package.nami"), "extends: busybox\npackages:\n  - ../common\nservices:\n  - web:\n      run: busybox httpd -f -p 8080\n").unwrap();
    std::fs::write(d.join("packages/api/package.nami"), "extends: socat\npackages:\n  - ../common\nservices:\n  - api:\n      run: socat TCP-LISTEN:8081,fork EXEC:cat\nfiles:\n  /etc/api.conf: x\n").unwrap();
    std::fs::write(d.join("packages/common/package.nami"), "extends: jq\nfiles:\n  /etc/common.conf: shared\n").unwrap();
    let text = "packages:\n  - ./packages/stack\n";
    super::merge::TEST_ON_NAMI_OS.with(|c| c.set(false));
    let off = load_text(text, SYSTEM_FILE, &d);
    let said = own_setup();
    let here = [set_up_here("stack"), set_up_here("busybox"), set_up_here("socat")];
    super::merge::TEST_ON_NAMI_OS.with(|c| c.set(true));
    let off = off.unwrap();
    assert_eq!(off.services["web"]["run"], Value::from("busybox httpd -f -p 8080"), "{:?}", off.services);
    assert_eq!(off.services["api"]["run"], Value::from("socat TCP-LISTEN:8081,fork EXEC:cat"));
    assert_eq!(off.files["/etc/api.conf"], Value::from("x"));
    assert_eq!(off.files["/etc/common.conf"], Value::from("shared"));
    for p in ["busybox", "socat", "jq"] {
        assert!(off.packages.iter().any(|x| x == p), "{p}: {:?}", off.packages);
    }
    assert_eq!(said.iter().filter(|s| s.contains("common")).count(), 1, "each package once: {said:?}");
    assert!(said.iter().any(|s| s == "./packages/web/package.nami: services"), "{said:?}");
    assert_eq!(here, [true, true, true]);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A person's own folders, off namiOS: one that lists packages is those, whatever it's called
/// (`dev/db` isn't the catalog's db), at any depth; one that lists none, or names its program,
/// is that program; and all of each one's setup applies, so nothing is said to be left out.
#[test]
fn a_persons_folders_are_what_they_list() {
    let d = std::env::temp_dir().join(format!("nami-folders-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (p, text) in [
        ("dev", "packages:\n  - ./db\n  - ./zed\n"),
        ("dev/db", "packages:\n  - nixpkgs:\n      - usql\n      - redis\nfiles:\n  ~/.agents/db.md: x\n"),
        ("dev/zed", "packages:\n  - cask:\n      - zed\nenv:\n  VISUAL: zed\n"),
        ("bat", "files:\n  ~/.config/bat/config: x\n"),
        ("edit", "extends: helix\npackages:\n  - nil\n"),
    ] {
        std::fs::create_dir_all(d.join(p)).unwrap();
        std::fs::write(d.join(p).join("package.nami"), text).unwrap();
    }
    super::merge::TEST_ON_NAMI_OS.with(|c| c.set(false));
    let read = load_text("packages:\n  - ./dev\n  - ./bat\n  - ./edit\n", USER_FILE, &d);
    let (groups, here) = (groups(), [set_up_here("bat"), set_up_here("helix")]);
    super::merge::TEST_ON_NAMI_OS.with(|c| c.set(true));
    let read = read.unwrap();
    let mut packages = read.packages.clone();
    packages.sort();
    assert_eq!(packages, ["bat", "cask:zed", "helix", "nil", "redis", "usql"]);
    let home = read.home.as_ref().unwrap();
    assert_eq!(home.env["VISUAL"], "zed");
    assert!(home.files.contains_key(".agents/db.md") && home.files.contains_key(".config/bat/config"));
    assert_eq!(groups, [("db".to_string(), "./dev/db".to_string()), ("dev".into(), "./dev".into()), ("zed".into(), "./dev/zed".into())]);
    assert_eq!(here, [true, true]);
    // The computer's keep the folder's name as their program.
    let system = load_text("packages:\n  - ./dev/db\n", SYSTEM_FILE, &d).unwrap();
    assert!(system.os.unwrap().packages.iter().any(|p| p == "db"));
    std::fs::remove_dir_all(&d).unwrap();
}

/// Packages that list each other in a circle are refused, with the circle.
#[test]
fn packages_in_a_circle_are_refused() {
    let d = std::env::temp_dir().join(format!("nami-circle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for p in ["a", "b"] {
        std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
    }
    std::fs::write(d.join("packages/a/package.nami"), "packages:\n  - ../b\nfiles:\n  /etc/a: a\n").unwrap();
    std::fs::write(d.join("packages/b/package.nami"), "packages:\n  - ../a\n").unwrap();
    for on in [false, true] {
        super::merge::TEST_ON_NAMI_OS.with(|c| c.set(on));
        let e = load_text("packages:\n  - ./packages/a\n", SYSTEM_FILE, &d).map(|_| String::new()).unwrap_or_else(|e| e.to_string());
        super::merge::TEST_ON_NAMI_OS.with(|c| c.set(true));
        assert!(e.contains("these packages list each other in a circle: a → b → a"), "{e}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}

/// A bare name in a package's `packages:` is the catalog's package, even with a folder of that
/// name beside it; `../git` is that folder. `nami check` says which is which.
#[test]
fn a_bare_name_in_a_package_is_the_catalogs() {
    let d = std::env::temp_dir().join(format!("nami-bare-in-package-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for p in ["forgejo", "git", "site"] {
        std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
    }
    std::fs::write(d.join("packages/forgejo/package.nami"), "packages:\n  - git\nservices:\n  - forgejo:\n      run: forgejo web\n").unwrap();
    std::fs::write(d.join("packages/git/package.nami"), "files:\n  /etc/gitconfig: from the folder\n").unwrap();
    std::fs::write(d.join("packages/site/package.nami"), "packages:\n  - ../git\n").unwrap();
    for on in [false, true] {
        super::merge::TEST_ON_NAMI_OS.with(|c| c.set(on));
        let c = load_text("packages:\n  - ./packages/forgejo\n", SYSTEM_FILE, &d);
        super::merge::TEST_ON_NAMI_OS.with(|c| c.set(true));
        let c = c.unwrap();
        let os = c.os.clone().unwrap_or_default();
        assert!(!c.files.contains_key("/etc/gitconfig") && !os.files.contains_key("/etc/gitconfig"), "the folder git isn't the catalog's git: {:?} {:?}", c.files, os.files);
        let all: Vec<String> = c.packages.iter().chain(&os.packages).cloned().collect();
        assert!(all.iter().any(|p| p == "git") && !all.iter().any(|p| p.contains("packages/git")), "{all:?}");
        // By its path: the folder.
        super::merge::TEST_ON_NAMI_OS.with(|c| c.set(on));
        let c = load_text("packages:\n  - ./packages/site\n", SYSTEM_FILE, &d);
        super::merge::TEST_ON_NAMI_OS.with(|c| c.set(true));
        let c = c.unwrap();
        let files = if on { c.os.unwrap().files } else { c.files };
        assert_eq!(files["/etc/gitconfig"], Value::from("from the folder"), "on namiOS: {on}");
    }
    // The top file's bare name still looks in packages/ first.
    let top = load_text("packages:\n  - git\n", SYSTEM_FILE, &d).unwrap();
    assert_eq!(top.os.unwrap().files["/etc/gitconfig"], Value::from("from the folder"));
    // nami check says which one a bare name is.
    let forgejo = std::fs::read_to_string(d.join("packages/forgejo/package.nami")).unwrap();
    let said = check(&forgejo, &d.join("packages/forgejo/package.nami").display().to_string(), &d.join("packages/forgejo"), None);
    let w: Vec<&Diagnostic> = said.iter().filter(|x| x.message.contains("is the catalog's git")).collect();
    assert_eq!(w.len(), 1, "{said:?}");
    assert_eq!((w[0].severity, w[0].line), (Severity::Warning, 2));
    assert_eq!(w[0].message, "packages: git is the catalog's git, not the package ../git beside this one");
    let site = std::fs::read_to_string(d.join("packages/site/package.nami")).unwrap();
    assert!(!check(&site, &d.join("packages/site/package.nami").display().to_string(), &d.join("packages/site"), None).iter().any(|x| x.message.contains("catalog's")));
    std::fs::remove_dir_all(&d).unwrap();
}

/// nami's own packages list each other by name: namios's `- niri` is niri's folder beside it.
#[test]
fn namis_own_packages_list_each_other_by_name() {
    let dir = examples_folder();
    let mut v: Value = serde_yaml::from_str("packages:\n  - niri\n  - ripgrep\n").unwrap();
    let by_name = super::read::resolve_package_names(&mut v, &dir.join(a_computer()), false, false);
    assert_eq!(by_name, ["../niri"], "{v:?}");
    assert_eq!(v["packages"][0], Value::from("../niri"));
    assert_eq!(v["packages"][1], Value::from("ripgrep"));
    // From a repo, never: a community package's bare name is the catalog's.
    let mut v: Value = serde_yaml::from_str("packages:\n  - niri\n").unwrap();
    assert!(super::read::resolve_package_names(&mut v, &dir.join(a_computer()), true, false).is_empty());
    assert_eq!(v["packages"][0], Value::from("niri"));
}

pub(crate) fn examples() -> Vec<(String, String, String)> {
    let root = examples_folder().to_path_buf();
    let mut out: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().filter_map(|e| {
        let text = std::fs::read_to_string(e.path().join("package.nami")).ok()?;
        Some((e.file_name().to_string_lossy().into_owned(), e.path().display().to_string(), text))
    }).collect();
    out.sort();
    out
}

/// nami's example service `name`, under the name it has in examples/.
fn example_service(name: &str) -> std::path::PathBuf {
    crate::oldnames::find(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/services").join(format!("{name}.nami")))
}

pub(crate) fn ex(name: &str) -> String {
    format!("{}/{name}", examples_folder().display())
}

/// nami's and namiOS's example packages in one folder, as a computer has them; namiOS's
/// list nami's by `../niri`. Made once a run, of links, in the build's own folder.
fn examples_folder() -> &'static Path {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else if std::fs::hard_link(e.path(), to.join(e.file_name())).is_err() {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    static FOLDER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    FOLDER.get_or_init(|| {
        let top = Path::new(env!("CARGO_MANIFEST_DIR"));
        // One per run, by process id; those of ended runs are removed.
        let own = Path::new(env!("OUT_DIR")).join("examples-for-tests");
        if let Ok(old) = std::fs::read_dir(&own) {
            for e in old.flatten() {
                if !Path::new("/proc").join(e.file_name()).exists() {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        let dir = own.join(format!("{}/examples/packages", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for from in [top.join("examples/packages"), top.join("../namios/packages")] {
            if from.is_dir() {
                copy(&from, &dir);
            }
        }
        dir
    })
}

/// Whether namiOS's own example packages are here; nami's public repo has none.
pub(crate) fn namios_examples() -> bool {
    crate::new::is_package("namios-bare")
}

/// A whole computer to test with: namiOS barebones, or niri without namiOS's packages.
pub(crate) fn a_computer() -> &'static str {
    if namios_examples() { "namios-bare" } else { "niri-desktop" }
}

#[test]
fn packages_only_add() {
    for (name, _, text) in examples() {
        let v: Value = crate::lang::read(&text).unwrap();
        for k in SINGLE_KEYS {
            assert!(v.get(*k).is_none(), "packages/{name}/package.nami sets {k}");
        }
    }
}

#[test]
fn a_folder_per_computer() {
    let d = std::env::temp_dir().join(format!("nami-computers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("laptop")).unwrap();
    std::fs::create_dir_all(d.join("files")).unwrap();
    std::fs::create_dir_all(d.join(".git")).unwrap();
    std::fs::write(d.join(SYSTEM_FILE), "packages:\n  - htop\n").unwrap();
    assert_eq!(computer_dir(&d, None, None).unwrap(), d);
    std::fs::remove_file(d.join(SYSTEM_FILE)).unwrap();
    std::fs::create_dir_all(d.join(SHARED_DIR)).unwrap();
    std::fs::write(d.join(SHARED_DIR).join("me.nami"), "packages:\n  - jq\n").unwrap();
    std::fs::create_dir_all(d.join("laptop/ada")).unwrap();
    std::fs::write(person_file(&d.join("laptop"), "ada"), "packages:\n  - ../../shared/me.nami\n").unwrap();
    std::fs::write(d.join("laptop").join(SYSTEM_FILE), "hostname: laptop\n").unwrap();
    assert_eq!(people(&d.join("laptop")), ["ada"]);
    assert_eq!(computers(&d), ["laptop"]);
    assert_eq!(computer_dir(&d, None, None).unwrap(), d.join("laptop"));
    std::fs::create_dir_all(d.join("desktop")).unwrap();
    std::fs::write(d.join("desktop").join(SYSTEM_FILE), "hostname: pc\n").unwrap();
    // A computer with only people's files, where nami doesn't manage the computer.
    std::fs::create_dir_all(d.join("work/ada")).unwrap();
    std::fs::write(person_file(&d.join("work"), "ada"), "packages:\n  - jq\n").unwrap();
    assert_eq!(computers(&d), ["desktop", "laptop", "work"]);
    assert_eq!(computer_dir(&d, None, Some("laptop")).unwrap(), d.join("laptop"));
    assert_eq!(computer_dir(&d, Some("desktop"), Some("laptop")).unwrap(), d.join("desktop"));
    let e = computer_dir(&d, None, Some("other")).unwrap_err().to_string();
    assert!(e.contains("several computers (desktop, laptop, work): none is named after this one (other)"), "{e}");
    let e = computer_dir(&d, Some("server"), None).unwrap_err().to_string();
    assert!(e.contains("no computer server there"), "{e}");
    let user = check("packages:\n  - ../../shared/me.nami\n", USER_FILE, &d.join("laptop/ada"), None);
    assert!(user.iter().all(|x| x.severity != Severity::Error), "{user:?}");
    let at = |c: &str| check(&std::fs::read_to_string(d.join(c).join(SYSTEM_FILE)).unwrap(), SYSTEM_FILE, &d.join(c), None);
    assert!(at("laptop").iter().all(|x| x.severity != Severity::Error), "{:?}", at("laptop"));
    assert!(at("desktop").iter().any(|x| x.message.contains("desktop/system.nami says hostname: pc: a computer's folder is named after it")), "{:?}", at("desktop"));
    let used = used(&d.join("laptop").join(SYSTEM_FILE)).unwrap();
    assert!(used.folders.contains(&d.join(SHARED_DIR).canonicalize().unwrap()), "{:?}", used.folders);
    std::fs::remove_dir_all(&d).unwrap();
}

use super::*;

/// What `nami check` says of a file, without the warnings for how its YAML is written: these
/// tests write their files short, with braces and brackets (yaml_text's tests have those).
fn check(text: &str, name: &str, base: &Path, index: Option<&Index>) -> Vec<Diagnostic> {
    unstyled(text, super::check(text, name, base, index))
}

fn check_project(text: &str, base: &Path, index: Option<&Index>) -> Vec<Diagnostic> {
    unstyled(text, super::check_project(text, base, index))
}

fn check_tier(text: &str, base: &Path, index: Option<&Index>, tier: Tier) -> Vec<Diagnostic> {
    unstyled(text, super::check_tier(text, base, index, tier))
}

fn unstyled(text: &str, said: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let style = strict_yaml(text);
    said.into_iter().filter(|d| !style.iter().any(|s| s.line == d.line && s.message == d.message)).collect()
}

#[test]
fn the_checks_say_how_yaml_is_written() {
    let d = super::check("packages: [jq]\nhistory: 5\n", USER_FILE, Path::new("."), None);
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!((d[0].line, d[0].severity), (1, Severity::Warning));
    assert_eq!(d[0].hint.as_deref(), Some("write it as:\npackages:\n  - jq"));
    assert_eq!(d[0].shown(USER_FILE, crate::style::Paint(false)), "user.nami:1: warning: brackets write a list on one line, and nami files write an item a line; write it as:\n    packages:\n      - jq");
    let d = super::check_project("packages: [jq]\ntasks:\n  t: echo\n", Path::new("."), None);
    assert_eq!(d.len(), 1, "{d:?}");
    // A mistake is said at its line, and the file isn't read.
    let d = super::check("packages:\n  - git\n   - ripgrep\n", USER_FILE, Path::new("."), None);
    assert_eq!((d.len(), d[0].line, d[0].severity), (1, 3, Severity::Error), "{d:?}");
    assert!(d[0].message.starts_with("`- ripgrep` is indented further than `- git` above it"), "{d:?}");
    let e = load_text("packages:\n\t- git\n", USER_FILE, Path::new(".")).unwrap_err();
    assert_eq!(e.to_string(), "user.nami:2: this line is indented with a tab, and nami files indent with spaces");
    assert_eq!(crate::errors::classify(&e), (crate::errors::Code::InvalidFile, Some("replace the tab with spaces, lined up with the lines around it".into())));
}

#[test]
fn updates_manual_keeps_the_daily_timer_off() {
    let base = Path::new("/");
    let mask = |text: &str| load_text(text, SYSTEM_FILE, base).unwrap().os.map(|o| o.mask).unwrap_or_default();
    assert_eq!(mask("packages: []\nupdates: manual\n"), [UPDATE_TIMER]);
    assert!(mask("packages: []\nupdates: auto\n").is_empty());
    assert!(mask("packages: []\n").is_empty());
    // Said both ways: once.
    assert_eq!(mask("updates: manual\nwithout: [nami-update.timer]\n"), [UPDATE_TIMER]);
    let e = load_text("updates: sometimes\n", SYSTEM_FILE, base).unwrap_err();
    assert!(format!("{e:#}").contains("updates: auto or manual, not sometimes"), "{e:#}");
    let d = check("packages: []\nupdates: false\n", SYSTEM_FILE, base, None);
    assert!(d.iter().any(|d| d.line == 2 && d.severity == Severity::Error && d.message.contains("auto or manual")), "{d:?}");
    assert!(check("packages: []\nupdates: manual\n", SYSTEM_FILE, base, None).iter().all(|d| d.severity != Severity::Error));
    assert!(load_text("updates: manual\n", USER_FILE, base).is_err());
    assert!(not_on_this_distro("packages: []\nupdates: manual\n", Some("Ubuntu"), None).is_empty());
    assert_eq!(only_on_nami_os("updates: manual\nhostname: a\n").as_deref(), Some("hostname:"));
}

#[test]
fn whether_the_computer_updates_itself() {
    assert!(updates_itself(""));
    assert!(updates_itself("packages: [vlc]\n"));
    assert!(updates_itself("updates: auto\n"));
    assert!(!updates_itself("updates: manual\n"));
    // The way earlier versions turned it off still counts.
    assert!(!updates_itself("without:\n  - nami-update.timer\n"));
    assert!(updates_itself("without: [printing]\n"));
    assert!(updates_itself("updates: [\n"));
}

#[test]
fn edits_versioned_entries() {
    let edit = |t: &str, ops: Vec<crate::config_edit::Op>| ops.iter().fold(t.to_string(), |t, op| crate::config_edit::apply(&t, op).unwrap());
    let text = "packages:\n  - firefox: 150   # for work\n  - jq\n";
    let listed = listed_packages(text);
    assert_eq!(listed.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["firefox@150", "jq"]);
    let removed = edit(text, remove_package(text, "firefox"));
    assert_eq!(removed, "packages:\n  - jq\n");
    let added = edit(&removed, add_package(&removed, "firefox@150").unwrap());
    assert_eq!(added, "packages:\n  - jq\n  - firefox: 150\n");
    let moved = edit(&added, add_package(&added, "firefox@151").unwrap());
    assert_eq!(listed_packages(&moved).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["jq", "firefox@151"], "{moved}");
    let t = "packages:\n  - git:\n      version: 2.50\n      ~/.gitconfig: { user: { name: A } }\n  - jq\n";
    assert_eq!(listed_packages(t)[0].0, "git@2.50");
    assert!(add_package(t, "git@2.51").is_err());
    assert_eq!(edit(t, remove_package(t, "git")), "packages:\n  - jq\n");
}

/// A package folder is the same package by path or name; the installer used to write
/// `./packages/nami-gui`.
#[test]
fn a_package_folder_by_its_path_or_its_name() {
    let edit = |t: &str, ops: Vec<crate::config_edit::Op>| ops.iter().fold(t.to_string(), |t, op| crate::config_edit::apply(&t, op).unwrap());
    let dir = std::env::temp_dir().join(format!("nami-same-package-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("packages/nami-gui")).unwrap();
    std::fs::write(dir.join("packages/nami-gui/package.nami"), "name: nami-gui\n").unwrap();
    let by_path = "packages:\n  - jq\n  - ./packages/nami-gui\n";
    assert!(same_package("./packages/nami-gui", "nami-gui", &dir));
    assert!(same_package("nami-gui", "./packages/nami-gui", &dir));
    assert!(same_package(&dir.join("packages/nami-gui").display().to_string(), "nami-gui", &dir));
    assert_eq!(edit(by_path, remove_package_in(by_path, "nami-gui", &dir)), "packages:\n  - jq\n");
    let by_name = "packages:\n  - jq\n  - nami-gui\n";
    assert_eq!(edit(by_name, remove_package_in(by_name, "./packages/nami-gui", &dir)), "packages:\n  - jq\n");
    assert!(!same_package("firefox@150", "firefox@151", &dir) && same_package("firefox@150", "firefox@150", &dir));
    let fx = "packages:\n  - firefox: 150\n";
    assert_eq!(remove_package_in(fx, "firefox", &dir).len(), 1);
    assert!(!same_package("./packages/nami-gui", "jq", &dir));
    assert!(remove_package_in(by_path, "gui", &dir).is_empty());
    std::fs::remove_dir_all(dir.join("packages/nami-gui")).unwrap();
    assert!(!same_package("./packages/nami-gui", "nami-gui", &dir));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn versions_are_the_text_written_however_written() {
    let here = Path::new(".");
    for text in [
        "packages: [{python3: 3.10}]\n",
        "packages:\n  - \"python3\": 3.10\n",
        "files:\n  ~/notes: { python3: 3.12 }\npackages:\n  - python3: 3.10\n",
        "packages:\n  - python3:\n      version: 3.10\n",
    ] {
        let c = load_text(text, "user.nami", here).unwrap();
        assert_eq!(c.packages, ["python3@3.10"], "{text}");
    }
    let said = check("packages:\n  - python3: 3.10\n  - python3: 3.12\n", "user.nami", here, None);
    assert_eq!(said.len(), 1, "{:?}", said.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!(said[0].message.contains("two versions, 3.10 and 3.12"), "{}", said[0].message);
}

#[test]
fn a_recipes_version_is_the_text_written() {
    let text = "name: hello\nversion: 1.10\nsource: { url: https://example.org/hello-1.10.tar.gz, sha256: ab }\n";
    let (recipe, _) = crate::build::split_package(text).unwrap();
    let recipe: crate::build::Recipe = serde_yaml::from_value(Value::Mapping(recipe.unwrap())).unwrap();
    assert_eq!(recipe.version, "1.10");
    assert!(check(text, "packages/hello/package.nami", Path::new("."), None).is_empty());
}

#[test]
fn env_is_the_text_written_in_every_file() {
    let env = "env:\n  PORT: 8080\n  V: 3.10\n  DEBUG: true\n";
    let want = [("DEBUG", "true"), ("PORT", "8080"), ("V", "3.10")];
    let pairs = |m: &std::collections::BTreeMap<String, String>| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>();
    let want: Vec<(String, String)> = want.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let user = load_text(env, "user.nami", Path::new(".")).unwrap();
    assert_eq!(pairs(&user.home.unwrap().env), want);
    let computer = load_text(env, "system.nami", Path::new(".")).unwrap();
    assert_eq!(pairs(&computer.os.unwrap().environment), want);
    let dir = std::env::temp_dir().join(format!("nami-env-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("project.nami"), format!("packages: [jq]\n{env}")).unwrap();
    let project = crate::project::read(&dir.join("project.nami")).unwrap();
    assert_eq!(pairs(&project.env), want);
    for name in ["user.nami", "system.nami"] {
        assert!(check(env, name, Path::new("."), None).is_empty(), "{name}");
    }
    assert!(check(&format!("packages: [jq]\n{env}tasks: {{ t: echo }}\n"), "project.nami", &dir, None).is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn config_edits_keep_versions_and_env_as_text() {
    use crate::config_edit::{apply, Op};
    let p = |s: &str| s.split('.').map(String::from).collect::<Vec<_>>();
    let v = |path: &str, item: bool, t: &str| crate::yaml_text::at(&p(path), item, t).unwrap();
    let t = apply("env:\n  A: b\n", &Op::Set { path: p("env.V"), value: v("env.V", false, "3.10") }).unwrap();
    assert_eq!(load_text(&t, "user.nami", Path::new(".")).unwrap().home.unwrap().env["V"], "3.10");
    let t = apply("env:\n  A: b\n", &Op::Set { path: p("env.PORT"), value: v("env.PORT", false, "8080") }).unwrap();
    assert!(t.contains("PORT:"), "{t}");
    let flow = "packages: [jq, {python3: 3.10}]\n";
    let t = apply(flow, &Op::Add { path: p("packages"), value: Value::from("git") }).unwrap();
    assert_eq!(load_text(&t, "user.nami", Path::new(".")).unwrap().packages, ["jq", "python3@3.10", "git"]);
    let t = apply("packages:\n  - jq\n  - python3: 3.10\n", &Op::Remove { path: p("packages"), value: v("packages", true, "python3: 3.10") }).unwrap();
    assert_eq!(t, "packages:\n  - jq\n");
}

#[test]
fn versioned_packages() {
    let c = load_text("packages:\n  - firefox: 150\n  - python3: 3.10   # as written, not 3.1\n  - jq@1.7\n  - git\n  - htop: \"3.4\"\n", "t", Path::new(".")).unwrap();
    assert_eq!(c.packages, ["firefox@150", "python3@3.10", "jq@1.7", "git", "htop@3.4"]);
    assert_eq!(c.os.unwrap().packages[4], "htop@3.4");
    assert!(load_text("packages:\n  - firefox: [1]\n", "t", Path::new(".")).is_err());
}

#[test]
fn a_python_with_its_packages() {
    let c = load_text("packages:\n  - jq\n  - python3:\n      version: 3.13\n      with: [requests, numpy]\n  - python314: { with: [django] }\n  - python3: { with: [] }\n", "t", Path::new(".")).unwrap();
    assert_eq!(c.packages, ["jq", "python313 with numpy, requests", "python314 with django", "python3"]);
    let err = |text: &str| load_text(text, "t", Path::new(".")).unwrap_err().to_string();
    assert!(err("packages:\n  - python3: 3.13\n    with: [numpy]\n").contains("`with` goes under it, with its version: `python3 { version 3.13 with { ... } }`"));
    assert!(err("packages:\n  - nodejs: { with: [typescript] }\n").contains("`with` is for a Python"));
    assert!(err("packages:\n  - python3: { with: { numpy: 1 } }\n").contains("its packages' names"));
    let text = "packages:\n  - jq\n  - python3:\n      version: 3.13\n      with: [numpy]\n";
    assert_eq!(listed_packages(text).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["jq", "python3@3.13"]);
    assert_eq!(remove_package(text, "python3").len(), 1);

    let tmp = std::env::temp_dir().join(format!("nami-python-check-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("nix/var/nami")).unwrap();
    let out = |n: &str| format!("{{\"name\":\"{n}-1\",\"outputs\":{{\"out\":\"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-{n}-1\"}}}}");
    let names = ["python3", "python313", "python312", "python313Packages.numpy", "python313Packages.requests", "python3Packages.numpy", "ripgrep"];
    let json = names.iter().map(|n| format!("\"{n}\":{}", out(n))).collect::<Vec<_>>().join(",");
    std::fs::write(tmp.join("nix/var/nami/index.json"), format!("{{{json}}}")).unwrap();
    let store = crate::store::Store::open_direct_readonly(&tmp).unwrap();
    let index = crate::index::Index::load(&store).unwrap();
    let said = |text: &str| check(text, "user.nami", &tmp, Some(&index)).into_iter().map(|d| (d.line, d.message, d.hint.unwrap_or_default())).collect::<Vec<_>>();
    assert!(said("packages:\n  - python3:\n      version: 3.13\n      with: [numpy, requests]\n").is_empty());
    let d = said("packages:\n  - jq\n  - python3:\n      version: 3.13\n      with: [numpyy, ripgrep, nothing-like-it]\n");
    assert!(d.contains(&(3, "numpyy isn't in python313Packages".into(), "did you mean `numpy`?".into())), "{d:?}");
    assert!(d.iter().any(|(_, m, h)| m == "ripgrep isn't in python313Packages" && h.contains("a program, not a Python package")), "{d:?}");
    assert!(d.iter().any(|(_, m, h)| m == "nothing-like-it isn't in python313Packages" && h.contains("nami search nothing-like-it --all")), "{d:?}");
    let d = said("packages:\n  - python3: { version: 3.12, with: [numpy] }\n");
    assert_eq!(d, [(2, "the catalog has no packages for python312 (python312Packages)".into(), "the catalog has packages for python3, python313".into())]);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn check_catches_the_typos_a_file_can_have() {
    let tmp = std::env::temp_dir().join(format!("nami-typos-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("nix/var/nami")).unwrap();
    let out = |n: &str| format!("{{\"name\":\"{n}-1\",\"outputs\":{{\"out\":\"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-{n}-1\"}}");
    std::fs::write(tmp.join("nix/var/nami/index.json"), format!("{{\"htop\":{}}},\"steam\":{},\"unfree\":true}}}}", out("htop"), out("steam"))).unwrap();
    let store = crate::store::Store::open_direct_readonly(&tmp).unwrap();
    let index = crate::index::Index::load(&store).unwrap();
    let said = |text: &str, name: &str| check(text, name, &tmp, Some(&index)).into_iter().map(|d| (d.line, d.message)).collect::<Vec<_>>();
    let d = said("unfree: false\npackages: [htop, steam]\n", "system.nami");
    assert!(d.iter().any(|(l, m)| *l == 2 && m == "steam isn't free software, and this file says unfree false"), "{d:?}");
    let d = said("packages: [htop]\nwithout: [plymuth]\n", "system.nami");
    assert!(d.iter().any(|(l, m)| *l == 2 && m == "exclude: plymuth isn't a package here"), "{d:?}");
    let d = said("services:\n  - backup:\n      run: restic backup\n      user: root\n", "user.nami");
    assert!(d.iter().any(|(_, m)| m.contains("your services run as you")), "{d:?}");
    let d = said("namios:\n  dok: { size: small }\n", "user.nami");
    assert!(d.iter().any(|(l, m)| *l == 2 && m == "namios: dok: not a setting namiOS's desktop has"), "{d:?}");
    let d = said("language: dansk\n", "system.nami");
    assert!(d.iter().any(|(l, m)| *l == 1 && m.starts_with("language: dansk isn't")), "{d:?}");
    if time_zones().is_some() {
        let d = said("timezone: Europe/Copenhagn\n", "system.nami");
        assert!(d.iter().any(|(l, m)| *l == 1 && m == "timezone: Europe/Copenhagn isn't a time zone"), "{d:?}");
        assert!(said("timezone: Europe/Copenhagen\n", "system.nami").iter().all(|(_, m)| !m.starts_with("timezone")));
        assert!(said("timezone: auto\n", "system.nami").iter().all(|(_, m)| !m.starts_with("timezone")));
    }
    if keyboard_layouts().is_some() {
        let d = said("keyboard: dkk\n", "system.nami");
        assert!(d.iter().any(|(_, m)| m == "keyboard: dkk isn't a keyboard layout"), "{d:?}");
        assert!(said("keyboard: us(dvorak)\n", "system.nami").iter().all(|(_, m)| !m.starts_with("keyboard")));
    }
    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn messages_are_in_the_files_words() {
    assert_eq!(plain_message("os.users.ada.hours: x"), "users.ada.hours: x");
    assert_eq!(plain_message("home.env.TOKEN: can't open"), "env.TOKEN: can't open");
    assert_eq!(plain_message("user.nami: home: invalid type: boolean `true`, expected a string"), "user.nami: text, not true");
    assert_eq!(plain_message("history: invalid type: string \"ten\", expected usize"), "history: a whole number, not the text \"ten\"");
    assert_eq!(plain_message("unknown variant `sometimes`, expected one of `no`, `always`"), "sometimes isn't one of no, always");
    assert_eq!(plain_message("missing field `run`"), "run: is needed");
    assert_eq!(plain_message("unfree: invalid type: string \"no\", expected a boolean"), "unfree: true or false: write false (no is text)");
    let d = check("unfree: no\n", "system.nami", Path::new("."), None);
    assert_eq!((d.len(), d[0].line), (1, 1), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!(d[0].message.contains("write false"), "{}", d[0].message);
    let d = check("namios:\n  dock:\n    on: yes\n", "user.nami", Path::new("."), None);
    assert!(d.iter().any(|d| d.message == "namios: dock.on: yes is text, not true or false"), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert_eq!(plain_message("namios.local and photos.app"), "namios.local and photos.app");
    let d = Diagnostic { line: 0, column: 0, severity: Severity::Note, message: String::new(), hint: None };
    assert_eq!(d.at("user.nami"), "user.nami");
}

#[test]
fn packages_no_cache_has() {
    let tmp = std::env::temp_dir().join(format!("nami-uncached-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("nix/var/nami")).unwrap();
    let out = |n: &str| format!("{{\"name\":\"{n}-1\",\"outputs\":{{\"out\":\"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-{n}-1\"}}");
    let index = format!(
        "{{\"htop\":{}}},\"steam\":{},\"unfree\":true,\"closure\":\"x\"}},\"steam-run\":{},\"uncached\":true}},\"lutris\":{},\"uncached\":true,\"closure\":\"y\"}}}}",
        out("htop"), out("steam"), out("steam-run"), out("lutris")
    );
    std::fs::write(tmp.join("nix/var/nami/index.json"), index).unwrap();
    let store = crate::store::Store::open_direct_readonly(&tmp).unwrap();
    let index = crate::index::Index::load(&store).unwrap();
    let said = check("packages: [htop, steam, steam-run, lutris]\n", SYSTEM_FILE, &tmp, Some(&index));
    let said: Vec<String> = said.iter().map(|d| format!("{:?} {}", d.severity, d.message)).collect();
    // A free package a Mac compiles, said before it does.
    let compiled: crate::index::Package = serde_json::from_str(&format!("{},\"uncached\":true,\"sourceClosure\":\"z\"}}", out("resterm"))).unwrap();
    let d = super::check::how_a_mac_has_it(&compiled, "resterm", 3).unwrap();
    assert!(d.severity == Severity::Note && d.line == 3 && d.message.starts_with("resterm: built from source on this Mac"), "{}", d.message);
    // A Mac builds what its catalog has build definitions for; the rest isn't installed.
    if crate::index::MAC {
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("Warning steam-run: it'll be left out: it isn't ready-built for Mac"), "{said:?}");
        std::fs::remove_dir_all(&tmp).unwrap();
        return;
    }
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].starts_with("Note steam: built on this computer"), "{said:?}");
    assert!(said[1].starts_with("Warning steam-run: 1"), "{said:?}");
    assert!(said[2].starts_with("Note lutris: built on this computer"), "{said:?}");
    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn package_nami_keys() {
    let dir = std::env::temp_dir().join(format!("nami-package-keys-{}", std::process::id()));
    let pkg = dir.join("packages/mydesk");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("package.nami"),
        "packages: [gdm, htop]\nenv: { A: b }\nwithout: [systemd-networkd.service, nano]\nlogin:\n  mytool: su\n  all: [auth optional pam_x.so]\nsetuid: [bin/mytool]\n\
             boot:\n  microcode: [intel-ucode.img]\n  initrd-modules: [dm_crypt]\n  kernel-options: [pcie_aspm=off]\ndrivers:\n  firmware: [linux-firmware]\n  graphics-32bit: [pkgsi686Linux.mesa]\n\
             files:\n  /etc/mytool.conf: x\n  /etc/systemd/system/mytool.service: |\n    [Service]\n  /etc/systemd/user/me.path: p\n  /etc/mytool/made:\n    tools: [glib.dev]\n    script: mkdir $out\n",
    )
    .unwrap();
    std::fs::write(pkg.join("checks.nami"), "\"it runs\":\n  run: mytool --version\n  expect: mytool\n").unwrap();
    std::fs::create_dir_all(dir.join("packages/nvme-fix")).unwrap();
    std::fs::write(dir.join("packages/nvme-fix/package.nami"), "boot:\n  kernel-options: [nvme_core.default_ps_max_latency_us=0, pcie_aspm=off]\n").unwrap();
    let c = load_text("packages: [./packages/mydesk, ./packages/nvme-fix]\nusers: { a: { admin: true } }\n", SYSTEM_FILE, &dir).unwrap();
    let os = c.os.unwrap();
    assert!(os.kernel_options.contains(&"pcie_aspm=off".to_string()) && os.kernel_options.contains(&"nvme_core.default_ps_max_latency_us=0".to_string()), "{:?}", os.kernel_options);
    assert_eq!(os.graphics_32bit, ["pkgsi686Linux.mesa"]);
    for bad in ["tray.root=UUID=x", "root=/dev/sda1", "\"a b\""] {
        std::fs::write(dir.join("packages/nvme-fix/package.nami"), format!("boot:\n  kernel-options: [{bad}]\n")).unwrap();
        let e = load_text("packages: [./packages/nvme-fix]\n", SYSTEM_FILE, &dir).unwrap_err();
        assert!(format!("{e:#}").contains("kernel-options"), "{bad}: {e:#}");
    }
    assert!(os.files.iter().any(|(k, _)| k == "/etc/mytool.conf") && c.files.is_empty());
    assert_eq!(os.environment["A"], "b");
    assert_eq!(os.mask, ["systemd-networkd.service"]);
    assert_eq!(os.without, ["nano"]);
    assert_eq!(os.login_services["mytool"], "su");
    assert_eq!(os.login, ["auth optional pam_x.so"]);
    // Only in its own package's files: mydesk can't make another package's program setuid.
    assert_eq!(os.wrappers, ["4755 mydesk:bin/mytool"]);
    // nami's own sudo and other-linuxes-desktop (fusermount is fuse's, which it lists): as written.
    let own = load_text(&format!("packages: [{}, {}]\n", ex("sudo"), ex("other-linuxes-desktop")), SYSTEM_FILE, &dir).unwrap().os.unwrap();
    assert!(own.wrappers.contains(&"4755 bin/sudo".to_string()) && own.wrappers.contains(&"4755 bin/fusermount".to_string()), "{:?}", own.wrappers);
    assert_eq!((os.early_boot.clone(), os.initrd_modules.clone(), os.firmware.clone()), (vec!["intel-ucode.img".to_string()], vec!["dm_crypt".to_string()], vec!["linux-firmware".to_string()]));
    // gdm, which it lists, brings a drop-in of its own.
    assert!(os.units.contains_key("mytool.service") && os.units.contains_key("user/me.path"));
    assert_eq!(os.build["/etc/mytool/made"], "mkdir $out");
    assert_eq!(os.build_tools, ["glib.dev"]);
    assert!(!os.files.contains_key("/etc/systemd/system/mytool.service"));
    assert_eq!(os.checks["it runs"].run, "mytool --version");
    assert_eq!(os.desktop, ["mydesk"]);
    let e = |text: &str, name: &str| load_text(text, name, &dir).unwrap_err().to_string();
    assert!(e("units: { a.service: x }\n", SYSTEM_FILE).contains("in `files`: /etc/systemd/system/<name>"));
    assert!(e("setuid: [bin/sudo]\n", SYSTEM_FILE).contains("is a package's"));
    assert!(e("desktop: [x]\n", "packages/x/package.nami").contains("is a desktop by itself"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn option_examples_are_valid() {
    let dir = std::env::temp_dir().join(format!("nami-options-{}/laptop", std::process::id()));
    std::fs::create_dir_all(dir.join("nami")).unwrap();
    // The example packages they list, copied next to it as `nami new` does.
    let copied: Vec<String> = ["namios", "base", "niri", "tailscale", "kernel-zen"].into_iter().filter(|p| crate::new::is_package(p)).map(String::from).collect();
    crate::new::copy_packages(&dir, &copied).unwrap();
    std::fs::create_dir_all(dir.join("recipes/my-tool")).unwrap();
    std::fs::create_dir_all(dir.join("dotfiles/nvim")).unwrap();
    std::fs::create_dir_all(dir.join("packages/dux")).unwrap();
    std::fs::write(dir.join("packages/dux/package.nami"), "provides:\n  shell: { service: dms }\n  lock-screen: { command: dms lock }\n  notifications: {}\npackages: [dux-shell]\n").unwrap();
    std::fs::write(dir.join("recipes/my-tool/package.nami"), "name: my-tool\ninstall: mkdir $out\n").unwrap();
    std::fs::write(dir.join("work.nami"), "packages: [jq]\n").unwrap();
    std::fs::write(dir.join("nami/common.nami"), "env: { A: b }\n").unwrap();
    std::fs::create_dir_all(dir.join("services")).unwrap();
    for s in ["postgres", "redis", "mailpit"] {
        std::fs::copy(example_service("postgres"), dir.join("services/testdb.nami")).unwrap();
        std::fs::copy(example_service(s), dir.join(format!("services/{s}.nami"))).unwrap();
    }
    for o in OPTIONS {
        if !namios_examples() && o.example.contains("namios") {
            continue;
        }
        if o.key.contains("project") {
            let example = o.example.replace("\t\tgithub:acme/dev/node-service.nami\n", "");
            let d = check_project(&example, &dir, None);
            assert!(d.is_empty(), "{}: {:?}", o.key, d.iter().map(|d| &d.message).collect::<Vec<_>>());
            continue;
        }
        if o.key.contains("a build)") {
            let d = check(o.example, "packages/example/package.nami", &dir, None);
            assert!(d.is_empty(), "{}: {:?}", o.key, d.iter().map(|d| &d.message).collect::<Vec<_>>());
            continue;
        }
        if o.key.starts_with("checks.nami") {
            let checks: std::collections::BTreeMap<String, crate::config::computer::Check> = crate::lang::read(o.example).unwrap();
            assert!(!checks.is_empty(), "{}", o.key);
            continue;
        }
        let name = if o.key.contains("user.nami") { USER_FILE } else if o.key.contains("package.nami") { "packages/example/package.nami" } else { SYSTEM_FILE };
        if let Err(e) = load_text(o.example, name, &dir) {
            panic!("{}: {e}", o.key);
        }
        // Off namiOS, an example of its desktop rightly says it does nothing here; off x86_64 Linux,
        // one from the AUR that it can't be installed.
        let d: Vec<_> = super::check(o.example, name, &dir, None).into_iter().filter(|d| !d.message.starts_with("namios: is namiOS's desktop;") && !d.message.contains("AUR packages are Arch Linux's")).collect();
        assert!(d.is_empty(),
 "{}: {:?}", o.key, d.iter().map(|d| &d.message).collect::<Vec<_>>());
    }
    std::fs::remove_dir_all(dir.parent().unwrap()).ok();
}

#[test]
fn without_leaves_out_a_folder_and_its_setup() {
    let without = load_text(&format!("packages: [{}]\nhostname: x\nwithout: [plymouth, printing]\n", ex(a_computer())), "system.nami", Path::new(".")).unwrap();
    let with = load_text(&format!("packages: [{}]\nhostname: x\n", ex(a_computer())), "system.nami", Path::new(".")).unwrap();
    let (a, b) = (with.os.unwrap(), without.os.unwrap());
    assert!(a.packages.iter().any(|p| p == "plymouth") && a.packages.iter().any(|p| p == "cups"));
    // printing's folder isn't loaded, cups being its; the names go at build time.
    assert!(!b.packages.iter().any(|p| p == "cups" || p == "hplip"), "{:?}", b.packages);
    assert!(b.packages.iter().any(|p| p.ends_with("/niri")));
}

#[test]
fn a_missing_package_folder_is_said() {
    let e = format!("{:#}", load_text("packages: [../nowhere/namios, htop]\nhostname: x\n", "system.nami", Path::new(".")).unwrap_err());
    assert!(e.contains("no package at ../nowhere/namios"), "{e}");
}

#[test]
fn a_versioned_package_is_said_on_its_line() {
    let mut out = Vec::new();
    let p = ["nodejs@22".to_string(), "nodejs@22".to_string()];
    check_packages("packages:\n  - ripgrep\n  - nodejs: 22\n  - nodejs: 22\n", &p, Path::new("."), None, &mut out);
    assert_eq!(out.iter().map(|d| d.line).collect::<Vec<_>>(), [4], "{out:?}");
}

#[test]
fn flathub_apps_are_a_persons() {
    let text = "packages:\n  - htop\n  - flathub:org.gnome.Calculator\n";
    let errors = |tier| check_tier(text, Path::new("."), None, tier).into_iter().filter(|d| d.severity == Severity::Error).collect::<Vec<_>>();
    assert!(errors(Tier::User).is_empty(), "{:?}", errors(Tier::User));
    let d = errors(Tier::System);
    assert_eq!((d.len(), d[0].line), (1, 3), "{d:?}");
    assert!(d[0].message.contains("each person's own"), "{d:?}");
    let mut out = Vec::new();
    check_packages("packages:\n  - flathub:spotify\n", &["flathub:spotify".to_string()], Path::new("."), None, &mut out);
    assert_eq!(out.iter().map(|d| (d.line, d.severity)).collect::<Vec<_>>(), [(2, Severity::Error)], "{out:?}");
    let p = check_project("packages:\n  - flathub:org.gnome.Calculator\n", Path::new("."), None);
    assert!(p.iter().any(|d| d.severity == Severity::Error && d.message.contains("not a project's tool")), "{p:?}");
    let c = load_text(text, "user.nami", Path::new(".")).unwrap();
    assert_eq!(c.packages, ["htop", "flathub:org.gnome.Calculator"]);
}

#[test]
fn casks_are_never_a_projects() {
    let text = "packages:\n  - htop\n  - cask:rectangle\n";
    for tier in [Tier::User, Tier::System] {
        let d = check_tier(text, Path::new("."), None, tier);
        assert!(!d.iter().any(|d| d.severity == Severity::Error), "{d:?}");
    }
    // Named by its token on Linux too, so one file serves both.
    let mut out = Vec::new();
    check_packages("packages:\n  - cask:Bad_Name\n", &["cask:Bad_Name".to_string()], Path::new("."), None, &mut out);
    assert_eq!(out.iter().map(|d| (d.line, d.severity)).collect::<Vec<_>>(), [(2, Severity::Error)], "{out:?}");
    let p = check_project("packages:\n  - cask:rectangle\n", Path::new("."), None);
    assert!(p.iter().any(|d| d.severity == Severity::Error && d.message.contains("not a project's tool")), "{p:?}");
    let c = load_text(text, "user.nami", Path::new(".")).unwrap();
    assert_eq!(c.packages, ["htop", "cask:rectangle"]);
    assert!(!is_plain_entry("cask:rectangle"));
}

#[test]
fn export_reads_back() {
    let m: Manifest = serde_json::from_value(serde_json::json!({ "generation": 3, "created": 0, "packages": [
        { "attr": "ripgrep", "name": "ripgrep-15", "paths": [] }, { "attr": "python3@3.12", "name": "python3-3.12.4", "paths": [] } ] })).unwrap();
    let c = load_text(&export(&m, true), "export", Path::new(".")).unwrap();
    assert_eq!(c.packages, ["ripgrep", "python3@3.12"]);
}

#[test]
fn wifi_in_a_system_file() {
    let text = concat!("packages: [htop]\nhostname: x\nwifi:\n  home: { password: !secret \"", sealed_example!(), "\" }\n  cafe: {}\nfiles:\n  /etc/x.conf: hi\n");
    let c = load_text(text, "t", Path::new(".")).unwrap();
    let home = &c.files["/run/NetworkManager/system-connections/home.nmconnection"];
    assert!(crate::secrets::contains(home) && home["reload"] == "nmcli connection reload" && home["mode"] == "0600", "{home:?}");
    assert!(!crate::secrets::contains(&c.files["/run/NetworkManager/system-connections/cafe.nmconnection"]));
    assert_eq!(c.files["/etc/x.conf"], "hi");
    assert!(check(text, "t", Path::new("."), None).is_empty(), "{:?}", check(text, "t", Path::new("."), None).iter().map(|d| &d.message).collect::<Vec<_>>());
    let d = check("hostname: x\n\nwifi:\n  home: { pasword: x }\n", "t", Path::new("."), None);
    assert!(d.len() == 1 && d[0].line == 3 && d[0].message.contains("wifi.home: pasword: did you mean password?"), "{:?}", d.iter().map(|d| (d.line, &d.message)).collect::<Vec<_>>());
    let bad = concat!("hostname: x\nwifi:\n  home: { identity: !secret \"", sealed_example!(), "\" }\n");
    assert!(load_text(bad, "t", Path::new(".")).unwrap_err().to_string().contains("wifi.home.identity: a secret can't go here"));
}

/// Layers from a git repo: pinned on first use, kept at that commit, refused unpinned with
/// --locked, moved by an update. Names in a layer are its repo's first, then nami's.
#[test]
fn layers_from_a_repo() {
    use crate::layers::{set_mode, Mode};
    use std::process::Command;
    if std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).all(|d| !d.join("git").is_file()) {
        return;
    }
    let d = std::env::temp_dir().join(format!("nami-layers-repo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("me")).unwrap();
    let d = d.canonicalize().unwrap();
    // SAFETY: the tests beside this one read the environment through std, which locks it.
    unsafe { std::env::set_var("NAMI_LAYERS_DIR", d.join("cache")) };
    let git = |dir: &Path, args: &[&str]| {
        let o = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@x", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"]).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    git(&d, &["init", "-q", "--bare", "os.git"]);
    git(&d, &["clone", "-q", "os.git", "work"]);
    let work = d.join("work");
    std::fs::write(work.join("default.nami"), "packages: [./extra.nami, jq]\n").unwrap();
    std::fs::write(work.join("extra.nami"), "packages: [./gaming.nami, ripgrep]\n").unwrap();
    std::fs::write(work.join("gaming.nami"), "packages: [./packages/printing, steam]\n").unwrap();
    std::fs::create_dir_all(work.join("packages/printing")).unwrap();
    std::fs::write(work.join("packages/printing/package.nami"), "packages: [cups]\n").unwrap();
    std::fs::create_dir_all(work.join("packages/tailscale")).unwrap();
    std::fs::copy(crate::oldnames::find(&Path::new(&ex("tailscale")).join("package.nami")), work.join("packages/tailscale/package.nami")).unwrap();
    std::fs::write(work.join("escape.nami"), "packages: [../../me/secret.nami]\n").unwrap();
    std::fs::write(work.join("net.nami"), "packages: [./packages/tailscale]\n").unwrap();
    std::fs::create_dir_all(work.join("packages/all")).unwrap();
    std::fs::write(work.join("packages/all/package.nami"), "packages: [../../gaming.nami]\n").unwrap();
    std::fs::write(work.join("all.nami"), "packages: [./packages/all]\n").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-qm", "one"]);
    git(&work, &["push", "-q", "origin", "HEAD:main"]);
    let first = git(&work, &["rev-parse", "HEAD"]);
    let url = format!("git+file://{}", d.join("os.git").display());
    let me = d.join("me");
    let file = format!("packages: [{url}#default.nami, git]\n");
    let two = load_text(&format!("packages: [{url}#default.nami, {url}#gaming.nami]\n"), "system.nami", &d.join("me")).unwrap_err().to_string();
    assert!(two.contains("it builds on one file"), "{two}");
    let load = |text: &str| load_text(text, "system.nami", &me);
    let c = load(&file).unwrap();
    assert_eq!(c.packages, ["printing", "steam", "ripgrep", "jq", "git"]);
    assert!(c.os.is_some_and(|o| o.packages.iter().any(|p| p == "cups")), "printing is the repo's own package");
    // A package's question says what the packages it lists do; a nami file could bring anything.
    let e = format!("{:#}", load(&format!("packages: [{url}#all.nami]\n")).unwrap_err());
    assert!(e.contains("a package from a repo lists packages, not nami files"), "{e}");
    let lock = crate::lock::load(&me.join("nami.lock")).unwrap();
    assert_eq!(lock.layers.len(), 1, "{:?}", lock.layers);
    assert_eq!(lock.layers[&url].rev, first);
    let flat = flat_text(&file, "system.nami", &me).unwrap();
    assert!(flat.contains("  - git  # system.nami\n"), "{flat}");
    assert!(flat.contains(&format!("  - ripgrep  # {url}/extra.nami at {}\n", &first[..12])), "{flat}");
    assert!(flat.contains(&format!("  - steam  # {url}/gaming.nami at {}\n", &first[..12])), "{flat}");
    std::fs::write(work.join("default.nami"), "packages: [./gaming.nami, fd]\n").unwrap();
    git(&work, &["commit", "-qam", "two"]);
    git(&work, &["push", "-q", "origin", "HEAD:main"]);
    assert_eq!(load(&file).unwrap().packages, ["printing", "steam", "ripgrep", "jq", "git"]);
    set_mode(Mode::Locked);
    let err = load(&format!("packages: [{url}#default.nami@main]\n")).unwrap_err().to_string();
    assert!(err.contains("isn't pinned"), "{err}");
    assert_eq!(load(&file).unwrap().packages, ["printing", "steam", "ripgrep", "jq", "git"], "pinned ones still work, offline too");
    set_mode(Mode::Update);
    assert_eq!(load(&file).unwrap().packages, ["printing", "steam", "fd", "git"]);
    set_mode(Mode::Pin);
    assert_eq!(crate::lock::load(&me.join("nami.lock")).unwrap().layers[&url].rev, git(&work, &["rev-parse", "HEAD"]));
    // A layer with nami's tailscale, and the file's own wifi and Tailscale secrets: no mistakes.
    let text = format!(concat!("packages: [{}#net.nami]\nhostname: x\nwifi:\n  home: {{ password: !secret \"", sealed_example!(), "\" }}\nfiles:\n  /etc/tailscale/up.conf: {{ set: {{ ssh: true }} }}\n  /run/nami/secrets/tailscale-auth-key: !secret \"", sealed_example!(), "\"\n"), url);
    let errs: Vec<_> = check_tier(&text, &me, None, Tier::System).into_iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(errs.is_empty(), "{errs:?}");
    let err = format!("{:#}", load(&format!("packages: [{url}#nope.nami]\n")).unwrap_err());
    assert!(err.contains("has no nope.nami") && err.contains("default, escape, extra, gaming, net"), "{err}");
    let err = format!("{:#}", load(&format!("packages: [git+file://{}/missing.git#default.nami]\n", d.display())).unwrap_err());
    assert!(err.contains("can't reach"), "{err}");
    std::fs::write(me.join("secret.nami"), "packages: [x]\n").unwrap();
    let err = format!("{:#}", load(&format!("packages: [{url}#escape.nami]\n")).unwrap_err());
    assert!(err.contains("files of that repo"), "{err}");

    // Projects are in the same test because the pinning mode is global.
    std::fs::write(
        work.join("node.nami"),
        "packages: [./svc.nami, jq, ./tools/lint]\nenv: { MODE: layer, FROM_LAYER: \"yes\" }\ntasks: { test: layer-test, lint: lint . }\nservices:\n  - ./services/redis.nami: { version: 7 }\n  - worker: { run: sleep 1000, port: 9000 }\n",
    )
    .unwrap();
    std::fs::write(work.join("svc.nami"), "services:\n  - ./services/postgres.nami\n").unwrap();
    std::fs::create_dir_all(work.join("services")).unwrap();
    for s in ["postgres", "redis"] {
        std::fs::copy(example_service(s), work.join(format!("services/{s}.nami"))).unwrap();
    }
    std::fs::create_dir_all(work.join("tools/lint")).unwrap();
    std::fs::write(work.join("tools/lint/package.nami"), "name: lint\ninstall: mkdir $out\n").unwrap();
    std::fs::write(work.join("sealed.nami"), concat!("env:\n  TOKEN: !secret \"", sealed_example!(), "\"\n")).unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-qm", "three"]);
    git(&work, &["push", "-q", "origin", "HEAD:main"]);
    let third = git(&work, &["rev-parse", "HEAD"]);
    let proj = d.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("common.nami"), format!(concat!("packages: [{}#node.nami]\nenv:\n  COMMON: \"1\"\n  SHARED: !secret \"", sealed_example!(), "\"\n"), url)).unwrap();
    let pfile = proj.join("project.nami");
    std::fs::write(&pfile, format!("packages: [./common.nami, nodejs]\nenv: {{ MODE: mine }}\ntasks: {{ test: own-test }}\nservices:\n  - worker: {{ port: 9001 }}\n")).unwrap();
    set_mode(Mode::Pin);
    let (p, used) = crate::project::read_with_layers(&pfile).unwrap();
    assert_eq!(used.len(), 1);
    assert_eq!((p.packages[0].as_str(), p.packages[2].as_str()), ("jq", "nodejs"), "the set's, then the project's own");
    let lint = &p.packages[1];
    assert!(lint.starts_with(&d.join("cache").display().to_string()) && lint.ends_with("/tools/lint"), "the layer's recipe, in its repo: {lint}");
    assert_eq!((p.env["MODE"].as_str(), p.env["FROM_LAYER"].as_str(), p.env["COMMON"].as_str()), ("mine", "yes", "1"), "the project's own wins");
    assert!(crate::secrets::marked(&p.env["SHARED"]).is_some(), "a file of the project's may have its secrets");
    assert_eq!((p.tasks["test"].run.as_deref(), p.tasks["lint"].run.as_deref()), (Some("own-test"), Some("lint .")));
    let services = crate::up::resolve(&p.services, &proj).unwrap();
    let names: Vec<&str> = services.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["postgres", "redis", "worker"]);
    assert_eq!(p.services["worker"]["port"], 9001);
    assert_eq!(p.services["worker"]["run"], "sleep 1000");
    assert_eq!(crate::lock::load(&proj.join("nami.lock")).unwrap().layers[&url].rev, third, "pinned in the project's nami.lock");
    assert!(check_project(&std::fs::read_to_string(&pfile).unwrap(), &proj, None).is_empty());
    // The hook never touches the network.
    set_mode(Mode::Offline);
    assert_eq!(crate::project::read(&pfile).unwrap().tasks["lint"].run.as_deref(), Some("lint ."));
    std::fs::write(proj.join("other.nami"), format!("packages: [{url}#default.nami@main]\n")).unwrap();
    std::fs::write(&pfile, format!("packages: [{url}#svc.nami@main]\n")).unwrap();
    let err = format!("{:#}", crate::project::read(&pfile).unwrap_err());
    assert!(err.contains("isn't pinned") && err.contains("`nami layers` (or `nami shell`)"), "{err}");
    std::fs::write(&pfile, format!("packages: [{url}#node.nami]\n")).unwrap();
    std::fs::rename(d.join("cache"), d.join("cache.away")).unwrap();
    let err = format!("{:#}", crate::project::read(&pfile).unwrap_err());
    assert!(err.contains("isn't fetched here yet"), "{err}");
    std::fs::rename(d.join("cache.away"), d.join("cache")).unwrap();
    set_mode(Mode::Pin);
    std::fs::write(&pfile, format!("packages: [{url}#sealed.nami]\n")).unwrap();
    let err = format!("{:#}", crate::project::read(&pfile).unwrap_err());
    assert!(err.contains("can't bring secrets into a project"), "{err}");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_value_of_the_wrong_kind_says_where() {
    let d = check("hostname: pc\nusers:\n  - ada\npackages:\n  - htop\n", "system.nami", Path::new("."), None);
    assert!(d.len() == 1 && d[0].line == 2 && d[0].message == "users: a map, not a list", "{:?}", d.iter().map(|d| (d.line, &d.message)).collect::<Vec<_>>());
}

#[test]
fn known_formats_are_settings() {
    let d = check("packages:\n  - git:\n      ~/.gitconfig: |\n        [user]\n        name = A\n", USER_FILE, Path::new("."), None);
    assert!(d.len() == 1 && d[0].message.contains("written as text") && d[0].hint.as_deref().is_some_and(|h| h.contains("source")), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!(check("files:\n  ~/.vimrc: |\n    set number\n  ~/.config/app.conf: |\n    a b\n", USER_FILE, Path::new("."), None).is_empty());
    for (name, dir, text) in examples() {
        let d: Vec<_> = check(&text, &format!("{dir}/package.nami"), Path::new(&dir), None).into_iter().filter(|d| d.message.contains("written as text")).collect();
        assert!(d.is_empty(), "{name}: {:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    }
}

#[test]
fn a_packages_own_setup_is_under_it() {
    let text = "packages:\n  - ripgrep\n  - firefox: 150\n  - git:\n      ~/.gitconfig:\n        user: { name: A }\n  - gnome-text-editor:\n      org.gnome.TextEditor: { show-line-numbers: true }\n  - syncthing\n  - zsh:\n      login-shell: true\n      version: 5.9\nenv: { EDITOR: vi }\nservices:\n  - syncthing\n";
    let c = load_text(text, USER_FILE, Path::new(".")).unwrap();
    assert_eq!(c.packages, ["ripgrep", "firefox@150", "git", "gnome-text-editor", "syncthing", "zsh@5.9"]);
    let home = c.home.unwrap();
    assert_eq!(home.files[".gitconfig"]["user"]["name"], Value::from("A"));
    assert_eq!(home.login_shell.as_deref(), Some("zsh"));
    assert_eq!(c.settings.unwrap()["org.gnome.TextEditor"]["show-line-numbers"], Value::Bool(true));
    assert_eq!(c.services["syncthing"], Value::Bool(true));
    let errors: Vec<_> = check(text, USER_FILE, Path::new("."), None).into_iter().filter(|d| d.severity == Severity::Error).map(|d| d.message).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let e = load_text("packages:\n  - git:\n      ~/.gitconfig: a\nfiles:\n  ~/.gitconfig: b\n", USER_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(e.contains("~/.gitconfig is given twice"), "{e}");
    let e = load_text("packages:\n  jq:\n", USER_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(e.contains("`packages` has a name to a line"), "{e}");
    let e = load_text("packages:\n  - git:\n      colour: auto\n", USER_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(e.contains("git: colour: isn't one of git's settings (config, ignore)"), "{e}");
    let e = load_text("packages:\n  - jq:\n      colour: auto\n", USER_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(e.contains("jq: colour: under a package go its files"), "{e}");
    let c = load_text("services:\n  - adguardhome:\n      /etc/adguardhome.yaml:\n        dns: { port: 53 }\n  - syncthing\n", SYSTEM_FILE, Path::new(".")).unwrap();
    assert_eq!(c.files["/etc/adguardhome.yaml"]["dns"]["port"], Value::from(53));
    assert_eq!(c.services["adguardhome"]["restart-on"][0], Value::from("/etc/adguardhome.yaml"));
    let e = load_text("services:\n  - a:\n      /etc/x: hi\nfiles:\n  /etc/x: ho\n", SYSTEM_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(e.contains("/etc/x is given twice (also under services: a)"), "{e}");
    let e = load_text("packages:\n  - syncthing:\n      service: true\n", USER_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(e.contains("syncthing: services go under `services` (`syncthing`)"), "{e}");
}

#[test]
fn everything_is_a_package() {
    let d = std::env::temp_dir().join(format!("nami-sets-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::create_dir_all(d.join("desk")).unwrap();
    std::fs::write(d.join("desk/package.nami"), format!("packages: [{}, {}, nautilus]\n", ex("graphical-base"), ex("gdm"))).unwrap();
    std::fs::write(d.join("mine.nami"), "packages: [./desk, ./more.nami, htop]\nsettings:\n  a.b: { x: 1 }\n").unwrap();
    std::fs::write(d.join("more.nami"), "packages: [jq]\n").unwrap();
    // Sets bring their sets: desk, a desktop of someone's own, brings desktop, which brings base.
    let c = load_text("packages: [./mine.nami, git]\nhostname: x\n", "system.nami", &d).unwrap();
    let os = c.os.unwrap();
    for p in ["systemd", "pipewire", "gdm", "nautilus", "jq", "htop", "git"] {
        assert!(os.packages.iter().any(|x| x == p), "no {p}");
    }
    let at = |p: &str| os.packages.iter().position(|x| x == p).unwrap();
    assert!(at("systemd") < at("gdm") && at("gdm") < at("htop"), "base's first, as its files win in sw/");
    assert_eq!(os.desktop, ["desk"]);
    assert_eq!(os.settings.unwrap()["a.b"]["x"], Value::from(1));
    // The file's own apps, which a computer nami didn't make installs: its sets', not nami's.
    assert_eq!(c.packages, ["jq", "desk", "htop", "git"]);
    let c = load_text("hostname: x\n", "system.nami", &d).unwrap();
    assert!(c.os.unwrap().packages.is_empty());
    let e = load_text("hostname: x\n", USER_FILE, &d).unwrap_err().to_string();
    assert!(e.contains("hostname: is the computer's, in system.nami"), "{e}");
    let e = load_text("aliases: { ll: ls -l }\n", SYSTEM_FILE, &d).unwrap_err().to_string();
    assert!(e.contains("aliases: is a person's, in their user.nami"), "{e}");
    let e = load_text("files: { /etc/x: hi }\n", USER_FILE, &d).unwrap_err().to_string();
    assert!(e.contains("a person's files are in their home, ~/"), "{e}");
    let c = load_text("files: { ~/.gitconfig: { user: { name: A } } }\nenv: { EDITOR: vi }\n", USER_FILE, &d).unwrap();
    let home = c.home.unwrap();
    assert!(home.files.contains_key(".gitconfig") && home.env["EDITOR"] == "vi");
    let e = load_text("pakages: [jq]\n", SYSTEM_FILE, &d).unwrap_err().to_string();
    assert!(e.contains("unknown key `pakages` (did you mean `packages`? or this file needs a newer nami (nami self-update))"), "{e}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn tailscale_in_a_system_file() {
    let text = concat!(
        "packages: [TS, TSR]\nhostname: x\nfiles:\n  /etc/tailscale/up.conf:\n    up: { login-server: http://hs }\n    set:\n      hostname: laptop\n      advertise-routes: [10.0.0.0/24, 10.1.0.0/24]\n  /run/nami/secrets/tailscale-auth-key: !secret \"",
        sealed_example!(),
        "\"\n"
    );
    let text = &text.replace("[TS, TSR]", &format!("[{}, {}]", ex("tailscale"), ex("tailscale-router")));
    let c = load_text(text, "t", Path::new(".")).unwrap();
    let os = c.os.as_ref().unwrap();
    assert!(os.packages.iter().any(|p| p == "tailscale") && os.start.contains(&"tailscaled.service".to_string()) && os.start.contains(&"tailscale-up.service".to_string()), "{:?}", os.start);
    // The layer's file has the options, the system file's is its content.
    let files = merge_files(os.files.clone(), c.files.clone()).unwrap();
    let conf = &files["/etc/tailscale/up.conf"];
    assert_eq!(conf["restarts"][0], "tailscale-up.service");
    assert_eq!(crate::home::render("up.conf", &conf["content"]).unwrap(), "[up]\nlogin-server = http://hs\n[set]\nhostname = laptop\nadvertise-routes = 10.0.0.0/24\nadvertise-routes = 10.1.0.0/24\n");
    let v: serde_yaml::Value = serde_yaml::from_str("to: disk:Backups\nleave-out: [~/Downloads, ~/Videos]\nkeep: { daily: 7 }").unwrap();
    assert_eq!(crate::home::render("backup.conf", &v).unwrap(), "to = disk:Backups\nleave-out = ~/Downloads\nleave-out = ~/Videos\n[keep]\ndaily = 7\n");
    assert!(crate::secrets::contains(&files["/run/nami/secrets/tailscale-auth-key"]));
    assert!(files.contains_key("/etc/sysctl.d/60-tailscale.conf"));
    assert!(check(text, "t", Path::new("."), None).is_empty(), "{:?}", check(text, "t", Path::new("."), None).iter().map(|d| &d.message).collect::<Vec<_>>());
    let c = load_text(&format!("packages: [{}]\nhostname: x\n", ex("tailscale")), "t", Path::new(".")).unwrap();
    let os = c.os.unwrap();
    assert_eq!(os.files["/etc/tailscale/up.conf"]["content"], Value::Mapping(Default::default()));
    assert!(!os.files.contains_key("/etc/sysctl.d/60-tailscale.conf"));
    // Package files are for a computer nami makes: elsewhere, nothing of theirs.
    assert!(c.files.is_empty());
}

#[test]
fn files_and_lists_merge() {
    let y = |s: &str| serde_yaml::from_str::<Value>(s).unwrap();
    let under = y("files: { /etc/a.conf: { content: { s: { x: 1, y: 2 } }, restart: a.service }, /etc/b: { mode: dark } }");
    let over = y("files: { /etc/a.conf: { s: { y: 3 } }, /etc/b: { content: hi, mode: \"0600\" } }");
    let m = merge(under, over).unwrap();
    assert_eq!(m["files"]["/etc/a.conf"], y("{ content: { s: { x: 1, y: 3 } }, restart: a.service }"));
    assert_eq!(m["files"]["/etc/b"], y("{ content: hi, mode: \"0600\" }"), "text replaces settings");
    let m = merge(y("files: { /etc/c: { content: a, restart: c.service } }"), y("files: { /etc/c: { source: ./c, mode: \"0600\" } }")).unwrap();
    assert_eq!(m["files"]["/etc/c"], y("{ restart: c.service, source: ./c, mode: \"0600\" }"));
    assert_eq!(merge(y("x: { content: a, restart: b }"), y("x: { k: 1 }")).unwrap(), y("x: { content: a, restart: b, k: 1 }"));
    let e = merge(y("without: [a]"), y("without: b")).unwrap_err().to_string();
    assert!(e.contains("without: a list in one file, a single value in another"), "{e}");
    let c = load_text(&format!("packages: [{}]\ndesktop: niri\nhostname: x\n", ex(a_computer())), "t", Path::new(".")).unwrap();
    assert_eq!(c.os.unwrap().desktop, ["niri"]);
    for (name, dir, _) in examples() {
        if let Err(e) = load_text(&format!("packages: [{dir}]\nhostname: x\n"), "t", Path::new(".")) {
            panic!("{name}: {e:#}");
        }
    }
}

#[test]
fn docker_in_a_system_file() {
    let text = &"packages: [docker]\nhostname: x\nusers: { ada: { groups: [docker] }, bob: {} }\nfiles:\n  /etc/docker/daemon.json:\n    content: { registry-mirrors: [https://m.example.org], log-opts: { max-size: 10m } }\n    restart: docker.service\n".replacen("[docker]", &format!("[{}]", ex("docker")), 1);
    let c = load_text(text, "t", Path::new(".")).unwrap();
    let os = c.os.as_ref().unwrap();
    assert!(os.packages.iter().any(|p| p == "docker") && os.start.contains(&"docker.socket".to_string()) && os.start.contains(&"docker.service".to_string()), "{:?}", os.start);
    assert!(os.files.contains_key("/etc/sysusers.d/docker.conf") && !c.files.contains_key("/etc/sysusers.d/docker.conf") && os.units.contains_key("docker.service.d/nami.conf"));
    assert_eq!(os.users["ada"].groups, ["docker"]);
    let json = &c.files["/etc/docker/daemon.json"];
    assert_eq!(crate::home::render("daemon.json", &json["content"]).unwrap(), "{\n  \"registry-mirrors\": [\n    \"https://m.example.org\"\n  ],\n  \"log-opts\": {\n    \"max-size\": \"10m\"\n  }\n}\n");
    assert!(check(text, "t", Path::new("."), None).is_empty(), "{:?}", check(text, "t", Path::new("."), None).iter().map(|d| &d.message).collect::<Vec<_>>());
    let d = check("hostname: x\nusers: { ada: { groups: [Docker] } }\n", "t", Path::new("."), None);
    assert!(d.iter().any(|d| d.message.contains("users.ada.groups: Docker: a group's name")), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
}

#[test]
fn a_set_is_the_including_files() {
    let d = std::env::temp_dir().join(format!("nami-personal-set-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let work = "env:\n  WORK: yes\naliases:\n  w: echo work\nfiles:\n  ~/.work: hi\n";
    std::fs::write(d.join("work.nami"), work).unwrap();
    let c = load_text("packages: [./work.nami, git]\n", USER_FILE, &d).unwrap();
    let home = format!("{:?}", c.home.unwrap());
    assert!(home.contains("WORK") && home.contains("echo work") && home.contains(".work"), "{home}");
    assert!(check(work, "work.nami", &d, None).is_empty(), "checked alone, it's a person's by what it says");
    std::fs::write(d.join("office.nami"), "env:\n  OFFICE: yes\n").unwrap();
    let c = load_text("packages: [./office.nami, git]\n", SYSTEM_FILE, &d).unwrap();
    assert_eq!(c.os.unwrap().environment["OFFICE"], "yes");
    // Whatever its name, a set takes the scope of the file that lists it.
    let c = load_text("packages: [./office.nami]\n", USER_FILE, &d).unwrap();
    assert_eq!(c.home.unwrap().env["OFFICE"], "yes");
    // Listed by either spelling, found by either: ./office.nami is office.nami, and a set
    // from before .nami (home.nami) is still read, by either.
    let c = load_text("packages: [./office.nami]\n", USER_FILE, &d).unwrap();
    assert_eq!(c.home.unwrap().env["OFFICE"], "yes");
    std::fs::write(d.join("home.nami"), "env:\n  HOME_SET: yes\n").unwrap();
    for listed in ["./home.nami", "./home.nami"] {
        let c = load_text(&format!("packages: [{listed}]\n"), USER_FILE, &d).unwrap();
        assert_eq!(c.home.unwrap().env["HOME_SET"], "yes", "{listed}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_sets_paths_are_from_its_folder() {
    assert_eq!(relative_to(Path::new("/a/b/c"), Path::new("/a")), "./b/c");
    assert_eq!(relative_to(Path::new("/a/x/y"), Path::new("/a/b/c")), "../../x/y");
    assert_eq!(tidy(Path::new("/a/b/../c/./d")), Path::new("/a/c/d"));
    let d = std::env::temp_dir().join(format!("nami-set-paths-{}", std::process::id()));
    std::fs::create_dir_all(d.join("parts/deeper")).unwrap();
    std::fs::write(d.join("parts/work.nami"), "packages: [./deeper/more.nami]\nfiles:\n  ~/.note: { source: ./note.txt }\n").unwrap();
    std::fs::write(d.join("parts/deeper/more.nami"), "files:\n  ~/.more: { source: ../../top.txt }\n").unwrap();
    let c = load_text("packages: [./parts/work.nami]\n", USER_FILE, &d).unwrap();
    let files = &c.home.unwrap().files;
    assert_eq!(files[".note"]["source"], "./parts/note.txt");
    assert_eq!(files[".more"]["source"], "./top.txt");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn includes_merge() {
    let d = std::env::temp_dir().join(format!("nami-include-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("work.nami"), "packages: [slack, git]\nsettings:\n  a.b: { x: [1], y: 2 }\n").unwrap();
    let c = load_text("packages: [./work.nami, git, vim]\nsettings:\n  a.b: { x: [3] }\n", USER_FILE, &d).unwrap();
    assert_eq!(c.packages, ["slack", "git", "vim"]);
    let ab = &c.settings.unwrap()["a.b"];
    assert_eq!(ab["x"], serde_yaml::from_str::<Value>("[3]").unwrap(), "a setting is replaced, not joined");
    assert_eq!(ab["y"], Value::from(2));
    assert!(load_text("packages: [./nope.nami]\n", "t", &d).is_err());
    std::fs::write(d.join("loop.nami"), "packages: [./loop.nami]\n").unwrap();
    assert!(load_text("packages: [./loop.nami]\n", "t", &d).is_err());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn typo_in_key_has_line_and_hint() {
    let d = check("packages: [jq]\nhistroy: 3\n", "t", Path::new("."), None);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].line, 2);
    assert_eq!(d[0].hint.as_deref(), Some("did you mean `history`? or this file needs a newer nami (nami self-update)"));
}

#[test]
fn finds_problems_with_lines() {
    let text = "packages:\n  - jq\n  - ./nope\nenv:\n  2BAD: x\nfiles:\n  ~/../escape: hi\n  ~/.bashrc:\n    a: 1\n";
    let d = check(text, USER_FILE, Path::new("/nonexistent"), None);
    let got: Vec<(usize, &str)> = d.iter().map(|d| (d.line, d.message.as_str())).collect();
    assert_eq!(got.len(), 4, "{got:?}");
    assert_eq!(got[0].0, 3); // missing recipe
    assert_eq!(got[1].0, 5); // bad env name
    assert_eq!(got[2].0, 7); // escapes home
    assert_eq!(got[3].0, 8); // unknown format
    let d = check("packages:\n  - jq\n  - jq\n", USER_FILE, Path::new("/nonexistent"), None);
    assert!(d.len() == 1 && d[0].message.contains("listed twice"), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
}

#[test]
fn services_and_files_are_checked() {
    let text = "services:\n  - myapp:\n      run: x\n      restart: sometimes\n  - ok\nfiles:\n  /etc/passwd: x\n  /etc/app.conf: hi\n  /etc/app.json: { a: 1 }\n  /etc/app.weird: { a: 1 }\n";
    let d = check(text, "t", Path::new("/nonexistent"), None);
    let got: Vec<(usize, &str)> = d.iter().map(|d| (d.line, d.message.as_str())).collect();
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[0].0, 2);
    assert!(got[0].1.contains("restart"));
    assert_eq!(got[1].0, 7);
    assert!(got[1].1.contains("user accounts"));
    assert_eq!(got[2].0, 10);
}

#[test]
fn a_services_own_files() {
    let d = check("services:\n  - myapp:\n      run: x\n      restart-on: [/etc/x]\n", "t", Path::new("."), None);
    assert!(d.iter().any(|d| d.message.contains("myapp: its own files go under it")), "{d:?}");
    let d = check("services:\n  - myapp:\n      run: x\n      /etc/myapp/app.conf: hi\n", "t", Path::new("."), None);
    assert!(d.iter().all(|d| d.severity != Severity::Error), "{d:?}");
    let e = load_text("services:\n  jq: true\n", SYSTEM_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(e.contains("`services` has a name to a line"), "{e}");
}

#[test]
fn tier_rules() {
    let text = "services:\n  - myapp:\n      run: x\n      user: myapp\n";
    assert!(check_tier(text, Path::new("."), None, Tier::System).is_empty());
    let d = check_tier(text, Path::new("."), None, Tier::User);
    let got: Vec<(usize, &str)> = d.iter().map(|d| (d.line, d.message.as_str())).collect();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, 4);
    assert!(got[0].1.contains("your services run as you"));
    let d = check_tier("files:\n  /etc/x.conf: hi\n", Path::new("."), None, Tier::User);
    assert!(d.len() == 1 && d[0].line == 2 && d[0].message.contains("a person's files are in their home"), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    let d = check("packages: [nodejs]\ntasks: { dev: npm run dev }\nfiles:\n  /etc/x: y\n", "t", Path::new("."), None);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].line, 3);
    assert!(d[0].message.contains("not a project's"), "{}", d[0].message);
}

#[test]
fn an_output_written_with_a_caret_is_a_notice_not_an_error() {
    let d = check("packages:\n  - jq\n  - util-linux^bin\n", SYSTEM_FILE, Path::new("/nowhere"), None);
    let d: Vec<_> = d.iter().filter(|d| d.message.contains('^')).collect();
    assert!(d.len() == 1 && d[0].severity == Severity::Warning && d[0].line == 3 && d[0].message.contains("util-linux.bin"), "{d:?}");
    let mut v: Value = serde_yaml::from_str("packages: [util-linux^bin, jq]").unwrap();
    old_outputs(&mut v, "t");
    assert_eq!(v["packages"][0].as_str(), Some("util-linux.bin"));
    let d = check("name: x\nversion: \"1\"\nsource: { path: . }\ndeps: [libgcc^lib]\n", "package.nami", Path::new("/nowhere"), None);
    assert!(d.iter().any(|d| d.severity == Severity::Warning && d.line == 4 && d.message.contains("libgcc.lib")), "{d:?}");
}

#[test]
fn a_task_of_the_wrong_kind_is_said_at_its_line_and_doesnt_hang() {
    // These used to look for an empty word forever.
    let d = check_project("packages: [jq]\ntasks:\n  test: [a, b]\n", Path::new("/p"), None);
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0].line, 3);
    assert!(d[0].message.starts_with("tasks: test: a task is a command") && d[0].message.contains("&&"), "{}", d[0].message);
    let d = check_project("tasks: { test: { run: x, decsription: y } }\n", Path::new("/p"), None);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].message.contains("did you mean `description`"), "{}", d[0].message);
    assert_eq!(d[0].line, 1);
    let d = check_project("tasks: [a, b]\n", Path::new("/p"), None);
    assert_eq!((d.len(), d[0].line), (1, 1), "{d:?}");
    assert!(check_project("tasks:\n  build: { run: make }\n  test: { run: x, description: Runs the tests, depends: [build] }\n", Path::new("/p"), None).is_empty());
    let d = check_project("tasks:\n  test: { run: x, depends: [biuld] }\n", Path::new("/p"), None);
    assert!(d.len() == 1 && d[0].message.contains("depends on biuld, which isn't a task here") && d[0].line == 2, "{d:?}");
    let d = check_project("tasks:\n  a: { run: x, depends: [b] }\n  b: { depends: [a] }\n", Path::new("/p"), None);
    assert!(d.len() == 1 && d[0].message.contains("circle (a -> b -> a)"), "{d:?}");
    assert_eq!(find_line("a: b\n", None, ""), 0);
}

#[test]
fn project_services_are_checked() {
    let ex = |s: &str| example_service(s).display().to_string();
    let ok = &format!("packages: [nodejs]\ntasks: {{ dev: npm run dev }}\nservices:\n  - {}\n  - {}: {{ version: 7 }}\n  - worker: {{ run: npm run worker }}\n", ex("postgres"), ex("redis"));
    assert!(check(ok, "t", Path::new("/p"), None).is_empty(), "{:?}", check(ok, "t", Path::new("/p"), None).iter().map(|d| &d.message).collect::<Vec<_>>());
    let d = check(&format!("tasks: {{ dev: x }}\nservices:\n  - {}\n  - {}: {{ prot: 7 }}\n", ex("postgres"), ex("redis")), "t", Path::new("/p"), None);
    assert_eq!(d.len(), 1, "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert_eq!(d[0].line, 4);
    assert!(d[0].message.contains(&format!("{}: no key `prot` (did you mean `port`?)", ex("redis"))), "{}", d[0].message);
    let d = check_project("packages: [jq]\nservics:\n  postgres: true\n", Path::new("/p"), None);
    assert_eq!((d.len(), d[0].line, d[0].hint.as_deref()), (1, 2, Some("did you mean `services`? or this file needs a newer nami (nami self-update)")));
    let d = check_project("services:\n  - postgres\n", Path::new("/p"), None);
    assert!(d[0].message.contains("from nami import postgres"), "{}", d[0].message);
    let d = check_project("services:\n  - ./services/postgress.nami\n", Path::new("/p"), None);
    assert!(d[0].message.contains("postgress.nami: No such file"), "{}", d[0].message);
}

#[test]
fn a_computer_uses_its_folder_and_what_it_lists() {
    let d = std::env::temp_dir().join(format!("nami-used-{}", std::process::id()));
    for f in ["laptop/files", "packages/greet", "packages/base", "other"] {
        std::fs::create_dir_all(d.join(f)).unwrap();
    }
    std::fs::write(d.join("laptop/system.nami"), "hostname: laptop\npackages:\n  - ../packages/greet\n").unwrap();
    std::fs::write(d.join("packages/greet/package.nami"), "packages: [../base]\n").unwrap();
    std::fs::write(d.join("packages/base/package.nami"), "packages: [bash]\n").unwrap();
    let u = used(&d.join("laptop/system.nami")).unwrap();
    let d = d.canonicalize().unwrap();
    assert_eq!(u.top, d);
    assert_eq!(u.folders, [d.join("laptop"), d.join("packages/base"), d.join("packages/greet")]);
    assert_eq!(u.rel(&u.computer), Path::new("laptop"));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn names_are_looked_up_in_the_nearest_packages_folder() {
    let d = std::env::temp_dir().join(format!("nami-names-{}", std::process::id()));
    for f in ["laptop/ada", "packages/greet", "packages/base", ".git"] {
        std::fs::create_dir_all(d.join(f)).unwrap();
    }
    std::fs::write(d.join("packages/greet/package.nami"), "packages: [base]\nenv: { GREETING: mine }\n").unwrap();
    std::fs::write(d.join("packages/base/package.nami"), "packages: [base, bash]\n").unwrap();
    let laptop = d.join("laptop");
    // A folder there is the folder, and what it lists its neighbours by name; a name with none is the catalog's.
    let c = load_text("hostname: laptop\npackages: [greet, htop]\n", SYSTEM_FILE, &laptop).unwrap();
    assert!(c.packages.contains(&"htop".to_string()), "{:?}", c.packages);
    // base's package.nami listing base means the catalog's, not itself.
    assert!(c.os.as_ref().unwrap().packages.contains(&"base".to_string()), "{:?}", c.os);
    assert_eq!(c.os.unwrap().environment["GREETING"], "mine");
    let mut v: Value = serde_yaml::from_str("packages: [greet]").unwrap();
    resolve_names(&mut v, &d.join("laptop/ada"));
    assert_eq!(v["packages"][0].as_str(), Some("../../packages/greet"));
    let e = format!("{:#}", load_text("from: ../packages\npackages: [htop]\n", SYSTEM_FILE, &laptop).unwrap_err());
    assert!(e.contains("nearest packages/ folder"), "{e}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_persons_file_gets_what_is_theirs_of_a_folder() {
    let d = std::env::temp_dir().join(format!("nami-personal-{}", std::process::id()));
    for f in ["laptop/ann", "packages/zsh", ".git"] {
        std::fs::create_dir_all(d.join(f)).unwrap();
    }
    std::fs::write(d.join("packages/zsh/package.nami"), "files:\n  /etc/zshrc: |\n    setopt autocd\n  ~/.zshrc: |\n    bindkey -e\n").unwrap();
    let c = load_text("packages:\n  - zsh: { login-shell: true }\n", USER_FILE, &d.join("laptop/ann")).unwrap();
    assert!(c.packages.contains(&"zsh".to_string()), "{:?}", c.packages);
    let home = c.home.unwrap();
    let keys: Vec<&str> = home.files.keys().filter_map(Value::as_str).collect();
    assert!(keys == [".zshrc"], "{keys:?}");
    std::fs::create_dir_all(d.join("packages/sync")).unwrap();
    std::fs::write(d.join("packages/sync/package.nami"), "services:\n  - syncthing.service: { per-person: true }\n  - cupsd.service\n").unwrap();
    let c = load_text("packages:\n  - sync\n", USER_FILE, &d.join("laptop/ann")).unwrap();
    let services: Vec<&str> = c.services.keys().filter_map(Value::as_str).collect();
    assert_eq!(services, ["syncthing.service"]);
    for (k, v) in &c.services {
        crate::services::parse(k.as_str().unwrap(), v).unwrap();
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn sync_by_name_is_namis_own_package_where_no_folder_has_it() {
    let d = std::env::temp_dir().join(format!("nami-built-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (cache, alone) = (d.join("cache"), d.join("home/.config/nami"));
    std::fs::create_dir_all(&alone).unwrap();
    std::fs::write(d.join("home/.git"), "").unwrap();
    let resolved = |base: &Path| {
        let mut v: Value = serde_yaml::from_str("packages: [sync, htop]").unwrap();
        resolve_names_with(&mut v, base, Some(&cache));
        (v["packages"][0].as_str().unwrap().to_string(), v["packages"][1].as_str().unwrap().to_string())
    };
    // No packages/ folder: nami's own, copied into the cache; other names stay the catalog's.
    let own = cache.join("nami/packages/sync");
    assert_eq!(resolved(&alone), (own.display().to_string(), "htop".to_string()));
    assert!(std::fs::read_to_string(own.join("package.nami")).unwrap().contains("per-person true"));
    assert!(own.join("src/nami-sync").is_file());
    // Changed there: this nami's again.
    std::fs::write(own.join("package.nami"), "mine").unwrap();
    resolved(&alone);
    assert!(std::fs::read_to_string(own.join("package.nami")).unwrap().contains("per-person true"));
    // A packages/ folder with a sync of its own: that one.
    std::fs::create_dir_all(alone.join("packages/sync")).unwrap();
    std::fs::write(alone.join("packages/sync/package.nami"), "packages: [syncthing]\n").unwrap();
    assert_eq!(resolved(&alone).0, "./packages/sync");
    // A person's file gets Syncthing and nami-sync as their own units, nothing in /etc.
    std::fs::remove_dir_all(alone.join("packages")).unwrap();
    let mut v: Value = serde_yaml::from_str("packages: [sync]").unwrap();
    resolve_names_with(&mut v, &alone, Some(&cache));
    let c = load_text(&serde_yaml::to_string(&v).unwrap(), USER_FILE, &alone).unwrap();
    let services: Vec<&str> = c.services.keys().filter_map(Value::as_str).collect();
    assert_eq!(services, ["syncthing.service", "nami-sync.service", "nami-sync.path"]);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_user_file_is_in_the_config_folder() {
    let home = std::env::temp_dir().join(format!("nami-user-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let at = |xdg: Option<&str>| user_file_with(&home, xdg.map(std::ffi::OsStr::new));
    let config = home.join(".config/nami/user.nami");
    // Neither: a new one goes in ~/.config/nami, folder or not.
    assert_eq!(at(None), config, "neither there: the config folder's");
    std::fs::create_dir_all(home.join(".config/nami")).unwrap();
    assert_eq!(at(None), config, "an empty config folder: still its");
    // XDG_CONFIG_HOME: a full path is used, an empty or relative one isn't.
    let xdg = home.join("cfg");
    assert_eq!(at(Some(xdg.to_str().unwrap())), xdg.join("nami/user.nami"));
    assert_eq!(at(Some("")), config, "empty: ~/.config");
    assert_eq!(at(Some("cfg")), config, "relative: ~/.config");
    // Only the new one.
    std::fs::write(&config, "packages: []\n").unwrap();
    assert_eq!(at(None), config);
    assert_eq!(at(Some(xdg.to_str().unwrap())), xdg.join("nami/user.nami"), "XDG_CONFIG_HOME's, not ~/.config's");
    // Both, two files: ~/user.nami, as before.
    std::fs::write(home.join("user.nami"), "packages: [git]\n").unwrap();
    assert_eq!(at(None), home.join("user.nami"), "both there: ~/user.nami wins");
    // Both, one file: ~/user.nami linked to it, or it to ~/user.nami.
    std::fs::remove_file(home.join("user.nami")).unwrap();
    std::os::unix::fs::symlink(&config, home.join("user.nami")).unwrap();
    assert_eq!(at(None), home.join("user.nami"), "linked to it, it's the one file");
    // Only the old one: it keeps working, as a file or a link.
    std::fs::remove_file(&config).unwrap();
    assert_eq!(at(None), home.join("user.nami"), "a link at ~/user.nami (to a checkout, say) is used, even dangling");
    std::fs::remove_file(home.join("user.nami")).unwrap();
    std::fs::write(home.join("user.nami"), "packages: []\n").unwrap();
    assert_eq!(at(None), home.join("user.nami"), "only ~/user.nami: it stays");
    assert_eq!(at(Some(xdg.to_str().unwrap())), home.join("user.nami"), "with XDG_CONFIG_HOME too");
    // tray's ~/.config/tray, while ~/.config/nami isn't there.
    std::fs::remove_file(home.join("user.nami")).unwrap();
    std::fs::remove_dir_all(home.join(".config/nami")).unwrap();
    std::fs::create_dir_all(home.join(".config/tray")).unwrap();
    std::fs::write(home.join(".config/tray/user.tray"), "packages: []\n").unwrap();
    assert_eq!(at(None), home.join(".config/tray/user.tray"));
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn paths_in_your_home_are_shown_with_a_tilde() {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if home.as_os_str().is_empty() || home == Path::new("/") {
        return;
    }
    assert_eq!(shown(&home.join(".config/nami/user.nami")), "~/.config/nami/user.nami");
    assert_eq!(shown(Path::new("/etc/nami/system.nami")), "/etc/nami/system.nami");
}

#[test]
fn clean_config_is_clean() {
    let text = "packages: [jq]\nhistory: 5\nfiles:\n  ~/.gitconfig:\n    user: { name: A }\n";
    assert!(check(text, USER_FILE, Path::new("."), None).is_empty());
}

#[test]
fn cleanup_in_either_file() {
    let here = Path::new(".");
    let p = |text: &str, file: &str| load_text(text, file, here).map(|c| c.cleanup);
    assert_eq!(p("packages: [jq]\n", USER_FILE).unwrap(), None);
    assert_eq!(p("cleanup: 7d\n", USER_FILE).unwrap(), Some(crate::cleanup::Policy { after: Some(7 * 86400), keep: 3 }));
    assert_eq!(p("cleanup: off\n", SYSTEM_FILE).unwrap(), Some(crate::cleanup::Policy { after: None, keep: 3 }));
    assert_eq!(p("cleanup:\n  older-than: 90d\n  keep: 5\n", SYSTEM_FILE).unwrap(), Some(crate::cleanup::Policy { after: Some(90 * 86400), keep: 5 }));
    let e = p("cleanup: soon\n", USER_FILE).unwrap_err().to_string();
    assert!(e.contains("cleanup") && e.contains("30d"), "{e}");
    let d = check("cleanup: { keep: 0 }\n", USER_FILE, here, None);
    assert!(d.iter().any(|d| d.message.contains("1 or more")), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!(check("cleanup: 30d\n", USER_FILE, here, None).is_empty());
}

#[test]
fn old_names_work_and_say_the_new_one() {
    let here = Path::new(".");
    let text = "keep-generations: 5\nunfree: false\nshell:\n  zsh: echo hi\nsettings:\n  org.gnome.desktop.interface: { color-scheme: prefer-dark }\n";
    let c = load_text(text, USER_FILE, here).unwrap();
    assert_eq!((c.history, c.unfree), (Some(5), Some(false)));
    assert_eq!(c.home.unwrap().shell["zsh"], "echo hi");
    assert!(c.settings.is_some());
    // Whether this computer has GNOME's schemas isn't what's tested here.
    let said: Vec<(usize, String)> = check(text, USER_FILE, here, None).into_iter().filter(|d| !d.message.contains("no schema")).map(|d| (d.line, d.message)).collect();
    // settings:, shell: and unfree: keep their names.
    assert_eq!(said, [(1, "keep-generations is now history".to_string())]);
    let e = load_text("desktop-settings: {}\n", USER_FILE, here).unwrap_err().to_string();
    assert!(e.contains("did you mean `settings`?"), "{e}");
    let e = load_text("keep-generations: 5\nhistory: 6\n", USER_FILE, here).unwrap_err().to_string();
    assert!(e.contains("keep-generations: and history: both say it"), "{e}");
    let t = crate::config_edit::apply("keep-generations: 3 # mine\npackages: [jq]\n", &crate::config_edit::Op::Set { path: vec!["keep-generations".into()], value: 4.into() }).unwrap();
    assert_eq!(t, "history: 4 # mine\npackages: [jq]\n");
}

#[test]
fn a_newer_format_is_refused_plainly() {
    let here = Path::new(".");
    assert!(load_text("format: 1\npackages: [jq]\n", USER_FILE, here).is_ok());
    let e = load_text("format: 2\npackages: [jq]\n", USER_FILE, here).unwrap_err().to_string();
    assert!(e.ends_with("format: 2: this file needs a newer nami: nami self-update"), "{e}");
    let d = check("format: 2\npackages: [jq]\n", "system.nami", here, None);
    assert_eq!((d.len(), d[0].line), (1, 1), "{:?}", d.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!(load_text("format: one\n", USER_FILE, here).is_err());
    let project = check("format: 9\npackages: [jq]\ntasks: { t: echo }\n", "project.nami", here, None);
    assert!(project[0].message.contains("needs a newer nami"), "{}", project[0].message);
}

#[test]
fn flat_file_says_where_each_value_came_from() {
    let d = std::env::temp_dir().join(format!("nami-flat-{}", std::process::id()));
    std::fs::create_dir_all(d.join("parts")).unwrap();
    std::fs::write(d.join("parts/work.nami"), "timezone: Europe/Copenhagen\nhostname: work\npackages: [jq, git]\n").unwrap();
    let top = &format!("hostname: laptop\nusers: {{ ada: {{ admin: true }} }}\npackages: [{}, ./parts/work.nami, git, htop]\n", ex(a_computer()));
    let flat = flat_text(top, "system.nami", &d).unwrap();
    assert!(flat.contains("hostname: laptop  # system.nami\n"), "{flat}");
    assert!(flat.contains("timezone: Europe/Copenhagen  # parts/work.nami\n"), "{flat}");
    assert!(flat.contains("\n  - git  # system.nami\n"), "{flat}");
    assert!(flat.contains("\n  - htop  # system.nami\n"), "{flat}");
    assert!(flat.contains("\n  - jq  # parts/work.nami\n"), "{flat}");
    let files = if namios_examples() { ["namios-bare", "graphical-base", "base", "namios-greeter"] } else { ["niri-desktop", "graphical-base", "base", "gdm"] };
    assert!(files.iter().all(|p| flat.contains(&format!("examples/packages/{p}/package.nami"))), "{flat}");
    assert!(flat.starts_with("hostname: laptop  # system.nami\n"), "{flat}");
    let mut back: Value = serde_yaml::from_str(&flat).unwrap();
    package_map(&mut back, "flat").unwrap();
    // `- fuse: 2` is fuse@2, as a file is read.
    crate::config::versioned_packages(&mut back, "flat").unwrap();
    // In the keys files are written with, as a package would write it.
    let whole = |text: &str| {
        let (v, sources) = crate::flat::recorded(|| load_whole(text, "system.nami", &d));
        written_keys(v.unwrap().0, &sources)
    };
    assert_eq!(back, whole(top));
    assert_eq!(flat, flat_text(top, "system.nami", &d).unwrap());
    for (name, dir, _) in examples() {
        let text = format!("packages: [{dir}]\nhostname: x\n");
        let mut back: Value = serde_yaml::from_str(&flat_text(&text, "system.nami", &d).unwrap()).unwrap();
        package_map(&mut back, "flat").unwrap();
        crate::config::versioned_packages(&mut back, "flat").unwrap();
        assert_eq!(back, whole(&text), "{name}");
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn flat_file_says_which_file_lists_each_package() {
    // A folder of packages, one of them a folder named like a package it lists (./go, with go).
    let d = std::env::temp_dir().join(format!("nami-flat-folders-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let write = |p: &str, text: &str| {
        std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
        std::fs::write(d.join(p), text).unwrap();
    };
    write("dev/package.nami", "packages:\n  - ./go\n  - ./js\n");
    write("dev/go/package.nami", "packages:\n  - nixpkgs:air\n  - nixpkgs:go\n  - gopls\n");
    write("dev/js/package.nami", "packages:\n  - nixpkgs:\n      - bun\n      - biome\n");
    write("shell/package.nami", "packages:\n  - nixpkgs:fish:\n      login-shell: true\n");
    let top = "packages:\n  - ./dev\n  - ./shell\n  - jq\n";
    let flat = flat_text(top, USER_FILE, &d).unwrap();
    // Each brought by a package inside one the file lists says which of the file's lines.
    for line in [
        "  - nixpkgs:air  # dev/go/package.nami, from dev\n",
        "  - nixpkgs:go  # dev/go/package.nami, from dev\n",
        "  - gopls  # dev/go/package.nami, from dev\n",
        "  - nixpkgs:bun  # dev/js/package.nami, from dev\n",
        "  - nixpkgs:biome  # dev/js/package.nami, from dev\n",
        "  - nixpkgs:fish  # shell/package.nami\n",
        "  - jq  # user.nami\n",
    ] {
        assert!(flat.contains(line), "{line:?} in:\n{flat}");
    }
    // The folders themselves are no package.
    assert!(!flat.contains("- js ") && !flat.contains("- dev "), "{flat}");
    // Read again, it's the same packages.
    let mut back: Value = serde_yaml::from_str(&flat).unwrap();
    back.as_mapping_mut().unwrap().remove("login-shell");
    package_map(&mut back, "flat").unwrap();
    crate::config::versioned_packages(&mut back, "flat").unwrap();
    let (v, sources) = crate::flat::recorded(|| load_whole(top, USER_FILE, &d));
    assert_eq!(back.get("packages"), written_keys(v.unwrap().0, &sources).get("packages"));
    std::fs::remove_dir_all(&d).ok();
}

/// Here rather than in config_edit.rs, which the namiOS Installer shares and which has no config/.
mod edits {
    use super::super::{add_package, listed_packages, remove_package};
    use crate::config_edit::{apply, parse_path, Op};
    use serde_yaml::Value;

    fn s(v: &str) -> Value {
        Value::String(v.into())
    }
    fn p(path: &str) -> Vec<String> {
        parse_path(path).unwrap()
    }

    const CONFIG: &str = "# my laptop\npackages:\n  - firefox   # browser\n  - jq\n\nkeep-generations: 5  # enough\nhome:\n  env:\n    EDITOR: nvim\n  files:\n    .gitconfig:\n      user: { name: Ada }\n";

    #[test]
    fn add_and_remove_packages_keep_comments() {
        let edit = |t: &str, ops: Vec<Op>| ops.iter().fold(t.to_string(), |t, op| apply(&t, op).unwrap());
        let t = edit(CONFIG, add_package(CONFIG, "ripgrep").unwrap());
        assert!(t.contains("  - jq\n  - ripgrep\n\nkeep-generations"), "{t}");
        assert!(t.contains("# my laptop") && t.contains("# browser") && t.contains("# enough"));
        let t = edit(&t, remove_package(&t, "firefox"));
        assert!(!t.contains("firefox") && t.contains("  - jq\n  - ripgrep"), "{t}");
        assert!(add_package(&t, "jq").unwrap().is_empty());
        let t2 = edit(&t, add_package(&t, "python3@3.10").unwrap());
        assert!(t2.contains("  - python3: '3.10'\n") || t2.contains("  - python3: \"3.10\"\n"), "{t2}");
    }


    /// Install then remove of a repo package, written every way: the file comes back as it was,
    /// comments included.
    #[test]
    fn repo_packages_install_and_remove() {
        let edit = |t: &str, ops: Vec<Op>| ops.iter().try_fold(t.to_string(), |t, op| apply(&t, op));
        let zen = "github:0xc000022070/zen-browser-flake";
        for (file, name) in [
            ("# my laptop\npackages: []\n", zen),
            ("# my laptop\npackages:\n", zen),
            ("packages: [jq]\n", zen),
            ("# head\npackages:\n  - jq   # json\n\nenv:\n  A: b\n", "github:acme/tools#greet"),
            ("packages:\n  - jq\n", "git+https://codeberg.org/bob/os#gaming.nami@v2"),
            ("packages:\n  - jq\n", "github:acme/tools@v2"),
        ] {
            let added = edit(file, add_package(file, name).unwrap()).unwrap_or_else(|e| panic!("adding {name} to {file:?}: {e}"));
            assert!(listed_packages(&added).iter().any(|(h, _)| h == name), "{added}");
            let back = edit(&added, remove_package(&added, name)).unwrap_or_else(|e| panic!("removing {name} from {added:?}: {e}"));
            let bare = |t: &str| t.replace("packages: []\n", "").replace("packages:\n", "");
            // A list in brackets comes back written out, an item a line.
            let written_out = crate::yaml_text::block_style(file);
            assert!(back == file || bare(&back) == bare(file) || written_out.as_deref() == Some(back.as_str()), "{name}: {file:?} came back as {back:?}");
        }
        for entry in [
            "github:acme/tools#greet",
            "'github:acme/tools#greet'",
            "\"github:acme/tools#greet\"  # mine",
            "github:acme/tools#greet # mine",
            "git+https://codeberg.org/bob/os#gaming.nami@v2",
            "github:acme/tools#greet:\n      version: 1.0",
        ] {
            for file in [format!("# c\npackages:\n  - {entry}\n  - jq\n"), format!("packages:\n  - jq\n  - {entry}\n"), format!("# c\npackages:\n  - {entry}\n")] {
                let (have, _) = listed_packages(&file).into_iter().find(|(h, _)| h != "jq").unwrap();
                let out = edit(&file, remove_package(&file, &have)).unwrap_or_else(|e| panic!("removing {have} from {file:?}: {e}"));
                assert!(!out.contains("acme") && !out.contains("codeberg"), "{out}");
                assert_eq!(out.contains("jq"), file.contains("jq"), "{out}");
                assert_eq!(out.starts_with("# c\n"), file.starts_with("# c\n"), "{out}");
            }
        }
        assert_eq!(apply("# just this\n", &Op::Add { path: p("packages"), value: s("jq") }).unwrap(), "# just this\npackages:\n  - jq\n");
    }
}

/// `nami-dock on|off|set …` (namios-dock's script): each edit it sends `nami config json`, made
/// in a person's file, is nami's strict YAML and reads back as asked.
#[test]
fn the_dock_scripts_edits() {
    use crate::config_edit::{apply, Op};
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../namios/packages/namios-dock/package.nami");
    let Ok(text) = std::fs::read_to_string(&package) else { return };
    let script = crate::yaml_text::from_str(&text).unwrap()["files"]["/etc/namios/dock"]["content"].as_str().unwrap().to_string();
    let dir = std::env::temp_dir().join(format!("nami-dock-script-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    // Its own PATH out: a `nami` here notes each edit instead.
    let script: String = script.lines().filter(|l| !l.trim_start().starts_with("PATH=")).map(|l| format!("{l}\n")).collect();
    std::fs::write(dir.join("dock"), script).unwrap();
    std::fs::write(dir.join("bin/nami"), "#!/bin/sh\ncat >> \"$EDITS\"\necho >> \"$EDITS\"\n").unwrap();
    std::fs::set_permissions(dir.join("bin/nami"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let asked: &[(&[&str], &[&str], serde_json::Value)] = &[
        (&["on"], &["namios", "dock", "on"], serde_json::json!(true)),
        (&["off"], &["namios", "dock", "on"], serde_json::json!(false)),
        (&["set", "size", "large"], &["namios", "dock", "size"], serde_json::json!("large")),
        (&["set", "size", "48"], &["namios", "dock", "size"], serde_json::json!(48)),
        (&["set", "magnification", "off"], &["namios", "dock", "magnification"], serde_json::json!("off")),
        (&["set", "position", "left"], &["namios", "dock", "position"], serde_json::json!("left")),
        (&["set", "hide", "on"], &["namios", "dock", "hide"], serde_json::json!(true)),
        (&["set", "open-apps", "off"], &["namios", "dock", "open-apps"], serde_json::json!(false)),
        (&["set", "effect", "scale"], &["namios", "minimize"], serde_json::json!("scale")),
    ];
    let file = "# mine\npackages:\n  - jq\nnamios:\n  dock:\n    on: false  # for now\n";
    for (args, path, want) in asked {
        let edits = dir.join("edits");
        let _ = std::fs::remove_file(&edits);
        let ran = std::process::Command::new("sh").arg(dir.join("dock")).args(*args).env("EDITS", &edits).env("PATH", format!("{}:{}", dir.join("bin").display(), std::env::var("PATH").unwrap_or_default())).output().unwrap();
        assert!(ran.status.success(), "nami-dock {args:?}: {}", String::from_utf8_lossy(&ran.stderr));
        let op = std::fs::read_to_string(&edits).unwrap();
        let t = apply(file, &Op::from_json(op.trim()).unwrap()).unwrap_or_else(|e| panic!("nami-dock {args:?} sent {op}: {e}"));
        assert!(crate::yaml_text::strays(&t).is_empty() && t.starts_with("# mine\n") && t.contains("# for now"), "{t}");
        let got = serde_json::to_value(crate::yaml_text::from_str(&t).unwrap()).unwrap();
        assert_eq!(path.iter().fold(&got, |v, k| &v[*k]), want, "nami-dock {args:?}:\n{t}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program's settings under its package: written as its file, from nami's own package or
/// one of your packages/ folder, and checked against what the package says it takes.
#[test]
fn settings_under_a_package_become_its_file() {
    let d = std::env::temp_dir().join(format!("nami-package-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("packages/mytool")).unwrap();
    std::fs::write(d.join("packages/mytool/package.nami"), "extends: hello\nsettings-files:\n  config:\n    path: ~/.config/mytool/conf\n    format: ini\n    defaults: { core: { color: auto, pager: less } }\n    keys: { core.color: [auto, always, never] }\n").unwrap();
    let text = "packages:\n  - mytool:\n      config:\n        core: { color: always }\n  - helix:\n      settings:\n        theme: onedark\n";
    let c = load_text(text, USER_FILE, &d).unwrap();
    let files = c.home.unwrap().files;
    assert_eq!(files[".config/mytool/conf"], Value::String("[core]\ncolor = always\npager = less\n".into()));
    assert_eq!(files[".config/helix/config.toml"]["theme"], Value::from("onedark"));
    let errors = |t: &str| -> Vec<String> { check(t, USER_FILE, &d, None).into_iter().filter(|x| x.severity == Severity::Error).map(|x| format!("{}: {}", x.line, x.message)).collect() };
    assert!(errors(text).is_empty(), "{:?}", errors(text));
    assert_eq!(errors("packages:\n  - mytool:\n      config:\n        core: { color: purple }\n"), ["3: packages: mytool: config: core.color: \"purple\" is one of auto, always, never, not text"]);
    assert_eq!(errors("packages:\n  - helix:\n      setings: { theme: x }\n"), ["3: packages: helix: setings: isn't one of helix's settings (settings, languages)"]);
    assert!(errors("packages:\n  - jq:\n      colour: auto\n")[0].contains("under a package go its files"));
    // A person's file in their home: not in system.nami.
    let e = load_text("packages:\n  - helix:\n      settings: { theme: x }\n", SYSTEM_FILE, &d).unwrap_err().to_string();
    assert!(e.contains("in a person's home: give it in their user.nami"), "{e}");
    let e = load_text("packages:\n  - helix:\n      settings: { theme: x }\nfiles:\n  ~/.config/helix/config.toml: { theme: y }\n", USER_FILE, &d).unwrap_err().to_string();
    assert!(e.contains("is in `files` too"), "{e}");
    // A 0.25 setup with settings under nami's own packages still reads, and writes the same files.
    let old = "packages:\n  - zed-editor:\n      settings:\n        vim_mode: true\n  - go:\n      env:\n        GOFLAGS: -mod=mod\n      telemetry: off\n  - claude-code:\n      rules:\n        go: |\n          - Use gofumpt.\n";
    assert!(errors(old).is_empty(), "{:?}", errors(old));
    let files = load_text(old, USER_FILE, &d).unwrap().home.unwrap().files;
    assert_eq!(files[".config/zed/settings.json"]["content"]["vim_mode"], Value::Bool(true));
    let go = if crate::index::MAC { "Library/Application Support/go" } else { ".config/go" };
    assert_eq!(files[format!("{go}/env").as_str()], Value::String("GOFLAGS=-mod=mod\n".into()));
    assert_eq!(files[format!("{go}/telemetry/mode").as_str()], Value::String("off".into()));
    assert_eq!(files[".claude/rules/go.md"], Value::String("- Use gofumpt.\n".into()));
    let _ = std::fs::remove_dir_all(&d);
}

/// `nixpkgs:ripgrep` is `ripgrep` wherever a package is named: read, versioned, with its setup,
/// added and removed either way, and found at its line by `nami check`.
#[test]
fn nixpkgs_prefix_is_the_bare_name() {
    use crate::index::strip_nixpkgs;
    assert_eq!(strip_nixpkgs("nixpkgs:ripgrep"), "ripgrep");
    assert_eq!(strip_nixpkgs("nixpkgs:firefox@150"), "firefox@150");
    assert_eq!(strip_nixpkgs("nixpkgs:python3Packages.numpy"), "python3Packages.numpy");
    for kept in ["ripgrep", "nixpkgs:", "nixpkgs:./x", "nixpkgs:/x", "nixpkgs:github:o/r", "github:nixpkgs:x", "flathub:org.gimp.GIMP", "cask:iterm2", "https://x.org/nixpkgs:y"] {
        assert_eq!(strip_nixpkgs(kept), kept);
    }

    let d = std::env::temp_dir().join(format!("nami-nixpkgs-prefix-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let text = "packages:\n  - nixpkgs:ripgrep\n  - nixpkgs:nodejs: 22\n  - nixpkgs:git:\n      ~/.gitconfig: { user: { name: Ada } }\n  - nixpkgs:zsh:\n      login-shell: true\n";
    let c = load_text(text, USER_FILE, &d).unwrap();
    assert_eq!(c.packages, ["ripgrep", "nodejs@22", "git", "zsh"]);
    let mut v: Value = crate::yaml_text::from_str(text).unwrap();
    package_map(&mut v, "t").unwrap();
    assert_eq!(v["login-shell"], Value::from("zsh"));
    assert!(v["files"].get("~/.gitconfig").is_some());
    assert_eq!(listed_packages(text).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["ripgrep", "nodejs@22", "git", "zsh"]);

    let edit = |t: &str, ops: Vec<crate::config_edit::Op>| ops.iter().fold(t.to_string(), |t, op| crate::config_edit::apply(&t, op).unwrap());
    // Written as given, and the same package either way: no second line.
    let t = edit("packages:\n  - jq\n", add_package("packages:\n  - jq\n", "nixpkgs:ripgrep").unwrap());
    assert!(t.contains("  - nixpkgs:ripgrep\n"), "{t}");
    assert!(add_package(&t, "ripgrep").unwrap().is_empty());
    assert!(add_package("packages:\n  - ripgrep\n", "nixpkgs:ripgrep").unwrap().is_empty());
    let t2 = edit(&t, add_package(&t, "nixpkgs:ripgrep@14").unwrap());
    assert!(t2.contains("  - nixpkgs:ripgrep: 14\n") && !t2.contains("  - nixpkgs:ripgrep\n"), "{t2}");
    // Removed either way.
    assert_eq!(edit(&t, remove_package(&t, "ripgrep")), "packages:\n  - jq\n");
    assert_eq!(edit(&t, remove_package_in(&t, "ripgrep", &d)), "packages:\n  - jq\n");
    let bare = "packages:\n  - jq\n  - ripgrep\n";
    assert_eq!(edit(bare, remove_package_in(bare, "nixpkgs:ripgrep", &d)), "packages:\n  - jq\n");
    assert_eq!(edit(text, remove_package(text, "nodejs")).matches("nodejs").count(), 0);
    assert!(same_package("nixpkgs:ripgrep", "ripgrep", &d) && same_package("ripgrep", "nixpkgs:ripgrep", &d));
    assert!(!same_package("nixpkgs:ripgrep", "fd", &d));

    // `nami check`: a name the catalog hasn't got, at its line.
    std::fs::create_dir_all(d.join("nix/var/nami")).unwrap();
    std::fs::write(d.join("nix/var/nami/index.json"), "{\"htop\":{\"name\":\"htop-1\",\"outputs\":{\"out\":\"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-htop-1\"}}}").unwrap();
    let store = crate::store::Store::open_direct_readonly(&d).unwrap();
    let index = crate::index::Index::load(&store).unwrap();
    let said: Vec<(usize, String)> = check("packages:\n  - nixpkgs:htop\n  - nixpkgs:nothing-like-it\n", USER_FILE, &d, Some(&index)).into_iter().map(|d| (d.line, d.message)).collect();
    assert_eq!(said, [(3, "nothing-like-it isn't in the catalog".to_string())]);
    let _ = std::fs::remove_dir_all(&d);
}

/// A config repo's home/ folders: shared/home/ on every computer, the computer's own over it
/// file by file, nothing in the YAML; and a computer's etc/ as its /etc files.
#[test]
fn home_folders_of_a_config_repo() {
    let d = std::env::temp_dir().join(format!("nami-home-layout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let put = |rel: &str, text: &str| {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    put("shared/user.nami", "packages: [jq]\n");
    put("shared/home/.gitconfig", "[user]\n\tname = Ada\n");
    put("shared/home/.vimrc", "set number\n");
    put("laptop/ada/user.nami", "packages:\n  - ../../shared/user.nami\n  - ripgrep\nfiles:\n  ~/.inputrc: { source: ./mine/inputrc }\n");
    put("laptop/ada/home/.vimrc", "set number\nset mouse=a\n");
    put("laptop/ada/home/.inputrc", "ignored: the file says ~/.inputrc itself\n");
    put("laptop/ada/home/.config/kitty/kitty.conf", "font_size 12\n");
    put("laptop/ada/mine/inputrc", "set editing-mode vi\n");
    put("laptop/system.nami", "packages: [htop]\n");
    put("laptop/etc/ssh/sshd_config.d/10-mine.conf", "PasswordAuthentication no\n");
    let d = d.canonicalize().unwrap();
    let c = load(&d.join("laptop/ada/user.nami")).unwrap();
    let files = c.home.unwrap().files;
    let src = |rel: &str| files.get(rel).and_then(|v| v.get("source")).and_then(serde_yaml::Value::as_str).map(String::from);
    let mut keys: Vec<&str> = files.keys().filter_map(serde_yaml::Value::as_str).collect();
    keys.sort();
    assert_eq!(keys, [".config/kitty/kitty.conf", ".gitconfig", ".inputrc", ".vimrc"]);
    assert_eq!(src(".gitconfig").as_deref(), Some("../../shared/home/.gitconfig"));
    // The computer's own file wins over the shared one.
    assert_eq!(src(".vimrc").as_deref(), Some("./home/.vimrc"));
    assert_eq!(src(".config/kitty/kitty.conf").as_deref(), Some("./home/.config/kitty/kitty.conf"));
    // What the file says itself wins over home/.
    assert_eq!(src(".inputrc").as_deref(), Some("./mine/inputrc"));
    // The paths are read from the user file's folder, as apply reads them.
    assert_eq!(std::fs::read_to_string(d.join("laptop/ada").join(src(".gitconfig").unwrap())).unwrap(), "[user]\n\tname = Ada\n");

    // The computer's etc/.
    let c = load(&d.join("laptop/system.nami")).unwrap();
    assert_eq!(c.files.get("/etc/ssh/sshd_config.d/10-mine.conf").and_then(|v| v.get("source")).and_then(serde_yaml::Value::as_str), Some("./etc/ssh/sshd_config.d/10-mine.conf"));
    let _ = std::fs::remove_dir_all(&d);
}

/// `- cask:` with a list under it is each of them with that prefix, versions and setup too.
#[test]
fn a_group_is_its_sources_entries() {
    let grouped = "packages:\n  - cask:\n      - visual-studio-code\n      - ghostty\n  - nixpkgs:\n      - ripgrep\n      - nodejs: 22\n      - fish:\n          login-shell: true\n  - npm:\n    - prettier\n  - jq\n";
    let flat = "packages:\n  - cask:visual-studio-code\n  - cask:ghostty\n  - nixpkgs:ripgrep\n  - nixpkgs:nodejs: 22\n  - nixpkgs:fish:\n      login-shell: true\n  - npm:prettier\n  - jq\n";
    let a = load_text(grouped, USER_FILE, Path::new(".")).unwrap();
    let b = load_text(flat, USER_FILE, Path::new(".")).unwrap();
    assert_eq!(a.packages, ["cask:visual-studio-code", "cask:ghostty", "ripgrep", "nodejs@22", "fish", "npm:prettier", "jq"]);
    assert_eq!(a.packages, b.packages);
    assert_eq!(a.home.and_then(|h| h.login_shell).as_deref(), Some("fish"));
    assert!(check(grouped, USER_FILE, Path::new("."), None).iter().all(|d| d.severity != Severity::Error));
    assert_eq!(listed_packages(grouped).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["cask:visual-studio-code", "cask:ghostty", "ripgrep", "nodejs@22", "fish", "npm:prettier", "jq"]);

    // What `- go:` meant before stays: a version or setup is the package go's; a list, go:'s tools.
    let go = |t: &str| load_text(t, USER_FILE, Path::new(".")).map(|c| c.packages);
    assert_eq!(go("packages:\n  - go: 1.22\n").unwrap(), ["go@1.22"]);
    assert_eq!(go("packages:\n  - go:\n").unwrap(), ["go"]);
    assert_eq!(go("packages:\n  - go:\n      version: 1.22\n").unwrap(), ["go@1.22"]);
    assert_eq!(go("packages:\n  - go:\n      - golang.org/x/tools/gopls\n").unwrap(), ["go:golang.org/x/tools/gopls"]);
    assert_eq!(go("packages:\n  - cask: []\n  - jq\n").unwrap(), ["jq"]);

    let err = |t: &str| load_text(t, USER_FILE, Path::new(".")).unwrap_err().to_string();
    assert!(err("packages:\n  - ripgrep:\n      - fd\n").contains("ripgrep isn't a source"));
    assert!(err("packages:\n  - cask:\n      - cask:ghostty\n").contains("each is a name alone, like `ghostty`"));
    assert!(err("packages:\n  - nixpkgs:\n      - ./mine\n").contains("each is a name alone"));
    assert!(err("packages:\n  - nixpkgs:\n      - fd:\n          - x\n").contains("not of groups"));
    let d = check("packages:\n  - flathub:\n      - flathub:org.gnome.Calculator\n", USER_FILE, Path::new("."), None);
    assert!(d.iter().any(|d| d.severity == Severity::Error && d.line == 2), "{d:?}");
}

/// nami's edits find a package in its group, add to the group, and keep the file's comments.
#[test]
fn edits_in_a_group() {
    let edit = |t: &str, ops: Vec<crate::config_edit::Op>| ops.iter().fold(t.to_string(), |t, op| crate::config_edit::apply(&t, op).unwrap());
    let text = "packages:\n  # Mac apps\n  - cask:\n      - ghostty      # terminal\n      - rectangle\n  - jq\n";
    let added = edit(text, add_package(text, "cask:iina").unwrap());
    assert_eq!(added, "packages:\n  # Mac apps\n  - cask:\n      - ghostty      # terminal\n      - rectangle\n      - iina\n  - jq\n");
    assert!(add_package(&added, "cask:iina").unwrap().is_empty(), "already there");
    // No group of its source: at the end, as written.
    assert_eq!(edit(text, add_package(text, "flathub:org.gnome.Calculator").unwrap()), format!("{text}  - flathub:org.gnome.Calculator\n"));
    // A plain name stays out of a nixpkgs group (a name alone may be a package folder's).
    let nix = "packages:\n  - nixpkgs:\n      - fd\n";
    assert_eq!(edit(nix, add_package(nix, "ripgrep").unwrap()), "packages:\n  - nixpkgs:\n      - fd\n  - ripgrep\n");
    assert_eq!(edit(nix, add_package(nix, "nixpkgs:ripgrep").unwrap()), "packages:\n  - nixpkgs:\n      - fd\n      - ripgrep\n");

    let removed = edit(&added, remove_package(&added, "cask:rectangle"));
    assert_eq!(removed, "packages:\n  # Mac apps\n  - cask:\n      - ghostty      # terminal\n      - iina\n  - jq\n");
    // The last one out takes its group along.
    let one = "packages:\n  - cask:\n      - ghostty\n  - jq\n";
    assert_eq!(edit(one, remove_package(one, "cask:ghostty")), "packages:\n  - jq\n");
    let only = "packages:\n  - cask:\n      - ghostty\n      - iina\nenv:\n  A: b\n";
    assert_eq!(edit(only, [remove_package(only, "cask:ghostty"), remove_package(only, "cask:iina")].concat()), "env:\n  A: b\n");
    // By path or name, like `nami remove`.
    assert_eq!(edit(nix, remove_package_in(nix, "fd", Path::new("/nowhere"))), "");

    // Another version, in its place in the group.
    let ver = "packages:\n  - nixpkgs:\n      - nodejs: 20   # LTS\n";
    assert_eq!(edit(ver, add_package(ver, "nodejs@22").unwrap()), "packages:\n  - nixpkgs:\n      - nodejs: 22\n");
    // A group written with its items at its key's column, and one in brackets.
    let flush = "packages:\n- cask:\n  - ghostty\n- jq\n";
    assert_eq!(edit(flush, add_package(flush, "cask:iina").unwrap()), "packages:\n- cask:\n  - ghostty\n  - iina\n- jq\n");
    assert_eq!(edit(flush, remove_package(flush, "cask:ghostty")), "packages:\n- jq\n");
    let flow = "packages:\n  - cask: [ghostty, iina]\n";
    assert_eq!(edit(flow, remove_package(flow, "cask:iina")), "packages:\n  - cask:\n      - ghostty\n");
    assert_eq!(edit(flow, add_package(flow, "cask:stats").unwrap()), "packages:\n  - cask:\n      - ghostty\n      - iina\n      - stats\n");
}

/// A file has no `mac:` or `linux:`: what's one computer's goes in its folder of a config repo.
#[test]
fn no_keys_for_one_kind_of_computer() {
    for text in ["packages: [jq]\nmac:\n  packages: [htop]\n", "linux:\n  env: { A: b }\n"] {
        let err = load_text(text, USER_FILE, Path::new(".")).unwrap_err().to_string();
        assert!(err.contains("isn't a key") && err.contains("one folder per computer"), "{err}");
        let d = check(text, USER_FILE, Path::new("."), None);
        let e = d.iter().find(|d| d.severity == Severity::Error).expect("an error");
        assert!(e.message.ends_with(": isn't a key") && e.line > 0, "{e:?}");
        assert!(e.hint.as_deref().is_some_and(|h| h.contains("config-repos#share-what-your-computers-have-in-common")), "{e:?}");
    }
}

/// `{program.gopls}` is the profile's gopls, in the files nami writes.
#[test]
fn files_name_a_program() {
    let d = std::env::temp_dir().join(format!("nami-program-paths-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("home/.config/nope")).unwrap();
    std::fs::write(d.join("home/.config/nope/a.toml"), "x = {program.jq}\n").unwrap();
    let text = "packages:\n  - jq\nfiles:\n  ~/.config/jq/c.json:\n    content:\n      path: \"{program.jq}\"\n      kept: \"${program.jq}\"\n  ~/.config/x/d.txt:\n    source: ./home/.config/nope/a.toml\n";
    let c = load_text(text, USER_FILE, &d).unwrap();
    let files = c.home.unwrap().files;
    let c_json = &files[".config/jq/c.json"];
    let home = std::env::var("HOME").unwrap();
    assert_eq!(c_json["content"]["path"].as_str().unwrap(), format!("{}/.local/state/nami/profile/bin/jq", home.trim_end_matches('/')));
    assert_eq!(c_json["content"]["kept"], "${program.jq}");
    assert!(files[".config/x/d.txt"]["source"].as_str().is_some_and(|s| s.ends_with("home/.config/nope/a.toml")));
    assert!(check(text, USER_FILE, &d, None).iter().all(|d| d.severity != Severity::Error), "{:?}", check(text, USER_FILE, &d, None));

    // The computer's file: nami's own profile.
    let sys = "files:\n  /etc/jq.conf: |\n    jq={program.jq}\n";
    let c = load_text(sys, SYSTEM_FILE, &d).unwrap();
    assert_eq!(c.files.get("/etc/jq.conf").and_then(serde_yaml::Value::as_str), Some(format!("jq=/{}/profiles/default/bin/jq\n", crate::migrate::VAR).as_str()));
    // `when-installed:` isn't a file's option: under a file, it's that file's settings.
    let c = load_text("files:\n  ~/.config/nope/z.json:\n    when-installed: jq\n", USER_FILE, &d).unwrap();
    assert_eq!(c.home.unwrap().files[".config/nope/z.json"]["when-installed"], "jq");
    let _ = std::fs::remove_dir_all(&d);
}

/// What a file in nami's language imports from nami is nami's, with no packages/ folder at all;
/// a program from nixpkgs has the setup nami has for it, unless the file leaves that out.
#[test]
fn an_import_from_nami_is_namis() {
    let d = std::env::temp_dir().join(format!("nami-import-own-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let read = |t: &str| merged(t, "system.nami", &d).unwrap();
    let with = |docker: &str| read(&format!("from nami import base\nfrom nixpkgs import docker\n\nsystem x {{\n\tpackages {{\n\t\tbase\n\t\t{docker}\n\t}}\n}}\n"));
    let has = |v: &Value, what: &str| serde_json::to_string(v).unwrap().contains(what);
    let (ours, theirs) = (with("docker"), with("docker {\n\t\t\texclude setup\n\t\t}"));
    assert!(has(&ours, "docker.socket") || has(&ours, "docker.service"), "its setup comes with it: {ours:?}");
    assert!(!has(&theirs, "docker.socket") && !has(&theirs, "docker.service") && has(&theirs, "docker"), "{theirs:?}");
    let set = with("docker {\n\t\t\t/etc/docker/daemon.json {\n\t\t\t\tdebug true\n\t\t\t}\n\t\t}");
    assert!(has(&set, "docker.socket") && has(&set, "daemon.json"), "with settings of its own too: {set:?}");
    // On another distribution, its own setup of docker isn't nami's to change: the program alone.
    if !crate::nami_os::here() {
        let v = read("from nixpkgs import docker\n\nsystem x {\n\tpackages {\n\t\tdocker\n\t}\n}\n");
        assert!(!has(&v, "docker.socket") && has(&v, "docker"), "{v:?}");
    }
    // One person's file can't set up the computer: there it's the program.
    let mine = merged("from nixpkgs import {\n\tdocker\n\tgit\n}\n\nuser ada {\n\tpackages {\n\t\tdocker\n\t\tgit\n\t}\n}\n", "user.nami", &d).unwrap();
    assert!(!has(&mine, "docker.socket") && has(&mine, "docker"), "{mine:?}");
    assert!(has(&read("from nami import base\n\nsystem x {\n\tpackages {\n\t\tbase\n\t}\n}\n"), "nix-ld") || has(&read("from nami import base\n\nsystem x {\n\tpackages {\n\t\tbase\n\t}\n}\n"), "systemd"));
    // Picked, it's brought: nothing else to list or copy.
    let v = read("from nami import {\n\tbase\n\tkernel-zen\n}\n\nsystem x {\n\tpackages {\n\t\tbase\n\t}\n\tkernel kernel-zen\n}\n");
    assert!(has(&v, "linux_zen"), "{v:?}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// Each file a package of nami's gives as settings is in a format nami writes: a computer that
/// lists it can be made.
#[test]
fn every_packages_files_can_be_written() {
    let mut n = 0;
    for (name, _, text) in examples() {
        let v: Value = crate::lang::read(&text).unwrap();
        for (path, value) in v.get("files").and_then(Value::as_mapping).into_iter().flatten() {
            let path = path.as_str().unwrap();
            let content = crate::etc::as_options(value.clone())["content"].clone();
            if !content.is_mapping() || content.get("script").is_some() || content.get("source").is_some() {
                continue;
            }
            n += 1;
            let made = home::render(path, &content).unwrap_or_else(|e| panic!("{name}: {path}: {e}"));
            if path.ends_with(".nami") {
                assert!(crate::lang::is(&made) && crate::lang::from_str(&made).unwrap() == content, "{name}: {path}: {made}");
            }
        }
    }
    assert!(n > 0);
}

/// A packages/ folder someone keeps in git has what an older nami put there: packages by the names
/// they had, which say nothing of what they provide. All of it still counts.
#[test]
fn an_older_namis_packages_folder_still_counts() {
    let d = std::env::temp_dir().join(format!("nami-older-folder-{}", std::process::id()));
    let put = |name: &str, text: &str| {
        let f = d.join("packages").join(name);
        std::fs::create_dir_all(&f).unwrap();
        std::fs::write(f.join("package.nami.yaml"), text).unwrap();
    };
    std::fs::create_dir_all(d.join("c")).unwrap();
    put("desktop", "files:\n  /etc/from-the-old-desktop: x\n");
    put("gdm", "packages: [gnome-shell]\nfiles:\n  /etc/gdm/x: x\n");
    put("niri", "packages: [desktop, gdm]\n");
    let v = merged("hostname: x\npackages: [niri]\n", "system.nami.yaml", &d.join("c")).unwrap();
    let has = |k: &str| v["files"].get(k).is_some();
    assert!(has("/etc/from-the-old-desktop") && has("/etc/gdm/x"), "{v:?}");
    assert_eq!(v["login-screen"], "gdm", "{v:?}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// What's after a package's `@`: a version, which takes the place of the one before; in a cask's
/// name it's part of the name.
#[test]
fn a_version_added_in_the_language() {
    let add = |text: &str, name: &str| {
        let mut t = text.to_string();
        for op in add_package(text, name).unwrap() {
            t = crate::config_edit::apply(&t, &op).unwrap_or_else(|e| panic!("adding {name}: {e}\n{t}"));
        }
        t
    };
    let names = |t: &str| listed_packages(t).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
    let casks = "from cask import rectangle\n\nuser ada {\n\tpackages {\n\t\trectangle\n\t}\n}\n";
    for other in ["cask:rectangle@0.80", "cask:rectangle@beta"] {
        let t = add(casks, other);
        assert_eq!(names(&t), ["cask:rectangle", other], "{t}");
        let t = add(&t, "cask:rectangle@17");
        assert_eq!(names(&t), ["cask:rectangle", other, "cask:rectangle@17"], "{t}");
        assert_eq!(names(&remove_package(&t, other).iter().fold(t.clone(), |t, op| crate::config_edit::apply(&t, op).unwrap())), ["cask:rectangle", "cask:rectangle@17"], "{t}");
    }
    // Homebrew's own names, written by hand and by nami.
    let t = add("user ada {\n}\n", "formula:openssl@3");
    let t = add(&add(&t, "cask:temurin@21"), "cask:temurin@17");
    assert_eq!(names(&t), ["formula:openssl@3", "cask:temurin@21", "cask:temurin@17"], "{t}");
    assert!(t.contains("temurin@21 as temurin-21") && t.contains("temurin@17 as temurin-17") && t.contains("openssl@3 as openssl-3"), "{t}");
    let t = "from cask import {\n\ttemurin\n\ttemurin@21 as java\n}\n\nuser ada {\n\tpackages {\n\t\ttemurin\n\t\tjava\n\t}\n}\n";
    assert_eq!(names(t), ["cask:temurin", "cask:temurin@21"]);
    for source in ["npm", "pypi", "crates"] {
        let text = format!("from {source} import prettier\n\nuser ada {{\n\tpackages {{\n\t\tprettier\n\t}}\n}}\n");
        let t = add(&text, &format!("{source}:prettier@3"));
        assert_eq!(names(&t), [format!("{source}:prettier@3")], "{t}");
        let t = add(&t, &format!("{source}:prettier@4"));
        assert_eq!(names(&t), [format!("{source}:prettier@4")], "{t}");
        let t = remove_package(&t, &format!("{source}:prettier")).iter().fold(t, |t, op| crate::config_edit::apply(&t, op).unwrap());
        assert!(names(&t).is_empty(), "{t}");
    }
}

/// `nami install` into a file with nothing in it yet: it's in the language from the first line.
#[test]
fn an_empty_file_is_edited_in_the_language() {
    let file = Path::new("/home/ada/.config/nami/user.nami");
    for empty in ["", "\n", "# Your apps\n"] {
        let t = crate::convert::edited(file, empty, &add_package(empty, "formula:blueutil").unwrap()).unwrap();
        assert!(crate::lang::is(&t) && t.contains("from formula import blueutil\n"), "{t}");
        assert_eq!(crate::convert::edited(file, empty, &remove_package(empty, "jq")).unwrap(), empty);
    }
    let yaml = "packages:\n  - jq\n";
    assert_eq!(crate::convert::edited(file, yaml, &add_package(yaml, "fd").unwrap()).unwrap(), "packages:\n  - jq\n  - fd\n", "YAML stays YAML");
}

/// An import names the source: a folder in packages/ with the name too never changes what is meant
/// (someone's git, jq and docker beside the file), in the computer's file, a person's and a package.
/// The folder is what an import from it names; in YAML a name alone is still the folder.
#[test]
fn an_import_isnt_the_folder_beside_it() {
    let d = std::env::temp_dir().join(format!("nami-import-source-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let names = ["git", "jq", "docker", "backup"];
    for p in names.iter().chain(&["stack", "web"]) {
        std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
    }
    let put = |p: &str, t: &str| std::fs::write(d.join("packages").join(p).join("package.nami"), t).unwrap();
    for p in names {
        put(p, &format!("package {p} {{\n\tfiles {{\n\t\t/etc/folder-{p} \"x\"\n\t\t~/.folder-{p} \"x\"\n\t}}\n}}\n"));
    }
    put("web", "from nixpkgs import busybox\n\npackage web {\n\textends busybox\n\tfiles {\n\t\t/etc/web \"x\"\n\t}\n}\n");
    let imports = "from nixpkgs import {\n\tgit\n\tjq\n\tdocker\n}\nfrom nami import backup\n";
    let list = "\tpackages {\n\t\tgit\n\t\tjq\n\t\tdocker\n\t\tbackup\n\t}\n";
    put("stack", &format!("from .. import web\n{imports}\npackage stack {{\n{}}}\n", list.replace("\t\tgit\n", "\t\tweb\n\t\tgit\n")));
    // Each as a nami of its own reads it (what's read is kept by thread), with what it says of the
    // programs that come without their setup.
    let read = |t: &str, name: &str, on: bool| {
        std::thread::scope(|s| {
            s.spawn(|| {
                super::merge::TEST_ON_NAMI_OS.with(|c| c.set(on));
                (format!("{:?}", load_text(t, name, &d).unwrap()), [package_setup("git"), package_setup("jq")].concat())
            })
            .join()
            .unwrap()
        })
    };
    for on in [true, false] {
        for (what, t, name) in [
            ("system", format!("{imports}\nsystem x {{\n{list}}}\n"), SYSTEM_FILE),
            ("user", format!("{imports}\nuser ada {{\n{list}}}\n"), USER_FILE),
            ("a package", "from ./packages import stack\n\nsystem x {\n\tpackages {\n\t\tstack\n\t}\n}\n".to_string(), SYSTEM_FILE),
        ] {
            let (c, setup) = read(&t, name, on);
            assert!(!c.contains("folder-"), "{what}, on namiOS {on}: {c}");
            assert!(["git", "jq", "docker"].iter().all(|n| c.contains(&format!("\"{n}\""))), "{what}: {c}");
            // (What `nami apply` says of a program that comes without its setup is said of nami's.)
            assert_eq!(setup, [""; 0], "{what}");
        }
        let (c, _) = read("from ./packages import git\n\nsystem x {\n\tpackages {\n\t\tgit\n\t}\n}\n", SYSTEM_FILE, on);
        assert!(c.contains("folder-git"), "by its folder: {c}");
        let (c, _) = read("packages:\n  - git\n  - jq\n  - docker\n  - backup\n", "system.nami.yaml", on);
        assert!(names.iter().all(|n| c.contains(&format!("folder-{n}"))), "in YAML the folder: {c}");
    }
    // A program's settings go where nixpkgs' says, or that folder's own package file.
    put("jq", "from nixpkgs import jq\n\npackage jq {\n\textends jq\n\tsettings-files {\n\t\tconf {\n\t\t\tpath \"~/.folder-jq\"\n\t\t\tformat \"json\"\n\t\t}\n\t}\n}\n");
    let set = |from: &str| std::thread::scope(|s| s.spawn(|| load_text(&format!("from {from} import jq\n\nuser ada {{\n\tpackages {{\n\t\tjq {{\n\t\t\tconf {{\n\t\t\t\ta 1\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n"), USER_FILE, &d).map(|c| format!("{c:?}"))).join().unwrap());
    assert!(set("./packages").unwrap().contains("folder-jq"));
    assert!(set("nixpkgs").is_err(), "nixpkgs' jq has no settings called conf");
    let said = check(&format!("{imports}\nsystem x {{\n{list}}}\n"), SYSTEM_FILE, &d, None);
    let git: Vec<&Diagnostic> = said.iter().filter(|x| x.message == "packages: git is the one its import names, not ./packages/git").collect();
    assert!(git.len() == 1 && git[0].severity == Severity::Warning && git[0].hint.as_deref() == Some("For the package in that folder: from ./packages import git"), "{said:?}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// nami's own package, copied into packages/ by nami and changed there, is still nami's: what an
/// import from nami, and nami's setup of a program, take.
#[test]
fn namis_own_copied_and_changed_is_namis() {
    let d = std::env::temp_dir().join(format!("nami-import-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    crate::new::copy_packages(&d.join("pc"), &["docker".to_string(), "backup".into()]).unwrap();
    for p in ["docker", "backup"] {
        let f = d.join("packages").join(p).join("package.nami");
        let t = std::fs::read_to_string(&f).unwrap();
        std::fs::write(&f, t.replacen(&format!("package {p} {{\n"), &format!("package {p} {{\n\tenvironment {{\n\t\tMINE_{p} \"1\"\n\t}}\n"), 1)).unwrap();
    }
    let t = "from nami import {\n\tbackup\n\tbase\n}\nfrom nixpkgs import docker\n\nsystem x {\n\tpackages {\n\t\tbackup\n\t\tbase\n\t\tdocker\n\t}\n}\n";
    std::fs::create_dir_all(d.join("pc")).unwrap();
    let c = format!("{:?}", load_text(t, SYSTEM_FILE, &d.join("pc")).unwrap());
    assert!(c.contains("MINE_docker") && c.contains("MINE_backup"), "{c}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// `from nami import hello` in a project is nami's build, `from nixpkgs import hello` nixpkgs'; in
/// a service's packages too.
#[test]
fn a_project_has_namis_where_it_says_nami() {
    let d = std::env::temp_dir().join(format!("nami-project-own-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("packages/hello")).unwrap();
    std::fs::write(d.join("packages/hello/package.nami"), "from nixpkgs import hello\n\npackage hello {\n\textends hello\n\tenvironment {\n\t\tMINE \"1\"\n\t}\n}\n").unwrap();
    let load = |from: &str| serde_json::to_value(load_project(&format!("from {from} import hello\n\nproject x {{\n\tpackages {{\n\t\thello\n\t}}\n\tservices {{\n\t\tweb {{\n\t\t\trun \"hello\"\n\t\t\tpackages {{\n\t\t\t\thello\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n"), "project.nami", &d).unwrap().0).unwrap();
    let packages = |v: &serde_json::Value| v["packages"][0].as_str().unwrap().to_string();
    let service = |v: &serde_json::Value| {
        let s: serde_yaml::Mapping = serde_yaml::from_str(&v["services"].to_string()).unwrap();
        crate::up::resolve(&s, &d).unwrap()[0].packages[0].clone()
    };
    let (ours, theirs) = (load("nami"), load("nixpkgs"));
    assert!(packages(&ours).ends_with("/nami/packages/hello") && service(&ours).ends_with("/nami/packages/hello"), "{ours}");
    assert_eq!((packages(&theirs), service(&theirs)), ("hello".to_string(), "hello".to_string()), "{theirs}");
    assert!(!theirs.to_string().contains("MINE"), "{theirs}");
    // YAML: the folder, as it was.
    let old = serde_json::to_string(&load_project("packages:\n  - hello\n", "project.nami.yaml", &d).unwrap().0).unwrap();
    assert!(old.contains("MINE"), "{old}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A setup with a component from before 0.52 still applies: it's a warning, not a mistake.
#[test]
fn a_component_that_runs_a_command_is_only_a_warning() {
    let old: serde_yaml::Value = serde_yaml::from_str("name: Disk\nbar: { run: df -h, every: 60 }").unwrap();
    for path in ["/etc/namios/components/disk/component.nami", ".local/share/nami/components/disk/component.nami"] {
        assert!(crate::home::old_component(path, &old) && crate::home::render(path, &old).is_ok_and(|t| t.contains("df -h")));
    }
    let now: serde_yaml::Value = serde_yaml::from_str("name: Disk\nbar: { text: a }").unwrap();
    assert!(!crate::home::old_component("/etc/namios/components/disk/component.nami", &now));
}

#[test]
fn icons_of_apps_are_checked() {
    let said = |icons: &str| {
        let text = format!("user ada {{\n\tnamios {{\n\t\ticons {{\n{icons}\t\t}}\n\t}}\n}}\n");
        super::check(&text, "user.nami", Path::new("."), None).into_iter().map(|d| (d.line, d.message)).filter(|(_, m)| m.contains("icons")).collect::<Vec<_>>()
    };
    assert!(said("\t\t\ttheme \"Papirus\"\n\t\t\torg.gimp.GIMP \"~/a.PNG\"\n\t\t\tfirefox \"/x/fox.svg\"\n").is_empty());
    let wrong = said("\t\t\ttheme \"../x\"\n\t\t\tfirefox \"fox\"\n");
    assert_eq!(wrong.iter().map(|w| w.0).collect::<Vec<_>>(), [4, 5], "{wrong:?}");
}

#[test]
fn the_ai_agent_is_checked() {
    let said = |agent: &str| {
        let text = format!("user ada {{\n\tnamios {{\n\t\tagent {agent}\n\t}}\n}}\n");
        super::check(&text, "user.nami", Path::new("."), None).into_iter().filter(|d| d.message.contains("agent")).map(|d| (d.line, d.message, d.hint.unwrap_or_default())).collect::<Vec<_>>()
    };
    for right in crate::ai_agents::KNOWN.iter().map(|k| k.word).chain(["\"my-agent --acp\"", "\"/home/ada/bin/agent\"", "\"'/home/ada/my agent' acp\""]) {
        assert!(said(right).is_empty(), "{right}: {:?}", said(right));
    }
    assert!(super::check("namios:\n  agent: codex\n", "user.nami.yaml", Path::new("."), None).iter().all(|d| !d.message.contains("agent")));
    let wrong = said("codx");
    assert_eq!((wrong[0].0, wrong[0].2.as_str()), (3, "did you mean `codex`?"), "{wrong:?}");
    assert!(said("whatever")[0].2.contains("my-agent --acp"));
    assert_eq!(said("\"my-agent 'x\"").len(), 1);
    assert_eq!(said("true").len(), 1);
}

#[test]
fn an_agents_command_is_words() {
    use crate::ai_agents::{name_of, own_folders, words};
    assert_eq!(words("my-agent  --name 'a b' \"\"").unwrap(), ["my-agent", "--name", "a b", ""]);
    assert!(words("  ").is_none() && words("'a").is_none());
    let name = |s: &str| name_of(&words(s).unwrap()).to_string();
    assert_eq!([name("/opt/my-agent --acp"), name("npx -y @x/my-agent@1.2 --acp"), name("uvx my-agent==1"), name("npx")], ["my-agent", "my-agent", "my-agent", "npx"]);
    assert_eq!(own_folders("my-agent"), [".my-agent", ".config/my-agent", ".local/share/my-agent", ".local/state/my-agent", ".cache/my-agent"]);
    // (~/.config/nami is the setup, ~/.ssh the keys.)
    assert!(own_folders("nami").is_empty() && own_folders("ssh").is_empty() && own_folders(".config").is_empty() && own_folders("npx").is_empty());
}
