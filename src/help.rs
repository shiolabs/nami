//! What nami says about itself: `nami` alone, `nami help` (the commands to start with),
//! `nami help --all` (every one), the examples under a command's `--help`, and a command
//! line nami doesn't understand. Each command's short line is the
//! first line of its doc comment in cli.rs.

use clap::builder::StyledStr;
use clap::error::{ContextKind, ContextValue, ErrorKind};

use crate::style::Paint;

pub const PROMISE: &str = "declarative Linux and macOS made easy";
pub const DOCS: &str = "https://namios.dev/docs";

/// The commands people use, by what they're doing, most used first: `nami help --all`. A
/// command in no group is hidden (`nami help --all` lists those too).
pub const GROUPS: &[(&str, &[&str])] = &[
    ("Get started", &["install", "remove", "search", "info", "versions", "list", "upgrade", "update"]),
    ("Your setup", &["apply", "check", "config", "show", "options", "secret", "home", "layers", "import", "adopt"]),
    ("Servers", &["deploy"]),
    ("Changes and backups", &["undo", "history", "diff", "why", "backup", "sync", "keep"]),
    ("Projects", &["new", "shell", "run", "try", "allow", "up", "down", "logs", "project"]),
    ("Ship your apps", &["bundle", "image", "build", "package", "push"]),
    ("Apps from other distributions", &["start", "libraries", "add-to-launcher", "package-info", "file-apps"]),
    ("namiOS", &["desktop"]),
    ("Agents", &["skill", "agents", "propose", "proposals"]),
    ("nami itself", &["status", "state", "doctor", "report", "self-update", "storage", "gc", "migrate", "completions", "self-uninstall"]),
];

/// Commands that only say what to use now: in no list.
const GONE: &[&str] = &["mcp"];

/// What `nami help` shows of them: installing apps, your computer in one file, applying it,
/// undoing it. The namiOS group too, on namiOS.
const SHORT: &[&str] = &[
    "install", "remove", "search", "info", "list", "upgrade",
    "apply", "check", "config", "show",
    "undo", "history", "diff", "backup", "sync",
    "new", "shell", "run", "try",
    "status", "doctor", "self-update",
];

/// How to see every command, the last line of `nami help`.
pub const ALL: &str = "nami help --all";

const OPTIONS: &[(&str, &str)] = &[("--color <WHEN>", "auto, always or never"), ("-h, --help", "Show help"), ("-V, --version", "Show nami's version")];

const WELCOME: &[&str] = &["install", "search", "remove", "upgrade", "apply", "undo", "shell", "doctor"];

const TOP_EXAMPLES: &[(&str, &str)] = &[
    ("Install an app", "nami install firefox"),
    ("Find one", "nami search photo"),
    ("Go back to how it was", "nami undo"),
];

