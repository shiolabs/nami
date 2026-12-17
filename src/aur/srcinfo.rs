//! .SRCINFO: what makepkg --printsrcinfo says of a PKGBUILD, as plain `key = value` lines. A
//! `pkgbase` section, then a `pkgname` section for each package it makes; a package's own
//! value of a key replaces the base's (`depends =` alone empties it). Arrays for one kind of
//! computer are `key_<arch>` (`source_x86_64`), added after the plain ones.

use std::collections::BTreeMap;

use anyhow::{bail, ensure, Result};

/// The only kind of computer AUR packages are built for here.
pub const CARCH: &str = "x86_64";

type Section = BTreeMap<String, Vec<String>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SrcInfo {
    pub pkgbase: String,
    base: Section,
    packages: Vec<(String, Section)>,
}

/// One file makepkg puts in $srcdir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// Its name in $srcdir.
    pub name: String,
    /// What the PKGBUILD says: an address, or a file next to it.
    pub location: String,
    pub kind: SourceKind,
    /// Hex, as the PKGBUILD gives them; None for SKIP or none given.
    pub sha256: Option<String>,
    pub sha512: Option<String>,
    pub b2: Option<String>,
    /// md5, sha1, sha224, sha384 (algorithm, hex): checked too. md5 and sha1 catch a swapped
    /// or broken download, not a maintainer who means harm.
    pub other: Vec<(&'static str, String)>,
}

impl SourceFile {
    /// Whether the PKGBUILD gives it a sum that can't be forged (not md5 or sha1).
    pub fn strong_sum(&self) -> bool {
        self.sha256.is_some() || self.sha512.is_some() || self.b2.is_some() || self.other.iter().any(|(a, _)| matches!(*a, "sha224" | "sha384"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKind {
    /// http(s) or ftp: fetched by nami before the build.
    Download,
    /// A file in the AUR repo, next to the PKGBUILD.
    Local,
    /// git+, svn+, hg+, bzr+, fossil+: a branch, not a fixed file.
    Vcs(String),
}

/// One package of a PKGBUILD, its values with the package's own put over the base's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Package {
    pub pkgbase: String,
    pub pkgname: String,
    pub pkgver: String,
    pub pkgrel: String,
    pub epoch: Option<String>,
    pub description: String,
    pub url: Option<String>,
    pub arch: Vec<String>,
    pub license: Vec<String>,
    pub depends: Vec<String>,
    /// What makepkg installs to build it: the base's depends and every package's of the
    /// PKGBUILD (libsoup-docs' are none, but its build is libsoup's).
    pub build_depends: Vec<String>,
    pub makedepends: Vec<String>,
    pub checkdepends: Vec<String>,
    pub optdepends: Vec<String>,
    pub provides: Vec<String>,
    pub conflicts: Vec<String>,
    pub install: Option<String>,
    pub sources: Vec<SourceFile>,
    /// noextract: names in $srcdir makepkg leaves as they are.
    pub noextract: Vec<String>,
    /// makepkg's options: `!strip` leaves programs as they are.
    pub options: Vec<String>,
    /// The packages the same PKGBUILD makes.
    pub split: Vec<String>,
}

impl Package {
    /// `[epoch:]pkgver-pkgrel`, as pacman says it.
    pub fn version(&self) -> String {
        match &self.epoch {
            Some(e) if !e.is_empty() && e != "0" => format!("{e}:{}-{}", self.pkgver, self.pkgrel),
            _ => format!("{}-{}", self.pkgver, self.pkgrel),
        }
    }

    /// For a store path's name: no `:`.
    pub fn store_version(&self) -> String {
        self.version().replace(':', "_")
    }
}

pub fn parse(text: &str) -> Result<SrcInfo> {
    let mut info = SrcInfo::default();
    let mut current: Option<usize> = None; // None: the base; Some(i): packages[i]
    let mut seen_base = false;
    // (A BOM from an editor isn't part of the first key; lines() takes CRLF too.)
    for (n, raw) in text.strip_prefix('\u{feff}').unwrap_or(text).lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { bail!(".SRCINFO line {}: {line:?} isn't key = value", n + 1) };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "pkgbase" => {
                ensure!(!seen_base, ".SRCINFO has two pkgbase lines");
                seen_base = true;
                info.pkgbase = value.to_string();
                current = None;
            }
            "pkgname" => {
                ensure!(seen_base, ".SRCINFO: pkgname before pkgbase");
                ensure!(valid_name(value), ".SRCINFO: {value:?} isn't a package name");
                info.packages.push((value.to_string(), Section::new()));
                current = Some(info.packages.len() - 1);
            }
            _ => {
                ensure!(seen_base, ".SRCINFO: {key} before pkgbase");
                let section = match current {
                    None => &mut info.base,
                    Some(i) => &mut info.packages[i].1,
                };
                // Kept when empty: `depends =` in a package empties the base's, and an empty
                // sum (`sha256sums =`) still holds its source's place. Readers leave them out.
                section.entry(key.to_string()).or_default().push(value.to_string());
            }
        }
    }
    ensure!(valid_name(&info.pkgbase), ".SRCINFO has no pkgbase");
    ensure!(!info.packages.is_empty(), ".SRCINFO names no package (pkgname)");
    Ok(info)
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && !n.starts_with(['-', '.']) && n.len() <= 200 && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"@._+-".contains(&b))
}

