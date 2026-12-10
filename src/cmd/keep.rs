//! `nami keep`: a copy of everything nami.lock has from outside nixpkgs, in the folder `keep:`
//! names (keep.rs); `--check` lists what isn't there.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::cmd::files::default_config;
use crate::keep::{self, Item, Keep, Need, Place};
use crate::{errors, flathub, foreign, lock, profile, style, tell};

/// One thing to keep, and how it's said.
struct Thing {
    package: String,
    what: String,
    kept: bool,
    need: Option<Need>,
    /// A download you installed: where it was, its sha256.
    opened: Option<(PathBuf, String)>,
}

/// The store's records of the sources it fetched, by their sha256: root's and yours.
fn source_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![crate::layout::cache(&crate::migrate::var_dir(root)).join("sources")];
    let mine = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")));
    if let Some(m) = mine {
        out.push(m.join("nami/sources"));
    }
    out
}

/// The file in the store fetched with this sha256, if it's still there.
fn fetched_here(root: &Path, sha256: &str) -> Option<PathBuf> {
    for dir in source_dirs(root) {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !e.file_name().to_string_lossy().strip_prefix(sha256).is_some_and(|r| r.starts_with('-')) {
                continue;
            }
            let Ok(path) = std::fs::read_to_string(e.path()) else { continue };
            let phys = root.join(path.trim().trim_start_matches('/'));
            if phys.is_file() {
                return Some(phys);
            }
        }
    }
    None
}

fn download(url: &str, sha256: &str, dest: &Path) -> Result<()> {
    anyhow::ensure!(url.starts_with("https://") || url.starts_with("http://"), "it has no address to download it from: it's kept as it's installed");
    let agent = crate::net::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(10)).timeout_read(std::time::Duration::from_secs(60)).user_agent(concat!("nami/", env!("CARGO_PKG_VERSION"))).build();
    let answer = agent.get(url).call().map_err(|e| anyhow::anyhow!("fetching {url}: {e}"))?;
    let mut f = std::fs::File::create(dest)?;
    std::io::copy(&mut answer.into_reader(), &mut f).with_context(|| format!("fetching {url}"))?;
    let got = keep::sha256_file(dest)?;
    anyhow::ensure!(got == sha256, "{url} isn't the file nami.lock has now (its sha256 is {got}, not {sha256})");
    Ok(())
}

