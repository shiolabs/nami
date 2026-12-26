//! Whether nami builds an AUR package, as the last test of the AUR's most used packages found
//! (tests/aur-batch.sh, weekly on GitHub's runners: .github/workflows/aur.yml). A snapshot,
//! tested.json, is built into nami; NAMI_AUR_TESTED names another file (for tests, or a newer
//! report). `nami search` tags each package with it, `nami info` says it with the reason.

use std::collections::BTreeMap;

use serde::Deserialize;

/// How the tag of one that doesn't build starts; why comes after.
pub const FAILS: &str = "known not to build with nami";

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Tested {
    pub ok: bool,
    #[serde(default)]
    pub class: String,
    /// Why it doesn't build; for one built on Arch Linux, why nixpkgs' libraries didn't build it.
    #[serde(default)]
    pub reason: String,
    /// Built on Arch Linux, with Arch's libraries: the archive's day, how many of Arch's
    /// packages it has as its libraries, and its size.
    #[serde(default)]
    pub arch: Option<OnArch>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct OnArch {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub packages: u32,
    #[serde(default)]
    pub mb: u64,
}

#[derive(Debug, Default, Deserialize)]
pub struct Report {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub packages: BTreeMap<String, Tested>,
}

pub fn parse(text: &str) -> Report {
    serde_json::from_str(text).unwrap_or_default()
}

fn report() -> &'static Report {
    static R: std::sync::OnceLock<Report> = std::sync::OnceLock::new();
    R.get_or_init(|| match std::env::var_os("NAMI_AUR_TESTED") {
        Some(f) => parse(&std::fs::read_to_string(f).unwrap_or_default()),
        None => parse(include_str!("tested.json")),
    })
}

/// The last test of `name`, with that test's date and nami version.
pub fn of(name: &str) -> Option<(&'static Tested, &'static str, &'static str)> {
    let r = report();
    r.packages.get(name).map(|t| (t, r.date.as_str(), r.version.as_str()))
}

/// Why it doesn't build, in a few words: what search shows.
pub fn short(t: &Tested) -> &'static str {
    match t.class.as_str() {
        "timeout" => "takes too long to build",
        "not-x86_64" => "not for x86_64",
        "kernel" => "a Linux kernel",
        "vcs" => "a source nami can't pin",
        "dep-not-found" => "a dependency nami can't find",
        "arch-fallback" => "an Arch package that didn't fit",
        "source-fetch" => "a source that couldn't be fetched",
        "network-in-build" => "downloads during its build",
        "library-check" => "a library nami can't find",
        "aur-missing" => "gone from the AUR",
        "fails-on-arch" => "doesn't build on Arch Linux either",
        "too-big" => "a git repo too big to fetch",
        _ => "its build fails",
    }
}

/// The tag `nami search` shows.
pub fn tag(name: &str) -> Option<String> {
    of(name).map(|(t, _, _)| tag_of(t))
}

fn tag_of(t: &Tested) -> String {
    match (t.ok, &t.arch) {
        (true, None) => "builds with nami".to_string(),
        (true, Some(_)) => "built on Arch Linux, with Arch's libraries".to_string(),
        (false, _) => format!("{FAILS}: {}", short(t)),
    }
}

/// The line `nami info` and the question before an install show.
pub fn line(name: &str) -> Option<String> {
    of(name).map(|(t, date, version)| line_of(t, date, version))
}

fn line_of(t: &Tested, date: &str, version: &str) -> String {
    let when = match (date.is_empty(), version.is_empty()) {
        (false, false) => format!(" (tested {date}, nami {version})"),
        (false, true) => format!(" (tested {date})"),
        _ => String::new(),
    };
    if let (true, Some(a)) = (t.ok, &t.arch) {
        let stop = if t.reason.ends_with('…') { "" } else { "." };
        let why = if t.reason.is_empty() { String::new() } else { format!("nixpkgs' libraries didn't build it: {}{stop}\n", t.reason.trim_end_matches('.')) };
        format!("{why}Built with makepkg on Arch Linux (archive of {}), with {} of Arch's packages as its libraries: {} MB{when}.", a.date, a.packages, a.mb)
    } else if t.ok {
        format!("Builds with nami{when}.")
    } else if t.reason.is_empty() {
        format!("Known not to build with nami{when}: {}.", short(t))
    } else {
        format!("Known not to build with nami{when}: {} ({}).", short(t), t.reason.trim_end_matches('.'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_reads() {
        let r = parse(r#"{"date": "2026-12-10", "version": "0.26.1", "packages": {"a": {"ok": true}, "b": {"ok": false, "class": "network-in-build", "reason": "go: dial tcp: lookup proxy.golang.org"}}}"#);
        assert!(r.packages["a"].ok);
        assert_eq!(short(&r.packages["b"]), "downloads during its build");
        assert_eq!(parse("not json").packages.len(), 0);
        assert_eq!(tag_of(&r.packages["a"]), "builds with nami");
        assert_eq!(tag_of(&r.packages["b"]), "known not to build with nami: downloads during its build");
        assert_eq!(line_of(&r.packages["a"], "2026-12-10", "0.26.1"), "Builds with nami (tested 2026-12-10, nami 0.26.1).");
        assert_eq!(line_of(&r.packages["b"], "2026-12-10", ""), "Known not to build with nami (tested 2026-12-10): downloads during its build (go: dial tcp: lookup proxy.golang.org).");
    }

    #[test]
    fn one_built_on_arch_says_how() {
        let r = parse(r#"{"date": "2026-12-10", "version": "0.26.1", "packages": {"c": {"ok": true, "class": "built-on-arch", "reason": "a library nami can't find: libjvm.so", "arch": {"date": "2026-12-09", "packages": 38, "mb": 412}}}}"#);
        assert_eq!(tag_of(&r.packages["c"]), "built on Arch Linux, with Arch's libraries");
        assert_eq!(
            line_of(&r.packages["c"], "2026-12-10", ""),
            "nixpkgs' libraries didn't build it: a library nami can't find: libjvm.so.\nBuilt with makepkg on Arch Linux (archive of 2026-12-09), with 38 of Arch's packages as its libraries: 412 MB (tested 2026-12-10)."
        );
    }

    #[test]
    fn the_snapshot_reads() {
        let r = parse(include_str!("tested.json"));
        assert!(!r.packages.is_empty() && !r.date.is_empty(), "tested.json has results");
        assert!(r.packages.values().all(|t| t.ok || !t.class.is_empty()));
        // Each reason whole: cut, if at all, at a clause, or at a word with "…".
        for (name, t) in &r.packages {
            let words: Vec<&str> = t.reason.split_whitespace().collect();
            assert!(t.reason.chars().count() <= 240, "{name}: {}", t.reason);
            assert!(!matches!(words.last(), Some(&("neither" | "which" | "nor" | "by" | "the" | "a" | "of" | "for"))), "{name}: {}", t.reason);
        }
    }
}