pub const EXAMPLES: &[(&str, &[(&str, &str)])] = &[
    ("install", &[
        ("Install two apps for yourself", "nami install firefox gimp"),
        ("For the system: everyone on this computer (administrators)", "nami install --system docker"),
        ("An app from Flathub, or a download", "nami install flathub:org.gimp.GIMP ./app.deb"),
    ]),
    ("remove", &[
        ("Remove an app", "nami remove gimp"),
        ("The same, as other package managers say it", "nami uninstall gimp"),
    ]),
    ("search", &[
        ("Find apps for photos", "nami search photo"),
        ("Tools and libraries too", "nami search --all ripgrep"),
        ("The most used games", "nami search --category games"),
    ]),
    ("info", &[
        ("What firefox is, and whether you have it", "nami info firefox"),
        ("All of its description, and its screenshots", "nami info firefox --all"),
    ]),
    ("versions", &[
        ("Every version of firefox, newest first", "nami versions firefox"),
        ("Every release, not only each version's newest", "nami versions python3 --all"),
        ("Is there a firefox 150?", "nami search firefox@150"),
        ("Install it", "nami install firefox@150"),
    ]),
    ("upgrade", &[
        ("See what would be updated", "nami upgrade --dry-run"),
        ("Update everything", "nami upgrade"),
    ]),
    ("apply", &[
        ("Apply your nami file", "nami apply"),
        ("See what would change first", "nami apply --dry-run"),
        ("Set this computer up from your config repo", "nami apply github:ada/nami-config"),
    ]),
    ("check", &[("Check a file before applying it", "nami check ./user.nami")]),
    ("config", &[
        ("Set a value", "nami config set env.EDITOR nvim"),
        ("Add to a list", "nami config add packages tree"),
    ]),
    ("deploy", &[
        ("What would change on every server", "nami deploy --plan"),
        ("Two servers", "nami deploy web1 web2"),
        ("Every server whose files list the set shared/web.nami", "nami deploy web"),
        ("Each server's commit, and what was changed since", "nami deploy status"),
    ]),
    ("undo", &[
        ("Undo the last change", "nami undo"),
        ("Go back to change 12", "nami undo 12"),
    ]),
    ("history", &[("Every change, newest last", "nami history")]),
    ("diff", &[("What changed since change 12", "nami diff 12")]),
    ("why", &[
        ("Which line installs ripgrep, and which change added it", "nami why ripgrep"),
        ("Where a dotfile comes from", "nami why ~/.gitconfig"),
    ]),
    ("adopt", &[
        ("Bring in what apt, pip, npm and cargo installed", "nami adopt"),
        ("Only one of them", "nami adopt htop"),
    ]),
    ("state", &[
        ("This computer in a few lines", "nami state"),
        ("All of it, for a script or an agent", "nami state --json"),
    ]),
    ("new", &[
        ("List the examples", "nami new"),
        ("A Node project in ./shop", "nami new shop --from node"),
    ]),
    ("shell", &[
        ("A shell with this project's tools", "nami shell"),
        ("Another project's, from GitHub", "nami shell github:ada/site"),
    ]),
    ("run", &[
        ("Run the project's test task", "nami run test"),
        ("Run any command with the project's tools", "nami run -- npm test"),
    ]),
    ("try", &[("Run cowsay without installing it", "nami try cowsay hi")]),
    ("allow", &[
        ("Let the cd hook load the project here", "nami allow"),
        ("Take the permission back", "nami allow --remove"),
    ]),
    ("up", &[
        ("Start every service, in the foreground", "nami up"),
        ("Start postgres in the background", "nami up -d postgres"),
    ]),
    ("bundle", &[
        ("This folder's project as one file", "nami bundle ."),
        ("A package from the catalog", "nami bundle jq"),
        ("Then test it on seven distributions", "nami bundle . --test"),
    ]),
    ("image", &[
        ("This project as shop.tar, an OCI archive", "nami image"),
        ("Into the local Docker or Podman", "nami image --tag shop:1.2 --load"),
        ("To a registry, for x86 and ARM", "nami image --push ghcr.io/ada/shop:1.2 --arch x86,arm"),
        ("List what it would have in it", "nami image --dry-run"),
    ]),
    ("sync", &[
        ("Turn it on for this computer", "nami sync on"),
        ("See what's synced", "nami sync status"),
    ]),
    ("backup", &[
        ("Back up now", "nami backup now"),
        ("List the backups", "nami backup list"),
    ]),
    ("doctor", &[("Check this computer", "nami doctor")]),
    ("storage", &[
        ("How full the disk is, and what nami takes", "nami storage"),
        ("The same, for a script", "nami storage --json"),
    ]),
    ("gc", &[
        ("See what would be freed", "nami gc --dry-run"),
        ("Keep the last month of changes", "nami gc --older-than 30d"),
    ]),
    ("migrate", &[
        ("Rename your file and the project's here to .nami", "nami migrate"),
        ("Every nami file in a config repo", "nami migrate ~/my-config"),
    ]),
    ("skill", &[
        ("Give Claude Code nami's skill", "nami skill install"),
        ("Into another agent's skills folder", "nami skill install --dir ~/.agents/skills"),
        ("Print it, for any agent", "nami skill show"),
    ]),
    ("self-update", &[("Is there a newer nami?", "nami self-update --check")]),
    ("self-uninstall", &[("Uninstall nami itself from this computer", "sudo nami self-uninstall")]),
];

fn groups() -> Vec<(&'static str, Vec<&'static str>)> {
    GROUPS
        .iter()
        .map(|(title, names)| {
            let os = crate::nami_os::plugin().filter(|_| *title == "namiOS").map_or(&[][..], |os| os.help_group());
            (*title, os.iter().chain(names.iter()).copied().collect())
        })
        .collect()
}

fn all_examples() -> impl Iterator<Item = &'static (&'static str, &'static [(&'static str, &'static str)])> {
    EXAMPLES.iter().chain(crate::nami_os::plugin().map_or(&[][..], |os| os.examples()))
}

fn grouped(cmd: &clap::Command) -> Vec<(&'static str, Vec<(String, String)>)> {
    groups()
        .into_iter()
        .map(|(title, names)| (title, names.iter().map(|n| (n.to_string(), about(cmd, n))).collect()))
        .collect()
}

