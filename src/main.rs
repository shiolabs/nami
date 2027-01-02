// Without namiOS's part, what only it uses is dead code.
#![cfg_attr(not(namios), allow(dead_code))]

mod admin;
mod agents;
mod folder_rule;
mod why;
mod after_apply;
mod ai_agents;
mod outside;
mod state;
mod cli;
mod cmd;
mod arch;
mod cross;
mod aur;
mod archive;
mod auto_update;
mod backup;
mod bar_items;
mod control_words;
mod build;
mod build_errors;
mod build_plan;
mod build_kinds;
mod bring;
mod bundle;
mod bundle_app;
mod bundle_delta;
mod bundle_format;
mod bundle_menu;
mod bundle_publish;
mod bundle_sandbox;
mod bundle_test;
mod bundle_trust;
mod bundle_update;
mod catalog;
mod blocked;
mod community;
mod conda;
mod effects;
mod cleanup;
mod complete;
mod config;
mod doctor;
mod config_edit;
mod daemon;
mod deb;
mod deploy;
mod dlopen;
mod elf;
mod errors;
mod flake;
mod flake_ask;
mod flake_git;
mod flake_read;
mod casks;
mod appstore;
mod formulae;
mod fixes;
mod flathub;
mod newest;
mod gitref;
mod foreign;
mod globs;
mod follow;
mod desktop;
mod desktop_ctl;
mod dotfiles;
mod home_keep;
mod home_secrets;
mod drift;
mod duration;
mod etc;
mod file_diff;
mod flat;
mod format;
mod hardware;
mod help;
mod home;
mod image;
mod import;
mod index;
mod index_file;
mod kdl_merge;
mod launchd;
mod convert;
mod lang;
mod layers;
mod keep;
mod look_files;
mod looks;
mod desktop_preview;
mod desktop_use;
mod lock;
mod log;
mod machine;
mod mac_apps;
mod mac_defaults;
mod mac_certs;
mod mac_shells;
mod mac_store;
mod new;
mod oldnames;
mod package_settings;
mod ops;
mod query;
mod same;
mod recipe;
mod releases;
mod replace;
mod rpm;
mod schema;
mod redact;
mod report;
mod nar;
mod migrate;
mod langs;
mod layout;
mod narinfo;
mod net;
mod nix;
mod npm_global;
mod openpgp;
mod other_linux;
mod plan;
mod pipe;
mod plan_try;
mod components;
mod profile;
mod proposals;
mod skill;
mod nami_os;
// Built in when its folder is beside nami/ (../namios); see build.rs.
#[cfg(namios)]
#[path = "../../namios/src/mod.rs"]
mod namios;
mod project;
mod push;
mod prefetch;
mod python_env;
mod secrets;
mod settings;
mod setup_sync;
mod site;
mod runtime;
mod vendor;
mod run_once;
mod selfupdate;
mod services;
mod show;
mod storage;
mod store;
mod store_lock;
mod style;
mod sys;
mod tell;
mod tmpfiles;
mod up;
mod uptodate;
mod wifi;
mod yaml_text;
mod zsync;

use std::path::PathBuf;

use anyhow::Result;

use profile::Profiles;
use store::Store;
use cli::{CatalogCommand, Cli, Command, Parsed, ProjectCommand, RecipeCommand, SkillCommand};
use cmd::files::CHILD_APPS;
use cmd::packages::upgrade_flathub;
use cmd::apply::layers_command;
use cmd::config::config_command;
use cmd::generations::{clean_up_mine_daily, cleans_up_mine, gc_auto};
use cmd::update::NAMI_IS_FRESH;
use cmd::daemon::{changes_own_apps, changes_system, for_whom};
use cmd::propose::{Waiting, proposals_command, propose_command};
use cmd::desktop::home_command;
use cmd::misc::secret_command;

