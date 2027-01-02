//! The rest: `nami doctor`, `report`, `self-update`, `secret`, `try` and `import`.

use std::path::PathBuf;

use anyhow::Result;

use crate::index::Index;
use crate::profile::Profiles;
use crate::store::Store;
use crate::cli::SecretCommand;
use crate::cmd::files::system_config;
use crate::cmd::catalog::caches_for_import;
use crate::{doctor, hardware, import, profile, recipe, report, run_once, runtime, secrets, selfupdate, services, style, tell};

/// `nami migrate`'s files: those named, else yours and the project's here (root: the system's).
pub(crate) fn migrate_files(root: &std::path::Path, files: Vec<PathBuf>) -> Result<()> {
    crate::oldnames::quiet();
    let root_runs = profile::is_root();
    let starts: Vec<PathBuf> = if !files.is_empty() {
        files
    } else if root_runs {
        vec![crate::config::system_file()]
    } else {
        let here = std::env::current_dir().ok().and_then(|d| crate::project::find(&d));
        std::iter::once(crate::config::user_file()).chain(here).collect()
    };
    let starts: Vec<PathBuf> = starts.into_iter().filter(|f| f.symlink_metadata().is_ok()).collect();
    let said = crate::bring::bring(&starts, root)?;
    for line in &said {
        println!("{line}");
    }
    if said.is_empty() {
        println!("{}", if starts.is_empty() { "no nami files here" } else { "your nami files are in nami's own language already" });
    }
    let system = crate::config::system_file();
    if !root_runs && system.exists() && !crate::oldnames::in_the_language(&system) {
        println!("{}", crate::admin::said(&format!("the system's {} is an administrator's to change: sudo nami migrate", system.display())));
    }
    Ok(())
}

/// Secrets need neither root nor the daemon: they only touch your files.
pub(crate) fn secret_command(command: SecretCommand) -> Result<()> {
    match command {
        SecretCommand::Seal { files } => secrets::seal(&files),
        SecretCommand::Edit { file } => secrets::edit(&file),
        SecretCommand::Show { file, key } => secrets::show(&file, key.as_deref()),
        SecretCommand::Allow { name, key, remove } => {
            if !secrets::allow(&name, key.as_deref(), remove, None)?.is_empty() {
                eprintln!("commit {} and the files, and push", secrets::RECIPIENTS);
            }
            Ok(())
        }
        SecretCommand::Key => secrets::key(),
        SecretCommand::Hook => secrets::hook(),
        SecretCommand::Clean { path } => {
            use std::io::{Read, Write};
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input)?;
            let out = crate::home_secrets::git_clean(&path, &input)?;
            std::io::stdout().write_all(&out)?;
            Ok(())
        }
        SecretCommand::Smudge { path } => {
            use std::io::{Read, Write};
            let mut input = Vec::new();
            std::io::stdin().read_to_end(&mut input)?;
            std::io::stdout().write_all(&crate::home_secrets::git_smudge(&path, &input))?;
            Ok(())
        }
        SecretCommand::Check { files, staged } => {
            let problems = secrets::check(&files, staged)?;
            for p in &problems {
                eprintln!("{p}");
            }
            if !problems.is_empty() {
                let how = if staged { "`nami secret seal`, then `git add` the files again" } else { "`nami secret seal` seals them" };
                anyhow::bail!("{} secret{} not sealed: {how}", problems.len(), if problems.len() == 1 { "" } else { "s" });
            }
            Ok(())
        }
    }
}

pub(crate) fn run_once(root: &std::path::Path, package: Option<String>, not_found: bool, command: Vec<String>) -> Result<()> {
    // A package alone runs its main program.
    let command = match (command.first(), &package) {
        (None, Some(p)) => vec![run_once::main_program(&root, p)?],
        // `nami try nixpkgs:ripgrep -i x`: the package by its name, its main program run.
        (Some(first), Some(p)) if first == p => [vec![run_once::main_program(&root, p)?], command[1..].to_vec()].concat(),
        _ => command,
    };
    let Some((cmd, args)) = command.split_first() else { anyhow::bail!("what to run: `nami try cowsay hi`") };
    let code = if not_found { run_once::not_found(&root, cmd, args)? } else { run_once::run_once(&root, package.as_deref(), cmd, args)? };
    std::process::exit(code);
}

