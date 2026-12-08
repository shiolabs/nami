use super::*;
use crate::services::{parse_for, script_exec};
use std::path::PathBuf;

#[test]
fn a_jobs_folders_are_made_and_given_away_never_through_a_link() {
    let top = std::env::temp_dir().join(format!("nami-launchd-links-{}", std::process::id()));
    let _ = fs::remove_dir_all(&top);
    fs::create_dir_all(top.join("lib/app")).unwrap();
    fs::create_dir_all(top.join("elsewhere")).unwrap();
    let top = fs::canonicalize(&top).unwrap();
    // Made where missing, part by part.
    assert!(open_dir_unfollowed(&top.join("lib/app/state/deep")).unwrap().metadata().unwrap().is_dir());
    assert!(top.join("lib/app/state/deep").is_dir());
    // The service's user put a link in its own folder: neither followed nor made through.
    std::os::unix::fs::symlink(top.join("elsewhere"), top.join("lib/app/cache")).unwrap();
    assert!(open_dir_unfollowed(&top.join("lib/app/cache")).unwrap_err().to_string().contains("is a link"));
    assert!(open_dir_unfollowed(&top.join("lib/app/cache/x")).is_err());
    assert!(!top.join("elsewhere/x").exists());
    // A log that is a link.
    std::os::unix::fs::symlink(top.join("elsewhere/target"), top.join("lib/app/x.log")).unwrap();
    assert!(open_log_unfollowed(&top.join("lib/app/x.log")).is_err());
    assert!(!top.join("elsewhere/target").exists());
    assert!(open_log_unfollowed(&top.join("lib/app/y.log")).unwrap().metadata().unwrap().is_file());
    let _ = fs::remove_dir_all(&top);
}

fn y(s: &str) -> serde_yaml::Value {
    serde_yaml::from_str(s).unwrap()
}

/// Ada's Mac: her home, and the people it has.
fn homes(n: &str) -> Option<(String, String)> {
    match n {
        "ada" => Some(("/Users/ada".into(), "staff".into())),
        "caddy" | "myapp" => Some((format!("/var/{n}"), "300".into())),
        "nobody" => Some(("/var/empty".into(), "nobody".into())),
        _ => None,
    }
}

fn ctx(user_units: bool) -> Ctx<'static> {
    Ctx { user_units, home: "/Users/ada".into(), login: "ada".into(), account: &homes }
}

fn fixture(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/launchd/fixtures").join(name)).unwrap()
}

/// The plist as it's kept in src/launchd/golden/<name>.plist. NAMI_UPDATE_GOLDEN=1 writes
/// them (then read the diff).
fn golden(name: &str, text: &str) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/launchd/golden").join(format!("{name}.plist"));
    if std::env::var_os("NAMI_UPDATE_GOLDEN").is_some() {
        fs::write(&file, text).unwrap();
        return;
    }
    let kept = fs::read_to_string(&file).unwrap_or_else(|_| panic!("no {}: NAMI_UPDATE_GOLDEN=1 makes it", file.display()));
    assert!(kept == text, "{name}: the plist isn't {} (NAMI_UPDATE_GOLDEN=1 to take the new one):\n{text}", file.display());
}

fn mac(key: &str, value: &str) -> Service {
    parse_for(key, &y(value), true).unwrap()
}