fn main() {
    lang::ours_are(new::is_package, new::sets_up, new::in_nixpkgs);
    lang::host_is(config::hostname);
    // `nami search | head`: a closed pipe ends nami quietly, as it does other tools.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    // Tab completion comes first, so it stays quick.
    if std::env::args().nth(1).as_deref() == Some(flake_ask::COMMAND) {
        std::process::exit(flake_ask::main());
    }
    if std::env::args().nth(1).as_deref() == Some(flake_read::COMMAND) {
        std::process::exit(flake_read::main(&std::env::args().nth(2).unwrap_or_default()));
    }
    if std::env::args().nth(1).as_deref() == Some("__complete") {
        // (Nothing said of a file to rename while a word is being completed.)
        oldnames::quiet();
        let args: Vec<String> = std::env::args().skip(2).collect();
        complete::main(cli::command(), &args);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("__complete-fetch") {
        oldnames::quiet();
        complete::fetch(&std::env::args().skip(2).collect::<Vec<_>>());
        return;
    }
    tell::start();
    // tray's TRAY_* variables, read as NAMI_* (until 1.0).
    // SAFETY: nothing has started another thread yet.
    unsafe { oldnames::environment() };
    let args: Vec<String> = std::env::args().collect();
    let json = errors::wants_json(&args);
    errors::set_json(json);
    // Before anything is printed, help included.
    let choice = help::color_arg(&args);
    style::set_choice(choice);
    if let Some(screen) = help::screen(&args) {
        let cmd = cli::command();
        match screen {
            help::Screen::Welcome => print!("{}", help::welcome(style::out(), &cmd, !config::user_file().exists())),
            help::Screen::Help { all } => print!("{}", help::top(style::out(), &cmd, all)),
            help::Screen::Json => println!("{}", serde_json::to_string_pretty(&help::json(&cmd)).unwrap_or_default()),
        }
        return;
    }
    let parsed = help::command(choice).try_get_matches_from(&args).and_then(Parsed::from_matches);
    let cli = match parsed {
        Ok(cli) => cli,
        // namiOS's commands, from a nami built without namiOS's part.
        Err(_) if nami_os::without(&args).is_some() => {
            let said = nami_os::without(&args).unwrap_or_default();
            if json {
                println!("{}", errors::shape(errors::Code::InvalidArgs, &said, None));
            } else {
                eprintln!("{}", style::err().line(&format!("error: {said}")));
            }
            std::process::exit(2);
        }
        Err(e) if !json && help::error(style::err(), &e).is_some() => {
            eprint!("{}", help::error(style::err(), &e).unwrap_or_default());
            std::process::exit(2);
        }
        Err(e) if json && !matches!(e.kind(), clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion | clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand) => {
            let message = e.to_string();
            let first = message.lines().next().unwrap_or_default().trim_start_matches("error: ").to_string();
            println!("{}", errors::shape(errors::Code::InvalidArgs, &first, Some("See the command's --help.")));
            eprint!("{message}");
            std::process::exit(2);
        }
        Err(e) => e.exit(),
    };
    style::set_choice(cli.color());
    if let Parsed::Nami(Cli { command: Command::Completions { shell }, .. }) = &cli {
        print!("{}", complete::script(shell).unwrap_or_default());
        return;
    }
    let says_ok = json && matches!(&cli, Parsed::Nami(c) if only_changes(&c.command));
    let ran = run(cli);
    errors::stdout_back();
    if ran.is_ok() && says_ok {
        println!("{}", serde_json::json!({ "ok": true }));
    }
    if let Err(e) = ran {
        log::settle();
        let text = config::plain_message(&format!("{e:#}"));
        if json {
            println!("{}", errors::json_of(&e));
        }
        if style::is_said_as_check(&text) {
            for l in text.lines() {
                eprintln!("{}", style::err().line(l));
            }
        } else {
            let (text, hint) = errors::plain(&text, errors::hint_now(errors::classify(&e).1, agents::asking()));
            eprintln!("{}", style::err().line(&format!("error: {text}")));
            if let Some(h) = hint.filter(|_| !json) {
                eprintln!("{}", style::err().line(&format!("hint: {h}")));
            }
        }
        // 75 (EX_TEMPFAIL) for the network, so a retry may work; 77 needs an admin; 2 bad usage.
        std::process::exit(errors::classify(&e).0.exit_code());
    }
}

/// Commands that change what someone's files say, or what's made from them: before one, the
/// files are brought into nami's own language (src/bring.rs). One that only shows something
/// reads them as they are.
fn uses_files(command: &Command) -> bool {
    match command {
        Command::Install { .. } | Command::Remove { .. } | Command::Update { .. } | Command::Upgrade { dry_run: false, .. } | Command::Apply { dry_run: false, plan: false, try_plan: false, .. } => true,
        Command::Config { command, .. } => matches!(command, cli::ConfigCommand::Set { .. } | cli::ConfigCommand::Unset { .. } | cli::ConfigCommand::Add { .. } | cli::ConfigCommand::Remove { .. }),
        _ => false,
    }
}

/// Commands that move the computer's packages to other versions: an agent's rules come first,
/// before nami itself or the catalog is updated on the way.
fn upgrades_system(command: &Command, root: bool) -> bool {
    match command {
        Command::Upgrade { dry_run: false, flathub: false, system, mine, .. } => *system || root && !mine,
        Command::Apply { upgrade: true, dry_run: false, plan: false, try_plan: false, file, system, user, .. } => {
            *system || !user && (root || file.as_deref().is_some_and(cmd::files::is_system_config))
        }
        Command::SystemUse { upgrade: true, dry_run: false, .. } | Command::OsUpdate { set_up: false } | Command::OsGoLive => true,
        _ => false,
    }
}

/// Commands that only change something: with --json they print `{"ok": true}` when they're
/// done, and nothing else on stdout.
fn only_changes(command: &Command) -> bool {
    matches!(command, Command::Install { .. } | Command::Adopt { .. } | Command::Remove { .. } | Command::Rollback { .. } | Command::Update { .. } | Command::Apply { dry_run: false, plan: false, try_plan: false, .. })
}

fn run(cli: Parsed) -> Result<()> {
    // NAMI_ROOT lets tests use a scratch directory instead of `/`.
    let root = PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into()));
    // nami's skill: a file of the person's own, nothing of the computer's.
    if let Parsed::Nami(Cli { command: Command::Mcp, .. }) = &cli {
        return Err(skill::mcp_is_gone());
    }
    if let Parsed::Nami(Cli { command: Command::Skill { command }, .. }) = &cli {
        return match command {
            SkillCommand::Install { dir } => skill::install(dir.clone()),
            SkillCommand::Show => {
                print!("{}", skill::text());
                Ok(())
            }
            SkillCommand::Remove { dir } => skill::remove(dir.clone()),
        };
    }
    if root == std::path::Path::new("/") {
        nami_os::refuse_without()?;
    }
    // tray's old places move to nami's (docs/rename-migration.md). The tools that only
    // make files run anywhere, so they skip it.
    let makes_only = matches!(
        &cli,
        Parsed::Nami(Cli { command: Command::AttachBundleRuntime { .. } | Command::Options { .. } | Command::Keygen { .. } | Command::Catalog { .. } | Command::Build { .. } | Command::Bundle { .. } | Command::Image { .. } | Command::Recipe { .. }, .. })
    );
    if root == std::path::Path::new("/") && !makes_only {
        migrate::computer(&root);
        migrate::person();
    }
    // namiOS's commands: each run where nami's own would be.
    let mut cli = match cli {
        Parsed::NamiOs(m) => return nami_os::require()?.run(&root, &m),
        Parsed::Nami(cli) => cli,
    };
    without_nixpkgs(&mut cli.command);
    // What writes system.nami, or what it lists, without applying it: an agent's rules first.
    if match &cli.command {
        Command::Layers { file, update: true, .. } => cmd::files::is_system_config(&cmd::apply::layers_file(file.clone())),
        Command::Recipe { command: RecipeCommand::Fork { system, .. } | RecipeCommand::Diff { system, apply: true, .. } } => *system || profile::is_root(),
        Command::New { folder: Some(f), .. } => cmd::files::system_config().parent().and_then(|d| d.canonicalize().ok()).is_some_and(|d| f.canonicalize().is_ok_and(|f| f.starts_with(d))),
        Command::SystemInit { .. } => true,
        _ => false,
    } {
        agents::may_write_system()?;
    }
    if upgrades_system(&cli.command, profile::is_root()) {
        agents::may_upgrade_system()?;
    }
    // (A scratch root's own files, never the real person's.)
    if uses_files(&cli.command) && (profile::is_root() || root == std::path::Path::new("/")) {
        bring::automatically(&root);
    }
    // `nami adopt`: what's here from outside nami, said; an install of it, as if typed; then
    // how to take the copies from outside away.
    if let Command::Adopt { names, json, yes, why } = cli.command {
        let (packages, remove) = cmd::packages::adopt(&root, &names, json)?;
        if packages.is_empty() {
            return Ok(());
        }
        run(Parsed::Nami(Cli { color: cli.color, command: Command::Install { packages, system: false, user: false, json, yes, why } }))?;
        cmd::packages::adopted(&remove, json);
        return Ok(());
    }
    // Needs no store, so it runs on a GitHub runner.
    if let Command::Catalog { command: CatalogCommand::CaskIcons { casks, installs, top, also } } = &cli.command {
        return cmd::catalog::cask_icons(casks.clone(), installs.clone(), *top, also.clone());
    }
    if let Command::Catalog { command: CatalogCommand::Verify { path, key } } = &cli.command {
        return cmd::catalog::verify(path, key);
    }
    // Needs nothing of this computer's nami but the program.
    if let Command::Deploy { command, targets, plan, plan_hash, yes, at_once, one_by_one, keep_going, dirty, upgrade, install_nami, ssh_config, json: _, why } = cli.command {
        if let Some(cli::DeployCommand::Status { targets, ssh_config, json: _ }) = command {
            return deploy::rollout::status(&root, &targets, ssh_config);
        }
        agents::set_why(why);
        let at_once = if one_by_one { 1 } else { at_once };
        return deploy::rollout::deploy(&root, &deploy::rollout::Options { targets, plan, at_once, yes, plan_hash, dirty, upgrade, install_nami, keep_going, ssh_config });
    }
    if let Command::DeployServer { op, id, base64 } = &cli.command {
        return deploy::server::command(&root, op, id.as_deref(), *base64);
    }
    if let Command::Recipe { command: RecipeCommand::Show { address, system, json } } = &cli.command {
        return cmd::catalog::recipe_show(&root, address, *system || profile::is_root(), *json);
    }
    if let Command::Recipe { command: RecipeCommand::Fork { what, system, github, listed, json, yes } } = &cli.command {
        let system = *system || profile::is_root();
        // nami's daemon, for --system --github: the copy is pushed already.
        if let Some(l) = listed {
            return cmd::fork::list_pushed(&root, what, l, system, *json);
        }
        // gh's login and git's name are yours, not root's.
        if github.is_some() && profile::is_root() && std::env::var_os("SUDO_USER").is_some() {
            anyhow::bail!("a copy on GitHub is made as you, with your gh login: run it without sudo (nami package fork --github --system {what})");
        }
        let mut copy = what.clone();
        // A copy in the computer's packages/ folder is set up for everyone: what it does, and a
        // yes, first, as an install asks. The commit shown is the one copied.
        if system && !*yes {
            let asked = cmd::packages::confirm_packages(&root, std::slice::from_ref(what), true, *json)?;
            if let Some((a, Some(c))) = asked.first().map(|p| community::split_approved(p))
                && gitref::parse(a, gitref::Use::Repo).is_ok_and(|r| r.git_ref.is_none())
            {
                copy = format!("{a}@{c}");
            }
            // Someone who isn't root: nami's daemon copies it, already asked.
            if !profile::is_root() && github.is_none() {
                let mut args: Vec<String> = std::env::args().skip(1).map(|a| if a == *what { copy.clone() } else { a }).collect();
                args.push("--yes".into());
                let code = daemon::client::run(&store::daemon_socket(&root), &args, &std::env::current_dir()?)?;
                std::process::exit(code);
            }
        }
        if let Some(repo) = github {
            return cmd::fork::fork_github(&root, &copy, repo, system, *json);
        }
        return cmd::fork::fork(&root, &copy, system, *json);
    }
    if let Command::Recipe { command: RecipeCommand::Diff { name, apply, system, json } } = &cli.command {
        return cmd::fork::diff(&root, name, *apply, *system || profile::is_root(), *json);
    }
    if let Command::Recipe { command: RecipeCommand::Status { name, json } } = &cli.command {
        return cmd::publish::status(&root, name.as_deref(), *json);
    }
    if matches!(&cli.command, Command::Recipe { command: RecipeCommand::Publish { .. } }) && profile::is_root() && std::env::var_os("SUDO_USER").is_some() {
        anyhow::bail!("a package is published as you, with your gh login and your git name: run it without sudo");
    }
    if let Command::Catalog { command: CatalogCommand::Patch { old, new, out } } = &cli.command {
        return cmd::catalog::patch(old.clone(), new.clone(), out.clone());
    }
    match &cli.command {
        Command::Apply { locked: true, .. } | Command::SystemUse { locked: true, .. } | Command::OsUpdate { .. } | Command::OsUpdateCasks => layers::set_mode(layers::Mode::Locked),
        Command::Apply { upgrade: true, .. } | Command::SystemUse { upgrade: true, .. } | Command::Layers { update: true, .. } => layers::set_mode(layers::Mode::Update),
        Command::Shell { locked: true, .. } | Command::Run { locked: true, .. } | Command::Env { locked: true, .. } | Command::Up { locked: true, .. } => layers::set_mode(layers::Mode::Locked),
        Command::Shell { upgrade: true, .. } => layers::set_mode(layers::Mode::Update),
        // Runs at every prompt, so never the network, and says nothing of a file to rename
        // (nami shell, run and the rest do).
        Command::HookEnv { .. } | Command::Project { command: ProjectCommand::List { .. } } => {
            layers::set_mode(layers::Mode::Offline);
            oldnames::quiet();
        }
        _ => {}
    }
    // The person's own old changes, cleaned once a day as their `cleanup:` says.
    if !profile::is_root() && cleans_up_mine(&cli.command) {
        clean_up_mine_daily(&root);
    }
    if says_user(&cli.command) && profile::is_root() {
        anyhow::bail!("--user is your own user.nami: run it without sudo");
    }
    // `install --user`, `remove --user`: what's the system's is refused, with how to propose it.
    cmd::packages::only_yours(&root, &cli.command)?;
    // `--why`: kept with the change it makes (crate::agents).
    if let Command::Apply { keep: true, .. } = &cli.command {
        after_apply::set_keep(true);
    }
    if let Command::Apply { why, .. } | Command::Install { why, .. } | Command::Remove { why, .. } = &cli.command {
        agents::set_why(why.clone());
    }
    if let Command::Apply { prepared_by, .. } = &cli.command {
        agents::set_prepared_by(prepared_by.clone());
    }
    // `nami install --yes`, as typed: a cask's installer package runs as root without asking.
    if matches!(cli.command, Command::Install { yes: true, .. }) {
        casks::pkg::assume_yes();
    }
    // An AUR or community package's yes is to the commit it was shown at: `--yes aur:x` alone is refused.
    if let Command::Install { packages, system, yes: true, .. } = &cli.command {
        cmd::packages::refuse_unshown(&root, packages, *system || profile::is_root())?;
    }
    let cli = match cli.command {
        // Arms that return here run without the daemon or the store's lock.
        Command::Convert { file, write } => return convert::run(file, write),
        // Migrating already ran above; the installers also need nami's folder made.
        Command::Migrate { files, places } => {
            if root == std::path::Path::new("/") && profile::is_root() {
                migrate::make(&root).map_err(|e| anyhow::anyhow!("making nami's folder: {e}"))?;
            }
            if !places {
                cmd::misc::migrate_files(&root, files)?;
            }
            return Ok(());
        }
        Command::Gc { auto: true, json, .. } => return gc_auto(&root, json),
        Command::Backup { command } => return backup::cli(command),
        Command::Sync { command } => return setup_sync::cli(command),
        Command::Desktop(args) => return desktop_ctl::cli(args),
        Command::Install { packages, .. } if !packages.is_empty() && packages.iter().all(|p| bundle_app::is_entry(p)) => return cmd::bundle::install_bundles(packages),
        Command::Install { packages, .. } if !packages.is_empty() && packages.iter().all(|p| foreign::is_package_file(p) || bundle_app::is_bundle_file(p)) => {
            return bundle_app::install_cli(&root, &packages, std::env::var_os("NAMI_NO_LIBRARIES").is_none());
        }
        Command::Remove { packages, .. } if !packages.is_empty() && !profile::is_root() && packages.iter().all(|p| foreign::find_installed(&foreign::Places::here(), p).is_some()) => return cmd::bundle::remove_downloads(packages),
        Command::PackageInfo { file, json } if bundle_app::is_bundle_file(&file.to_string_lossy()) => return cmd::bundle::bundle_info(file, json),
        Command::OpenPackage { file } if bundle_app::is_bundle_file(&file.to_string_lossy()) => std::process::exit(bundle_app::open(&file)?),
        Command::PackageInfo { file, json } => return cmd::bundle::package_info(file, json),
        Command::OpenPackage { file } => std::process::exit(foreign::open(&file)?),
        Command::FileApps { check: Some(file), .. } => return foreign::update::check_download(&file),
        Command::FileApps { automatic: Some(on), app, .. } => {
            let app = app.ok_or_else(|| anyhow::anyhow!("which app? `nami file-apps --automatic {on} <app>`"))?;
            return foreign::update::set_automatic(&foreign::Places::here(), &app, on == "on");
        }
        Command::FileApps { update: true, app, background, .. } => return foreign::update::run(&root, &foreign::Places::here(), app.as_deref(), background),
        Command::FileApps { json, updates, .. } => return foreign::list(json, updates),
        Command::Layers { file, update, json } if !changes_system(&Command::Layers { file: file.clone(), update, json }) || profile::is_root() || !profile::is_admin() => {
            return layers_command(file, update, json);
        }
        #[cfg(target_os = "linux")]
        Command::StoreLock { off } => {
            anyhow::ensure!(profile::is_root(), "locking the store takes root");
            let store = root.join("nix/store");
            return if off { store_lock::unlock(&store) } else { store_lock::lock(&store) };
        }
        #[cfg(not(target_os = "linux"))]
        Command::StoreLock { .. } => anyhow::bail!("the store is locked on Linux alone"),
        Command::Daemon => {
            anyhow::ensure!(profile::is_root(), "the daemon must run as root");
            return daemon::serve(&root);
        }
        Command::Secret { command } => return secret_command(command),
        Command::Try { update_table: true, .. } => return run_once::update_cli(&root),
        Command::Try { package, not_found, command, .. } => {
            newest::ensure_to_look(&root);
            return cmd::misc::run_once(&root, package, not_found, command);
        }
        Command::Hook { shell } => {
            print!("{}", project::hook_script(&shell)?);
            return Ok(());
        }
        Command::HookEnv { fish } => return cmd::project::hook_env(&root, fish),
        Command::Allow { dir, remove } => return cmd::project::allow(dir, remove),
        Command::New { folder, from, force, json } => return cmd::project::new(&root, folder, from, force, json),
        Command::Project { command: ProjectCommand::List { json } } => return cmd::project::list_projects(&root, json),
        Command::Project { command: ProjectCommand::Tasks { json } } => return cmd::project::tasks(json),
        Command::Project { command: ProjectCommand::Services { json } } => return cmd::project::services(json),
        // Not on a Mac yet: services are supervised with Linux's process tools.
        Command::Up { .. } | Command::Down { .. } | Command::Logs { .. } if index::MAC => {
            anyhow::bail!("a project's services (nami up) aren't on a Mac yet: start them yourself, in `nami shell`")
        }
        // Not under the store's lock while they run.
        Command::Up { names, detach, project: p, locked } => return cmd::project::up(&root, names, detach, p, locked),
        Command::Down { names, project: p } => return cmd::project::down(names, p),
        Command::Logs { name, project: p } => return cmd::project::logs(name, p),
        Command::Config { command, file, system, .. } => return config_command(&root, command, file.or_else(|| system.then(cmd::files::system_config))),
        Command::Propose { edit, reason, by, wait, timeout, json, quiet } => return propose_command(&root, &edit, &reason, by.as_deref(), Waiting { wait, timeout, json, quiet }),
        Command::Proposals { command } => return proposals_command(&root, command),
        Command::Agents { command } => return cmd::propose::agents_command(&root, command),
        Command::Check { file, base, for_kind, for_host, json } => return cmd::apply::check(&root, file, base, cmd::plan_for::computer(for_kind.as_deref(), for_host)?, json),
        // For another computer: nothing here is looked at but the file and nami.lock.
        Command::Apply { file, plan: true, for_kind, for_host, system, .. } if for_kind.is_some() || for_host.is_some() => {
            if let Some(f) = cmd::plan_for::computer(for_kind.as_deref(), for_host)? {
                f.everywhere();
            }
            let file = file.unwrap_or_else(|| if system || profile::is_root() { cmd::files::system_config() } else { cmd::files::personal_config() });
            return cmd::plan_for::plan(&Store::open_direct_readonly(&root)?, &file);
        }
        Command::Why { what, json, system, user } => return why::command(&root, &what, why::Look { system: !user, user: !system }, json),
        Command::State { json } => return cmd::misc::state(&root, json),
        Command::Show { file, json, .. } => return cmd::apply::show(&root, file, json),
        Command::Options { json, schema } => return cmd::apply::options(json, schema),
        // Only copies files into the keep: no store lock, no daemon.
        Command::Keep { file, check, to, json } => return cmd::keep::keep(&root, file, check, to, json),
        // A config repo: cloned as you, then applied by nami itself.
        Command::Apply { file: Some(f), locked, upgrade, dry_run, plan, plan_hash, try_plan, .. } if f.to_str().is_some_and(machine::is_repo) => {
            anyhow::ensure!(!plan && !try_plan && plan_hash.is_none(), "--plan, --try and --plan-hash take a nami file, not a config repo: apply the repo once, then plan its file");
            return machine::run(&root, f.to_str().unwrap(), machine::Flags { locked, upgrade, dry_run });
        }
        Command::Import { path, to, file, dry_run, json, out, user, host, repo, recipes, home, only } => return cmd::misc::import(&root, path, to, file, dry_run, json, out, user, host, repo, recipes, home, only),
        Command::Libraries { program, add, after_failure } => std::process::exit(other_linux::libraries(&root, &program, add, after_failure)?),
        Command::AttachBundleRuntime { nami, runtime, net, arm, arm_net } => return bundle::attach_runtime(&nami, &runtime, net.as_deref(), arm.as_deref(), arm_net.as_deref()),
        Command::Bundle { show_signing_key: true, .. } => return bundle_publish::show_key(),
        Command::Bundle { rotate_key: true, .. } => return bundle_publish::rotate_key(),
        Command::Bundle { verify: Some(file), .. } => return cmd::bundle::verify(file),
        Command::Start { file, args } => std::process::exit(other_linux::start(&root, &file, &args)?),
        Command::AddToLauncher { file } => return other_linux::add_to_launcher(&file).map(|_| ()),
        Command::Doctor { json, about: true, .. } => return cmd::misc::doctor_about(json),
        Command::Doctor { json, hardware: true, .. } => return cmd::misc::doctor_hardware(json),
        Command::Info { packages, json, versions: true, all, .. } | Command::Versions { packages, json, all } => {
            newest::ensure_to_look(&root);
            return cmd::packages::versions(&root, packages, json, all);
        }
        Command::Info { packages, json, screenshots, all, .. } => {
            newest::ensure_to_look(&root);
            return cmd::packages::info(&root, packages, json, screenshots, all);
        }
        Command::Gc { old, keep, older_than, now, dry_run: true, mine, json, .. } => return cmd::generations::gc_dry_run(&root, old, keep, older_than, now, mine, json),
        Command::Storage { json } => return cmd::generations::storage(&root, json),
        Command::Search { term, json, community, source, .. } if community || source.as_deref() == Some("community") => return cmd::packages::search_community(&root, term, json),
        Command::Search { term, all, category, json, flathub: with_flathub, source, .. } => {
            newest::ensure_to_look(&root);
            return cmd::packages::search(&root, term, all, category, json, with_flathub, source);
        }
        // Without nami's lock: it runs nami doctor and nami history.
        Command::Report { message, yes, no_files, show, json } => return cmd::misc::send_report(&root, message, yes, no_files, show, json),
        // Not under the lock: the new release's setup.sh runs nami commands that take it.
        // What's New, offline: namiOS's window after an update shows it (no store, no daemon).
        Command::SelfUpdate { notes: true, json, since, .. } => return cmd::misc::self_update_notes(json, since.as_deref()),
        Command::SelfUpdate { check, json, .. } if profile::is_root() || !profile::is_admin() || check => return cmd::misc::self_update(&root, check, json),
        // Not under the lock: it runs `nami let-go`, which takes it.
        Command::SelfUninstall { yes, packages } => return cmd::self_uninstall::run(&root, yes, packages),
        // `nami remove` or `nami uninstall` with nothing named.
        Command::Remove { packages, .. } if packages.is_empty() => {
            return Err(errors::coded_hint(errors::Code::InvalidArgs, "which apps? `nami remove <name>`", format!("To uninstall nami itself: {}", cmd::self_uninstall::COMMAND)));
        }
        Command::OsGoLive => {
            anyhow::ensure!(profile::is_root() && nami_os::here(), "nami os-go-live is for a namiOS computer's own update, as root");
            return nami_os::require()?.go_live(&root);
        }
        Command::OsUpdate { set_up: true } => {
            anyhow::ensure!(profile::is_root(), "nami os-update --set-up is for install.sh, as root");
            return auto_update::set_up_as_file_says(&root);
        }
        Command::OsUpdate { set_up: false } if profile::is_root() && std::env::var_os(NAMI_IS_FRESH).is_none() => {
            // A Mac's daily job whose file was removed while loaded ends itself.
            if !auto_update::job_still_wanted() {
                return Ok(());
            }
            cmd::update::update_nami_first(&root)?;
            Cli { color: style::Choice::Auto, command: Command::OsUpdate { set_up: false } }
        }
        // A recipe from someone's repo: what it does, and a yes, before anything changes.
        // A package that does more than install its program: what it does, and a yes, first.
        Command::Install { packages, system, user, json, yes: false, why } if packages.iter().any(|p| cmd::packages::asks_first(p)) => {
            let packages = cmd::packages::confirm_packages(&root, &packages, system || profile::is_root(), json)?;
            Cli { color: style::Choice::Auto, command: Command::Install { packages, system, user, json, yes: true, why } }
        }
        other => Cli { color: style::Choice::Auto, command: other },
    };
    let cli = for_whom(cli, &root)?;
    cmd::daemon::forward(&cli.command, &root)?;
    // Done here, not by the daemon (whose own nami does the same): what's said along the way
    // goes to stderr.
    if errors::json() && only_changes(&cli.command) {
        errors::stdout_aside();
    }
    if profile::is_child() && changes_own_apps(&cli.command) {
        anyhow::bail!("{CHILD_APPS}");
    }
    let store = Store::open(&root)?;
    if newest::chooses(&cli.command) {
        newest::ensure(&store);
    }
    let flathub_only = matches!(&cli.command, Command::Install { packages, .. } | Command::Remove { packages, .. } if !packages.is_empty() && packages.iter().all(|p| flathub::is_flathub(p)));
    // Sudo or --system makes it the system's; otherwise it's the person's own.
    let own_app = matches!(&cli.command, Command::Gc { mine: true, .. } | Command::Install { system: false, .. } | Command::Remove { system: false, .. } | Command::Rollback { system: false, .. } | Command::Generations { system: false, .. } | Command::Diff { system: false, .. } | Command::Upgrade { system: false, .. });
    let system_side = matches!(&cli.command, Command::Upgrade { system: true, .. } | Command::Rollback { system: true, .. } | Command::Generations { system: true, .. } | Command::Diff { system: true, .. });
    let profiles = if system_side { Profiles::system(&store) } else if flathub_only || own_app { Profiles::personal(&store)? } else { Profiles::for_current_user(&store)? };

    match cli.command {
        Command::Home { command, config } => return home_command(&store, &Profiles::personal(&store)?, command, config),
        Command::Shell { dir, project: p, locked, upgrade, command } => cmd::project::shell(&store, dir, p, locked, upgrade, command)?,
        Command::Run { project: p, locked, force, command } => cmd::project::run(&store, p, locked, force, command)?,
        Command::Env { project: p, locked, fish } => cmd::project::env(&store, p, locked, fish)?,
        // nami itself was updated first, above.
        Command::OsUpdate { .. } if !nami_os::here() => cmd::update::update_other_distribution(&store, &profiles)?,
        Command::OsUpdate { .. } => nami_os::require()?.daily_update(&store)?,
        Command::OsUpdateCasks => cmd::update::update_my_casks(&store)?,
        Command::LetGo => {
            anyhow::ensure!(profile::is_root() && !nami_os::here(), "nami let-go is for uninstall.sh, as root (on a computer nami didn't make)");
            Profiles::system(&store).let_go()?;
        }
        Command::Update { from: None, drvs: None, icons: None, trust: None, unsigned: false, .. } => cmd::catalog::refresh(&store)?,
        Command::Update { from, drvs, icons, trust, unsigned, .. } => cmd::catalog::update(&store, &profiles, from, drvs, icons, trust, unsigned)?,
        Command::Export => cmd::apply::export(&profiles)?,
        Command::Apply { file, locked, upgrade, dry_run, plan, plan_hash, try_plan, tried, password_stdin, .. } => {
            let mode = match (plan_hash, plan, dry_run) {
                (h, _, _) if try_plan => cmd::apply::Mode::Try(h),
                (Some(h), _, _) => cmd::apply::Mode::PlanHash(h, tried),
                (None, true, _) => cmd::apply::Mode::Plan,
                (None, false, true) => cmd::apply::Mode::DryRun,
                (None, false, false) => cmd::apply::Mode::Apply,
            };
            cmd::apply::apply(&store, &profiles, file, locked, upgrade, mode, password_stdin)?
        }
        Command::Bundle { what, out, program, mesa, desktop, level, exclude, appimage, thin, name, app_version, icon, desktop_file, update_url, publish_dir, previous, developer, sandbox, test, test_on, test_args, json, arch, .. } => cmd::bundle::bundle(&store, what, out, program, mesa, desktop, level, exclude, appimage, thin, name, app_version, icon, desktop_file, update_url, publish_dir, previous, developer, sandbox, test, test_on, test_args, json, arch.unwrap_or_else(|| crate::arch::ARCH.to_string()))?,
        Command::Image { project, tag, output, load, push, run, shell, env, files, with, without, arch, sbom, locked, dry_run, json } => return cmd::image::image(&store, image::Options { project, run, shell, environment: env, files, with, without, locked, arch }, cmd::image::Where { tag, output, load, push, sbom, dry_run, json }),
        Command::Build { recipe, keep_failed, plan, json, compare, check } => cmd::catalog::build(&store, recipe, cmd::catalog::How { keep_failed, plan, json, compare, check })?,
        Command::Recipe { command: RecipeCommand::FromDeb { what, out, release } } => cmd::catalog::recipe_from_deb(&store, what, out, release)?,
        Command::Recipe { command: RecipeCommand::FromUrl { url, version, out } } => cmd::catalog::recipe_from_source(&store, "from-url", url, version, out)?,
        Command::Recipe { command: RecipeCommand::New { folder, out } } => cmd::catalog::recipe_from_source(&store, "new", folder.display().to_string(), None, out)?,
        Command::Recipe { command: RecipeCommand::Update { dir, version, refetch } } => cmd::catalog::recipe_update(&store, dir, version, refetch)?,
        Command::Recipe { command: RecipeCommand::Publish { what, github, make_public, dry_run, json, yes } } => cmd::publish::publish(&store, cmd::publish::Asked { what, github, make_public, dry_run, json, yes })?,
        Command::Catalog { command: CatalogCommand::Patch { old, new, out } } => cmd::catalog::patch(old, new, out)?,
        Command::Catalog { command: CatalogCommand::Community { repos, out, previous, failed, build, tested } } => cmd::catalog::community(&store, repos, out, previous, failed, build, tested)?,
        Command::Recipe { command: RecipeCommand::Show { .. } | RecipeCommand::Fork { .. } | RecipeCommand::Diff { .. } | RecipeCommand::Status { .. } } => unreachable!(),
        Command::Catalog { command: CatalogCommand::Sign { path, key } } => cmd::catalog::sign(&store, path, key)?,
        Command::Catalog { command: CatalogCommand::CaskIcons { casks, installs, top, also } } => cmd::catalog::cask_icons(casks, installs, top, also)?,
        Command::Catalog { command: CatalogCommand::Verify { path, key } } => cmd::catalog::verify(&path, &key)?,
        Command::Keygen { name } => cmd::catalog::keygen(&store, name)?,
        Command::Push { dest, targets, key } => cmd::catalog::push(&store, &profiles, dest, targets, key)?,
        Command::Install { packages, .. } => cmd::packages::install(&store, &profiles, packages)?,
        Command::Remove { packages, .. } => cmd::packages::remove(&store, &profiles, packages)?,
        Command::Upgrade { flathub: true, dry_run: false, .. } => return upgrade_flathub(&store),
        Command::Upgrade { dry_run, json, flathub: only_flathub, .. } => cmd::packages::upgrade(&store, &profiles, dry_run, json, only_flathub)?,
        Command::List { json } => cmd::packages::list(&store, &profiles, json)?,
        Command::Status { json } => cmd::apply::status(&store, &profiles, json)?,
        // On namiOS the system's history is its systems.
        Command::Generations { json: true, .. } if profiles.is_system() && nami_os::here() => {
            println!("{}", serde_json::to_string(&nami_os::require()?.history(std::path::Path::new("/"))?)?);
        }
        Command::Generations { json: false, .. } if profiles.is_system() && nami_os::here() => {
            let mut steps = nami_os::require()?.history(std::path::Path::new("/"))?;
            steps.reverse();
            print!("{}", tell::timeline(&show::Term::out(), &steps, tell::now(), tell::undo_command(true)));
        }
        Command::Generations { json: true, .. } => println!("{}", serde_json::to_string(&query::history(&profiles)?)?),
        Command::Generations { json: false, .. } => {
            print!("{}", tell::timeline(&show::Term::out(), &query::history(&profiles)?, tell::now(), tell::undo_command(profiles.is_system())));
        }
        Command::Diff { from, to, raw, json, .. } if profiles.is_system() && nami_os::here() => nami_os::require()?.diff(from, to, raw, json)?,
        Command::Diff { from, to, raw, json, .. } => cmd::generations::diff(&profiles, from, to, raw, json)?,
        Command::Rollback { generation, .. } if profiles.is_system() && nami_os::here() => return nami_os::require()?.undo(&store, &profiles, generation),
        Command::Rollback { generation, .. } => cmd::generations::rollback(&profiles, generation)?,
        Command::SelfUpdate { .. } | Command::SelfUninstall { .. } | Command::New { .. } | Command::Report { .. } | Command::Migrate { .. } | Command::Convert { .. } => unreachable!("handled before the store is locked"),
        Command::Layers { file, update, json } => layers_command(file, update, json)?,
        Command::SystemUse { from, locked, upgrade, dry_run } => cmd::setup::system_use_command(&store, &profiles, from, locked, upgrade, dry_run)?,
        Command::SystemInit { from } => cmd::setup::system_init(&store, &profiles, from)?,
        Command::Doctor { json, .. } => cmd::misc::doctor(&store, &profiles, json)?,
        Command::Gc { old, keep, older_than, now, .. } => cmd::generations::gc(&store, &profiles, old, keep, older_than, now)?,
        Command::AttachBundleRuntime { .. } | Command::Completions { .. } | Command::Backup { .. } | Command::Sync { .. } | Command::Desktop(_) | Command::Skill { .. } | Command::Mcp | Command::Proposals { .. } | Command::Propose { .. } | Command::Agents { .. } | Command::Daemon | Command::OsGoLive | Command::StoreLock { .. } | Command::Secret { .. } | Command::Config { .. } | Command::Check { .. } | Command::Options { .. } | Command::Show { .. } | Command::Import { .. } | Command::Libraries { .. } | Command::Start { .. } | Command::AddToLauncher { .. } | Command::PackageInfo { .. } | Command::OpenPackage { .. } | Command::FileApps { .. } | Command::Search { .. } | Command::Info { .. } | Command::Versions { .. } | Command::Project { .. } | Command::Hook { .. } | Command::Try { .. } | Command::HookEnv { .. } | Command::Allow { .. } | Command::Up { .. } | Command::Down { .. } | Command::Logs { .. } | Command::Storage { .. } | Command::Keep { .. } | Command::Why { .. } | Command::State { .. } | Command::Adopt { .. } | Command::Deploy { .. } | Command::DeployServer { .. } => unreachable!(),
    }
    Ok(())
}