impl SrcInfo {
    pub fn names(&self) -> Vec<String> {
        self.packages.iter().map(|(n, _)| n.clone()).collect()
    }

    /// The values of `key` for package `pkg`: its own, else the base's. Overriding keys
    /// replace the base's whole array, as makepkg does.
    fn values(&self, pkg: &Section, key: &str) -> Vec<String> {
        let mut out = match pkg.get(key) {
            Some(v) => v.clone(),
            None => self.base.get(key).cloned().unwrap_or_default(),
        };
        let arch_key = format!("{key}_{CARCH}");
        out.extend(match pkg.get(&arch_key) {
            Some(v) => v.clone(),
            None => self.base.get(&arch_key).cloned().unwrap_or_default(),
        });
        out.retain(|v| !v.is_empty());
        out
    }

    fn one(&self, pkg: &Section, key: &str) -> Option<String> {
        self.values(pkg, key).into_iter().next()
    }

    /// The package `name` makes, or the PKGBUILD's only one.
    pub fn package(&self, name: &str) -> Result<Package> {
        let Some((pkgname, own)) = self.packages.iter().find(|(n, _)| n == name) else {
            bail!("{} makes {}, not {name}", self.pkgbase, self.names().join(", "));
        };
        // Sources and their sums are the base's alone: makepkg fetches them once for every package.
        let base = &self.base;
        let get = |k: &str| -> Vec<String> {
            let mut v = base.get(k).cloned().unwrap_or_default();
            v.extend(base.get(&format!("{k}_{CARCH}")).cloned().unwrap_or_default());
            v.retain(|v| !v.is_empty());
            v
        };
        let plain_sources = base.get("source").cloned().unwrap_or_default();
        let arch_sources = base.get(&format!("source_{CARCH}")).cloned().unwrap_or_default();
        let sums_for = |algo: &str| -> Result<Vec<Option<String>>> {
            let mut out = Vec::new();
            for (list, n) in [(base.get(&format!("{algo}sums")), plain_sources.len()), (base.get(&format!("{algo}sums_{CARCH}")), arch_sources.len())] {
                match list {
                    Some(l) => {
                        ensure!(l.len() == n, "{}'s {algo}sums has {} entries for {n} sources", self.pkgbase, l.len());
                        out.extend(l.iter().map(|s| (!s.is_empty() && !s.eq_ignore_ascii_case("SKIP")).then(|| s.to_lowercase())));
                    }
                    None => out.extend(std::iter::repeat_n(None, n)),
                }
            }
            Ok(out)
        };
        let (sha256, sha512, b2, md5, sha1, sha224, sha384) = (sums_for("sha256")?, sums_for("sha512")?, sums_for("b2")?, sums_for("md5")?, sums_for("sha1")?, sums_for("sha224")?, sums_for("sha384")?);
        let mut sources = Vec::new();
        for (i, s) in plain_sources.iter().chain(&arch_sources).enumerate() {
            if s.is_empty() {
                continue;
            }
            let (name, location) = split_source(s);
            let kind = kind_of(location);
            let hex = |v: &[Option<String>]| v[i].clone();
            let other = [("md5", &md5), ("sha1", &sha1), ("sha224", &sha224), ("sha384", &sha384)];
            sources.push(SourceFile {
                name,
                location: location.to_string(),
                kind,
                sha256: hex(&sha256),
                sha512: hex(&sha512),
                b2: hex(&b2),
                other: other.into_iter().filter_map(|(a, v)| v[i].clone().map(|h| (a, h))).collect(),
            });
        }
        for s in &sources {
            let given = [("sha256", &s.sha256), ("sha512", &s.sha512), ("b2", &s.b2)].into_iter().filter_map(|(a, v)| v.as_ref().map(|h| (a, h)));
            for (algo, h) in given.chain(s.other.iter().map(|(a, h)| (*a, h))) {
                let len = super::sums::hex_len(algo);
                ensure!(h.len() == len && h.bytes().all(|b| b.is_ascii_hexdigit()), "{}: {algo}sum {h:?} of {} isn't {len} hex digits", self.pkgbase, s.name);
            }
            ensure!(!s.name.is_empty() && !s.name.contains('/') && s.name != "." && s.name != "..", "{}: a source named {:?}", self.pkgbase, s.name);
        }
        let epoch = self.one(own, "epoch");
        let p = Package {
            pkgbase: self.pkgbase.clone(),
            pkgname: pkgname.clone(),
            pkgver: self.one(base, "pkgver").unwrap_or_default(),
            pkgrel: self.one(base, "pkgrel").unwrap_or_default(),
            epoch: epoch.or_else(|| self.one(base, "epoch")),
            description: self.one(own, "pkgdesc").unwrap_or_default(),
            url: self.one(own, "url"),
            arch: self.values(own, "arch"),
            license: self.values(own, "license"),
            depends: self.values(own, "depends"),
            build_depends: {
                // (Not one the same PKGBUILD makes: a sibling's dependency on another.)
                let names = self.names();
                let mut all: Vec<String> = get("depends").into_iter().filter(|d| !names.iter().any(|n| n == dep_name(d))).collect();
                for (_, s) in &self.packages {
                    for d in self.values(s, "depends") {
                        if !all.contains(&d) && !names.iter().any(|n| n == dep_name(&d)) {
                            all.push(d);
                        }
                    }
                }
                all
            },
            makedepends: get("makedepends"),
            checkdepends: get("checkdepends"),
            optdepends: self.values(own, "optdepends"),
            provides: self.values(own, "provides"),
            conflicts: self.values(own, "conflicts"),
            install: self.one(own, "install"),
            sources,
            noextract: get("noextract"),
            options: self.values(own, "options"),
            split: self.names(),
        };
        ensure!(!p.pkgver.is_empty() && !p.pkgrel.is_empty(), "{}: .SRCINFO has no pkgver or pkgrel", self.pkgbase);
        let bad = |s: &str| s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || "._+~".contains(c));
        ensure!(!bad(&p.pkgver) && !bad(&p.pkgrel), "{}: version {:?} isn't one nami takes", self.pkgbase, p.version());
        Ok(p)
    }
}

