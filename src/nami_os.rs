//! Where namiOS plugs into nami: the one place the rest of nami asks about it.
//!
//! namiOS's part of nami is in namios/, built in when the folder is there (build.rs:
//! `cfg(namios)`). Whether this computer is namiOS is `here()`, from its disk; doing namiOS's
//! work is `plugin()`'s.

use std::path::Path;

use anyhow::Result;

use crate::config::Config;
use crate::profile::Profiles;
use crate::query::Step;
use crate::store::Store;

/// From its disk, whichever nami asks.
pub fn here() -> bool {
    Path::new("/run/booted-system/activate").exists() && has_systems(Path::new("/"))
}

pub fn has_systems(root: &Path) -> bool {
    crate::migrate::var_dir(root).join("os").is_dir()
}

#[cfg(namios)]
pub fn plugin() -> Option<&'static dyn NamiOs> {
    Some(&crate::namios::NAMI_OS)
}

/// Built without it, as the public repo's nami is.
#[cfg(not(namios))]
pub fn plugin() -> Option<&'static dyn NamiOs> {
    None
}

pub const BUILT_WITHOUT: &str = "This nami was built without namiOS support, so it can't change this computer. Use /nami/bin/nami instead.";

pub fn require() -> Result<&'static dyn NamiOs> {
    plugin().ok_or_else(|| anyhow::anyhow!("{BUILT_WITHOUT}"))
}

/// On namiOS, a nami built without namiOS's part changes nothing as root: only that part knows
/// what the systems use and how they update.
pub fn refuse_without() -> Result<()> {
    refuses(plugin().is_some(), crate::profile::is_root(), here())
}

fn refuses(built_in: bool, root: bool, on_namios: bool) -> Result<()> {
    anyhow::ensure!(built_in || !root || !on_namios, "{BUILT_WITHOUT}");
    Ok(())
}

const COMMANDS: &[&str] = &["usb", "iso", "install-to"];

/// What a nami built without namiOS's part says to one of namiOS's commands, instead of not
/// knowing it.
pub fn without(args: &[String]) -> Option<String> {
    without_in(args, plugin().is_some())
}

fn without_in(args: &[String], built_in: bool) -> Option<String> {
    if built_in {
        return None;
    }
    let mut words = args.iter().skip(1);
    let name = loop {
        match words.next()?.as_str() {
            "--color" => {
                words.next();
            }
            w if w.starts_with('-') => {}
            w => break w,
        }
    };
    COMMANDS.contains(&name).then(|| format!("`nami {name}` needs namiOS support, and this nami was built without it. The nami from namios.dev/install includes it."))
}

pub fn system_file_changed(before: &str, after: &str) {
    if let Some(os) = plugin() {
        os.system_file_changed(before, after);
    }
}

/// What namiOS does that the rest of nami asks for. Each is called once for a command.
pub trait NamiOs: Sync {
    // The command line.

    fn commands(&self, cmd: clap::Command) -> clap::Command;
    fn owns(&self, name: &str) -> bool;
    /// Called where main.rs's `run()` runs nami's own commands: after the computer's places are
    /// nami's, before the daemon and the store's lock.
    fn run(&self, root: &Path, m: &clap::ArgMatches) -> Result<()>;
    fn help_group(&self) -> &'static [&'static str];
    fn examples(&self) -> &'static [(&'static str, &'static [(&'static str, &'static str)])];
    /// Whether the daemon runs `args` as root for `uid`, who needn't be an admin (the login
    /// screen, setting up the first person). None: not namiOS's to say.
    fn daemon_allows(&self, args: &[String], uid: u32, name: &str) -> Option<Result<()>>;

    // The computer.

    fn switch(&self, store: &Store, file: &Path, config: &Config, dry_run: bool) -> Result<()>;
    /// After nami itself updates: a new system for the next start, if anything changed.
    fn daily_update(&self, store: &Store) -> Result<()>;
    /// What namiOS follows at once, such as the time zone.
    fn system_file_changed(&self, before: &str, after: &str);
    fn started_from_stick(&self) -> bool;

    // Its systems are the computer's history.

    fn history(&self, root: &Path) -> Result<Vec<Step>>;
    fn diff(&self, from: Option<u64>, to: Option<u64>, raw: bool, json: bool) -> Result<()>;
    /// The apps of that system again, through system.nami.yaml.
    fn undo(&self, store: &Store, profiles: &Profiles, generation: Option<u64>) -> Result<()>;
    fn current_system(&self, root: &Path) -> Option<(String, Vec<String>)>;
    fn roots(&self, root: &Path, except: &[u64]) -> Vec<String>;
    /// Never the running one, the one before it, or what starts next.
    fn pick(&self, root: &Path, policy: &crate::profile::Prune) -> Vec<u64>;
    fn remove(&self, root: &Path, systems: &[u64]) -> Vec<u64>;
    /// `low`: the disk is nearly full.
    fn clean_up(&self, root: &Path, policy: &crate::cleanup::Policy, now: u64, low: bool) -> Vec<u64>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On namiOS, a nami without namiOS's part refuses to run as root.
    #[test]
    fn without_namios_nothing_changes_namios() {
        assert_eq!(refuses(false, true, true).unwrap_err().to_string(), BUILT_WITHOUT);
        assert!(refuses(true, true, true).is_ok());
        assert!(refuses(false, false, true).is_ok());
        assert!(refuses(false, true, false).is_ok());
        assert!(BUILT_WITHOUT.contains("/nami/bin/nami"));
    }

    #[test]
    fn namios_commands_without_namios_are_said() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let said = without_in(&args(&["nami", "usb", "--list"]), false).unwrap();
        assert_eq!(said, "`nami usb` needs namiOS support, and this nami was built without it. The nami from namios.dev/install includes it.");
        assert!(without_in(&args(&["nami", "--color", "never", "install-to", "--list"]), false).unwrap().starts_with("`nami install-to`"));
        assert!(without_in(&args(&["nami", "--json", "iso"]), false).is_some());
        assert!(without_in(&args(&["nami", "usb"]), true).is_none());
        assert!(without_in(&args(&["nami", "install", "usb"]), false).is_none());
        assert!(without_in(&args(&["nami"]), false).is_none());
        // `nami try` is nami's own, not namiOS's.
        assert!(without_in(&args(&["nami", "try", "cowsay"]), false).is_none());
    }
}