/// --user: your own user.nami (the default without sudo).
/// `nixpkgs:ripgrep` is `ripgrep` from the start: nothing after this sees the prefix. An install
/// keeps it, to write the name into the file as given; `nami try nixpkgs:cowsay` runs cowsay's
/// own program.
fn without_nixpkgs(command: &mut Command) {
    let strip = |names: &mut Vec<String>| names.iter_mut().for_each(|n| *n = index::strip_nixpkgs(n).to_string());
    match command {
        Command::Remove { packages, .. } | Command::Info { packages, .. } | Command::Versions { packages, .. } => strip(packages),
        Command::Try { package, command, .. } => {
            if let Some(p) = package {
                *p = index::strip_nixpkgs(p).to_string();
            } else if let Some(first) = command.first().filter(|c| index::strip_nixpkgs(c) != c.as_str()) {
                let name = index::strip_nixpkgs(first).to_string();
                *package = Some(name.clone());
                command[0] = name;
            }
        }
        _ => {}
    }
}

fn says_user(command: &Command) -> bool {
    matches!(command, Command::Apply { user: true, .. } | Command::Config { user: true, .. } | Command::Diff { user: true, .. } | Command::Install { user: true, .. } | Command::Remove { user: true, .. }
        | Command::Upgrade { mine: true, .. } | Command::Generations { mine: true, .. } | Command::Rollback { mine: true, .. } | Command::Gc { mine: true, .. })
}
#[cfg(test)]
mod tests {
    #[test]
    fn what_upgrades_the_computer_is_an_agents_only_with_system() {
        std::thread::Builder::new().stack_size(64 << 20).spawn(what_upgrades_the_computer).unwrap().join().unwrap();
    }