#[test]
fn your_own_services_as_jobs() {
    const SRC: &str = "/Users/ada/.config/nami/user.nami.yaml";
    // Yours: a LaunchAgent, as you, restarted when it fails, nami's programs first on its PATH.
    let s = mac("myapp", "run: x --port 8080 --name \"my app\"\nenv: { RUST_LOG: info, MSG: 'a <b> & 100%' }\nafter: [network-online.target]");
    let job = custom_job(&s, "/nix/store/abc-myapp/bin/myapp-server --port 8080 --name \"my app\" --home ${HOME}", SRC, &ctx(true)).unwrap();
    assert_eq!(job.args[4..], ["/nix/store/abc-myapp/bin/myapp-server", "--port", "8080", "--name", "my app", "--home", "/Users/ada"]);
    assert_eq!(job.keep_alive, KeepAlive::OnFailure);
    assert!(job.env["PATH"].starts_with("/Users/ada/.local/state/nami/profile/bin:/nix/var/nami/profiles/default/bin:"), "{:?}", job.env);
    assert_eq!(job.log, "/Users/ada/Library/Logs/nami/myapp.log");
    assert!(!job.as_root && job.user.is_none() && job.left_out.is_empty());
    golden("user-myapp", &plist(&job, SRC, "myapp"));

    // The computer's, with no `user:`: root, with /var/lib/<name> made for it.
    const SYS: &str = "/etc/nami/system.nami.yaml";
    let s = mac("ollama", "run: ollama serve\nenv: { OLLAMA_HOST: 127.0.0.1:11434, OLLAMA_MODELS: /var/lib/ollama/models, HOME: /var/lib/ollama }\nafter: [network-online.target]");
    let job = custom_job(&s, "/nix/store/abc-ollama/bin/ollama serve", SYS, &ctx(false)).unwrap();
    assert!(job.as_root && job.user.is_none());
    assert_eq!(job.dirs, ["/var/lib/ollama"]);
    assert_eq!(job.env["STATE_DIRECTORY"], "/var/lib/ollama");
    assert_eq!(job.log, "/Library/Logs/nami/ollama.log");
    assert_eq!(job.prepare(), Prepare { dirs: vec!["/var/lib/ollama".into()], user: None, group: None, log: "/Library/Logs/nami/ollama.log".into(), scheduled: false });
    golden("system-ollama", &plist(&job, SYS, "ollama"));

    // As someone: their HOME, its folder made theirs at each start, then it becomes them;
    // restart: always.
    let s = mac("myapp", "run: x\nuser: myapp\nrestart: always\ndir: /srv/myapp\nsystemd: { Service: { Nice: 5, UMask: '0027', StateDirectory: myapp, RuntimeDirectory: myapp, AmbientCapabilities: CAP_NET_BIND_SERVICE } }");
    let job = custom_job(&s, "/opt/myapp/bin/server", SYS, &ctx(false)).unwrap();
    assert_eq!((job.user.as_deref(), job.becomes.clone(), job.keep_alive.clone(), job.dir.as_deref(), job.nice, job.umask), (None, Some(("myapp".into(), "300".into())), KeepAlive::Always, Some("/srv/myapp"), Some(5), Some(0o027)));
    assert_eq!(job.args[2], "/bin/wait4path /nix/store && /bin/mkdir -p /var/lib/myapp /var/run/myapp && /usr/sbin/chown -h myapp:300 /var/lib/myapp /var/run/myapp && exec /usr/sbin/chroot -u myapp -g 300 / \"$@\"");
    assert_eq!((job.prepare().user.as_deref(), job.prepare().group.as_deref()), (Some("myapp"), Some("300")));
    assert_eq!((job.env["HOME"].as_str(), job.env["USER"].as_str()), ("/var/myapp", "myapp"));
    assert!(!job.as_root && job.left_out.is_empty(), "capabilities are left out without a word: {:?}", job.left_out);
    golden("system-myapp-as-user", &plist(&job, SYS, "myapp"));
    let nobody = custom_job(&mac("x", "run: x\nuser: nobody-here"), "/bin/x", SYS, &ctx(false)).unwrap_err();
    assert!(nobody.contains("runs as nobody-here, and this Mac has nobody of that name"), "{nobody}");
}

