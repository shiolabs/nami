//! An AUR package's dependencies by Arch's names, as nixpkgs' packages first: arch_names.yaml,
//! then the same name in the catalog, then a library's file by its name. What nixpkgs doesn't
//! have is another AUR package or Arch's own package (mod.rs decides which).

use std::collections::BTreeMap;

use serde::Deserialize;

use super::srcinfo::{dep_name, soname_of};

#[derive(Deserialize)]
struct Names {
    packages: BTreeMap<String, Option<String>>,
}

fn table() -> &'static BTreeMap<String, Option<String>> {
    static NAMES: std::sync::OnceLock<Names> = std::sync::OnceLock::new();
    &NAMES.get_or_init(|| serde_yaml::from_str(include_str!("arch_names.yaml")).expect("arch_names.yaml")).packages
}

/// nixpkgs' package that comes with another for a build, as Arch's one package has both: rust
/// is cargo and rustc, meson runs ninja, wayland has wayland-scanner, mesa has libgbm, fftw has
/// its float and long double builds, extra-cmake-modules (KDE's) needs cmake, clang has libclang
/// (bindgen's), gtk-doc and
/// xmlto DocBook's stylesheets and DTDs (Arch's depend on them; nixpkgs' are given them apart).
pub const COMPANIONS: &[(&str, &str)] = &[
    ("cargo", "rustc"), ("rustc", "cargo"), ("meson", "ninja"), ("wayland", "wayland-scanner"), ("mesa", "libgbm"), ("fftw", "fftwFloat"), ("fftw", "fftwLongDouble"),
    ("kdePackages.extra-cmake-modules", "cmake"), ("clang", "libclang.lib"), ("gtk-doc", "docbook-xsl-nons"), ("gtk-doc", "docbook_xml_dtd_43"), ("xmlto", "docbook-xsl-nons"), ("xmlto", "docbook_xml_dtd_45"),
];

/// The libraries in Arch's build root whatever a PKGBUILD names: base-devel's own (pacman's
/// curl, openssl, gpgme and archives; gnupg's libgcrypt and gnutls; bash's readline and
/// ncurses; coreutils' acl; gcc's gmp), as nixpkgs names them. makepkg builds have their
/// headers and m4 macros; PKGBUILDs take them as there.
pub const BUILD_ROOT: &[&str] = &[
    "zlib", "ncurses", "readline", "openssl", "curl", "bzip2", "xz", "zstd", "lz4", "expat", "libxcrypt", "acl", "attr", "libarchive", "libxml2",
    "libgcrypt", "libgpg-error", "gpgme", "gnutls", "sqlite", "gmp", "libffi", "pcre2",
];

