//! `version: latest`: a package that follows its project's releases on GitHub.
//!
//!     version: latest
//!     source: { github: owner/repo, asset: "*-linux-x86_64.tar.gz" }
//!
//! (or one of those for each kind of computer, as any source). The first build looks up the
//! newest release (never a draft, and a prerelease only with `prerelease: true`), takes the one
//! file of it `asset:` matches, and pins its version, URL and sha256 in the nami.lock next to
//! the package file (`latest:`, for each kind of computer). An apply builds what's pinned, so
//! it's the same build every time; `nami upgrade` (and `--upgrade`) looks again and moves the
//! pin, and the version change shows in its output and in `nami history`. Without the network,
//! or when GitHub's limit on lookups is reached, the pin stays, and that's said.
//!
//! The checks are the ones app updates from GitHub have (crate::foreign::update): the file is
//! the repo's own release download, over HTTPS, and GitHub gives its sha256, which the download
//! is held to.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, ensure, Result};
use serde::{Deserialize, Serialize};

use crate::build::{Recipe, Source, Sources};
use crate::foreign::update::{self as gh, Release};
use crate::lock::Pins;

pub const LATEST: &str = "latest";
const SYSTEM: &str = crate::index::SYSTEM;

/// The release a package is at on one kind of computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub github: String,
    pub tag: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Build what's pinned; look up the newest only when nothing is.
    Pinned,
    /// Look up the newest and move the pin (`nami upgrade`).
    Upgrade,
    /// What's pinned, or an error (`--locked`).
    Locked,
    /// What's pinned, never the network (the prompt's hook).
    Offline,
}

pub enum Ask<'a> {
    Newest { prerelease: bool },
    Tag(&'a str),
}

/// How a release is looked up: GitHub's API, or a test's answers.
pub type Lookup<'a> = &'a dyn Fn(&str, Ask) -> Result<Option<Release>>;

pub fn github(repo: &str, ask: Ask) -> Result<Option<Release>> {
    match ask {
        Ask::Newest { prerelease: false } => gh::github_release(repo, None),
        Ask::Newest { prerelease: true } => Ok(gh::github_releases(repo, true)?.into_iter().next()),
        Ask::Tag(t) => gh::github_release(repo, Some(t)),
    }
}

fn valid_repo(r: &str) -> bool {
    let ok = |p: &str| !p.is_empty() && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    matches!(r.split_once('/'), Some((o, n)) if ok(o) && ok(n))
}

fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 128 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
}

fn valid_tag(t: &str) -> bool {
    !t.is_empty() && t.len() <= 255 && !t.split('/').any(|p| p.is_empty() || p == "." || p == "..") && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-._/".contains(&b))
}

fn downloads_of(repo: &str) -> String {
    format!("https://github.com/{repo}/releases/download/")
}

fn file_of(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

fn every(s: &Sources) -> Vec<&Source> {
    match s {
        Sources::One(s) => vec![s],
        Sources::Several(v) => v.iter().collect(),
        Sources::PerSystem(by) => by.values().flat_map(every).collect(),
    }
}

/// What's wrong with how a package file says it follows its releases, if anything.
pub fn problem(recipe: &Recipe) -> Option<String> {
    let all = recipe.source.as_ref().map(every).unwrap_or_default();
    let follows = recipe.version == LATEST;
    for s in &all {
        match (&s.github, &s.asset) {
            (Some(repo), _) if !valid_repo(repo) => return Some(format!("source: github: {repo:?} isn't a repo: write it owner/repo")),
            (Some(_), _) if !follows => return Some("source: `github` follows the repo's releases, with `version latest`; for one version, write its `url` and `sha256`".into()),
            (Some(_), None) => return Some("source: `github` needs `asset`, the file of each release to take (`*-linux-x86_64.tar.gz`)".into()),
            (Some(_), Some(a)) if a.is_empty() || a.contains('/') => return Some(format!("source: asset: {a:?} is a file name of the release's, or a pattern of one with *")),
            (Some(_), _) if s.url.is_some() || s.path.is_some() || s.sha256.is_some() => {
                return Some("source: `github` takes `asset` (and `name` or `type`), not `url`, `path` or `sha256` (nami pins those in nami.lock)".into())
            }
            (None, Some(_)) => return Some("source: `asset` goes with `github` owner/repo".into()),
            _ => {}
        }
    }
    if recipe.bundle.iter().any(|b| b.github.is_some() || b.asset.is_some()) {
        return Some("`bundle` takes `url` or `path`, not `github`".into());
    }
    if follows {
        let one_each = match &recipe.source {
            Some(Sources::One(s)) => s.github.is_some(),
            Some(Sources::PerSystem(by)) => !by.is_empty() && by.values().all(|s| matches!(s, Sources::One(s) if s.github.is_some())),
            _ => false,
        };
        if !one_each {
            return Some("`version latest` follows a GitHub repo's releases: it needs `source { github owner/repo asset ... }` (or one for each kind of computer)".into());
        }
    } else if recipe.prerelease {
        return Some("`prerelease` goes with `version latest`".into());
    }
    None
}

/// What a package file asks for here.
pub struct Wanted<'a> {
    pub repo: &'a str,
    pub asset: &'a str,
    pub prerelease: bool,
}