pub(crate) fn import(root: &std::path::Path, path: PathBuf, to: Option<import::Tier>, file: Option<PathBuf>, dry_run: bool, json: bool, out: Option<PathBuf>, user: Option<String>, host: Option<String>, repo: Option<String>, recipes: bool, home: Option<String>, only: Option<Vec<String>>) -> Result<()> {
    let index = Store::open_direct_readonly(&root).ok().and_then(|s| Index::load(&s).ok());
    if import::moving::what(&path).is_some() {
        anyhow::ensure!(host.is_none(), "--host is for a flake with several configurations");
        anyhow::ensure!(to.is_none() && file.is_none() && (!json || home.is_some()), "moving from a computer writes a config repo (--out), not one file");
        anyhow::ensure!(only.is_none() || home.as_deref().is_some_and(|h| !h.is_empty()), "--only picks which of your files --home <folder> copies");
        let make = |what: &str, dir: &std::path::Path| -> Result<()> {
            let store = Store::open(&root)?;
            let index = Index::load(&store)?;
            recipe::from_deb(&store, &index, what, Some(dir), recipe::RELEASE).map(|_| ())
        };
        return import::moving::run(import::moving::Options { root: path, out, user, repo, recipes, home, only, json, dry_run }, index.as_ref(), Some(&make));
    }
    anyhow::ensure!(out.is_none() && repo.is_none() && !recipes && home.is_none() && only.is_none(), "--out, --repo, --recipes, --home and --only are for moving from a computer (`nami import /`)");
    // A dotfiles repo or a Stow folder (no Nix in it): its files into home/, linked.
    if path.is_dir() && import::detect(&path, to).is_err() && !matches!(to, Some(import::Tier::System | import::Tier::Project)) {
        anyhow::ensure!(!json, "--json is for a Nix setup; a dotfiles folder's files are listed with --dry-run");
        let store = Store::open(&root)?;
        let profiles = crate::profile::Profiles::personal(&store)?;
        let file = file.unwrap_or_else(crate::cmd::files::personal_config);
        return crate::cmd::desktop::import_folder(&store, &profiles, &path, &file, false, dry_run);
    }
    caches_for_import(&root);
    import::run(import::Options { path, to, file, host, user, dry_run, json }, index.as_ref())
}

pub(crate) fn doctor_about(json: bool) -> Result<()> {
    let a = hardware::about(&hardware::sys_root());
    if json {
        println!("{a}");
    } else {
        print!("{}", hardware::about_text(&a));
    }
    Ok(())
}

pub(crate) fn doctor_hardware(json: bool) -> Result<()> {
    let file = std::fs::canonicalize(system_config()).ok();
    for s in hardware::suggestions(&hardware::sys_root(), file.as_deref()) {
        if json {
            println!("{}", serde_json::to_value(&s)?);
        } else {
            println!("{} ({}): {}{}", s.model.as_deref().unwrap_or(&s.hardware), s.hardware, s.package, if s.listed { ", listed" } else { "" });
        }
    }
    Ok(())
}

pub(crate) fn send_report(root: &std::path::Path, message: Option<String>, yes: bool, no_files: bool, show: bool, json: bool) -> Result<()> {
    let message = match message {
        Some(m) => m,
        None if show => String::new(),
        None => report::ask_message()?,
    };
    let r = report::gather(message, !no_files);
    if show {
        if json {
            println!("{}", serde_json::to_string(&r)?);
        } else {
            print!("{}", report::show(&r));
        }
        return Ok(());
    }
    if !yes {
        println!("\nThis is what would be sent:\n\n{}", report::show(&r));
        if !report::confirm()? {
            println!("Not sent.");
            return Ok(());
        }
    }
    let store = Store::open_direct_readonly(&root)?;
    let id = report::send(&store, &r)?;
    if json {
        println!("{}", serde_json::json!({ "id": id }));
    } else {
        println!("{}", style::out().line(&format!("✓ Sent as report {id} · mention that number if you write about it · thank you!")));
    }
    Ok(())
}