/// `nami help`'s: SHORT's of each group, and namiOS's group whole on namiOS.
fn short(cmd: &clap::Command, on_namios: bool) -> Vec<(&'static str, Vec<(String, String)>)> {
    grouped(cmd)
        .into_iter()
        .map(|(title, list)| {
            let whole = title == "namiOS" && on_namios;
            (title, list.into_iter().filter(|(n, _)| whole || SHORT.contains(&n.as_str())).collect::<Vec<_>>())
        })
        .filter(|(_, list)| !list.is_empty())
        .collect()
}

fn others(cmd: &clap::Command) -> Vec<(String, String)> {
    let listed: Vec<&str> = groups().into_iter().flat_map(|(_, n)| n).collect();
    cmd.get_subcommands()
        .filter(|s| s.get_name() != "help" && !listed.contains(&s.get_name()) && !GONE.contains(&s.get_name()))
        .map(|s| (s.get_name().to_string(), about(cmd, s.get_name())))
        .collect()
}

fn about(cmd: &clap::Command, name: &str) -> String {
    cmd.find_subcommand(name)
        .and_then(|s| s.get_about())
        .map(|a| a.to_string().lines().next().unwrap_or_default().trim().to_string())
        .unwrap_or_default()
}

fn header(p: Paint) -> String {
    format!("{} {} {PROMISE}  {}\n", p.bold("nami"), p.dim("–"), p.dim(env!("CARGO_PKG_VERSION")))
}

fn rows(p: Paint, rows: &[(String, String)], width: usize) -> String {
    rows.iter().map(|(n, a)| format!("  {}{}  {a}\n", p.accent(n), " ".repeat(width - n.len()))).collect()
}

fn example(p: Paint, line: &str) -> String {
    let mut words = line.splitn(3, ' ');
    let (nami, cmd, rest) = (words.next().unwrap_or_default(), words.next().unwrap_or_default(), words.next());
    let typed = p.accent(&format!("{nami} {cmd}").trim().to_string());
    format!("  {} {typed}{}\n", p.dim("$"), rest.map(|r| format!(" {r}")).unwrap_or_default())
}

/// `nami help`: the commands to start with, ending with how to see them all; `all`: every
/// command, as `nami help --all`.
pub fn top(p: Paint, cmd: &clap::Command, all: bool) -> String {
    top_on(p, cmd, all, crate::nami_os::here())
}

fn top_on(p: Paint, cmd: &clap::Command, all: bool, on_namios: bool) -> String {
    let groups = if all { grouped(cmd) } else { short(cmd, on_namios) };
    // One column for the commands and the options alike.
    let width = groups.iter().flat_map(|(_, r)| r.iter().map(|(n, _)| n.len())).chain(OPTIONS.iter().map(|(n, _)| n.len())).max().unwrap_or(0);
    let mut out = header(p);
    out += &format!("\n{} {} {}\n", p.bold("Usage:"), p.accent("nami"), "<COMMAND> [OPTIONS]");
    for (title, list) in &groups {
        out += &format!("\n{}\n", p.bold(title));
        out += &rows(p, list, width);
    }
    if all {
        // Their own column: their names are longer.
        let list = others(cmd);
        out += &format!("\n{}\n", p.bold("Other commands (nami runs these itself)"));
        out += &rows(p, &list, list.iter().map(|(n, _)| n.len()).max().unwrap_or(0));
    }
    out += &format!("\n{}\n", p.bold("Options"));
    let opts: Vec<(String, String)> = OPTIONS.iter().map(|(n, a)| (n.to_string(), a.to_string())).collect();
    out += &rows(p, &opts, width);
    out += &format!("\n{}\n", p.bold("Examples"));
    for (_, line) in TOP_EXAMPLES {
        out += &example(p, line);
    }
    out += &format!("\n{}\n", p.bold("Learn more"));
    out += &format!("  {} shows a command's details and examples\n", p.accent("nami <command> --help"));
    out += &format!("  {}\n", p.underline(DOCS));
    if !all {
        out += &format!("\nMore commands: {}\n", p.accent(ALL));
    }
    out
}

pub fn welcome(p: Paint, cmd: &clap::Command, first_time: bool) -> String {
    let list: Vec<(String, String)> = WELCOME.iter().map(|n| (n.to_string(), about(cmd, n))).collect();
    let width = list.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
    let mut out = header(p);
    out += &format!("\n{}\n", p.bold("Common commands"));
    out += &rows(p, &list, width);
    if first_time {
        out += &format!("\n{} {}\n", p.bold("Get started:"), p.accent("nami install firefox"));
    }
    out += &format!("\nSee more commands with {}, or read {}\n", p.accent("nami help"), p.underline(DOCS));
    out
}

