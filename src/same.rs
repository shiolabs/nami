//! Which of the search's sources' packages are the same program: nixpkgs' spotify,
//! flathub:com.spotify.Client, cask:spotify and aur:spotify are one, which Settings' search
//! shows once with each source's mark, as namios.dev's does.
//!
//! nami doesn't decide it: the site's search does (packaging/same_program.py), from every
//! package's homepage and name, and publishes it as search/<v>/same-<hash>.json, named in
//! search/live as "same". nami takes that file, so a program is one program in the same cases
//! here as there. It's fetched once a day into ~/.cache/nami/same (the file's name says the
//! start of its sha256, checked before it's kept); offline, the last one is used, however old;
//! with none, nothing's merged.
//!
//! The file: one JSON string, a line per program, its packages' addresses TAB-separated in
//! the sources' order (nixpkgs' attribute, flathub:<id>, cask:<token>, aur:<name>).

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};

/// Fetched again after a day; after a failed try, not tried again for an hour.
const FRESH: Duration = Duration::from_secs(24 * 3600);
const RETRY: Duration = Duration::from_secs(3600);
/// The most of the file taken (it's 260 KB now).
const LIMIT: u64 = 16 << 20;

/// The programs with packages from more than one source, and each address's program.
#[derive(Debug, Default)]
pub struct Same {
    programs: Vec<Vec<String>>,
    of: HashMap<String, usize>,
}

impl Same {
    /// The file's text (the JSON string, decoded).
    pub fn parse(text: &str) -> Same {
        let mut same = Same::default();
        for line in text.split('\n') {
            let program: Vec<String> = line.split('\t').map(str::trim).filter(|a| !a.is_empty()).map(String::from).collect();
            if program.len() < 2 {
                continue;
            }
            let at = same.programs.len();
            for a in &program {
                same.of.entry(a.clone()).or_insert(at);
            }
            same.programs.push(program);
        }
        same
    }

    pub fn len(&self) -> usize {
        self.programs.len()
    }

    /// The program `address` is a package of: each source's package, in the sources' order.
    pub fn program(&self, address: &str) -> Option<&[String]> {
        self.of.get(address).map(|&at| self.programs[at].as_slice())
    }
}

/// A search result's address, as the file has it: nixpkgs' attribute bare, the others' with
/// their source's prefix. A community package's, or a version's (`python3@3.12`), none.
pub fn address(item: &crate::query::Item) -> Option<&str> {
    let a = item.attr.as_str();
    if item.source.as_deref() == Some(crate::community::SOURCE) || a.contains('@') {
        return None;
    }
    if a.starts_with("flathub:") || a.starts_with("cask:") || a.starts_with("aur:") {
        return Some(a);
    }
    (!a.contains(':') && item.source.is_none()).then_some(a)
}

/// The sources a computer installs from: a Mac, nixpkgs' and Homebrew's casks; Linux,
/// nixpkgs' and Flathub's, and the AUR's where nami builds them (x86_64).
pub fn here(program: &[String], mac: bool, aur: bool) -> Vec<String> {
    program
        .iter()
        .filter(|a| match a.split_once(':').map(|(s, _)| s) {
            Some("cask") => mac,
            Some("flathub") => !mac,
            Some("aur") => !mac && aur,
            Some(_) => false,
            None => true,
        })
        .cloned()
        .collect()
}

/// Each result that's a program from more than one source here gets them all in `same`, the
/// recommended first (nixpkgs', then Flathub's, Homebrew's, the AUR's).
pub fn add_to(items: &mut [crate::query::Item], same: &Same) {
    let aur = crate::aur::here().is_ok();
    for i in items.iter_mut() {
        let Some(program) = address(i).and_then(|a| same.program(a)) else { continue };
        let program = here(program, crate::index::MAC, aur);
        if program.len() > 1 && program.iter().any(|a| *a == i.attr) {
            i.same = program;
        }
    }
}

/// Where the site's search files are: namios.dev's, or `NAMI_SEARCH_DATA` (an address, or a
/// folder laid out the same: live, <v>/same-<hash>.json).
fn from() -> String {
    std::env::var("NAMI_SEARCH_DATA").ok().filter(|s| !s.trim().is_empty()).map(|s| s.trim_end_matches('/').to_string()).unwrap_or_else(|| format!("{}/search", crate::site::SERVED_FROM))
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("nami/same"))
}