/// nixpkgs' package of a Qt library (`libQt6Quick3D.so.6`: qt6.qtquick3d, `libQt5Qml.so.5`:
/// libsForQt5.qtdeclarative), where `has` says the catalog has it.
pub fn qt_module(soname: &str, has: &dyn Fn(&str) -> bool) -> Option<String> {
    let rest = soname.strip_prefix("libQt")?;
    // (`libQt` alone, or a non-ASCII letter after it: no Qt module.)
    let (major, rest) = (rest.get(..1)?, rest.get(1..)?);
    let module = rest.split(".so").next()?;
    let set = match major {
        "6" => "qt6",
        "5" => "libsForQt5",
        _ => return None,
    };
    // Module names to the repository each is in, by prefix: the longest first.
    const IN: &[(&str, &str)] = &[
        ("Quick3D", "qtquick3d"), ("QuickControls2", "qtdeclarative"), ("QuickWidgets", "qtdeclarative"), ("QuickTemplates2", "qtdeclarative"),
        ("QuickShapes", "qtdeclarative"), ("QuickParticles", "qtdeclarative"), ("QuickTest", "qtdeclarative"), ("QuickDialogs2", "qtdeclarative"),
        ("QuickLayouts", "qtdeclarative"), ("QuickEffects", "qtdeclarative"), ("QuickTimeline", "qtquicktimeline"), ("Quick", "qtdeclarative"),
        ("Qml", "qtdeclarative"), ("LabsQml", "qtdeclarative"), ("Labs", "qtdeclarative"), ("3D", "qt3d"),
        ("WaylandClient", "qtwayland"), ("WaylandCompositor", "qtwayland"), ("WaylandEgl", "qtwayland"), ("WlShell", "qtwayland"), ("WaylandShell", "qtwayland"),
        ("Bodymovin", "qtlottie"), ("Multimedia", "qtmultimedia"), ("SpatialAudio", "qtmultimedia"), ("WebEngine", "qtwebengine"), ("Pdf", "qtwebengine"),
        ("WebChannel", "qtwebchannel"), ("WebSockets", "qtwebsockets"), ("WebView", "qtwebview"), ("Svg", "qtsvg"), ("SerialPort", "qtserialport"),
        ("SerialBus", "qtserialbus"), ("Positioning", "qtpositioning"), ("Location", "qtlocation"), ("Charts", "qtcharts"), ("DataVisualization", "qtdatavis3d"),
        ("Graphs", "qtgraphs"), ("VirtualKeyboard", "qtvirtualkeyboard"), ("ShaderTools", "qtshadertools"), ("Core5Compat", "qt5compat"),
        ("TextToSpeech", "qtspeech"), ("Sensors", "qtsensors"), ("Bluetooth", "qtconnectivity"), ("Nfc", "qtconnectivity"), ("RemoteObjects", "qtremoteobjects"),
        ("Scxml", "qtscxml"), ("StateMachine", "qtscxml"), ("Designer", "qttools"), ("Help", "qttools"), ("UiTools", "qttools"), ("Network", "qtbase"),
        ("Core", "qtbase"), ("Gui", "qtbase"), ("Widgets", "qtbase"), ("DBus", "qtbase"), ("XcbQpa", "qtbase"), ("OpenGL", "qtbase"), ("EglFS", "qtbase"),
        ("PrintSupport", "qtbase"), ("Sql", "qtbase"), ("Test", "qtbase"), ("Xml", "qtbase"), ("Concurrent", "qtbase"), ("X11Extras", "qtx11extras"),
        ("Script", "qtscript"), ("WebKit", "qtwebkit"),
    ];
    let repo = IN.iter().find(|(prefix, _)| module.starts_with(prefix)).map(|(_, r)| *r)?;
    let attr = format!("{set}.{repo}");
    has(&attr).then_some(attr)
}

/// What an Arch dependency is here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mapped {
    /// Every build has it (glibc, base-devel's tools).
    Nothing,
    /// nixpkgs' package, as a nami file names it (`libgcc.lib` for an output).
    Nix(String),
    /// A library by its file (`libcurl.so.4`), to look for by that.
    Library(String),
    /// Not nixpkgs' by any name nami knows: the AUR's or Arch's.
    Elsewhere(String),
}

/// `has`: whether the catalog has a package (`attr` or `attr.output`).
pub fn map(dep: &str, has: &dyn Fn(&str) -> bool) -> Mapped {
    let name = dep_name(dep);
    if name.contains(".so") {
        return match soname_of(dep) {
            Some(lib) => Mapped::Library(lib),
            None => Mapped::Elsewhere(name.to_string()),
        };
    }
    // A kernel module, as Arch's kernels provide them (NTSYNC-MODULE, WIREGUARD-MODULE): the
    // computer's kernel has it or not; nothing to install.
    if name.ends_with("-MODULE") || name.ends_with("-MODULES") {
        return Mapped::Nothing;
    }
    if let Some(entry) = table().get(name) {
        return match entry {
            None => Mapped::Nothing,
            Some(attr) if has(attr) => Mapped::Nix(attr.clone()),
            Some(_) => Mapped::Elsewhere(name.to_string()),
        };
    }
    for candidate in candidates(name) {
        if has(&candidate) {
            return Mapped::Nix(candidate);
        }
    }
    Mapped::Elsewhere(name.to_string())
}

