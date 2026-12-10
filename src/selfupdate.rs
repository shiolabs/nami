//! `nami self-update`: new versions of nami from the server the catalog comes
//! from. A release is trusted the way a catalog is, but by release keys alone
//! (`catalog::ReleaseKeys`: never nami's catalog keys): its SHA256SUMS is
//! signed with a key this machine trusts, and the tarball must match its line.
//! Then the release's own setup.sh installs it, as the installer would; on a
//! computer nami made, the new nami simply replaces the old one.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Serialize;

use crate::catalog;
use crate::store::Store;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Serialize)]
pub struct Check {
    pub current: String,
    pub latest: String,
    pub newer: bool,
    pub from: String,
    pub notes: Option<String>,
    pub size: Option<u64>,
}

pub const NOTES: Option<&str> = include!(concat!(env!("OUT_DIR"), "/notes.rs"));

pub const NOTES_FILE: &str = "notes.md";

pub(crate) fn base(store: &Store) -> Result<String> {
    let source = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-source")).context("no catalog source recorded; run the installer, or `nami update --from <url>` first")?;
    let source = source.trim();
    ensure!(source.starts_with("https://") || source.starts_with("http://"), "the catalog comes from {source}, not a server, so there is no nami site to ask (for new versions of nami, or to send a report to)");
    let base = source.rsplit_once("/menu/").map(|(b, _)| b).ok_or_else(|| anyhow!("{source} isn't a <server>/menu/<channel> address"))?;
    Ok(base.to_string())
}

fn get(store: &Store, url: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    match store.http().get(url).call() {
        Ok(r) => r.into_reader().read_to_end(&mut data).with_context(|| format!("downloading {url}"))?,
        Err(crate::net::Error::Status(404, _)) => bail!("{url} doesn't exist"),
        Err(e) => return Err(e).with_context(|| format!("fetching {url}")),
    };
    Ok(data)
}

pub fn tarball(version: &str) -> String {
    format!("nami-{version}-{}.tar.gz", crate::index::SYSTEM)
}

fn newer(latest: &str, current: &str) -> bool {
    let parts = |v: &str| v.split(['.', '-']).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(latest) > parts(current)
}