pub fn examples(p: Paint, name: &str) -> Option<String> {
    let (_, list) = all_examples().find(|(n, _)| *n == name)?;
    let mut out = format!("{}\n", p.bold("Examples:"));
    for (i, (what, line)) in list.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out += &format!("  {}\n", p.dim(&format!("# {what}")));
        out += &example(p, line);
    }
    Some(out.trim_end().to_string())
}

/// nami's command line, ready to parse: our own top-level help, each common command's
/// examples under its own. Colours are written in; clap leaves them out where colour is off.
pub fn command(choice: crate::style::Choice) -> clap::Command {
    let mut cmd = crate::cli::command();
    let colour = Paint(true);
    let help = top(colour, &cmd, false);
    for (name, _) in all_examples() {
        let text = examples(colour, name).unwrap_or_default();
        cmd = cmd.mut_subcommand(name, |s| s.after_help(StyledStr::from(text)));
    }
    cmd.override_help(StyledStr::from(help)).color(match choice {
        crate::style::Choice::Always => clap::ColorChoice::Always,
        crate::style::Choice::Never => clap::ColorChoice::Never,
        crate::style::Choice::Auto => clap::ColorChoice::Auto,
    })
}

/// `--color WHEN` before nami's own parsing, which needs it.
pub fn color_arg(args: &[String]) -> crate::style::Choice {
    use crate::style::Choice;
    let mut it = args.iter().skip(1).take_while(|a| *a != "--");
    let mut choice = Choice::Auto;
    while let Some(a) = it.next() {
        let v = match a.strip_prefix("--color") {
            Some("") => it.next().map(String::as_str),
            Some(v) => v.strip_prefix('='),
            None => None,
        };
        choice = match v {
            Some("always") => Choice::Always,
            Some("never") => Choice::Never,
            Some("auto") => Choice::Auto,
            _ => choice,
        };
    }
    choice
}

/// What nami says itself instead of clap: `nami` alone, or `nami help`, `--all` (or `all`)
/// or `--json`.
pub enum Screen {
    Welcome,
    Help { all: bool },
    Json,
}

pub fn screen(args: &[String]) -> Option<Screen> {
    let mut rest = Vec::new();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--color" => {
                it.next();
            }
            a if a.starts_with("--color=") => {}
            a => rest.push(a),
        }
    }
    match rest.as_slice() {
        [] => Some(Screen::Welcome),
        ["help" | "--help" | "-h"] => Some(Screen::Help { all: false }),
        ["help" | "--help" | "-h", "--all" | "-a"] | ["--all" | "-a", "--help" | "-h"] | ["help", "all"] => Some(Screen::Help { all: true }),
        ["help", "--json"] => Some(Screen::Json),
        _ => None,
    }
}

/// All of the groups as JSON, as `nami help --all` has them, for the docs (packaging/docs-data.py).
pub fn json(cmd: &clap::Command) -> serde_json::Value {
    grouped(cmd)
        .into_iter()
        .map(|(g, list)| serde_json::json!({ "group": g, "commands": list.into_iter().map(|(n, a)| serde_json::json!({ "name": n, "about": a })).collect::<Vec<_>>() }))
        .collect()
}