#[test]
fn scripts_and_schedules() {
    const SYS: &str = "/etc/nami/system.nami.yaml";
    let script = "cd /srv\necho \"$HOME\" 100% \\ 'done' $((1+1))\ntar czf /backup/srv.tgz .\n";
    let s = mac("backup", &format!("script: {}\nat: daily\nsystemd:\n  Service: {{ Nice: 10, Type: oneshot }}\n  Timer: {{ RandomizedDelaySec: 15min }}", serde_json::to_string(script).unwrap()));
    let job = custom_job(&s, &script_exec(script), SYS, &ctx(false)).unwrap();
    // The script reaches bash as it was written.
    assert_eq!(job.args[4..], ["/usr/bin/env", "bash", "-e", "-c", script]);
    assert_eq!(job.calendar, vec![vec![("Hour", 0), ("Minute", 0)]]);
    assert_eq!(job.keep_alive, KeepAlive::No, "a scheduled job isn't kept running");
    assert!(job.prepare().scheduled);
    golden("system-backup-daily", &plist(&job, SYS, "backup"));
    let s = mac("report", "run: report\nat: Mon..Fri 18:00");
    let job = custom_job(&s, "/bin/report", "/Users/ada/.config/nami/user.nami.yaml", &ctx(true)).unwrap();
    assert_eq!(job.calendar.len(), 5);
    golden("user-report-weekdays", &plist(&job, "/Users/ada/.config/nami/user.nami.yaml", "report"));
    let e = custom_job(&mac("x", "run: x\nat: '*-*-* 04:00:30'"), "/bin/x", SYS, &ctx(false)).unwrap_err();
    assert!(e.contains("has seconds") && e.contains("Mon..Fri 18:00"), "{e}");
}

#[test]
fn calendars() {
    let cal = |e: &str| calendar(e).unwrap();
    assert_eq!(cal("minutely"), vec![Vec::<(&str, u32)>::new()]);
    assert_eq!(cal("hourly"), vec![vec![("Minute", 0)]]);
    assert_eq!(cal("daily"), vec![vec![("Hour", 0), ("Minute", 0)]]);
    assert_eq!(cal("weekly"), vec![vec![("Weekday", 1), ("Hour", 0), ("Minute", 0)]]);
    assert_eq!(cal("monthly"), vec![vec![("Day", 1), ("Hour", 0), ("Minute", 0)]]);
    assert_eq!(cal("yearly"), cal("annually"));
    assert_eq!(cal("quarterly").len(), 4);
    assert_eq!(cal("*-*-* 04:00"), vec![vec![("Hour", 4), ("Minute", 0)]]);
    assert_eq!(cal("*-*-* 04:00:00"), cal("04:00"));
    assert_eq!(cal("Mon..Fri 18:00").iter().map(|d| d[0]).collect::<Vec<_>>(), (1..=5).map(|d| ("Weekday", d)).collect::<Vec<_>>());
    assert_eq!(cal("Sat,Sun 10:30"), vec![vec![("Weekday", 0), ("Hour", 10), ("Minute", 30)], vec![("Weekday", 6), ("Hour", 10), ("Minute", 30)]]);
    assert_eq!(cal("sunday *-*-* 02:00")[0][0], ("Weekday", 0));
    assert_eq!(cal("*-*-01 03:30"), vec![vec![("Day", 1), ("Hour", 3), ("Minute", 30)]]);
    assert_eq!(cal("*:0/15"), [0, 15, 30, 45].map(|m| vec![("Minute", m)]).to_vec());
    assert_eq!(cal("*-*-* 8,12,17:00").len(), 3);
    assert_eq!(cal("*-*-* 9..11:00").len(), 3);
    for (e, says) in [
        ("Mon *-*-01", "both a weekday and a day of the month"),
        ("*-*-* 04:00:30", "seconds"),
        ("2027-01-01", "names a year"),
        ("*-*-* 04:00 Europe/Berlin", "a time zone"),
        ("*-02~01", "end of the month"),
        ("Fri..Mon", "backwards"),
        ("Someday", "isn't a weekday"),
        ("*-*-* 25:00", "outside 0 to 23"),
        ("*:*:*", "seconds"),
    ] {
        let err = calendar(e).unwrap_err();
        assert!(err.contains(says) && err.contains("on a Mac `at:` takes"), "{e} -> {err}");
    }
}