/// As root or a non-admin, or `--check`.
pub(crate) fn self_update(root: &std::path::Path, check: bool, json: bool) -> Result<()> {
    let store = if profile::is_root() { Store::open_direct(&root, false)? } else { Store::open_direct_readonly(&root)? };
    if !check {
        let newer = selfupdate::check(&store)?.newer;
        selfupdate::run(&store)?;
        drop(store);
        // The catalog with it, by the nami that's here now.
        let nami = match newer {
            true => crate::migrate::var_dir(root).join("bin/nami"),
            false => std::env::current_exe()?,
        };
        let refreshed = std::process::Command::new(nami).args(["update", "--refresh"]).stdin(std::process::Stdio::null()).status();
        if !refreshed.is_ok_and(|s| s.success()) {
            eprintln!("The catalog wasn't updated; nami update gets the newest one.");
        }
        return Ok(());
    }
    let c = selfupdate::check(&store)?;
    if json {
        println!("{}", serde_json::to_string(&c)?);
    } else if c.newer {
        println!("nami {} is out (you have {}): nami self-update", c.latest, c.current);
    } else {
        println!("nami {} is the newest version", c.current);
    }
    Ok(())
}

/// This version's release notes, as they came with it (built in: nothing's fetched). With
/// --json, `{"version", "notes"}`, notes null for a version that has none. `since`: those of each
/// release after it, as `releases` too.
pub(crate) fn self_update_notes(json: bool, since: Option<&str>) -> Result<()> {
    if let Some(since) = since {
        anyhow::ensure!(since.split('.').count() == 3 && since.split('.').all(|p| p.parse::<u32>().is_ok()), "--since {since:?} isn't a version, such as 0.46.0");
        let releases = selfupdate::notes_since(since);
        if json {
            let each: Vec<_> = releases.iter().map(|(v, n)| serde_json::json!({ "version": v, "notes": n.trim() })).collect();
            println!("{}", serde_json::json!({ "version": selfupdate::CURRENT, "notes": selfupdate::NOTES.map(str::trim), "releases": each }));
            return Ok(());
        }
        anyhow::ensure!(!releases.is_empty(), "no release after {since} up to nami {}", selfupdate::CURRENT);
        println!("{}", releases.iter().map(|(v, n)| format!("# {v}\n\n{}", n.trim())).collect::<Vec<_>>().join("\n\n"));
        return Ok(());
    }
    let notes = selfupdate::NOTES.map(str::trim).filter(|n| !n.is_empty());
    if json {
        println!("{}", serde_json::json!({ "version": selfupdate::CURRENT, "notes": notes }));
        return Ok(());
    }
    match notes {
        Some(n) => println!("{n}"),
        None => anyhow::bail!("nami {} has no release notes", selfupdate::CURRENT),
    }
    Ok(())
}