/// A command line clap didn't take, said as nami says its errors; `None`: clap's own words.
pub fn error(p: Paint, e: &clap::Error) -> Option<String> {
    let get = |k: ContextKind| match e.get(k) {
        Some(ContextValue::String(s)) => Some(s.clone()),
        Some(ContextValue::Strings(v)) => v.last().cloned(),  // clap lists suggestions best last.
        Some(ContextValue::StyledStr(s)) => Some(s.to_string()),
        Some(ContextValue::StyledStrs(v)) => v.first().map(|s| s.to_string()),
        _ => None,
    };
    let usage = get(ContextKind::Usage).map(|u| u.trim().trim_start_matches("Usage:").trim().to_string());
    // `nami install` of `Usage: nami install [OPTIONS] ...`.
    let path = usage.as_deref().map(|u| u.split(' ').take_while(|w| !w.starts_with(['[', '<', '-'])).collect::<Vec<_>>().join(" ")).unwrap_or_else(|| "nami".into());
    let quoted = |s: &str| p.bold(&format!("'{s}'"));
    let (line, hint) = match e.kind() {
        ErrorKind::InvalidSubcommand => {
            let bad = get(ContextKind::InvalidSubcommand)?;
            let mut line = format!("{} isn't a {} command.", quoted(&bad), if path == "nami" { "nami".to_string() } else { format!("'{path}'") });
            if let Some(s) = get(ContextKind::SuggestedSubcommand) {
                line += &format!(" Did you mean {}?", quoted(&s));
            }
            let all = if path == "nami" { ALL.to_string() } else { format!("{path} --help") };
            (line, format!("{} lists them all", p.accent(&all)))
        }
        ErrorKind::UnknownArgument => {
            let bad = get(ContextKind::InvalidArg)?;
            let mut line = format!("{} doesn't take {}.", p.accent(&path), quoted(&bad));
            if let Some(s) = get(ContextKind::SuggestedArg) {
                line += &format!(" Did you mean {}?", quoted(&s));
            }
            (line, format!("{} lists what it takes", p.accent(&format!("{path} --help"))))
        }
        ErrorKind::MissingRequiredArgument => {
            let missing = match e.get(ContextKind::InvalidArg) {
                Some(ContextValue::Strings(v)) => v.clone(),
                _ => return None,
            };
            let line = format!("{} needs {}.", p.accent(&path), missing.iter().map(|m| p.bold(m)).collect::<Vec<_>>().join(" and "));
            (line, format!("{} says more", p.accent(&format!("{path} --help"))))
        }
        _ => return None,
    };
    let mut out = format!("{}: {line}\n", p.error("error"));
    if let Some(u) = usage.filter(|_| e.kind() == ErrorKind::MissingRequiredArgument) {
        out += &format!("\n  {} {u}\n\n", p.bold("Usage:"));
    }
    out += &format!("{}: {hint}\n", p.note("hint"));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// clap's unoptimised build of all of nami's commands needs a big stack.
    fn big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new().stack_size(32 << 20).spawn(f).unwrap().join().unwrap()
    }

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn plain(s: &str) -> String {
        let mut out = String::new();
        let mut esc = false;
        for c in s.chars() {
            match (esc, c) {
                (false, '\x1b') => esc = true,
                (true, 'm') => esc = false,
                (true, _) => {}
                _ => out.push(c),
            }
        }
        out
    }

    #[test]
    fn every_command_is_in_one_group_or_hidden() {
        big_stack(|| {
            let cmd = crate::cli::command();
            let listed: Vec<&str> = groups().into_iter().flat_map(|(_, n)| n).collect();
            for n in &listed {
                assert_eq!(listed.iter().filter(|m| *m == n).count(), 1, "{n} is in two groups");
                let s = cmd.find_subcommand(n).unwrap_or_else(|| panic!("no command {n}"));
                assert!(!s.is_hide_set(), "{n} is hidden but listed");
            }
            for s in cmd.get_subcommands() {
                let n = s.get_name();
                assert!(n == "help" || s.is_hide_set() || listed.contains(&n), "{n}: in no group, and not hidden");
            }
            for (n, _) in all_examples() {
                assert!(cmd.find_subcommand(n).is_some(), "examples for no command {n}");
            }
            for n in SHORT {
                assert!(listed.contains(n), "{n} is in `nami help` but in no group");
            }
            assert!(SHORT.len() <= 22, "`nami help` is for starting out: {} commands", SHORT.len());
        })
    }

    #[test]
    fn the_help_is_short_lines() {
        big_stack(|| {
            let cmd = crate::cli::command();
            for all in [false, true] {
                for namios in [false, true] {
                    let text = top_on(Paint(true), &cmd, all, namios);
                    assert_eq!(plain(&text), top_on(Paint(false), &cmd, all, namios), "colour changes only the colour");
                    assert!(!top_on(Paint(false), &cmd, all, namios).contains('\x1b'));
                    for l in plain(&text).lines() {
                        assert!(l.chars().count() <= 70, "{} columns: {l}", l.chars().count());
                    }
                }
            }
            let text = top_on(Paint(false), &cmd, false, false);
            assert!(text.contains("  install  ") && text.contains("Install apps\n"), "{text}");
            assert!(!text.contains("daemon") && !text.contains("attach-bundle-runtime") && !text.contains("os-update"));
            // The rest is one step away, said last.
            assert_eq!(text.lines().last(), Some("More commands: nami help --all"), "{text}");
            for gone in ["  bundle  ", "  mcp  ", "  start  ", "  versions  ", "  gc  ", "\nShip your apps\n", "\nAgents\n", "\nnamiOS\n", "  desktop  "] {
                assert!(!text.contains(gone), "{gone:?} in `nami help`: {text}");
            }
            // On namiOS, its group too.
            let text = top_on(Paint(false), &cmd, false, true);
            assert!(text.contains("\nnamiOS\n") && text.contains("  desktop  ") && !text.contains("  bundle  "), "{text}");
            // `nami help --all`: every group, and the commands nami runs itself.
            let text = top_on(Paint(false), &cmd, true, false);
            for (title, names) in groups() {
                assert!(text.contains(&format!("\n{title}\n")), "{title} not in `nami help --all`");
                for n in names {
                    assert!(text.contains(&format!("  {n}  ")), "{n} not in `nami help --all`");
                }
            }
            assert!(text.contains("attach-bundle-runtime") && !text.contains("More commands"));
            for l in plain(&welcome(Paint(true), &cmd, true)).lines() {
                assert!(l.chars().count() <= 70, "{l}");
            }
            // Every command a short line of its own, in sentence case, no full stop.
            for s in cmd.get_subcommands().filter(|s| s.get_name() != "help") {
                let a = about(&cmd, s.get_name());
                assert!(!a.is_empty() && a.len() <= 50 && !a.ends_with('.') && a.starts_with(|c: char| c.is_uppercase()), "{}: {a:?}", s.get_name());
            }
        })
    }

    #[test]
    fn hidden_commands_still_parse() {
        big_stack(|| {
            for a in [&["nami", "daemon"][..], &["nami", "os-update"], &["nami", "hook-env"], &["nami", "attach-bundle-runtime", "a", "b"], &["nami", "history"], &["nami", "generations"], &["nami", "rollback"]] {
                command(crate::style::Choice::Never).try_get_matches_from(strings(a)).unwrap_or_else(|e| panic!("{a:?}: {e}"));
            }
        })
    }

    #[test]
    fn mistakes_are_said_plainly() {
        big_stack(|| {
            let parse = |a: &[&str]| command(crate::style::Choice::Never).try_get_matches_from(strings(a)).err().unwrap();
            let said = error(Paint(false), &parse(&["nami", "instal", "firefox"])).unwrap();
            assert_eq!(said, "error: 'instal' isn't a nami command. Did you mean 'install'?\nhint: nami help --all lists them all\n");
            let said = error(Paint(false), &parse(&["nami", "install", "--sytem"])).unwrap();
            assert!(said.starts_with("error: nami install doesn't take '--sytem'. Did you mean '--system'?\n"), "{said}");
            assert!(said.ends_with("hint: nami install --help lists what it takes\n"), "{said}");
            let said = error(Paint(false), &parse(&["nami", "keygen"])).unwrap();
            assert!(said.starts_with("error: nami keygen needs <NAME>.\n"), "{said}");
            let said = error(Paint(false), &parse(&["nami", "config", "sett"])).unwrap();
            assert!(said.starts_with("error: 'sett' isn't a 'nami config' command. Did you mean 'set'?\n"), "{said}");
        })
    }

    #[test]
    fn screens_and_colour_from_the_arguments() {
        use crate::style::Choice;
        assert!(matches!(screen(&strings(&["nami"])), Some(Screen::Welcome)));
        assert!(matches!(screen(&strings(&["nami", "--color", "always"])), Some(Screen::Welcome)));
        assert!(matches!(screen(&strings(&["nami", "--help"])), Some(Screen::Help { all: false })));
        assert!(matches!(screen(&strings(&["nami", "help", "--all"])), Some(Screen::Help { all: true })));
        assert!(matches!(screen(&strings(&["nami", "help", "all"])), Some(Screen::Help { all: true })));
        assert!(matches!(screen(&strings(&["nami", "--help", "--all"])), Some(Screen::Help { all: true })));
        assert!(matches!(screen(&strings(&["nami", "help", "--json"])), Some(Screen::Json)));
        assert!(screen(&strings(&["nami", "help", "install"])).is_none());
        assert!(screen(&strings(&["nami", "install", "--help"])).is_none());
        assert_eq!(color_arg(&strings(&["nami", "--color", "never", "list"])), Choice::Never);
        assert_eq!(color_arg(&strings(&["nami", "list", "--color=always"])), Choice::Always);
        assert_eq!(color_arg(&strings(&["nami", "run", "--", "ls", "--color=always"])), Choice::Auto);
    }
}