/// The names nixpkgs may give Arch's `name`: the same, python-foo as python3Packages.foo,
/// perl-foo as perlPackages, a -bin or -git package's plain name never (that's another build).
fn candidates(name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    // nixpkgs writes many with _ where Arch has - (libcap-ng, nlohmann-json).
    if name.contains('-') && !name.starts_with("python-") && !name.starts_with("perl-") {
        out.push(name.replace('-', "_"));
    }
    // A Qt module by Arch's name (qt5-x11extras: libsForQt5.qtx11extras, qt6-speech: qt6.qtspeech).
    if let Some(m) = name.strip_prefix("qt5-") {
        out.push(format!("libsForQt5.qt{}", m.replace('-', "")));
    }
    if let Some(m) = name.strip_prefix("qt6-") {
        out.push(format!("qt6.qt{}", m.replace('-', "")));
    }
    // A version written on, as nixpkgs puts it after a _ (electron45: electron_45).
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if stem.len() > 1 && stem.len() < name.len() && stem.ends_with(|c: char| c.is_ascii_alphabetic()) {
        out.push(format!("{stem}_{}", &name[stem.len()..]));
    }
    if let Some(m) = name.strip_prefix("python-") {
        out.push(format!("python3Packages.{m}"));
        out.push(format!("python3Packages.{}", m.replace('-', "_")));
    }
    if let Some(m) = name.strip_prefix("perl-") {
        let camel: String = m.split('-').map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
        }).collect();
        out.push(format!("perlPackages.{camel}"));
    }
    // KDE's (Frameworks, Plasma, Gear: kconfig, kirigami, breeze), which nixpkgs keeps in
    // kdePackages; Arch's Qt 5 build of one ends in 5 (kpackage5), libsForQt5's.
    if !name.starts_with("python-") && !name.starts_with("perl-") && !name.starts_with("qt") {
        out.push(format!("kdePackages.{name}"));
        if let Some(stem) = name.strip_suffix('5').filter(|s| s.len() > 1) {
            out.push(format!("libsForQt5.{stem}"));
        }
    }
    // An X.Org program by Arch's name (xorg-xrdb: xrdb).
    if let Some(m) = name.strip_prefix("xorg-") {
        out.push(m.to_string());
    }
    // A library Arch names with lib before it, nixpkgs without (libinih: inih, libsoxr: soxr).
    if let Some(m) = name.strip_prefix("lib").filter(|m| m.len() > 2 && !name.starts_with("lib32-")) {
        out.push(m.to_string());
        out.push(format!("kdePackages.{m}"));
    }
    // Arch's lib32-, -git, -bin and -nightly are other builds of a thing: not nixpkgs' plain one.
    if name.starts_with("lib32-") || name.ends_with("-git") || name.ends_with("-bin") || name.ends_with("-nightly") {
        out.clear();
    }
    out
}

/// pacman's comparison of two versions (`[epoch:]pkgver[-pkgrel]`, alpm_pkg_vercmp): epochs
/// first, then versions, then releases when both have one.
pub fn vercmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    if a == b {
        return Equal;
    }
    let (e1, v1, r1) = evr(a);
    let (e2, v2, r2) = evr(b);
    let o = rpmvercmp(e1, e2).then_with(|| rpmvercmp(v1, v2));
    match (o, r1, r2) {
        (Equal, Some(r1), Some(r2)) => rpmvercmp(r1, r2),
        _ => o,
    }
}

/// (epoch, version, release), as libalpm's parseEVR splits them.
fn evr(s: &str) -> (&str, &str, Option<&str>) {
    let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (epoch, rest) = match s[digits..].strip_prefix(':') {
        Some(rest) => (if digits == 0 { "0" } else { &s[..digits] }, rest),
        None => ("0", s),
    };
    match rest.rsplit_once('-') {
        Some((v, r)) => (epoch, v, Some(r)),
        None => (epoch, rest, None),
    }
}

/// rpmvercmp: alternating numeric and letter segments; a numeric one is newer than a letter
/// one, a longer separator wins, and a trailing letter segment is older (1.0a < 1.0).
fn rpmvercmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if a == b {
        return Equal;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (si, sj) = (i, j);
        while i < a.len() && !a[i].is_ascii_alphanumeric() {
            i += 1;
        }
        while j < b.len() && !b[j].is_ascii_alphanumeric() {
            j += 1;
        }
        if i >= a.len() || j >= b.len() {
            break;
        }
        if i - si != j - sj {
            return if i - si < j - sj { Less } else { Greater };
        }
        let isnum = a[i].is_ascii_digit();
        let class = |c: u8| if isnum { c.is_ascii_digit() } else { c.is_ascii_alphabetic() };
        let (mut ei, mut ej) = (i, j);
        while ei < a.len() && class(a[ei]) {
            ei += 1;
        }
        while ej < b.len() && class(b[ej]) {
            ej += 1;
        }
        if ej == j {
            return if isnum { Greater } else { Less };
        }
        let (mut x, mut y) = (&a[i..ei], &b[j..ej]);
        if isnum {
            while x.len() > 1 && x[0] == b'0' {
                x = &x[1..];
            }
            while y.len() > 1 && y[0] == b'0' {
                y = &y[1..];
            }
            if x.len() != y.len() {
                return x.len().cmp(&y.len());
            }
        }
        match x.cmp(y) {
            Equal => {}
            o => return o,
        }
        (i, j) = (ei, ej);
    }
    match (a.get(i), b.get(j)) {
        (None, None) => Equal,
        // A remaining letter segment never beats nothing.
        (None, Some(c)) if !c.is_ascii_alphabetic() => Less,
        (Some(c), _) if c.is_ascii_alphabetic() => Less,
        _ => Greater,
    }
}