/// A pin is used only as the package file says it: its repo, a file its pattern matches,
/// downloaded from that repo's releases. Anything else in nami.lock is looked up again.
fn fits(pin: &Pin, want: &Wanted) -> bool {
    pin.github.eq_ignore_ascii_case(want.repo)
        && pin.url.to_ascii_lowercase().starts_with(&downloads_of(want.repo).to_ascii_lowercase())
        && !pin.url[downloads_of(want.repo).len()..].contains("..")
        && gh::glob(want.asset, file_of(&pin.url))
        && valid_version(&pin.version)
        && valid_tag(&pin.tag)
        && pin.sha256.len() == 64
        && pin.sha256.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The release's one file `asset:` matches, as a pin, with the checks app updates have.
fn pin_of(name: &str, want: &Wanted, rel: &Release) -> Result<Pin> {
    let repo = want.repo;
    ensure!(valid_tag(&rel.tag), "{name}: github.com/{repo}'s newest release has a tag nami can't use ({:?})", rel.tag);
    let matching: Vec<_> = rel.assets.iter().filter(|a| gh::glob(want.asset, &a.0)).collect();
    let (file, url, digest, _) = match matching.as_slice() {
        [one] => *one,
        [] => {
            let has: Vec<&str> = rel.assets.iter().take(8).map(|a| a.0.as_str()).collect();
            bail!(
                "{name}: release {} of github.com/{repo} has no file matching {}{}",
                rel.tag,
                want.asset,
                if has.is_empty() { " (it has no files)".to_string() } else { format!(" (it has {}{})", has.join(", "), if rel.assets.len() > 8 { ", …" } else { "" }) }
            )
        }
        many => bail!("{name}: {} matches {} files of release {} of github.com/{repo} ({}): make asset: match one", want.asset, many.len(), rel.tag, many.iter().map(|a| a.0.as_str()).collect::<Vec<_>>().join(", ")),
    };
    ensure!(
        url.to_ascii_lowercase().starts_with(&downloads_of(repo).to_ascii_lowercase()) && !url[downloads_of(repo).len().min(url.len())..].contains(".."),
        "{name}: {file} of release {} isn't downloaded from github.com/{repo}'s releases, so nami doesn't take it",
        rel.tag
    );
    let digest = digest.as_ref().filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(|| {
        anyhow!("{name}: GitHub doesn't give the checksum of {file} (release {}), so its download can't be checked: write its `url` and `sha256` in `source` instead", rel.tag)
    })?;
    let version = gh::tag_version(&rel.tag);
    ensure!(valid_version(version), "{name}: release {} of github.com/{repo} has a version nami can't use in a name ({version:?})", rel.tag);
    Ok(Pin { github: repo.to_string(), tag: rel.tag.clone(), version: version.to_string(), url: url.clone(), sha256: digest.clone() })
}

/// The release to build on this computer, and what to say about it. `have`: the one pinned
/// here; `others`: the ones pinned for other kinds of computer, whose release a computer
/// without a pin of its own takes, so one file is one version everywhere.
pub fn decide(name: &str, want: &Wanted, have: Option<&Pin>, others: &BTreeMap<String, Pin>, mode: Mode, lookup: Lookup) -> Result<(Pin, Option<String>)> {
    let repo = want.repo;
    let have = have.filter(|p| fits(p, want));
    match (mode, have) {
        (Mode::Pinned | Mode::Locked | Mode::Offline, Some(p)) => Ok((p.clone(), None)),
        (Mode::Locked, None) => bail!("{name} follows github.com/{repo}'s releases, and nami.lock has no release pinned for it on this kind of computer ({SYSTEM}): run it without --locked to pin one"),
        (Mode::Offline, None) => bail!("{name} follows github.com/{repo}'s releases, and none is pinned for it here yet: `nami apply` pins one"),
        (Mode::Upgrade, Some(p)) => {
            let stays = |why: String| -> Result<(Pin, Option<String>)> { Ok((p.clone(), Some(format!("{name}: {why}; it stays at {}", p.version)))) };
            let rel = match lookup(repo, Ask::Newest { prerelease: want.prerelease }) {
                Ok(Some(r)) => r,
                Ok(None) => return stays(format!("github.com/{repo} has no release now")),
                Err(e) => match gh::not_reached(&e) {
                    Some(why) => return stays(format!("couldn't look for a newer release ({why})")),
                    None => return Err(e.context(format!("looking up github.com/{repo}'s newest release"))),
                },
            };
            if rel.tag == p.tag {
                return Ok((p.clone(), None));
            }
            match pin_of(name, want, &rel) {
                Ok(new) => {
                    let said = format!("{name}: {} → {} (release {} of github.com/{repo})", p.version, new.version, new.tag);
                    Ok((new, Some(said)))
                }
                // A release whose files are still being added, or that has none for this computer.
                Err(e) => stays(format!("{e:#}").strip_prefix(&format!("{name}: ")).map(String::from).unwrap_or_else(|| format!("{e:#}"))),
            }
        }
        (Mode::Pinned | Mode::Upgrade, None) => {
            let same = if mode == Mode::Pinned { others.values().find(|o| o.github.eq_ignore_ascii_case(repo) && valid_tag(&o.tag)).map(|o| o.tag.clone()) } else { None };
            let ask = match &same {
                Some(t) => Ask::Tag(t),
                None => Ask::Newest { prerelease: want.prerelease },
            };
            let rel = lookup(repo, ask).map_err(|e| match gh::not_reached(&e) {
                Some(why) => anyhow!("{name} follows github.com/{repo}'s releases, and none is pinned for it here yet: couldn't look one up ({why})"),
                None => e.context(format!("looking up github.com/{repo}'s releases")),
            })?;
            let rel = rel.ok_or_else(|| match &same {
                Some(t) => anyhow!("{name}: github.com/{repo} has no release {t} any more, which nami.lock pins on other computers: `nami upgrade` takes the newest"),
                None => anyhow!("{name}: github.com/{repo} has no release{} to take", if want.prerelease { "" } else { " (prereleases aside)" }),
            })?;
            let pin = pin_of(name, want, &rel)?;
            let said = format!("{name}: {} (release {} of github.com/{repo}), pinned in nami.lock", pin.version, pin.tag);
            Ok((pin, Some(said)))
        }
    }
}

/// A package file that says `version: latest`, made the release pinned in the nami.lock next to
/// it (pinned now if none is, moved in Upgrade): its version, and that release's file with its
/// sha256 as the source. Nothing changes for any other package file.
pub fn resolve(recipe: &mut Recipe, dir: &Path, mode: Mode, lookup: Lookup) -> Result<()> {
    if let Some(p) = problem(recipe) {
        bail!("{p}");
    }
    if recipe.version != LATEST {
        return Ok(());
    }
    let name = if recipe.name.is_empty() { dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { recipe.name.clone() };
    let source = recipe.source.as_ref().map(|s| s.here(&name)).transpose()?.and_then(|s| s.first()).ok_or_else(|| anyhow!("{name} has no source for this computer"))?;
    let (repo, asset) = (source.github.clone().unwrap_or_default(), source.asset.clone().unwrap_or_default());
    let want = Wanted { repo: &repo, asset: &asset, prerelease: recipe.prerelease };
    let mut pins = Pins::load(dir)?;
    let have = pins.latest().get(SYSTEM).cloned();
    let others: BTreeMap<String, Pin> = pins.latest().iter().filter(|(k, _)| k.as_str() != SYSTEM).map(|(k, v)| (k.clone(), v.clone())).collect();
    let (pin, said) = decide(&name, &want, have.as_ref(), &others, mode, lookup)?;
    if let Some(l) = said {
        crate::say!("{l}");
    }
    if have.as_ref() != Some(&pin) {
        pins.set_latest(SYSTEM, pin.clone());
        if let Err(e) = pins.save() {
            crate::say!("{name}: couldn't record its release in {}: {e:#}", pins.path().display());
        }
    }
    let followed = Source {
        url: Some(pin.url.clone()),
        sha256: Some(pin.sha256.clone()),
        name: source.name.clone(),
        kind: source.kind.clone(),
        followed: Some(format!("release {} of github.com/{repo}", pin.tag)),
        ..Default::default()
    };
    recipe.version = pin.version;
    recipe.prerelease = false;
    recipe.source = Some(Sources::One(followed));
    Ok(())
}

/// How the builder looks: `upgrade` for `nami upgrade` and `--upgrade`; `--locked` and the
/// prompt's hook keep to what's pinned.
pub fn mode(upgrade: bool) -> Mode {
    match crate::layers::mode() {
        crate::layers::Mode::Locked => Mode::Locked,
        crate::layers::Mode::Offline => Mode::Offline,
        _ if upgrade => Mode::Upgrade,
        _ => Mode::Pinned,
    }
}

/// Before a community package is built: the release the person's nami.lock has it at goes
/// into the lock of its folder, so a new checkout of its repo builds that one again.
pub fn seed(address: &str, pinned: Option<&BTreeMap<String, Pin>>) {
    let (Some((dir, _)), Some(pinned)) = (crate::community::fetched(address), pinned) else { return };
    let Ok(mut pins) = Pins::load(&dir) else { return };
    for (system, pin) in pinned {
        pins.set_latest(system, pin.clone());
    }
    if let Err(e) = pins.save() {
        crate::say!("{address}: couldn't keep its release pinned: {e:#}");
    }
}

/// After it's built: the release it's at now, for the person's nami.lock.
pub fn taken(address: &str) -> Option<BTreeMap<String, Pin>> {
    let (dir, _) = crate::community::fetched(address)?;
    Some(Pins::load(&dir).ok()?.latest().clone()).filter(|l| !l.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// GitHub's API's answer for /repos/sharkdp/fd/releases/latest, cut down.
    const LATEST_JSON: &str = r#"{
        "tag_name": "v10.3.0", "draft": false, "prerelease": false,
        "assets": [
            { "name": "fd-v10.3.0-x86_64-unknown-linux-musl.tar.gz", "size": 1200,
              "browser_download_url": "https://github.com/sharkdp/fd/releases/download/v10.3.0/fd-v10.3.0-x86_64-unknown-linux-musl.tar.gz",
              "digest": "sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" },
            { "name": "fd-v10.3.0-aarch64-unknown-linux-musl.tar.gz", "size": 1100,
              "browser_download_url": "https://github.com/sharkdp/fd/releases/download/v10.3.0/fd-v10.3.0-aarch64-unknown-linux-musl.tar.gz",
              "digest": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" },
            { "name": "fd-v10.3.0-x86_64-unknown-linux-gnu.tar.gz", "size": 1300,
              "browser_download_url": "https://github.com/sharkdp/fd/releases/download/v10.3.0/fd-v10.3.0-x86_64-unknown-linux-gnu.tar.gz" }
        ]
    }"#;

    /// /repos/sharkdp/fd/releases: a draft, a prerelease, then releases.
    const LIST_JSON: &str = r#"[
        { "tag_name": "v11.0.0", "draft": true, "prerelease": false, "assets": [] },
        { "tag_name": "v11.0.0-rc.1", "draft": false, "prerelease": true, "assets": [
            { "name": "fd-v11.0.0-rc.1-x86_64-unknown-linux-musl.tar.gz", "size": 1,
              "browser_download_url": "https://github.com/sharkdp/fd/releases/download/v11.0.0-rc.1/fd-v11.0.0-rc.1-x86_64-unknown-linux-musl.tar.gz",
              "digest": "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc" } ] },
        { "tag_name": "v10.3.0", "draft": false, "prerelease": false, "assets": [] }
    ]"#;

    fn musl() -> Wanted<'static> {
        Wanted { repo: "sharkdp/fd", asset: "fd-*-x86_64-unknown-linux-musl.tar.gz", prerelease: false }
    }

    fn latest() -> Release {
        gh::release_of(&serde_json::from_str(LATEST_JSON).unwrap()).unwrap()
    }


    #[test]
    fn the_newest_release_is_pinned_with_githubs_checksum() {
        let asked = RefCell::new(Vec::new());
        let lookup = |repo: &str, ask: Ask| -> Result<Option<Release>> {
            asked.borrow_mut().push(match ask { Ask::Newest { prerelease } => format!("{repo} newest {prerelease}"), Ask::Tag(t) => format!("{repo} {t}") });
            Ok(Some(latest()))
        };
        let (pin, said) = decide("fd", &musl(), None, &BTreeMap::new(), Mode::Pinned, &lookup).unwrap();
        assert_eq!(pin.version, "10.3.0");
        assert_eq!(pin.tag, "v10.3.0");
        assert_eq!(pin.url, "https://github.com/sharkdp/fd/releases/download/v10.3.0/fd-v10.3.0-x86_64-unknown-linux-musl.tar.gz");
        assert_eq!(pin.sha256, "a".repeat(64), "GitHub's digest, lowercased");
        assert_eq!(said.as_deref(), Some("fd: 10.3.0 (release v10.3.0 of github.com/sharkdp/fd), pinned in nami.lock"));
        assert_eq!(asked.into_inner(), vec!["sharkdp/fd newest false"]);
    }

    #[test]
    fn an_apply_keeps_the_pin_and_never_asks() {
        let pin = Pin { github: "sharkdp/fd".into(), tag: "v10.2.0".into(), version: "10.2.0".into(), url: "https://github.com/sharkdp/fd/releases/download/v10.2.0/fd-v10.2.0-x86_64-unknown-linux-musl.tar.gz".into(), sha256: "d".repeat(64) };
        let lookup = |_: &str, _: Ask| -> Result<Option<Release>> { panic!("an apply looked up the newest release") };
        for mode in [Mode::Pinned, Mode::Locked, Mode::Offline] {
            assert_eq!(decide("fd", &musl(), Some(&pin), &BTreeMap::new(), mode, &lookup).unwrap(), (pin.clone(), None));
        }
        // Nothing pinned: --locked and the prompt's hook say so, and don't look.
        let locked = decide("fd", &musl(), None, &BTreeMap::new(), Mode::Locked, &lookup).unwrap_err().to_string();
        assert!(locked.contains("no release pinned") && locked.contains("without --locked"), "{locked}");
        assert!(decide("fd", &musl(), None, &BTreeMap::new(), Mode::Offline, &lookup).is_err());
    }

    #[test]
    fn upgrade_moves_the_pin_and_says_the_versions() {
        let old = Pin { github: "sharkdp/fd".into(), tag: "v10.2.0".into(), version: "10.2.0".into(), url: "https://github.com/sharkdp/fd/releases/download/v10.2.0/fd-v10.2.0-x86_64-unknown-linux-musl.tar.gz".into(), sha256: "d".repeat(64) };
        let lookup = |_: &str, _: Ask| -> Result<Option<Release>> { Ok(Some(latest())) };
        let (pin, said) = decide("fd", &musl(), Some(&old), &BTreeMap::new(), Mode::Upgrade, &lookup).unwrap();
        assert_eq!(pin.version, "10.3.0");
        assert_eq!(said.as_deref(), Some("fd: 10.2.0 → 10.3.0 (release v10.3.0 of github.com/sharkdp/fd)"));
        // At the newest already: nothing to say.
        assert_eq!(decide("fd", &musl(), Some(&pin), &BTreeMap::new(), Mode::Upgrade, &lookup).unwrap(), (pin.clone(), None));
    }

    #[test]
    fn without_the_network_or_on_githubs_limit_the_pin_stays() {
        let old = Pin { github: "sharkdp/fd".into(), tag: "v10.2.0".into(), version: "10.2.0".into(), url: "https://github.com/sharkdp/fd/releases/download/v10.2.0/fd-v10.2.0-x86_64-unknown-linux-musl.tar.gz".into(), sha256: "d".repeat(64) };
        let failing = |_: &str, _: Ask| -> Result<Option<Release>> { Err(gh::not_reached_error(true)) };
        let (pin, said) = decide("fd", &musl(), Some(&old), &BTreeMap::new(), Mode::Upgrade, &failing).unwrap();
        assert_eq!(pin, old);
        assert_eq!(said.as_deref(), Some("fd: couldn't look for a newer release (couldn't reach api.github.com (connection refused)); it stays at 10.2.0"));
        let limited = |_: &str, _: Ask| -> Result<Option<Release>> { Err(gh::not_reached_error(false)) };
        let (pin, said) = decide("fd", &musl(), Some(&old), &BTreeMap::new(), Mode::Upgrade, &limited).unwrap();
        assert_eq!(pin, old);
        assert_eq!(said.as_deref(), Some("fd: couldn't look for a newer release (GitHub's limit on lookups is reached for now); it stays at 10.2.0"));
        // With nothing pinned there's nothing to keep: said, as an error.
        let e = decide("fd", &musl(), None, &BTreeMap::new(), Mode::Pinned, &failing).unwrap_err().to_string();
        assert!(e.contains("none is pinned for it here yet: couldn't look one up"), "{e}");
        // Any other failure is an error, not a silent stay.
        let broken = |_: &str, _: Ask| -> Result<Option<Release>> { Err(anyhow!("api.github.com said 500")) };
        assert!(decide("fd", &musl(), Some(&old), &BTreeMap::new(), Mode::Upgrade, &broken).is_err());
    }

    #[test]
    fn a_file_github_gives_no_checksum_for_or_from_elsewhere_isnt_taken() {
        let lookup = |_: &str, _: Ask| -> Result<Option<Release>> { Ok(Some(latest())) };
        let gnu = Wanted { asset: "fd-*-x86_64-unknown-linux-gnu.tar.gz", ..musl() };
        let e = decide("fd", &gnu, None, &BTreeMap::new(), Mode::Pinned, &lookup).unwrap_err().to_string();
        assert!(e.contains("GitHub doesn't give the checksum of fd-v10.3.0-x86_64-unknown-linux-gnu.tar.gz"), "{e}");
        let several = Wanted { asset: "*-unknown-linux-musl.tar.gz", ..musl() };
        let e = decide("fd", &several, None, &BTreeMap::new(), Mode::Pinned, &lookup).unwrap_err().to_string();
        assert!(e.contains("matches 2 files of release v10.3.0") && e.contains("make asset: match one"), "{e}");
        let none = Wanted { asset: "*.dmg", ..musl() };
        let e = decide("fd", &none, None, &BTreeMap::new(), Mode::Pinned, &lookup).unwrap_err().to_string();
        assert!(e.contains("has no file matching *.dmg (it has fd-v10.3.0-x86_64-unknown-linux-musl.tar.gz"), "{e}");
        // A release whose file is downloaded from somewhere else.
        let elsewhere = |_: &str, _: Ask| -> Result<Option<Release>> {
            Ok(Some(gh::release_of(&serde_json::from_str(&LATEST_JSON.replace("https://github.com/sharkdp/fd/releases/download/v10.3.0/fd-v10.3.0-x86_64-unknown-linux-musl", "https://example.org/fd-v10.3.0-x86_64-unknown-linux-musl")).unwrap()).unwrap()))
        };
        let e = decide("fd", &musl(), None, &BTreeMap::new(), Mode::Pinned, &elsewhere).unwrap_err().to_string();
        assert!(e.contains("isn't downloaded from github.com/sharkdp/fd's releases"), "{e}");
        // On upgrade, a new release without this computer's file keeps the pin, and says why.
        let old = Pin { github: "sharkdp/fd".into(), tag: "v10.2.0".into(), version: "10.2.0".into(), url: "https://github.com/sharkdp/fd/releases/download/v10.2.0/fd-v10.2.0-x86_64-unknown-linux-gnu.tar.gz".into(), sha256: "d".repeat(64) };
        let (pin, said) = decide("fd", &gnu, Some(&old), &BTreeMap::new(), Mode::Upgrade, &lookup).unwrap();
        assert_eq!(pin, old);
        assert!(said.unwrap().contains("GitHub doesn't give the checksum"));
    }

    #[test]
    fn a_pin_that_isnt_what_the_file_says_is_looked_up_again() {
        let lookup = |_: &str, _: Ask| -> Result<Option<Release>> { Ok(Some(latest())) };
        let mut bad = Pin { github: "sharkdp/fd".into(), tag: "v1".into(), version: "1".into(), url: "https://evil.example/fd-v1-x86_64-unknown-linux-musl.tar.gz".into(), sha256: "d".repeat(64) };
        let (pin, _) = decide("fd", &musl(), Some(&bad), &BTreeMap::new(), Mode::Pinned, &lookup).unwrap();
        assert_eq!(pin.tag, "v10.3.0");
        bad.url = "https://github.com/sharkdp/fd/releases/download/v1/../../../other/x/releases/download/fd-v1-x86_64-unknown-linux-musl.tar.gz".into();
        assert_eq!(decide("fd", &musl(), Some(&bad), &BTreeMap::new(), Mode::Pinned, &lookup).unwrap().0.tag, "v10.3.0");
        // Another repo's pin, after the file changed its github:.
        bad = Pin { github: "other/fd".into(), url: "https://github.com/other/fd/releases/download/v1/fd-v1-x86_64-unknown-linux-musl.tar.gz".into(), ..bad };
        assert_eq!(decide("fd", &musl(), Some(&bad), &BTreeMap::new(), Mode::Pinned, &lookup).unwrap().0.tag, "v10.3.0");
        // And --locked doesn't take it either.
        assert!(decide("fd", &musl(), Some(&bad), &BTreeMap::new(), Mode::Locked, &lookup).is_err());
    }

    #[test]
    fn another_computer_takes_the_release_the_lock_has() {
        let other = Pin { github: "sharkdp/fd".into(), tag: "v10.3.0".into(), version: "10.3.0".into(), url: "https://github.com/sharkdp/fd/releases/download/v10.3.0/fd-v10.3.0-aarch64-unknown-linux-musl.tar.gz".into(), sha256: "b".repeat(64) };
        let asked = RefCell::new(String::new());
        let lookup = |_: &str, ask: Ask| -> Result<Option<Release>> {
            *asked.borrow_mut() = match ask { Ask::Tag(t) => t.to_string(), Ask::Newest { .. } => "newest".into() };
            Ok(Some(latest()))
        };
        let others: BTreeMap<String, Pin> = [("aarch64-linux".to_string(), other)].into_iter().collect();
        let (pin, _) = decide("fd", &musl(), None, &others, Mode::Pinned, &lookup).unwrap();
        assert_eq!((asked.borrow().as_str(), pin.version.as_str()), ("v10.3.0", "10.3.0"));
        // An upgrade takes the newest instead.
        decide("fd", &musl(), None, &others, Mode::Upgrade, &lookup).unwrap();
        assert_eq!(asked.borrow().as_str(), "newest");
    }

    #[test]
    fn drafts_never_and_prereleases_only_when_asked() {
        let all = gh::releases_in(LIST_JSON.as_bytes(), true).unwrap();
        assert_eq!(all.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(), vec!["v11.0.0-rc.1", "v10.3.0"]);
        let stable = gh::releases_in(LIST_JSON.as_bytes(), false).unwrap();
        assert_eq!(stable.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(), vec!["v10.3.0"]);
        let first = all.into_iter().next().unwrap();
        let pre = Wanted { prerelease: true, ..musl() };
        let lookup = move |_: &str, ask: Ask| -> Result<Option<Release>> {
            assert!(matches!(ask, Ask::Newest { prerelease: true }));
            Ok(Some(Release { tag: first.tag.clone(), prerelease: first.prerelease, assets: first.assets.clone() }))
        };
        let (pin, _) = decide("fd", &pre, None, &BTreeMap::new(), Mode::Pinned, &lookup).unwrap();
        assert_eq!(pin.version, "11.0.0-rc.1");
        assert!(gh::release_of(&serde_json::json!({ "tag_name": "v1", "draft": true })).is_none());
    }

    fn recipe(yaml: &str) -> Recipe {
        let (build, _) = crate::build::split_package(yaml).unwrap();
        serde_yaml::from_value(serde_yaml::Value::Mapping(build.unwrap())).unwrap()
    }

    #[test]
    fn how_a_package_file_says_it() {
        assert_eq!(problem(&recipe("name: fd\nversion: latest\nsource: { github: sharkdp/fd, asset: \"fd-*-x86_64-unknown-linux-musl.tar.gz\" }\n")), None);
        let per = "name: fd\nversion: latest\nprerelease: true\nsource:\n  x86_64-linux: { github: sharkdp/fd, asset: \"*x86_64*musl*\" }\n  aarch64-darwin: { github: sharkdp/fd, asset: \"*aarch64-apple-darwin*\" }\n";
        assert_eq!(problem(&recipe(per)), None);
        for (yaml, says) in [
            ("name: fd\nversion: \"1.0\"\nsource: { github: sharkdp/fd, asset: x }\n", "with `version latest`"),
            ("name: fd\nversion: latest\nsource: { github: sharkdp/fd }\n", "needs `asset`"),
            ("name: fd\nversion: latest\nsource: { github: ../fd, asset: x }\n", "isn't a repo"),
            ("name: fd\nversion: latest\nsource: { github: sharkdp/fd, asset: x, sha256: abc }\n", "not `url`, `path` or `sha256`"),
            ("name: fd\nversion: latest\nsource: { url: \"https://x/fd.tar.gz\" }\n", "it needs `source { github owner/repo"),
            ("name: fd\nversion: latest\nsource: [{ github: a/b, asset: x }, { github: a/b, asset: y }]\n", "it needs `source { github owner/repo"),
            ("name: fd\nversion: \"1\"\nprerelease: true\nsource: { url: \"https://x/fd.tar.gz\" }\n", "`prerelease` goes with"),
            ("name: fd\nversion: \"1\"\nsource: { url: \"https://x/fd.tar.gz\", asset: x }\n", "`asset` goes with `github`"),
        ] {
            let p = problem(&recipe(yaml)).unwrap_or_default();
            assert!(p.contains(says), "{yaml}: {p}");
        }
    }

    #[test]
    fn resolving_pins_in_the_lock_next_to_the_package_file() {
        let dir = std::env::temp_dir().join(format!("nami-follow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!("name: fd\nversion: latest\nsource:\n  {SYSTEM}: {{ github: sharkdp/fd, asset: \"fd-*-x86_64-unknown-linux-musl.tar.gz\" }}\n");
        let lookup = |_: &str, _: Ask| -> Result<Option<Release>> { Ok(Some(latest())) };
        let mut r = recipe(&text);
        resolve(&mut r, &dir, Mode::Pinned, &lookup).unwrap();
        assert_eq!(r.version, "10.3.0");
        let s = r.source.as_ref().unwrap().list();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].url.as_deref(), Some("https://github.com/sharkdp/fd/releases/download/v10.3.0/fd-v10.3.0-x86_64-unknown-linux-musl.tar.gz"));
        assert_eq!(s[0].sha256.as_deref(), Some("a".repeat(64).as_str()));
        let lock = std::fs::read_to_string(dir.join("nami.lock")).unwrap();
        assert!(lock.contains("\"latest\"") && lock.contains(SYSTEM) && lock.contains("\"tag\": \"v10.3.0\""), "{lock}");
        // The next build takes the pin, without the network.
        let never = |_: &str, _: Ask| -> Result<Option<Release>> { panic!("looked up again") };
        let mut again = recipe(&text);
        resolve(&mut again, &dir, Mode::Pinned, &never).unwrap();
        assert_eq!(serde_json::to_string(&again).unwrap(), serde_json::to_string(&r).unwrap(), "the same build");
        // A package file that doesn't follow is left as it is.
        let mut fixed = recipe("name: fd\nversion: \"1.0\"\nsource: { url: \"https://x/fd.tar.gz\" }\n");
        resolve(&mut fixed, &dir, Mode::Upgrade, &never).unwrap();
        assert_eq!(fixed.version, "1.0");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