    fn what_upgrades_the_computer() {
        let is = |line: &str, root: bool| match Cli::try_parse_from(line.split(' ')) {
            Ok(c) => upgrades_system(&c.command, root),
            Err(e) => panic!("{line}: {e}"),
        };
        for line in ["nami upgrade --system", "nami apply --system --upgrade", "nami os-update", "nami os-go-live", "nami system-use --from /x --upgrade"] {
            assert!(is(line, false) && is(line, true), "{line}");
        }
        // The computer's as root, the person's own without.
        for line in ["nami upgrade", "nami apply --upgrade"] {
            assert!(is(line, true) && !is(line, false), "{line}");
        }
        for line in ["nami upgrade --system --dry-run", "nami upgrade --dry-run", "nami upgrade --flathub", "nami apply --system --upgrade --plan", "nami apply --system --upgrade --dry-run", "nami apply --system --upgrade --try", "nami os-update --set-up", "nami apply --system", "nami update --refresh"] {
            assert!(!is(line, false) && !is(line, true), "{line}");
        }
    }

    #[test]
    fn network_errors_are_for_later() {
        assert!(crate::errors::offline("fetching https://x/menu: Dns Failed: resolve dns name 'x:443'"));
        assert!(crate::errors::offline("cloning http://10.0.2.2/cfg.git: fatal: unable to access: Failed to connect to 10.0.2.2 port 80"));
        assert!(!crate::errors::offline("user.nami:3: unknown key `pakages` (did you mean `packages`?)"));
    }