/// `name::url` -> (name, url); else the name makepkg gives it: the address's last part
/// without a #fragment, or a repo's name without ?query or .git.
pub fn split_source(s: &str) -> (String, &str) {
    if let Some((name, location)) = s.split_once("::") {
        return (name.to_string(), location);
    }
    let mut path = s.split('#').next().unwrap_or(s);
    let vcs = matches!(kind_of(s), SourceKind::Vcs(_));
    if vcs {
        // (`repo.git?signed`: makepkg's name is `repo`.)
        path = path.split('?').next().unwrap_or(path);
    }
    let path = path.trim_end_matches('/');
    let mut name = path.rsplit('/').next().unwrap_or(path).to_string();
    if vcs {
        name = name.trim_end_matches(".git").to_string();
    }
    (name, s)
}

fn kind_of(location: &str) -> SourceKind {
    let Some((proto, _)) = location.split_once("://") else { return SourceKind::Local };
    match proto.split_once('+') {
        Some((vcs, _)) => SourceKind::Vcs(vcs.to_string()),
        None if ["git", "svn", "hg", "bzr", "fossil"].contains(&proto) => SourceKind::Vcs(proto.to_string()),
        None if ["http", "https", "ftp"].contains(&proto) => SourceKind::Download,
        None if proto == "file" => SourceKind::Local,
        None => SourceKind::Vcs(proto.to_string()),
    }
}