/// The file, from the cache or fetched (see the top). None: there's none to be had.
pub fn load() -> Option<Same> {
    let dir = cache_dir()?;
    let from = from();
    load_with(&dir, |path| get(&from, path))
}

fn age(p: &Path) -> Option<Duration> {
    std::fs::metadata(p).ok()?.modified().ok()?.elapsed().ok()
}

/// As load(), `get` fetching a path under the search's files ("live", "<v>/same-<hash>.json").
fn load_with(dir: &Path, get: impl Fn(&str) -> Result<Vec<u8>>) -> Option<Same> {
    let (kept, name) = (dir.join("same.json"), dir.join("name"));
    let tried = dir.join("tried");
    let fresh = |p: &Path, within: Duration| age(p).is_some_and(|a| a < within);
    let read_kept = || -> Option<Same> {
        let file = std::fs::read_to_string(&name).ok()?;
        let data = std::fs::read(&kept).ok()?;
        checked(file.trim(), &data).ok()
    };
    if fresh(&name, FRESH) {
        // (Empty: the site had none, today.)
        if std::fs::read_to_string(&name).is_ok_and(|n| n.trim().is_empty()) {
            return None;
        }
        if let Some(s) = read_kept() {
            return Some(s);
        }
    }
    if fresh(&tried, RETRY) {
        return read_kept();
    }
    match fetch(&get, std::fs::read_to_string(&name).ok().as_deref().map(str::trim)) {
        Ok(Fetched::Same) => {
            keep(&name, std::fs::read(&name).unwrap_or_default().as_slice());
            read_kept()
        }
        Ok(Fetched::New(file, data, same)) => {
            keep(&kept, &data);
            keep(&name, file.as_bytes());
            let _ = std::fs::remove_file(&tried);
            Some(same)
        }
        Ok(Fetched::None) => {
            // The site has none now: none here either.
            let _ = std::fs::remove_file(&kept);
            keep(&name, b"");
            None
        }
        Err(_) => {
            keep(&tried, b"");
            read_kept()
        }
    }
}

enum Fetched {
    /// The one kept is the newest.
    Same,
    New(String, Vec<u8>, Same),
    None,
}

fn fetch(get: &impl Fn(&str) -> Result<Vec<u8>>, had: Option<&str>) -> Result<Fetched> {
    let live: serde_json::Value = serde_json::from_slice(&get("live")?).context("reading search/live")?;
    let (Some(v), file) = (live.get("v").and_then(|v| v.as_str()), live.get("same").and_then(|v| v.as_str())) else { bail!("search/live names no search") };
    let Some(file) = file else { return Ok(Fetched::None) };
    if !valid_name(file) || v.is_empty() || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("search/live names no file of its own: {file}");
    }
    if had == Some(file) {
        return Ok(Fetched::Same);
    }
    let data = get(&format!("{v}/{file}"))?;
    let same = checked(file, &data)?;
    Ok(Fetched::New(file.to_string(), data, same))
}