    use super::*;
    use std::path::PathBuf;
    use clap::Parser;
    use crate::cmd::files::{default_config, personal_config, system_config};
    use crate::cmd::packages::{install_split, remove_split};
    use crate::cmd::apply::check_default;
    use crate::cmd::daemon::changes_system;

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn user_says_your_own_file_and_mine_still_does() {
        // clap's command tree is deeper than a test thread's stack in a debug build.
        std::thread::Builder::new().stack_size(64 << 20).spawn(user_says_your_own_file).unwrap().join().unwrap();
    }

    fn user_says_your_own_file() {
        let says = |a: &[&str]| says_user(&Cli::try_parse_from(a).unwrap().command);
        for a in [&["nami", "apply", "--user"][..], &["nami", "undo", "--user"], &["nami", "undo", "--mine"], &["nami", "history", "--user"],
            &["nami", "upgrade", "--user"], &["nami", "diff", "--user"], &["nami", "config", "get", "packages", "--user"]] {
            assert!(says(a), "{a:?}");
        }
        assert!(!says(&["nami", "apply"]) && !says(&["nami", "undo", "--system"]) && !says(&["nami", "undo", "--computer"]));
        assert!(Cli::try_parse_from(["nami", "apply", "--user", "--system"]).is_err(), "one or the other");
        assert!(Cli::try_parse_from(["nami", "undo", "--user", "--system"]).is_err());
        // --computer is the old name; scripts and older nami-guis still pass it.
        for flag in ["--system", "--computer"] {
            for c in [&["nami", "apply", flag][..], &["nami", "undo", flag], &["nami", "history", flag], &["nami", "diff", flag], &["nami", "upgrade", flag], &["nami", "config", "path", flag]] {
                assert!(Cli::try_parse_from(c).is_ok(), "{c:?}");
            }
        }
    }