#[test]
fn package_units_from_nixpkgs() {
    // syncthing@ada, the computer's: as ada, in her home.
    let s = mac("syncthing@ada", "true");
    let found = vec![("syncthing@.service".to_string(), "syncthing@ada.service".to_string(), fixture("syncthing@.service"))];
    let job = package_job(&found, &s, "/etc/nami/system.nami.yaml", &ctx(false)).unwrap();
    assert_eq!(job.description.as_deref(), Some("Syncthing - Open Source Continuous File Synchronization for ada"));
    assert_eq!((job.user.as_deref(), job.env["HOME"].as_str(), job.keep_alive.clone(), job.throttle, job.umask), (Some("ada"), "/Users/ada", KeepAlive::OnFailure, Some(1), Some(0o027)));
    assert!(job.left_out.is_empty(), "its sandboxing has no Mac equivalent, and isn't worth a word: {:?}", job.left_out);
    golden("system-syncthing@ada", &plist(&job, "/etc/nami/system.nami.yaml", "syncthing@ada"));
    // Yours, with nami's changes from the entry (a drop-in on Linux).
    let s = mac("syncthing.service", "env: { STNORESTART: '1' }\nrestart: always");
    let found = vec![("syncthing.service".to_string(), "syncthing.service".to_string(), fixture("syncthing-user.service"))];
    let job = package_job(&found, &s, "/Users/ada/.config/nami/user.nami.yaml", &ctx(true)).unwrap();
    assert_eq!((job.env["STNORESTART"].as_str(), job.keep_alive.clone(), job.user.as_deref()), ("1", KeepAlive::Always, None));
    assert_eq!((job.label.as_str(), job.log.as_str()), ("dev.namios.svc.syncthing", "/Users/ada/Library/Logs/nami/syncthing.log"));
    golden("user-syncthing", &plist(&job, "/Users/ada/.config/nami/user.nami.yaml", "syncthing"));
    // caddy: Type=notify runs as it is; ExecReload isn't needed; caddy must be someone here.
    let s = mac("caddy", "true");
    let found = vec![("caddy.service".to_string(), "caddy.service".to_string(), fixture("caddy.service"))];
    let job = package_job(&found, &s, "/etc/nami/system.nami.yaml", &ctx(false)).unwrap();
    assert_eq!((job.user.as_deref(), job.group.as_deref(), job.exit_timeout, job.keep_alive.clone()), (Some("caddy"), Some("caddy"), Some(5), KeepAlive::No));
    golden("system-caddy", &plist(&job, "/etc/nami/system.nami.yaml", "caddy"));
    // Upstream's ollama, ntfy and navidrome units name users a Mac hasn't got: said, and left out.
    for (f, who) in [("ollama.service", "ollama"), ("ntfy.service", "ntfy"), ("navidrome.service", "navidrome")] {
        let found = vec![(f.to_string(), f.to_string(), fixture(f))];
        let e = package_job(&found, &mac(who, "true"), "f", &ctx(false)).unwrap_err();
        assert!(e.contains(&format!("runs as {who}, and this Mac has nobody of that name")), "{f}: {e}");
    }
    // ...and with `user:` they run as that person.
    let found = vec![("navidrome.service".to_string(), "navidrome.service".to_string(), fixture("navidrome.service"))];
    let job = package_job(&found, &mac("navidrome", "user: ada"), "/etc/nami/system.nami.yaml", &ctx(false)).unwrap();
    assert_eq!((job.user.as_deref(), job.dir.as_deref(), job.exit_timeout), (Some("ada"), Some("/var/lib/navidrome"), Some(20)));
    assert_eq!(job.args[4..], ["/usr/bin/navidrome", "--configfile", "/var/lib/navidrome/navidrome.toml"]);
    golden("system-navidrome-as-ada", &plist(&job, "/etc/nami/system.nami.yaml", "navidrome"));
    let found = vec![("ntfy.service".to_string(), "ntfy.service".to_string(), fixture("ntfy.service"))];
    let job = package_job(&found, &mac("ntfy", "user: ada"), "/etc/nami/system.nami.yaml", &ctx(false)).unwrap();
    golden("system-ntfy-as-ada", &plist(&job, "/etc/nami/system.nami.yaml", "ntfy"));
    let found = vec![("ollama.service".to_string(), "ollama.service".to_string(), fixture("ollama.service"))];
    let job = package_job(&found, &mac("ollama", "user: ada"), "/etc/nami/system.nami.yaml", &ctx(false)).unwrap();
    assert_eq!((job.env["PATH"].as_str(), job.keep_alive.clone(), job.throttle), ("$PATH", KeepAlive::Always, Some(3)), "Environment= isn't expanded, by systemd either");
    golden("system-ollama-unit-as-ada", &plist(&job, "/etc/nami/system.nami.yaml", "ollama"));
}