pub fn check(store: &Store) -> Result<Check> {
    let from = base(store)?;
    let latest = String::from_utf8(get(store, &crate::site::counted(store, &format!("{from}/releases/latest")))?)?.trim().to_string();
    ensure!(!latest.is_empty() && latest.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'), "{from}/releases/latest doesn't name a version");
    let newer = newer(&latest, CURRENT);
    // A release before 0.18.6 has no notes, and a server that won't say a size
    // needn't stop the check.
    let (notes, size) = if newer {
        let rel = format!("{from}/releases/{latest}");
        (release_notes(store, &rel), size_of(store, &format!("{rel}/{}", tarball(&latest))))
    } else {
        (NOTES.map(String::from).filter(|_| latest == CURRENT), None)
    };
    Ok(Check { newer, current: CURRENT.into(), latest, from, notes, size })
}

fn release_notes(store: &Store, rel: &str) -> Option<String> {
    let sums = get(store, &format!("{rel}/SHA256SUMS")).ok()?;
    let sig = get(store, &format!("{rel}/SHA256SUMS.sig")).ok()?;
    catalog::ReleaseKeys::of(store).verify(&sums, &String::from_utf8_lossy(&sig)).ok()?;
    let notes = get(store, &format!("{rel}/{NOTES_FILE}")).ok()?;
    checked_notes(&String::from_utf8_lossy(&sums), &notes)
}

fn checked_notes(sums: &str, notes: &[u8]) -> Option<String> {
    let want = sums.lines().find_map(|l| l.split_once("  ").filter(|(_, f)| *f == NOTES_FILE).map(|(h, _)| h))?;
    (catalog::sha256_hex(notes) == want).then(|| String::from_utf8_lossy(notes).trim().to_string()).filter(|n| !n.is_empty())
}

fn size_of(store: &Store, url: &str) -> Option<u64> {
    store.http().head(url).call().ok()?.header("content-length")?.parse().ok()
}

pub fn run(store: &Store) -> Result<()> {
    let c = check(store)?;
    if !c.newer {
        crate::say!("✓ nami {} is the newest version", c.current);
        return Ok(());
    }
    ensure!(crate::profile::is_root(), "nami {} is out; installing it needs root: sudo nami self-update", c.latest);
    let rel = format!("{}/releases/{}", c.from, c.latest);
    let file = tarball(&c.latest);

    let sums = get(store, &format!("{rel}/SHA256SUMS"))?;
    let sig = get(store, &format!("{rel}/SHA256SUMS.sig")).map_err(|_| anyhow!("nami {} isn't signed, so it can't be checked; install it with the installer instead", c.latest))?;
    let keys = catalog::ReleaseKeys::of(store);
    let signer = keys.verify(&sums, &String::from_utf8_lossy(&sig)).context("the release's checksums")?;
    let want = String::from_utf8_lossy(&sums)
        .lines()
        .find_map(|l| l.split_once("  ").filter(|(_, f)| *f == file).map(|(h, _)| h.to_string()))
        .ok_or_else(|| anyhow!("{file} isn't in the release's checksums"))?;
    let who = keys.signer_words(&signer);
    crate::say!("Downloading nami {} · {}", c.latest, if who == "namios.dev" { "verified".to_string() } else { format!("signed by {who}") });
    // ?via=update: the site counts it as an update, not a new install
    // (site/worker.js, /privacy); nothing else about the computer is sent.
    let tarball = get(store, &crate::site::counted(store, &format!("{rel}/{file}?via=update")))?;
    ensure!(catalog::sha256_hex(&tarball) == want, "{file} doesn't match its checksum; nothing was installed");

    let tmp = staging(store)?;
    let result = install(store, &tmp, &file, &tarball, &c);
    let _ = fs::remove_dir_all(&tmp);
    result
}

/// Where a release is unpacked and its setup.sh run: a new folder, of root's
/// alone, in nami's own. Never a name in /tmp, where anyone could have put a
/// link to a folder of theirs first and changed what root runs.
fn staging(store: &Store) -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let parent = crate::layout::cache(&store.var_dir()).join("self-update");
    match fs::DirBuilder::new().mode(0o700).create(&parent) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e).with_context(|| format!("making {}", parent.display())),
        _ => {}
    }
    let meta = parent.symlink_metadata()?;
    // SAFETY: geteuid can't fail.
    let me = unsafe { libc::geteuid() };
    ensure!(meta.is_dir() && meta.uid() == me && meta.mode() & 0o077 == 0, "{} isn't a folder of root's alone, so nami can't be updated safely; remove it and try again", parent.display());
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = parent.join(format!("{}-{nanos}", std::process::id()));
    // New, or it fails: never one that was there.
    fs::DirBuilder::new().mode(0o700).create(&dir).with_context(|| format!("making {}", dir.display()))?;
    Ok(dir)
}

/// The computer's own program, not one a PATH names.
fn program(name: &str) -> PathBuf {
    crate::daemon::system_program(name).unwrap_or_else(|| PathBuf::from(name))
}