/// A dependency's version constraint: `foo>=2.0` -> (">=", "2.0"). None for none, and for a
/// library's (`libfoo.so=3-64` is its soname's version, not a package's).
pub fn constraint(dep: &str) -> Option<(&str, &str)> {
    let at = dep.find(['<', '>', '='])?;
    if dep[..at].contains(".so") {
        return None;
    }
    let rest = &dep[at..];
    let op = ["<=", ">=", "<", ">", "="].into_iter().find(|o| rest.starts_with(o))?;
    let v = rest[op.len()..].trim();
    (!v.is_empty()).then_some((op, v))
}

/// Whether `version` (Arch's or the AUR's, `[epoch:]pkgver-pkgrel`) is one `dep` takes, as
/// pacman decides: a constraint without a pkgrel holds for every release of that version.
pub fn satisfies(dep: &str, version: &str) -> bool {
    use std::cmp::Ordering::*;
    let Some((op, want)) = constraint(dep) else { return true };
    let o = vercmp(version, want);
    match op {
        "=" => o == Equal,
        ">=" => o != Less,
        "<=" => o != Greater,
        ">" => o == Greater,
        _ => o == Less,
    }
}

/// The same for nixpkgs' version, which has no epoch or pkgrel: the constraint's are left out
/// (`go>=2:1.26` is go 1.26 or newer), and a `-` in nixpkgs' is part of its version. An
/// unknown version passes.
pub fn nix_satisfies(dep: &str, nix_version: &str) -> bool {
    let Some((op, want)) = constraint(dep) else { return true };
    if nix_version.is_empty() {
        return true;
    }
    let (_, v, _) = evr(want);
    satisfies(&format!("x{op}{v}"), &nix_version.replace('-', "."))
}