#[test]
fn what_a_mac_cant_run_is_said() {
    let unit = |service: &str| format!("[Unit]\nDescription=x\n[Service]\n{service}\n");
    for (service, says) in [
        ("Type=forking\nExecStart=/bin/x -d\nPIDFile=/run/x.pid", "goes into the background by itself"),
        ("ExecStart=/bin/x\nExecStop=/bin/x stop", "its own command to stop it"),
        ("ExecStart=/bin/x\nExecStartPost=/bin/y", "after it starts"),
        ("ExecStart=/bin/x\nSockets=x.socket", "a socket starts it"),
        ("Type=oneshot\nExecStart=/bin/x\nExecStart=/bin/y", "2 commands"),
        ("ExecStart=/bin/x\nEnvironmentFile=/etc/x.env", "reads settings from /etc/x.env"),
        ("ExecStart=/bin/x --uid %U", "it uses %U"),
        ("ExecStart=@/bin/x x-renamed", "another name"),
        ("Type=weird\nExecStart=/bin/x", "Type=weird"),
        ("Restart=always", "no ExecStart"),
    ] {
        let e = translate("x.service", "x", &[&unit(service)], None, &ctx(false)).unwrap_err();
        assert!(e.contains(says), "{service} -> {e}");
    }
    // An EnvironmentFile that may be missing and is: fine. ExecStartPre runs first; a `-` one may fail.
    let ok = translate("x.service", "x", &[&unit("EnvironmentFile=-/no/such/file\nExecStartPre=-/bin/mkdir -p '/var/lib/x y'\nExecStartPre=/bin/true\nExecStart=/bin/x $OPTS ${A}b\nEnvironment=OPTS=\"-a -b\" A=1\nLimitNOFILE=4096\nFooBar=1")], None, &ctx(false)).unwrap();
    assert_eq!(ok.args[2], "/bin/wait4path /nix/store && { /bin/mkdir -p '/var/lib/x y' || true; } && /bin/true && exec \"$@\"");
    assert_eq!(ok.args[4..], ["/bin/x", "-a", "-b", "1b"]);
    assert_eq!(ok.left_out, ["FooBar="], "a key nami doesn't know is said; LimitNOFILE isn't");
    // `+` runs as root, before the job becomes its user.
    let job = translate("x.service", "x", &[&unit("User=ada\nExecStartPre=+/bin/chown ada /srv\nExecStartPre=/bin/true\nExecStart=/bin/x")], None, &ctx(false)).unwrap();
    assert_eq!(job.args[2], "/bin/wait4path /nix/store && /bin/chown ada /srv && /usr/sbin/chroot -u ada -g staff / /bin/true && exec /usr/sbin/chroot -u ada -g staff / \"$@\"");
    // A drop-in clears and replaces, as systemd's do.
    let job = translate("x.service", "x", &[&unit("ExecStart=/bin/x\nEnvironment=A=1\nRestart=always"), "[Service]\nEnvironment=\nEnvironment=B=2\nRestart=no\n"], None, &ctx(false)).unwrap();
    assert_eq!((job.env.len(), job.keep_alive.clone()), (1, KeepAlive::No));
    // A package's companions.
    let found = |n: &str| vec![("x.service".to_string(), "x.service".to_string(), unit("ExecStart=/bin/x")), (n.to_string(), n.to_string(), "[Socket]\nListenStream=1\n".to_string())];
    assert!(package_job(&found("x.socket"), &mac("x", "true"), "f", &ctx(false)).unwrap_err().contains("its socket (x.socket) starts it"));
    assert!(package_job(&found("x.path"), &mac("x", "true"), "f", &ctx(false)).unwrap_err().contains("a path unit"));
    let timed = vec![("x.service".to_string(), "x.service".to_string(), unit("Type=oneshot\nExecStart=/bin/x")), ("x.timer".to_string(), "x.timer".to_string(), "[Timer]\nOnCalendar=weekly\nPersistent=true\n".to_string())];
    assert_eq!(package_job(&timed, &mac("x", "true"), "f", &ctx(false)).unwrap().calendar, vec![vec![("Weekday", 1), ("Hour", 0), ("Minute", 0)]]);
    let boot = vec![timed[0].clone(), ("x.timer".to_string(), "x.timer".to_string(), "[Timer]\nOnBootSec=5min\n".to_string())];
    assert!(package_job(&boot, &mac("x", "true"), "f", &ctx(false)).unwrap_err().contains("OnBootSec="));
}