pub(crate) fn keep(root: &Path, file: Option<PathBuf>, check: bool, to: Option<PathBuf>, json: bool) -> Result<()> {
    let file = file.unwrap_or_else(default_config);
    anyhow::ensure!(file.is_file(), "{} isn't there", file.display());
    let lock_path = lock::path_for(&file);
    let lock = lock::load(&lock_path)?;
    let k = match (to, keep::of_file(&file)) {
        (Some(d), _) => Keep::at(Place::Dir(std::path::absolute(&d)?)),
        (None, Some(k)) => k.with_context(|| format!("{}: keep:", file.display()))?,
        (None, None) => {
            return Err(errors::coded_hint(
                errors::Code::InvalidFile,
                format!("{} names no keep, so nothing is kept", file.display()),
                "Add `keep: /mnt/backup/nami` (a folder on another disk, or a share) to it, or name one: nami keep --to <folder>".to_string(),
            ))
        }
    };
    let mut things: Vec<Thing> = keep::needs(&lock, None)
        .into_iter()
        .map(|(package, need)| Thing { what: need.shown(), kept: need.in_keep(&k), package, need: Some(need), opened: None })
        .collect();
    // The downloads you installed (.deb, .rpm, AppImage) are yours, not a file's.
    if !profile::is_root() {
        for r in foreign::records(&foreign::Places::here()) {
            let opened = Some((PathBuf::from(&r.from), r.sha256.clone()));
            things.push(Thing { package: r.name.clone(), what: format!("{} (sha256 {})", r.from, &r.sha256[..r.sha256.len().min(12)]), kept: k.has(&r.sha256), need: None, opened });
        }
        // And those your nami.lock has that aren't installed here.
        for (name, d) in keep::opened_needs(&lock) {
            if things.iter().any(|t| t.opened.as_ref().is_some_and(|(_, s)| *s == d.sha256)) {
                continue;
            }
            let from = PathBuf::from(d.url.trim_start_matches("file://"));
            things.push(Thing { package: name, what: format!("{} (sha256 {})", from.display(), &d.sha256[..d.sha256.len().min(12)]), kept: k.has(&d.sha256), need: None, opened: Some((from, d.sha256)) });
        }
    }
    let shown = k.shown();
    if check {
        let missing: Vec<&Thing> = things.iter().filter(|t| !t.kept).collect();
        if json {
            let list: Vec<serde_json::Value> = missing.iter().map(|t| serde_json::json!({ "package": t.package, "what": t.what })).collect();
            println!("{}", serde_json::json!({ "keep": shown, "kept": things.len() - missing.len(), "missing": list }));
        } else if missing.is_empty() {
            println!("{}", style::out().line(&format!("✓ Everything is kept in {shown} ({})", tell::count(things.len(), "thing", "things"))));
        } else {
            println!("Not in {shown}:");
            for t in &missing {
                println!("  {}: {}", t.package, t.what);
            }
            println!("{}", style::out().dim(&format!("{} of {} kept · nami keep adds them", things.len() - missing.len(), things.len())));
        }
        if !missing.is_empty() {
            std::process::exit(1);
        }
        return Ok(());
    }
    let Place::Dir(dir) = &k.place else {
        anyhow::bail!("{shown} is an address: nami keeps into a folder (nami keep --to <folder>), which you then put there");
    };
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    k.make()?;
    keep::set_current(Some(k));
    let work = std::env::temp_dir().join(format!("nami-keep-{}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let (mut added, mut left) = (0usize, Vec::new());
    let fp = flathub::Flatpak::find().ok();
    for t in things.iter().filter(|t| !t.kept) {
        let tmp = work.join("file");
        let _ = std::fs::remove_file(&tmp);
        let done: Result<()> = match (&t.need, &t.opened) {
            (Some(Need::File(d)), _) => (|| {
                let name = d.url.rsplit('/').next().unwrap_or(&d.url).to_string();
                let from = match fetched_here(root, &d.sha256) {
                    Some(p) => p,
                    None => {
                        download(&d.url, &d.sha256, &tmp)?;
                        tmp.clone()
                    }
                };
                keep::with_current(|k| k.put(&from, Some(&d.sha256), Item { kind: "source".into(), name, of: d.url.clone(), size: 0 })).unwrap().map(|_| ())
            })(),
            (Some(Need::Flatpak { reference, commit, .. }), _) => match (&fp, lock.flathub.get(t.package.trim_start_matches(flathub::PREFIX))) {
                (Some(fp), Some(pin)) if flathub::is_at(reference, commit) => {
                    flathub::keep_pin(fp, pin);
                    let of = keep::flatpak_of(reference, commit);
                    anyhow::ensure!(keep::with_current(|k| k.find(&of)).flatten().is_some(), "Flatpak couldn't make a copy of it (it says why above)");
                    Ok(())
                }
                (None, _) => Err(anyhow::anyhow!("Flatpak isn't on this computer")),
                _ => Err(anyhow::anyhow!("it isn't at that commit here: nami apply puts it there, then nami keep keeps it")),
            },
            (None, Some((from, sha))) => (|| {
                anyhow::ensure!(from.is_file() && keep::sha256_file(from)? == *sha, "the file it was installed from isn't there now");
                keep::with_current(|k| k.put(from, Some(sha), Item { kind: "download".into(), name: t.package.clone(), of: format!("file://{}", from.display()), size: 0 })).unwrap().map(|_| ())
            })(),
            (None, None) => Ok(()),
        };
        match done {
            Ok(()) => added += 1,
            Err(e) => left.push(format!("{}: {}: {e:#}", t.package, t.what)),
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    let had = things.iter().filter(|t| t.kept).count();
    if json {
        println!("{}", serde_json::json!({ "keep": shown, "added": added, "had": had, "not_kept": left }));
    } else {
        for l in &left {
            eprintln!("  {l}");
        }
        println!("{}", style::out().line(&format!("✓ {} added to {shown}; {} there already", tell::count(added, "thing", "things"), had)));
    }
    if !left.is_empty() {
        return Err(errors::coded(errors::Code::NotFound, format!("{} couldn't be kept (said above)", tell::count(left.len(), "thing", "things"))));
    }
    Ok(())
}