/// What a git source follows: makepkg's `#branch=`, `#tag=`, `#commit=` (or none: the
/// repo's default branch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitRef {
    Head,
    Branch(String),
    Tag(String),
    Commit(String),
}

/// A git source (`git+https://host/repo.git#tag=v1?signed`): the address git fetches, and
/// what it follows. None for another kind of source, or a fragment makepkg doesn't know.
pub fn git_source(location: &str) -> Option<(String, GitRef)> {
    let rest = match location.strip_prefix("git+") {
        Some(r) => r,
        None if location.starts_with("git://") => location,
        None => return None,
    };
    let (url, fragment) = match rest.split_once('#') {
        Some((u, f)) => (u, Some(f)),
        None => (rest.split('?').next().unwrap_or(rest), None),
    };
    // `?signed` after the fragment: makepkg checks the tag's or commit's signature. nami
    // pins the commit itself, which names everything in it.
    let fragment = fragment.map(|f| f.split('?').next().unwrap_or(f));
    let r = match fragment.and_then(|f| f.split_once('=')) {
        None if fragment.is_none_or(str::is_empty) => GitRef::Head,
        Some(("branch", b)) if !b.is_empty() => GitRef::Branch(b.to_string()),
        Some(("tag", t)) if !t.is_empty() => GitRef::Tag(t.to_string()),
        Some(("commit", c)) if c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit()) => GitRef::Commit(c.to_lowercase()),
        _ => return None,
    };
    let ok = ["https://", "http://", "git://"].iter().any(|p| url.starts_with(p)) && !url.contains(char::is_whitespace);
    ok.then(|| (url.to_string(), r))
}

/// `foo>=1.2` -> `foo`; `libfoo.so=3-64` stays a library's name with its version.
pub fn dep_name(dep: &str) -> &str {
    let end = dep.find(['<', '>', '=']).unwrap_or(dep.len());
    dep[..end].trim()
}