#[test]
fn macos_settings_replace_their_own() {
    let v = "env: { A: '1', B: '2' }\nrun: syncthing serve\nmacos:\n  script: exec syncthing serve --no-browser\n  env: { B: mac }\n";
    let linux = parse_for("syncthing", &y(v), false).unwrap();
    assert_eq!((linux.run.as_deref(), linux.script.as_deref(), linux.env["B"].as_str()), (Some("syncthing serve"), None, "2"));
    let on_mac = parse_for("syncthing", &y(v), true).unwrap();
    assert_eq!((on_mac.run.as_deref(), on_mac.script.as_deref(), on_mac.env["A"].as_str(), on_mac.env["B"].as_str()), (None, Some("exec syncthing serve --no-browser"), "1", "mac"));
    // A package's own unit on Linux, your command on a Mac.
    let v = "macos: { run: syncthing serve --no-browser }";
    assert!(parse_for("syncthing.service", &y(v), false).unwrap().unit.is_some());
    let m = parse_for("syncthing.service", &y(v), true).unwrap();
    assert_eq!((m.name.as_str(), m.unit.as_deref(), m.run.as_deref()), ("syncthing", None, Some("syncthing serve --no-browser")));
    // An instance, with its package installed for it as on Linux.
    let m = parse_for("syncthing@ada", &y("macos: { run: syncthing serve, user: ada }"), true).unwrap();
    assert_eq!((m.name.as_str(), m.package_name().as_deref(), m.user.as_deref()), ("syncthing@ada", Some("syncthing"), Some("ada")));
    assert_eq!(parse_for("syncthing@ada", &y("macos: { run: syncthing serve }"), false).unwrap().package_name().as_deref(), Some("syncthing"));
    assert!(parse_for("x@y", &y("run: a"), true).is_err(), "your own, everywhere: a plain name");
    // systemd:'s sections add up too.
    let v = "run: x\nsystemd: { Service: { RuntimeDirectory: db, KillSignal: SIGINT } }\nmacos: { user: nobody, systemd: { Service: { StateDirectory: db } } }";
    let m = parse_for("db", &y(v), true).unwrap();
    assert_eq!((m.user.as_deref(), m.systemd["Service"].len()), (Some("nobody"), 3));
    assert_eq!(parse_for("db", &y(v), false).unwrap().systemd["Service"].len(), 2);
    // Checked on Linux too.
    for (v, says) in [("macos: { colour: red }", "unknown key `colour`"), ("macos: run x", "settings for a Mac"), ("macos: { /etc/x: y }", "the same on a Mac")] {
        let e = parse_for("x", &y(v), false).unwrap_err().to_string();
        assert!(e.contains(says), "{v} -> {e}");
    }
}