pub(crate) fn doctor(store: &Store, profiles: &Profiles, json: bool) -> Result<()> {
    // --json: JSON lines alone. Else a card: ✓ fine, ⚠ worth a look, ✗ wrong.
    let paint = style::out();
    let say = |l: &str| println!("{}", paint.line(&format!("  {l}")));
    if !json {
        println!("{}", paint.bold("This computer"));
        match store.nix() {
            Some(nix) => say(&format!("✓ Store · shared with Nix ({}) · its GC roots in /nix/var/nix/gcroots/tray", nix.bin().display())),
            None => say("✓ Store · nami's own (no Nix on this computer)"),
        }
        if crate::index::MAC {
            say(&crate::mac_store::doctor_line(store.root()));
            say(&crate::mac_shells::doctor_line(store.root()));
        }
        let about: std::collections::BTreeMap<String, String> = runtime::describe(store.root()).into_iter().collect();
        let runtime = profiles.current()?.map(|m| m.runtime).unwrap_or_default();
        let count_of = |k: &str| about.get(k).filter(|v| *v != "none").map_or(0, |v| v.split_whitespace().count());
        let (mesa, vulkan) = (count_of("mesa drivers"), count_of("vulkan ICDs"));
        let linked = about.get(runtime::OPENGL_DRIVER).is_some_and(|v| v != "missing");
        if linked && mesa > 0 {
            say(&format!("✓ Graphics · {} Mesa drivers, {} Vulkan drivers", mesa, vulkan));
        } else if runtime.is_empty() {
            say("✓ Graphics · none needed yet (no apps with windows)");
        } else {
            say(&format!("⚠ Graphics drivers aren't set up ({} is missing) · nami apply", runtime::OPENGL_DRIVER));
        }
        if let Some(v) = about.get("nvidia module").filter(|v| *v != "not loaded") {
            say(&format!("✓ NVIDIA driver {v}"));
        }
        match services::backend(store.root()) {
            services::Backend::Live if crate::index::MAC => say("✓ Services · launchd starts them"),
            services::Backend::Live => say("✓ Services · systemd starts them"),
            services::Backend::Offline => say(&format!("⚠ Services · set up, not started: {} is a scratch root", store.root().display())),
            services::Backend::Unsupported(why) => say(&format!("⚠ Services · {why}")),
        }
        if !runtime.is_empty() {
            let names: Vec<String> = runtime.iter().map(|e| tell::name_version(&e.name).0).collect();
            say(&format!("✓ For apps with windows · {}", names.join(", ")));
        }
    }
    let blocked = crate::cmd::packages::blocked_here(store.root());
    if json {
        println!("{}", serde_json::json!({ "check": "no installed community package is blocked", "ok": blocked.is_empty(), "saw": (!blocked.is_empty()).then(|| blocked.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join("\n")), "remove": blocked.iter().filter_map(|(_, c)| c.as_deref()).collect::<Vec<_>>() }));
    }
    for (said, _) in blocked.iter().filter(|_| !json) {
        say(&format!("✗ {said}"));
    }
    if json && crate::index::MAC {
        let lost = crate::mac_shells::missing(store.root());
        println!("{}", serde_json::json!({ "check": "shells find nami's programs", "ok": lost.is_empty(), "saw": (!lost.is_empty()).then(|| crate::mac_shells::doctor_line(store.root())) }));
    }
    if cfg!(target_os = "linux") {
        let file = std::fs::canonicalize(system_config()).ok();
        let found = hardware::suggestions(&hardware::sys_root(), file.as_deref());
        for s in &found {
            if json {
                println!("{}", serde_json::to_value(s)?);
            } else if !s.listed {
                let folder = file.as_deref().and_then(std::path::Path::parent).map_or("<computer's folder>".into(), |p| p.display().to_string());
                say(&format!("⚠ This computer has {} · the {} package is for it", s.hardware, s.package));
                println!("    {}{}{}", paint.accent(&format!("nami new {folder} --from {}", s.package)), paint.dim(", then list "), paint.dim(&format!("- {} in its system.nami", s.package)));
            }
        }
        // Devices no driver took, each with what to do.
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok().map(|k| k.trim().to_string());
        for u in hardware::undriven(&hardware::sys_root(), kernel.as_deref()) {
            if json {
                println!("{}", serde_json::json!({ "undriven": u.device, "id": u.id, "what_to_do": u.what_to_do }));
            } else {
                say(&format!("⚠ No driver for the {} ({})", u.device, u.id));
                println!("    {}", paint.dim(&u.what_to_do));
            }
        }
    }
    // system.nami is the admins' alone, so its packages' checks are too.
    if crate::nami_os::here() && std::fs::File::open(system_config()).is_err() {
        if !json {
            println!("\n{}", paint.dim("What this computer's packages set up is an administrator's to check (system.nami is theirs)."));
        }
    } else if crate::nami_os::here() {
        let file = system_config();
        if !json {
            println!("\n{} {}", paint.bold("What its packages set up"), paint.dim(&format!("· {}'s checks", file.display())));
        }
        let results = doctor::run(&file, |o| {
            if json {
                println!("{}", serde_json::json!({ "check": o.name, "ok": o.problem.is_none(), "saw": o.problem }));
            } else {
                match &o.problem {
                    None => println!("{}", paint.line(&format!("  ✓ {}", o.name))),
                    Some(saw) => println!("{}\n{}", paint.line(&format!("  ✗ {}", o.name)), paint.dim(saw.lines().map(|l| format!("      {l}\n")).collect::<String>().trim_end())),
                }
            }
        })?;
        let failed = results.iter().filter(|o| o.problem.is_some()).count();
        if failed > 0 {
            eprintln!("{}", style::err().line(&format!("✗ {failed} of {} checks failed · nami report tells nami's makers, with this", results.len())));
            std::process::exit(1);
        }
        if !json {
            println!("{}", paint.line(&format!("✓ All {} checks passed", results.len())));
        }
    }
    Ok(())
}

/// `nami state`: the computer as one document (crate::state), or in a few lines.
pub(crate) fn state(root: &std::path::Path, json: bool) -> Result<()> {
    let store = Store::open_direct_readonly(root)?;
    let v = crate::state::gather(&store)?;
    if json {
        println!("{v}");
    } else {
        let paint = crate::style::out();
        for l in crate::state::in_words(&v, crate::tell::now()).lines() {
            println!("{}", paint.line(l));
        }
    }
    Ok(())
}