fn install(store: &Store, tmp: &Path, file: &str, tarball: &[u8], c: &Check) -> Result<()> {
    fs::write(tmp.join(file), tarball)?;
    let ok = Command::new(program("tar")).arg("-xzf").arg(tmp.join(file)).arg("-C").arg(tmp).status().context("running tar")?.success();
    ensure!(ok, "unpacking {file} failed");
    let dir = tmp.join(format!("nami-{}", c.latest));
    // A computer nami made has nothing around nami to set up: the new nami takes its place.
    if crate::nami_os::here() {
        let bin = store.var_dir().join("bin/nami");
        let new = store.var_dir().join("bin/nami.new");
        fs::copy(dir.join("nami"), &new).context("copying the new nami")?;
        fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        fs::rename(&new, &bin).context("putting the new nami in place")?;
        crate::say!("✓ Updated nami to {} · was {}", c.latest, c.current);
        return Ok(());
    }
    let source = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-source"))?;
    crate::say!("installing nami {}", c.latest);
    let ok = Command::new(program("sh"))
        .arg("setup.sh")
        .current_dir(&dir)
        .env("NAMI_CHANNEL", source.trim())
        .status()
        .context("running the release's setup.sh")?
        .success();
    ensure!(ok, "installing nami {} didn't finish; run `sudo nami self-update` again to retry", c.latest);
    crate::say!("✓ Updated nami to {} · was {}", c.latest, c.current);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{checked_notes, newer, NOTES_FILE};

    // A release was unpacked and run as root in /tmp/nami-self-update-<pid>,
    // where anyone could put a link to a folder of theirs in its place first.
    #[test]
    fn a_release_is_unpacked_in_a_folder_of_its_own() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("nami-self-update-staging-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = crate::store::Store::open_direct(&root, false).unwrap();
        let (one, two) = (super::staging(&store).unwrap(), super::staging(&store).unwrap());
        assert_ne!(one, two);
        assert!(one.starts_with(crate::layout::cache(&store.var_dir()).join("self-update")) && !one.starts_with(std::env::temp_dir().join("nami-self-update")));
        assert_eq!(std::fs::metadata(&one).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(one.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        // A link in its place, or a folder others may write in, is refused.
        std::fs::remove_dir_all(crate::layout::cache(&store.var_dir()).join("self-update")).unwrap();
        let theirs = root.join("theirs");
        std::fs::create_dir_all(&theirs).unwrap();
        std::os::unix::fs::symlink(&theirs, crate::layout::cache(&store.var_dir()).join("self-update")).unwrap();
        assert!(super::staging(&store).is_err());
        assert_eq!(std::fs::read_dir(&theirs).unwrap().count(), 0);
        std::fs::remove_file(crate::layout::cache(&store.var_dir()).join("self-update")).unwrap();
        std::fs::create_dir(crate::layout::cache(&store.var_dir()).join("self-update")).unwrap();
        std::fs::set_permissions(crate::layout::cache(&store.var_dir()).join("self-update"), std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(super::staging(&store).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn compares_versions_by_number() {
        assert!(newer("0.2.0", "0.1.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.1.9", "0.2.0"));
    }

    #[test]
    fn notes_count_only_when_the_signed_sums_list_them() {
        let notes = b"- Updates in one place.\n";
        let hash = crate::catalog::sha256_hex(notes);
        let sums = format!("{}  nami-0.18.6-x86_64-linux.tar.gz\n{hash}  {NOTES_FILE}\n", "0".repeat(64));
        assert_eq!(checked_notes(&sums, notes).as_deref(), Some("- Updates in one place."));
        assert_eq!(checked_notes(&sums, b"- Something else.\n"), None);
        assert_eq!(checked_notes(&format!("{}  nami-0.18.6-x86_64-linux.tar.gz\n", "0".repeat(64)), notes), None);
        assert_eq!(checked_notes(&format!("{}  {NOTES_FILE}\n", crate::catalog::sha256_hex(b"")), b""), None);
    }

    #[test]
    fn every_release_has_short_plain_notes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/releases");
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let text = std::fs::read_to_string(e.path()).unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            assert!(name.ends_with(".md") && name.trim_end_matches(".md").split('.').all(|p| p.parse::<u32>().is_ok()), "{name}: <version>.md");
            assert!(text.lines().count() <= 40, "{name}: keep it short");
            assert!(!text.contains("journalctl") && !text.contains('`'), "{name}: plain words, no commands");
        }
    }

    #[test]
    fn the_changelog_has_every_release() {
        let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let log = std::fs::read_to_string(top.join("CHANGELOG.md")).unwrap();
        for e in std::fs::read_dir(top.join("docs/releases")).unwrap().flatten() {
            let v = e.file_name().to_string_lossy().trim_end_matches(".md").to_string();
            let first = std::fs::read_to_string(e.path()).unwrap().lines().next().unwrap_or("").trim().to_string();
            let heading = format!("## [{v}](docs/releases/{v}.md)");
            let at = log.find(&heading).unwrap_or_else(|| panic!("CHANGELOG.md: no {heading}"));
            assert!(log[at..].lines().skip(1).find(|l| !l.trim().is_empty()) == Some(first.as_str()), "CHANGELOG.md: {v}'s line isn't its notes' first: {first}");
        }
    }
}