    #[test]
    fn apps_are_yours_unless_they_set_up_the_system() {
        let (everyone, mine) = install_split(strings(&["gimp", "docker", "flathub:org.gimp.GIMP", "steam", "./packages/mine", "ripgrep"]), false);
        assert_eq!(everyone, ["docker", "steam"]);
        assert_eq!(mine, ["gimp", "flathub:org.gimp.GIMP", "./packages/mine", "ripgrep"]);
        // Flathub's apps are always each person's.
        let (everyone, mine) = install_split(strings(&["gimp", "flathub:org.gimp.GIMP", "docker"]), true);
        assert_eq!(everyone, ["gimp", "docker"]);
        assert_eq!(mine, ["flathub:org.gimp.GIMP"]);
        // nami-gui always goes in system.nami.
        let (everyone, mine) = install_split(strings(&["nami-gui", "gimp"]), false);
        assert_eq!((everyone, mine), (strings(&["nami-gui"]), strings(&["gimp"])));
        // Folder sync is each person's: their own Syncthing.
        let (everyone, mine) = install_split(strings(&["sync"]), false);
        assert_eq!((everyone, mine), (Vec::<String>::new(), strings(&["sync"])));
    }

    #[test]
    fn removing_takes_an_app_from_where_it_is() {
        let mine = "packages:\n  - gimp\n  - firefox: \"150\"\n  - flathub:org.gimp.GIMP\n";
        let (everyone, yours) = remove_split(strings(&["gimp", "firefox", "vlc", "flathub:org.gimp.GIMP"]), mine, std::path::Path::new("/home/x"));
        assert_eq!(yours, ["gimp", "firefox", "flathub:org.gimp.GIMP"]);
        assert_eq!(everyone, ["vlc"]);
    }