/// `libfoo.so=3-64` -> `libfoo.so.3`: the library file a soname dependency names.
pub fn soname_of(dep: &str) -> Option<String> {
    let (name, rest) = dep.split_once(".so")?;
    let version = rest.strip_prefix('=').map(|v| v.rsplit_once('-').map_or(v, |(v, _)| v));
    match version {
        Some(v) if !v.is_empty() => Some(format!("{name}.so.{v}")),
        _ if rest.is_empty() => Some(format!("{name}.so")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VSCODE: &str = "pkgbase = visual-studio-code-bin
\tpkgdesc = Visual Studio Code (vscode)
\tpkgver = 1.150.0
\tpkgrel = 1
\turl = https://code.visualstudio.com/
\tinstall = visual-studio-code-bin.install
\tarch = x86_64
\tarch = aarch64
\tlicense = custom: commercial
\tdepends = libxkbfile
\tdepends = gtk3
\tdepends = nss>=3.0
\toptdepends = glib2: Needed for move to trash
\tprovides = code
\tconflicts = code
\tsource = visual-studio-code-bin.desktop
\tsource = code-url-handler.desktop
\tsha256sums = 3b5c0b3a1d8d4fcae0b0d5c0f6d7a7d4e5d0b0d1d7f6d0c1b3b5c0d5e6f7a8b9
\tsha256sums = SKIP
\tsource_x86_64 = code_x64_1.150.0.tar.gz::https://update.code.visualstudio.com/1.150.0/linux-x64/stable
\tsha256sums_x86_64 = aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899
\tsource_aarch64 = code_arm64_1.150.0.tar.gz::https://update.code.visualstudio.com/1.150.0/linux-arm64/stable
\tsha256sums_aarch64 = 1111111111111111111111111111111111111111111111111111111111111111

pkgname = visual-studio-code-bin
";

    #[test]
    fn a_bin_package_reads() {
        let info = parse(VSCODE).unwrap();
        let p = info.package("visual-studio-code-bin").unwrap();
        assert_eq!(p.version(), "1.150.0-1");
        assert_eq!(p.depends, ["libxkbfile", "gtk3", "nss>=3.0"]);
        assert_eq!(p.install.as_deref(), Some("visual-studio-code-bin.install"));
        assert_eq!(p.optdepends, ["glib2: Needed for move to trash"]);
        // This computer's sources after the plain ones; another computer's left out.
        let names: Vec<&str> = p.sources.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["visual-studio-code-bin.desktop", "code-url-handler.desktop", "code_x64_1.150.0.tar.gz"]);
        assert_eq!(p.sources[0].kind, SourceKind::Local);
        assert_eq!(p.sources[1].sha256, None, "SKIP is no sum");
        assert_eq!(p.sources[2].kind, SourceKind::Download);
        assert_eq!(p.sources[2].location, "https://update.code.visualstudio.com/1.150.0/linux-x64/stable");
        assert_eq!(p.sources[2].sha256.as_deref(), Some("aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899"));
        assert!(info.package("code").unwrap_err().to_string().contains("makes visual-studio-code-bin, not code"));
    }

    #[test]
    fn a_split_package_has_its_own_values() {
        let text = "pkgbase = foo\n\tpkgver = 2.0\n\tpkgrel = 3\n\tepoch = 1\n\tdepends = glibc\n\tmakedepends = cmake\n\tsource = https://x.org/foo-2.0.tar.xz\n\tb2sums = "
            .to_string()
            + &"ab".repeat(64)
            + "\n\npkgname = foo\n\tdepends = glibc\n\tdepends = zlib\n\npkgname = foo-docs\n\tdepends = \n\tarch = any\n";
        let info = parse(&text).unwrap();
        assert_eq!(info.names(), ["foo", "foo-docs"]);
        let foo = info.package("foo").unwrap();
        assert_eq!(foo.depends, ["glibc", "zlib"]);
        assert_eq!(foo.makedepends, ["cmake"]);
        assert_eq!(foo.version(), "1:2.0-3");
        assert_eq!(foo.store_version(), "1_2.0-3");
        assert_eq!(foo.sources[0].b2.as_deref(), Some(&*"ab".repeat(64)));
        let docs = info.package("foo-docs").unwrap();
        assert!(docs.depends.is_empty(), "`depends =` empties the base's");
        assert_eq!(docs.build_depends, ["glibc", "zlib"], "its build is the base's");
        let text = "pkgbase = g\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = x86_64\n\npkgname = g-dkms\n\tdepends = g-firmware\n\tdepends = dkms\n\npkgname = g-firmware\n";
        let g = parse(text).unwrap().package("g-firmware").unwrap();
        assert_eq!(g.build_depends, ["dkms"], "not a package the same PKGBUILD makes");
        assert_eq!(docs.arch, ["any"]);
        assert_eq!(docs.split, ["foo", "foo-docs"]);
    }

    #[test]
    fn sources_and_dependencies_by_their_names() {
        assert_eq!(split_source("https://x.org/a/foo-1.tar.gz"), ("foo-1.tar.gz".to_string(), "https://x.org/a/foo-1.tar.gz"));
        assert_eq!(split_source("bar.tgz::https://x.org/dl?id=3"), ("bar.tgz".to_string(), "https://x.org/dl?id=3"));
        assert_eq!(split_source("git+https://github.com/a/yay.git#tag=v1").0, "yay");
        assert_eq!(kind_of("git+https://github.com/a/yay.git"), SourceKind::Vcs("git".into()));
        assert_eq!(kind_of("svn://x"), SourceKind::Vcs("svn".into()));
        assert_eq!(kind_of("fix.patch"), SourceKind::Local);
        assert_eq!(dep_name("nss>=3.0"), "nss");
        assert_eq!(dep_name("go>=2:1.26"), "go");
        assert_eq!(soname_of("libcurl.so=4-64").as_deref(), Some("libcurl.so.4"));
        assert_eq!(soname_of("libalpm.so"), Some("libalpm.so".into()));
        assert_eq!(soname_of("gtk3"), None);
    }

    #[test]
    fn what_a_git_source_follows() {
        assert_eq!(git_source("git+https://github.com/a/yay.git"), Some(("https://github.com/a/yay.git".into(), GitRef::Head)));
        assert_eq!(git_source("git+https://github.com/a/yay.git#branch=dev"), Some(("https://github.com/a/yay.git".into(), GitRef::Branch("dev".into()))));
        assert_eq!(git_source("git+https://x.org/r#tag=v1.2?signed"), Some(("https://x.org/r".into(), GitRef::Tag("v1.2".into()))));
        assert_eq!(git_source("git+https://x.org/r#commit=ABCDEF0123"), Some(("https://x.org/r".into(), GitRef::Commit("abcdef0123".into()))));
        assert_eq!(git_source("git://anongit.x.org/r.git"), Some(("git://anongit.x.org/r.git".into(), GitRef::Head)));
        assert_eq!(git_source("git+https://x.org/r?signed"), Some(("https://x.org/r".into(), GitRef::Head)));
        assert_eq!(git_source("git+https://x.org/r#revision=3"), None, "svn's word, not git's");
        assert_eq!(git_source("git+file:///etc"), None);
        assert_eq!(git_source("git+ssh://x.org/r"), None, "needs someone's key");
        assert_eq!(git_source("svn+https://x.org/r"), None);
        assert_eq!(git_source("https://x.org/a.tar.gz"), None);
    }

    #[test]
    fn mismatched_sums_and_bad_names_are_refused() {
        let text = "pkgbase = foo\n\tpkgver = 1\n\tpkgrel = 1\n\tsource = a.patch\n\tsource = b.patch\n\tsha256sums = SKIP\npkgname = foo\n";
        assert!(parse(text).unwrap().package("foo").unwrap_err().to_string().contains("1 entries for 2 sources"));
        assert!(parse("pkgbase = foo\n\tpkgver = 1\n").unwrap_err().to_string().contains("names no package"));
        assert!(parse("pkgbase = Foo\npkgname = Foo\n").is_err());
        let evil = "pkgbase = foo\n\tpkgver = $(rm -rf /)\n\tpkgrel = 1\npkgname = foo\n";
        assert!(parse(evil).unwrap().package("foo").is_err());
        let up = "pkgbase = foo\n\tpkgver = 1\n\tpkgrel = 1\n\tsource = ../../etc/passwd::https://x/y\npkgname = foo\n";
        assert!(parse(up).unwrap().package("foo").is_err());
        let short = "pkgbase = foo\n\tpkgver = 1\n\tpkgrel = 1\n\tsource = https://x/a.tgz\n\tmd5sums = abc\npkgname = foo\n";
        assert!(parse(short).unwrap().package("foo").unwrap_err().to_string().contains("isn't 32 hex digits"));
    }

    // Real .SRCINFOs from the AUR, as fetched.
    const BRAVE: &str = include_str!("testdata/brave-bin.SRCINFO");
    const NVIDIA: &str = include_str!("testdata/nvidia-470xx-utils.SRCINFO");
    const SPOTIFY: &str = include_str!("testdata/spotify.SRCINFO");

    #[test]
    fn real_srcinfos_read() {
        // source_x86_64 with its own sums, an epoch, another computer's left out.
        let brave = parse(BRAVE).unwrap().package("brave-bin").unwrap();
        assert_eq!(brave.version(), "1:1.101.63-1");
        assert_eq!(brave.sources.len(), 3);
        assert_eq!(brave.sources[2].name, "brave-bin-1.101.63-x86_64.zip");
        assert_eq!(brave.sources[2].sha256.as_deref(), Some("4c0803ed1ef38a8a15d5bf06e2cace6ef27d4eb0456968910e20266b0e6509f4"));
        assert_eq!(brave.provides, ["brave=1.101.63", "brave-browser"]);
        // A split PKGBUILD: three packages, sha512sums for every source.
        let info = parse(NVIDIA).unwrap();
        assert_eq!(info.names(), ["nvidia-470xx-utils", "opencl-nvidia-470xx", "nvidia-470xx-dkms"]);
        let dkms = info.package("nvidia-470xx-dkms").unwrap();
        assert_eq!(dkms.depends, ["dkms", "nvidia-470xx-utils=470.256.02", "libglvnd"]);
        assert_eq!(dkms.version(), "470.256.02-8.05");
        assert!(dkms.sources.iter().all(|s| s.sha512.is_some() && s.strong_sum()));
        assert!(!dkms.build_depends.iter().any(|d| d.starts_with("nvidia-470xx-utils")), "its sibling isn't a build dependency");
        assert_eq!(info.package("opencl-nvidia-470xx").unwrap().depends, ["zlib"]);
        // Sources over plain http, three with SKIP.
        let spotify = parse(SPOTIFY).unwrap().package("spotify").unwrap();
        assert_eq!(spotify.version(), "1:1.3.12.2781-1");
        assert!(spotify.sources[0].location.starts_with("http://") && spotify.sources[0].sha512.is_some());
        assert_eq!(spotify.sources.iter().filter(|s| !s.strong_sum()).count(), 3);
    }

    #[test]
    fn odd_but_valid_srcinfos() {
        let b2 = "cd".repeat(64);
        let sha512 = "ef".repeat(64);
        let md5 = "0123456789abcdef0123456789abcdef";
        // A BOM, CRLF ends, an empty sum element, several sum arrays together, source_x86_64
        // with b2sums and sha512sums, a file:// source, a package overriding depends_x86_64.
        let text = format!(
            "\u{feff}pkgbase = foo\r\n\tpkgver = 1.0\r\n\tpkgrel = 2\r\n\tepoch = 3\r\n\tdepends = base-dep\r\n\tdepends_x86_64 = arch-dep\r\n\
             \tsource = a.patch\r\n\tsource = file:///srv/b.patch\r\n\tsha256sums = SKIP\r\n\tsha256sums = \r\n\tmd5sums = {md5}\r\n\tmd5sums = SKIP\r\n\
             \tsource_x86_64 = https://x.org/foo-x64.tar.gz\r\n\tb2sums_x86_64 = {b2}\r\n\tsha512sums_x86_64 = {sha512}\r\n\r\n\
             pkgname = foo\r\n\r\npkgname = foo-extra\r\n\tdepends_x86_64 = own-dep\r\n"
        );
        let info = parse(&text).unwrap();
        assert_eq!(info.pkgbase, "foo");
        let foo = info.package("foo").unwrap();
        assert_eq!(foo.version(), "3:1.0-2");
        assert_eq!(foo.depends, ["base-dep", "arch-dep"]);
        let names: Vec<&str> = foo.sources.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["a.patch", "b.patch", "foo-x64.tar.gz"]);
        assert_eq!(foo.sources[0].other, [("md5", md5.to_string())]);
        assert!(!foo.sources[0].strong_sum());
        assert_eq!((foo.sources[1].sha256.as_ref(), foo.sources[1].kind.clone()), (None, SourceKind::Local), "an empty sum is none");
        assert_eq!(foo.sources[2].b2.as_deref(), Some(&*b2));
        assert_eq!(foo.sources[2].sha512.as_deref(), Some(&*sha512));
        assert_eq!(foo.sources[2].sha256, None, "plain sums aren't the x86_64 sources'");
        let extra = info.package("foo-extra").unwrap();
        assert_eq!(extra.depends, ["base-dep", "own-dep"], "its own depends_x86_64 replaces the base's; the base's depends stay");
        // A git source with a query and no fragment: makepkg's name has neither.
        assert_eq!(split_source("git+https://x.org/r/repo.git?signed").0, "repo");
        assert_eq!(split_source("git+https://x.org/r/repo.git#tag=v1?signed").0, "repo");
        assert_eq!(split_source("https://x.org/dl/foo.tar.gz").0, "foo.tar.gz");
    }
}