/// What to say when no version nami found will do: the constraint and each version found.
pub fn unsatisfied(dep: &str, found: &[(&str, &str)]) -> String {
    let (op, want) = constraint(dep).unwrap_or(("", ""));
    let had: Vec<String> = found.iter().map(|(by, v)| format!("{by} has {v}")).collect();
    format!("{} {op} {want} is needed, but {}", dep_name(dep), if had.is_empty() { "no version of it was found".to_string() } else { had.join(", ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_pacman_does() {
        use std::cmp::Ordering::*;
        // pacman's own vercmp tests (test/util/vercmptest.sh).
        let cases: &[(&str, &str, std::cmp::Ordering)] = &[
            ("1.5.0", "1.5.0", Equal), ("1.5.1", "1.5.0", Greater), ("1.5.1", "1.5", Greater),
            ("1.5.0-1", "1.5.0-1", Equal), ("1.5.0-1", "1.5.0-2", Less), ("1.5.0-1", "1.5.1-1", Less), ("1.5.0-2", "1.5.1-1", Less),
            ("1.5-1", "1.5.1-1", Less), ("1.5-2", "1.5.1-1", Less), ("1.5-2", "1.5.1-2", Less),
            ("1.5", "1.5-1", Equal), ("1.5-1", "1.5", Equal), ("1.1-1", "1.1", Equal), ("1.0-1", "1.1", Less), ("1.1-1", "1.0", Greater),
            ("1.5b-1", "1.5-1", Less), ("1.5b", "1.5", Less), ("1.5b-1", "1.5", Less), ("1.5b", "1.5.1", Less),
            ("1.0a", "1.0alpha", Less), ("1.0alpha", "1.0b", Less), ("1.0b", "1.0beta", Less), ("1.0beta", "1.0rc", Less), ("1.0rc", "1.0", Less),
            ("1.5.a", "1.5", Greater), ("1.5.b", "1.5.a", Greater), ("1.5.1", "1.5.b", Greater),
            ("1.5.b-1", "1.5.b", Equal), ("1.5-1", "1.5.b", Less),
            ("2.0", "2_0", Equal), ("2.0_a", "2_0.a", Equal), ("2.0a", "2.0.a", Less), ("2___a", "2_a", Greater),
            ("0:1.0", "0:1.0", Equal), ("0:1.0", "0:1.1", Less), ("1:1.0", "0:1.0", Greater), ("1:1.0", "0:1.1", Greater), ("1:1.0", "2:1.1", Less),
            ("1:1.0", "0:1.0-1", Greater), ("1:1.0-1", "0:1.1-1", Greater),
            ("0:1.0", "1.0", Equal), ("0:1.0", "1.1", Less), ("0:1.1", "1.0", Greater), ("1:1.0", "1.0", Greater), ("1:1.0", "1.1", Greater), ("1:1.1", "1.1", Greater),
            ("1.010", "1.9", Greater), ("1.0010", "1.10", Equal),
        ];
        for (a, b, want) in cases {
            assert_eq!(vercmp(a, b), *want, "{a} vs {b}");
            assert_eq!(vercmp(b, a), want.reverse(), "{b} vs {a}");
        }
    }

    #[test]
    fn constraints_hold_or_not() {
        assert_eq!(constraint("foo>=2.0"), Some((">=", "2.0")));
        assert_eq!(constraint("foo=1:2.3"), Some(("=", "1:2.3")));
        assert_eq!(constraint("foo<3"), Some(("<", "3")));
        assert_eq!(constraint("foo"), None);
        assert_eq!(constraint("libfoo.so=3-64"), None, "a soname's, not a version");
        assert!(satisfies("foo>=2.0", "2.0-1") && satisfies("foo>=2.0", "2.1-1") && !satisfies("foo>=2.0", "1.9-3"));
        assert!(satisfies("foo=1:2.3", "1:2.3-4"), "any release of it");
        assert!(!satisfies("foo=1:2.3", "2.3-4"), "another epoch");
        assert!(!satisfies("foo=2.3-1", "2.3-2"));
        assert!(satisfies("foo<3", "2.9-1") && !satisfies("foo<3", "3.0-1"));
        assert!(satisfies("foo>2", "2.1") && !satisfies("foo>2", "2-1"));
        assert!(satisfies("foo<=2", "2-5") && satisfies("foo", "0.1"));
        assert!(nix_satisfies("go>=2:1.26", "1.26.1"), "nixpkgs has no epochs");
        assert!(!nix_satisfies("go>=2:1.26", "1.25.4"));
        assert!(nix_satisfies("nss>=3.0", "3.112") && nix_satisfies("foo=1.2-3", "1.2"));
        assert!(nix_satisfies("foo>=1", ""), "an unknown version passes");
        assert!(unsatisfied("foo>=2", &[("nixpkgs", "1.5"), ("Arch", "1.6-1")]).contains("foo >= 2 is needed, but nixpkgs has 1.5, Arch has 1.6-1"));
    }

    #[test]
    fn odd_qt_names_dont_panic() {
        let has = |_: &str| true;
        assert_eq!(qt_module("libQt", &has), None);
        assert_eq!(qt_module("libQté.so", &has), None);
        assert_eq!(qt_module("libQt6", &has), None);
    }

    #[test]
    fn arch_names_as_nixpkgs_names() {
        let catalog = ["gtk3", "nss", "libxscrnsaver", "libgcc.lib", "foo_bar", "python3Packages.requests", "python3Packages.typing_extensions", "go", "zlib", "pkg-config", "electron_45"];
        let has = |a: &str| catalog.contains(&a);
        assert_eq!(map("electron45", &has), Mapped::Nix("electron_45".into()), "a version after a _");
        assert_eq!(map("electron44", &has), Mapped::Elsewhere("electron44".into()));
        let has = |a: &str| ["libsForQt5.qtx11extras", "qt6.qtspeech"].contains(&a);
        assert_eq!(map("qt5-x11extras", &has), Mapped::Nix("libsForQt5.qtx11extras".into()), "a Qt module by its name");
        assert_eq!(map("qt6-speech", &has), Mapped::Nix("qt6.qtspeech".into()));
        let has = |a: &str| catalog.contains(&a);
        assert_eq!(map("gtk3", &has), Mapped::Nix("gtk3".into()), "the same name");
        assert_eq!(map("nss>=3.40", &has), Mapped::Nix("nss".into()), "without its version");
        assert_eq!(map("libxss", &has), Mapped::Nix("libxscrnsaver".into()), "from the table");
        assert_eq!(map("gcc-libs", &has), Mapped::Nix("libgcc.lib".into()));
        assert_eq!(map("glibc", &has), Mapped::Nothing);
        assert_eq!(map("foo-bar", &has), Mapped::Nix("foo_bar".into()), "- as _");
        assert_eq!(map("glib2", &has), Mapped::Elsewhere("glib2".into()), "glib, by the table, isn't in this catalog");
        assert_eq!(map("NTSYNC-MODULE", &has), Mapped::Nothing, "the kernel's");
        assert!(COMPANIONS.contains(&("meson", "ninja")) && COMPANIONS.contains(&("cargo", "rustc")));
        assert_eq!(map("base-devel", &has), Mapped::Nothing);
        assert_eq!(map("pkgconf", &has), Mapped::Nix("pkg-config".into()));
        assert_eq!(map("go>=2:1.26", &has), Mapped::Nix("go".into()));
        assert_eq!(map("python-requests", &has), Mapped::Nix("python3Packages.requests".into()));
        assert_eq!(map("python-typing-extensions", &has), Mapped::Nix("python3Packages.typing_extensions".into()));
        assert_eq!(map("libcurl.so=4-64", &has), Mapped::Library("libcurl.so.4".into()));
        assert_eq!(map("libcurl-gnutls", &has), Mapped::Elsewhere("libcurl-gnutls".into()));
        assert_eq!(map("zlib-git", &has), Mapped::Elsewhere("zlib-git".into()), "another build of it");
        // A table entry nixpkgs no longer has is looked for elsewhere.
        assert_eq!(map("tbb", &has), Mapped::Elsewhere("tbb".into()));
    }

    #[test]
    fn kde_xorg_and_lib_names() {
        let catalog = ["kdePackages.kconfig", "kdePackages.breeze", "libsForQt5.kpackage", "xrdb", "inih", "kdePackages.accounts-qt", "libnotify", "notify"];
        let has = |a: &str| catalog.contains(&a);
        assert_eq!(map("kconfig", &has), Mapped::Nix("kdePackages.kconfig".into()), "KDE's, in kdePackages");
        assert_eq!(map("breeze>=6", &has), Mapped::Nix("kdePackages.breeze".into()));
        assert_eq!(map("kpackage5", &has), Mapped::Nix("libsForQt5.kpackage".into()), "a KDE Frameworks 5 one");
        assert_eq!(map("xorg-xrdb", &has), Mapped::Nix("xrdb".into()));
        assert_eq!(map("libinih", &has), Mapped::Nix("inih".into()), "without lib");
        assert_eq!(map("libaccounts-qt", &has), Mapped::Nix("kdePackages.accounts-qt".into()));
        assert_eq!(map("libnotify", &has), Mapped::Nix("libnotify".into()), "its own name first");
        assert_eq!(map("kconfig-git", &has), Mapped::Elsewhere("kconfig-git".into()));
        assert_eq!(map("python-kconfig", &has), Mapped::Elsewhere("python-kconfig".into()));
    }

    #[test]
    fn qt_libraries_by_module() {
        let catalog = ["qt6.qtquick3d", "qt6.qtdeclarative", "qt6.qtlottie", "qt6.qtwayland", "libsForQt5.qtdeclarative", "qt6.qtbase"];
        let has = |a: &str| catalog.contains(&a);
        assert_eq!(qt_module("libQt6Quick3DRuntimeRender.so.6", &has).as_deref(), Some("qt6.qtquick3d"), "the longest name first");
        assert_eq!(qt_module("libQt6QuickWidgets.so.6", &has).as_deref(), Some("qt6.qtdeclarative"));
        assert_eq!(qt_module("libQt6Bodymovin.so.6", &has).as_deref(), Some("qt6.qtlottie"));
        assert_eq!(qt_module("libQt6WlShellIntegration.so.6", &has).as_deref(), Some("qt6.qtwayland"));
        assert_eq!(qt_module("libQt5Qml.so.5", &has).as_deref(), Some("libsForQt5.qtdeclarative"));
        assert_eq!(qt_module("libQt6EglFSDeviceIntegration.so.6", &has).as_deref(), Some("qt6.qtbase"));
        assert_eq!(qt_module("libQt63DCore.so.6", &has), None, "qt3d isn't in this catalog");
        assert_eq!(qt_module("libfoo.so.1", &has), None);
    }

    #[test]
    fn every_table_entry_reads() {
        let t = table();
        assert!(t.len() > 100);
        assert_eq!(t["glibc"], None);
        assert_eq!(t["gdk-pixbuf2"].as_deref(), Some("gdk-pixbuf"));
        assert!(t.keys().all(|k| super::super::srcinfo::valid_name(k)), "Arch's names");
    }
}