/// `same-<12 hex>.json`.
fn valid_name(file: &str) -> bool {
    file.strip_prefix("same-").and_then(|r| r.strip_suffix(".json")).is_some_and(|h| h.len() == 12 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// The file read, if its sha256 starts as its name says.
fn checked(file: &str, data: &[u8]) -> Result<Same> {
    if !valid_name(file) {
        bail!("not a same file: {file}");
    }
    let hash = &file["same-".len()..file.len() - ".json".len()];
    if !crate::catalog::sha256_hex(data).starts_with(hash) {
        bail!("{file} isn't what its name says");
    }
    let text: String = serde_json::from_slice(&data).with_context(|| format!("reading {file}"))?;
    Ok(Same::parse(&text))
}

fn keep(file: &Path, data: &[u8]) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let part = file.with_extension("part");
    if std::fs::write(&part, data).is_ok() {
        let _ = std::fs::rename(&part, file);
    }
}

/// A path under the search's files, from the site (gzipped on the way) or a folder.
fn get(from: &str, path: &str) -> Result<Vec<u8>> {
    if !(from.starts_with("https://") || from.starts_with("http://")) {
        let mut data = Vec::new();
        std::fs::File::open(Path::new(from).join(path))?.take(LIMIT).read_to_end(&mut data)?;
        return Ok(data);
    }
    let url = format!("{from}/{path}");
    let agent = crate::net::AgentBuilder::new().timeout_connect(Duration::from_secs(3)).timeout_read(Duration::from_secs(8)).build();
    let answer = agent.get(&url).set("Accept-Encoding", "gzip").call().map_err(|e| anyhow::anyhow!("fetching {url}: {e}"))?;
    if answer.status() != 200 {
        bail!("{url} answered {}", answer.status());
    }
    let gzipped = answer.header("Content-Encoding").is_some_and(|e| e.eq_ignore_ascii_case("gzip"));
    let mut data = Vec::new();
    answer.into_reader().take(LIMIT).read_to_end(&mut data)?;
    if gzipped {
        let mut plain = Vec::new();
        flate2::read::GzDecoder::new(data.as_slice()).take(LIMIT).read_to_end(&mut plain)?;
        return Ok(plain);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of namios.dev's file as it is (December 2026), and a -git build, which
    /// same_program.py never puts with another package.
    pub const FILE: &str = "firefox\tflathub:org.mozilla.firefox\tcask:firefox\nspotify\tflathub:com.spotify.Client\tcask:spotify\taur:spotify\nvscode\tflathub:com.visualstudio.code\tcask:visual-studio-code\taur:visual-studio-code-bin\nspotify-qt\taur:spotify-qt\ncask:spotify-soloist\taur:spotify-soloist-bin";

    fn file_named(text: &str) -> (String, Vec<u8>) {
        let data = serde_json::to_vec(text).unwrap();
        (format!("same-{}.json", &crate::catalog::sha256_hex(&data)[..12]), data)
    }

    #[test]
    fn a_program_is_each_sources_package_of_it_and_nothing_else() {
        let same = Same::parse(FILE);
        assert_eq!(same.len(), 5);
        let spotify = ["spotify", "flathub:com.spotify.Client", "cask:spotify", "aur:spotify"];
        for a in spotify {
            assert_eq!(same.program(a).unwrap(), spotify, "{a}");
        }
        // Like names, other programs: spotify-player, spotifyd; a -git build; the soloist's its own.
        for a in ["spotify-player", "spotifyd", "aur:spotify-git", "aur:spotify-player-git", "spotify-soloist"] {
            assert_eq!(same.program(a), None, "{a}");
        }
        assert_eq!(same.program("cask:spotify-soloist").unwrap(), ["cask:spotify-soloist", "aur:spotify-soloist-bin"]);
        // Where each computer installs from.
        let program = same.program("spotify").unwrap();
        assert_eq!(here(program, false, true), ["spotify", "flathub:com.spotify.Client", "aur:spotify"]);
        assert_eq!(here(program, false, false), ["spotify", "flathub:com.spotify.Client"]);
        assert_eq!(here(program, true, false), ["spotify", "cask:spotify"]);
        assert_eq!(here(same.program("cask:spotify-soloist").unwrap(), false, true), ["aur:spotify-soloist-bin"]);
    }

    fn item(attr: &str, source: Option<&str>) -> crate::query::Item {
        let mut i: crate::query::Item = crate::query::Item::bare(attr);
        i.source = source.map(String::from);
        i
    }

    #[test]
    fn each_result_of_a_program_gets_its_sources() {
        let same = Same::parse(FILE);
        let mut items = vec![item("spotify", None), item("spotifyd", None), item("flathub:com.spotify.Client", Some("flathub")), item("aur:spotify-git", Some("aur")), item("github:ada/p/packages/spotify", Some("community")), item("firefox", None)];
        add_to(&mut items, &same);
        let linux = if crate::aur::here().is_ok() { vec!["spotify", "flathub:com.spotify.Client", "aur:spotify"] } else { vec!["spotify", "flathub:com.spotify.Client"] };
        if crate::index::MAC {
            assert_eq!(items[0].same, ["spotify", "cask:spotify"]);
            assert!(items[2].same.is_empty(), "not a Mac's");
        } else {
            assert_eq!(items[0].same, linux);
            assert_eq!(items[2].same, linux);
            assert_eq!(items[5].same, ["firefox", "flathub:org.mozilla.firefox"]);
        }
        for n in [1, 3, 4] {
            assert!(items[n].same.is_empty(), "{}", items[n].attr);
        }
    }

    #[test]
    fn fetched_once_a_day_checked_and_kept_for_offline() {
        let dir = std::env::temp_dir().join(format!("nami-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (file, data) = file_named(FILE);
        let live = format!("{{\"v\": \"r1-r2\", \"same\": \"{file}\"}}");
        let asked = std::cell::RefCell::new(Vec::new());
        let site = |path: &str| -> Result<Vec<u8>> {
            asked.borrow_mut().push(path.to_string());
            match path {
                "live" => Ok(live.clone().into_bytes()),
                p if p == format!("r1-r2/{file}") => Ok(data.clone()),
                _ => bail!("404"),
            }
        };
        assert_eq!(load_with(&dir, site).unwrap().len(), 5);
        assert_eq!(*asked.borrow(), ["live".to_string(), format!("r1-r2/{file}")]);
        // Within a day: the kept one, nothing asked.
        asked.borrow_mut().clear();
        assert_eq!(load_with(&dir, site).unwrap().len(), 5);
        assert!(asked.borrow().is_empty());
        // A day on, offline: the kept one, however old; not tried again for an hour.
        let day_ago = std::time::SystemTime::now() - Duration::from_secs(25 * 3600);
        std::fs::File::options().write(true).open(dir.join("name")).unwrap().set_modified(day_ago).unwrap();
        let offline = |_: &str| -> Result<Vec<u8>> { bail!("offline") };
        assert_eq!(load_with(&dir, offline).unwrap().len(), 5);
        assert!(dir.join("tried").exists());
        assert_eq!(load_with(&dir, |_: &str| -> Result<Vec<u8>> { panic!("asked within the hour") }).unwrap().len(), 5);
        // Online again, the same file: only live asked.
        std::fs::remove_file(dir.join("tried")).unwrap();
        std::fs::File::options().write(true).open(dir.join("name")).unwrap().set_modified(day_ago).unwrap();
        asked.borrow_mut().clear();
        assert_eq!(load_with(&dir, site).unwrap().len(), 5);
        assert_eq!(*asked.borrow(), ["live"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_isnt_what_its_name_says_or_none_merges_nothing() {
        let dir = std::env::temp_dir().join(format!("nami-same-bad-{}", std::process::id()));
        let (file, _) = file_named(FILE);
        let (_, other) = file_named("spotify\taur:evil");
        for (live, data) in [
            (format!("{{\"v\": \"r1\", \"same\": \"{file}\"}}"), other.clone()),
            (format!("{{\"v\": \"r1\", \"same\": \"../../evil.json\"}}"), other.clone()),
            (format!("{{\"v\": \"../x\", \"same\": \"{file}\"}}"), other.clone()),
            ("{\"v\": \"r1\"}".to_string(), other.clone()),
            ("not json".to_string(), other.clone()),
        ] {
            let _ = std::fs::remove_dir_all(&dir);
            let got = load_with(&dir, |p: &str| if p == "live" { Ok(live.clone().into_bytes()) } else { Ok(data.clone()) });
            assert!(got.is_none(), "{live}");
        }
        // One kept, then the site has none: none.
        let _ = std::fs::remove_dir_all(&dir);
        let (file, data) = file_named(FILE);
        let live = format!("{{\"v\": \"r1\", \"same\": \"{file}\"}}");
        assert!(load_with(&dir, |p: &str| if p == "live" { Ok(live.clone().into_bytes()) } else { Ok(data.clone()) }).is_some());
        std::fs::File::options().write(true).open(dir.join("name")).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(25 * 3600)).unwrap();
        assert!(load_with(&dir, |_: &str| Ok(b"{\"v\": \"r2\"}".to_vec())).is_none());
        assert!(load_with(&dir, |_: &str| -> Result<Vec<u8>> { bail!("offline") }).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_serves_as_the_site() {
        let dir = std::env::temp_dir().join(format!("nami-same-folder-{}", std::process::id()));
        let (file, data) = file_named(FILE);
        std::fs::create_dir_all(dir.join("site/r1")).unwrap();
        std::fs::write(dir.join("site/live"), format!("{{\"v\": \"r1\", \"same\": \"{file}\"}}")).unwrap();
        std::fs::write(dir.join("site/r1").join(&file), data).unwrap();
        let from = dir.join("site").display().to_string();
        assert_eq!(load_with(&dir.join("cache"), |p: &str| get(&from, p)).unwrap().len(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