#[test]
fn plists_are_well_formed() {
    let job = Job { label: label("a&b"), description: Some("ends in --".into()), args: vec!["<x>".into()], log: "/l".into(), ..Default::default() };
    let p = plist(&job, "/odd--path", "a&b");
    assert!(p.contains("<string>dev.namios.svc.a&amp;b</string>") && p.contains("<string>&lt;x&gt;</string>"), "{p}");
    let comments: Vec<&str> = p.lines().filter(|l| l.starts_with("<!--")).collect();
    assert!(comments.iter().all(|c| !c[4..c.len() - 3].contains("--")), "{comments:?}");
}

#[test]
fn job_states() {
    assert_eq!(state_of("system/dev.namios.svc.x = {\n\tstate = running\n\tpid = 12\n}"), "active");
    assert_eq!(state_of("\tstate = not running\n\tlast exit code = 1\n"), "failed");
    assert_eq!(state_of("\tstate = not running\n\tlast exit code = (never exited)\n"), "inactive");
    assert_eq!(state_of("\tstate = not running\n\tevent triggers = {\n\t\tcom.apple.launchd.calendarinterval.501 => {\n"), "active");
}

/// NAMI_RECIPES=<a recipes repo's packages/> cargo test launchd::tests::recipes -- --ignored
/// --nocapture: each recipe's services as a Mac runs them, or why it can't.
#[test]
#[ignore]
fn recipes() {
    let dir = PathBuf::from(std::env::var("NAMI_RECIPES").expect("NAMI_RECIPES"));
    let mut names: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    names.sort();
    for d in names {
        let Ok(text) = fs::read_to_string(d.join("package.nami.yaml")) else { continue };
        let v: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        for item in v.get("services").and_then(|s| s.as_sequence()).into_iter().flatten() {
            let (k, v) = match item {
                serde_yaml::Value::String(s) => (s.clone(), y("true")),
                serde_yaml::Value::Mapping(m) => {
                    let (k, v) = m.iter().next().unwrap();
                    let mut v = v.as_mapping().cloned().unwrap_or_default();
                    v.retain(|k, _| !k.as_str().is_some_and(|k| k.starts_with('/') || k == "per-person"));
                    (k.as_str().unwrap().to_string(), if v.is_empty() { y("true") } else { serde_yaml::Value::Mapping(v) })
                }
                _ => continue,
            };
            let s = parse_for(&k, &v, true).unwrap();
            let pkg = d.file_name().unwrap().to_string_lossy().into_owned();
            let user_units = pkg == "syncthing";
            let out = if s.is_custom() {
                let exec = match (&s.run, &s.script) {
                    (Some(r), _) => format!("/nix/store/0000-{pkg}/bin/{r}"),
                    (_, Some(sc)) => script_exec(sc),
                    _ => unreachable!(),
                };
                custom_job(&s, &exec, "system.nami.yaml", &ctx(user_units)).map(|j| format!("{}{}", plist(&j, "system.nami.yaml", &s.name), if j.left_out.is_empty() { String::new() } else { format!("(leaves out {})\n", j.left_out.join(", ")) }))
            } else {
                Err("a package's unit: what the Mac's package ships decides".into())
            };
            match out {
                Ok(p) => println!("== {pkg}: services.{} runs on a Mac\n{p}", s.name),
                Err(e) => println!("== {pkg}: services.{}: {e}", s.name),
            }
        }
    }
}