    #[test]
    fn check_without_a_file_takes_the_nearest_project() {
        let dir = std::env::temp_dir().join(format!("nami-check-default-{}", std::process::id()));
        let deep = dir.join("app/src/bin");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(check_default(&deep), None);
        std::fs::write(dir.join("app/project.nami"), "packages:\n  - ripgrep\n").unwrap();
        assert_eq!(check_default(&dir.join("app")), Some(PathBuf::from("project.nami")));
        assert_eq!(check_default(&deep), Some(PathBuf::from("../../project.nami")));
        // A computer's or a person's file is no project's.
        std::fs::remove_file(dir.join("app/project.nami")).unwrap();
        std::fs::write(dir.join("app/user.nami"), "packages:\n  - ripgrep\n").unwrap();
        assert_eq!(check_default(&deep), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn install_for_everyone_is_a_flag() {
        // clap's unoptimised build of every command needs more stack than a test thread has.
        let parse = |a: &[&str]| {
            let a = strings(a);
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn(move || match Cli::try_parse_from(a).unwrap().command {
                    Command::Install { packages, system, .. } | Command::Remove { packages, system, .. } => (packages, system),
                    _ => unreachable!(),
                })
                .unwrap()
                .join()
                .unwrap()
        };
        assert_eq!(parse(&["nami", "install", "gimp"]), (strings(&["gimp"]), false));
        assert_eq!(parse(&["nami", "install", "--for-everyone", "gimp", "vlc"]), (strings(&["gimp", "vlc"]), true));
        assert_eq!(parse(&["nami", "install", "gimp", "--everyone"]), (strings(&["gimp"]), true));
        assert_eq!(parse(&["nami", "remove", "--system", "gimp"]), (strings(&["gimp"]), true));
        assert!(changes_system(&Command::Install { packages: strings(&["gimp"]), system: true, user: false, json: false, yes: false, why: None }));
        assert!(!changes_system(&Command::Install { packages: strings(&["gimp"]), system: false, user: false, json: false, yes: false, why: None }));
        assert!(!changes_system(&Command::Install { packages: strings(&["flathub:a.b"]), system: true, user: false, json: false, yes: false, why: None }));
        assert!(!changes_system(&Command::Remove { packages: strings(&["gimp"]), system: false, user: false, json: false, why: None }));
        // Sudo decides: plain apply and undo are yours; --system or the system's file goes to the daemon.
        let apply = |file: Option<&str>, system: bool| Command::Apply { file: file.map(std::path::PathBuf::from), for_kind: None, for_host: None, locked: false, upgrade: false, dry_run: false, plan: false, plan_hash: None, try_plan: false, tried: false, password_stdin: false, json: false, system, user: false, keep: false, why: None, prepared_by: None };
        assert!(!changes_system(&apply(None, false)));
        assert!(changes_system(&apply(None, true)));
        assert!(!changes_system(&apply(Some("/home/ada/user.nami"), false)));
        assert!(changes_system(&apply(Some(&system_config().display().to_string()), false)));
        assert!(!changes_system(&Command::Rollback { generation: None, json: false, system: false, mine: false }));
        assert!(!changes_system(&Command::Rollback { generation: Some(3), json: false, system: false, mine: true }));
        assert!(changes_system(&Command::Rollback { generation: None, json: false, system: true, mine: false }));
        assert_eq!(daemon::asks_password(&strings(&["install", "--system", "docker"])).as_deref(), Some("docker is being installed on the system, for everyone on this computer."));
    }

    #[test]
    fn apply_defaults_to_the_system_or_user_file_never_a_project() {
        // Never ./project.nami. Sudo decides: root's is the system's, anyone else's their own.
        let file = default_config();
        assert_eq!(file, if crate::profile::is_root() { system_config() } else { personal_config() }, "{}", file.display());
        assert!(file.is_absolute() || std::env::var_os("HOME").is_none());
    }
}
