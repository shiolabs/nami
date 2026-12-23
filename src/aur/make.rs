//! An AUR package built in nami's build sandbox, in two jobs, each with no network:
//!
//! 1. makepkg's part: its sources (fetched before, by their sums) in $srcdir, archives
//!    unpacked as makepkg unpacks them, then the PKGBUILD's prepare(), build() and, under
//!    fakeroot, package() into $pkgdir. check() isn't run (makepkg --nocheck). Out: $pkgdir.
//! 2. That $pkgdir laid out as a nixpkgs package (bin, lib, share; deb.rs), then made to run
//!    here as a .deb recipe is: programs patched to the libraries found (autoPatchelfHook),
//!    paths into /usr pointed into the package.
//!
//! Both outputs are named by a hash of everything that went in: the PKGBUILD's files, each
//! source, every dependency. Before anything is installed, every library each program needs
//! must be found ([`unresolved`]).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use crate::build::{Built, Builder, Job, Recipe};
use crate::index::Index;
use crate::store::Store;

/// A source for $srcdir: its name there, the store path it is, and whether makepkg unpacks it.
#[derive(Debug, Clone)]
pub struct SrcFile {
    pub name: String,
    pub path: String,
    pub extract: bool,
    /// A git source: the commit it's checked out at (`path` is a git bundle).
    pub git: Option<String>,
    /// A git source's address: its checkout's origin, as a submodule's relative address
    /// is made from it.
    pub url: Option<String>,
    /// A git submodule of a git source (at `url`): not put in $srcdir, but where git finds
    /// that address in the build (`git submodule update` with no network).
    pub submodule: bool,
}

fn recipe(name: &str, version: &str) -> Recipe {
    serde_yaml::from_str::<Recipe>(&format!("name: {name:?}\nversion: {version:?}\n")).expect("a recipe")
}

fn attr_path(index: &Index, attr: &str) -> Result<String> {
    let pkg = index.get(attr)?;
    pkg.outputs.get("out").cloned().flatten().with_context(|| format!("{attr} has no out output"))
}

/// A tool's programs: its bin output where it has one (zstd's, xz's), else its out.
fn tool_path(index: &Index, attr: &str) -> Result<String> {
    let pkg = index.get(attr)?;
    ["bin", "out"].into_iter().find_map(|o| pkg.outputs.get(o).cloned().flatten()).with_context(|| format!("{attr} has no bin or out output"))
}

/// What makepkg's own script does before and around a PKGBUILD's functions, as far as building
/// one needs: CARCH and the folders it names, sources in place, `pkgname` the one being made.
const RUNNER: &str = r#"# Qt 5 and Qt 6 side by side, as Arch has them (a split PKGBUILD that builds for both): each
# one's setup hook refuses another Qt set up before it, so that one's mark is put aside first.
source() {
  if [[ -n "${__nix_qtbase-}" && "${1-}" == */nix-support/setup-hook ]] && grep -q __nix_qtbase "$1" 2>/dev/null && ! grep -qF "\"$__nix_qtbase\"" "$1"; then
    unset __nix_qtbase
  fi
  builtin source "$@"
}
builtin source "$stdenv/setup"
unset -f source
# stdenv's setup turns on nounset; PKGBUILDs are written for makepkg, which doesn't.
set +u
set -o pipefail
umask 0022
# startdir and srcdir as makepkg has them: set, not exported (autogen.sh and gtkdocize read
# an exported srcdir as the source folder).
export HOME=/build/home
startdir=/build/startdir srcdir=/build/src
mkdir -p "$HOME" "$startdir" "$srcdir"
cp -r --no-preserve=mode "$aurdir"/. "$startdir"/
export CARCH=x86_64 CHOST=x86_64-pc-linux-gnu MAKEFLAGS="-j$NIX_BUILD_CORES"
# As many jobs at once as the memory has room for (NIX_BUILD_CORES: make.rs's build_jobs), for
# the other build tools too: cmake --build, ninja (below), which would take every core, and
# cargo, half as many (rustc with one codegen unit and LTO takes 4 GiB and more).
export CMAKE_BUILD_PARALLEL_LEVEL=$NIX_BUILD_CORES CARGO_BUILD_JOBS=$(( NIX_BUILD_CORES > 1 ? NIX_BUILD_CORES / 2 : 1 ))
# No CC or CXX, as on Arch (a build script's own `${CC:-clang}` then picks clang; cc is gcc).
unset CC CXX
# A UTF-8 locale, as Arch's (bsdtar unpacks names in any script then).
export LANG=C.UTF-8
# Perl's modules where perl looks, a tool's (Module::Build) as a library's: on PERL5OPT too,
# which Arch's Perl PKGBUILDs keep (they empty PERL5LIB; Arch's perl looks in /usr).
for d in $nativeBuildInputs $buildInputs; do
  [ -d "$d/lib/perl5/site_perl" ] || continue
  PERL5LIB="${PERL5LIB:+$PERL5LIB:}$d/lib/perl5/site_perl"
  for v in "$d"/lib/perl5/site_perl/*/ "$d"/lib/perl5/site_perl/*/*-linux*/; do
    [ -d "$v" ] && PERL5OPT="${PERL5OPT:+$PERL5OPT }-I${v%/}"
  done
done
[ -n "${PERL5LIB:-}" ] && export PERL5LIB
[ -n "${PERL5OPT:-}" ] && export PERL5OPT
export CFLAGS="-O2 -pipe" CXXFLAGS="-O2 -pipe" LDFLAGS="" DEBUG_CFLAGS="-g" DEBUG_CXXFLAGS="-g"
unpack_one() {
  local file="$srcdir/$1" ext="${1##*.}" cmd mime
  mime=$(file -S -bizL -- "$file" 2>/dev/null || file -bizL -- "$file")
  case "$mime" in
    *application/x-tar*|*application/zip*|*application/x-zip*|*application/x-cpio*) cmd=bsdtar ;;
    *application/x-gzip*|*application/gzip*) case "$ext" in gz|z|Z) cmd=gzip ;; *) return 0 ;; esac ;;
    *application/x-bzip*) case "$ext" in bz2|bz) cmd=bzip2 ;; *) return 0 ;; esac ;;
    *application/x-xz*) case "$ext" in xz) cmd=xz ;; *) return 0 ;; esac ;;
    *application/zstd*) case "$ext" in zst) cmd=zstd ;; *) return 0 ;; esac ;;
    *) if bsdtar -tf "$file" -q '*' >/dev/null 2>&1; then cmd=bsdtar; else return 0; fi ;;
  esac
  echo "nami: unpacking $1"
  if [ "$cmd" = bsdtar ]; then
    (cd "$srcdir" && bsdtar -xf "$file")
  else
    rm -f -- "$srcdir/${1%.*}"
    "$cmd" -dcf -- "$file" > "$srcdir/${1%.*}"
  fi
}
while IFS=$'\t' read -r name path extract commit url sub; do
  [ -n "$name" ] || continue
  if [ "$sub" = 1 ]; then
    # A git source's submodule: git fetches its address from the bundle fetched before.
    git config --global protocol.file.allow always
    git config --global --add "url.$path.insteadOf" "$url"
    case $url in *.git) ;; *) git config --global --add "url.$path.insteadOf" "$url.git" ;; esac
  elif [ "$commit" != - ]; then
    # A git source, as makepkg checks one out: the repo, at the pinned commit, on a branch makepkg.
    echo "nami: checking out $name at $commit"
    git clone --quiet --no-checkout "$path" "$srcdir/$name"
    git -C "$srcdir/$name" -c advice.detachedHead=false checkout --quiet -B makepkg "$commit"
    git -C "$srcdir/$name" config protocol.file.allow always
    # Its address as origin: a submodule's relative one is made from it.
    [ "$url" = - ] || git -C "$srcdir/$name" remote set-url origin "$url"
  elif [ "${path#/nix/store/}" != "$path" ] && [ -f "$path" ]; then
    # A file it fetched: a copy it can change, as makepkg's are (chmod +x on an AppImage).
    cp --no-preserve=mode "$path" "$srcdir/$name"
  else
    ln -sfn "$path" "$srcdir/$name"
  fi
done < /build/.sources
while IFS=$'\t' read -r name path extract commit url sub; do
  [ "$extract" = 1 ] && unpack_one "$name"
done < /build/.sources
# makepkg's messages, which PKGBUILDs call too.
msg() { printf '==> %s\n' "$*"; }
msg2() { printf '  -> %s\n' "$*"; }
plain() { printf '    %s\n' "$*"; }
warning() { printf '==> WARNING: %s\n' "$*" >&2; }
error() { printf '==> ERROR: %s\n' "$*" >&2; }
stat_busy() { printf '==> %s...' "$*"; }
stat_done() { printf 'done\n'; }
export -f msg msg2 plain warning error stat_busy stat_done
# makepkg's check_option: whether an option (strip, debug, lto...) is on (y) or off (n), by the
# PKGBUILD's options=() over Arch's makepkg.conf.
check_option() {
  local o
  for o in "${options[@]}"; do
    [ "$o" = "$1" ] && { [ "$2" = y ]; return; }
    [ "$o" = "!$1" ] && { [ "$2" = n ]; return; }
  done
  case " strip docs emptydirs zipman purge debug lto " in *" $1 "*) [ "$2" = y ] ;; *) [ "$2" = n ] ;; esac
}
export -f check_option
# The loader where programs built elsewhere look for it, so one a PKGBUILD runs (to make its
# completions, say) starts.
if [ ! -e /lib64/ld-linux-x86-64.so.2 ] && loader=$(cat "$NIX_CC/nix-support/dynamic-linker" 2>/dev/null); then
  mkdir -p /lib64 2>/dev/null && ln -s "$loader" /lib64/ld-linux-x86-64.so.2 2>/dev/null || true
fi
# And /usr/bin/env and /bin/bash, which scripts' first lines name (`#!/usr/bin/env node`).
if [ ! -e /usr/bin/env ] && mkdir -p /usr/bin 2>/dev/null; then
  ln -s "$(command -v env)" /usr/bin/env 2>/dev/null || true
fi
[ -e /bin/bash ] || ln -s "$BASH" /bin/bash 2>/dev/null || true
# Arch's own helpers PKGBUILDs call: arch-meson, meson with Arch's defaults (its meson package's).
mkdir -p /build/.nami-bin
if command -v meson >/dev/null; then
  printf '#!/bin/sh\nexec meson setup --prefix /usr --libexecdir lib --sbindir bin --buildtype plain --auto-features enabled --wrap-mode nodownload -D b_pie=true -D python.bytecompile=1 "$@"\n' > /build/.nami-bin/arch-meson
  chmod +x /build/.nami-bin/arch-meson
fi
# ninja with as many jobs as make has (unless it's told how many).
if real=$(command -v ninja); then
  printf '#!%s\ncase " $* " in *" -j"*) exec %s "$@" ;; esac\nexec %s -j"$NIX_BUILD_CORES" "$@"\n' "$BASH" "$real" "$real" > /build/.nami-bin/ninja
  chmod +x /build/.nami-bin/ninja
fi
# And pkgconf, Arch's pkg-config, by its own name.
if ! command -v pkgconf >/dev/null && command -v pkg-config >/dev/null; then
  printf '#!%s\nexec pkg-config "$@"\n' "$BASH" > /build/.nami-bin/pkgconf
  chmod +x /build/.nami-bin/pkgconf
fi
export PATH="/build/.nami-bin:$PATH"
# Whether a glob names a file (stdenv's bash has no compgen).
nami_any() { [ -e "$1" ]; }
# Qt's tools in one folder, as Arch has them: qmake's QT_INSTALL_BINS is qtbase's alone in
# nixpkgs, where qttools' lrelease and qtdeclarative's qmlplugindump aren't. A copy of each
# qmake goes in a folder of every Qt tool, with a qt.conf beside it (which qmake reads, and the
# qmake its Makefiles run again is that copy): its paths as before, its tools that folder.
nami_qt_tools() {
  local q=$1 real v major d p f k val key
  real=$(command -v "$q") || return 0
  case $real in /build/*) return 0 ;; esac
  v=$("$real" -query QT_VERSION 2>/dev/null) || return 0
  major=${v%%.*}
  d=/build/.nami-qt$major
  if [ ! -e "$d/qt.conf" ]; then
    mkdir -p "$d"
    for p in "${pkgsBuildHost[@]}" "${pkgsHostTarget[@]}" $nativeBuildInputs $buildInputs; do
      nami_any "$p"/lib/cmake/Qt"$major"* || continue
      for f in "$p"/bin/* "$p"/libexec/*; do
        [ -f "$f" ] && [ -x "$f" ] && [ ! -e "$d/${f##*/}" ] && ln -s "$f" "$d/${f##*/}"
      done
    done
    {
      echo '[Paths]'
      "$real" -query | while IFS=: read -r k val; do
        [ -n "$val" ] || continue
        case $k in
          QT_INSTALL_PREFIX) key=Prefix ;; QT_INSTALL_ARCHDATA) key=ArchData ;; QT_INSTALL_DATA) key=Data ;;
          QT_INSTALL_DOCS) key=Documentation ;; QT_INSTALL_HEADERS) key=Headers ;; QT_INSTALL_LIBS) key=Libraries ;;
          QT_INSTALL_LIBEXECS) key=LibraryExecutables ;; QT_INSTALL_TESTS) key=Tests ;; QT_INSTALL_PLUGINS) key=Plugins ;;
          QT_INSTALL_QML) [ "$major" = 5 ] && key=Qml2Imports || key=QmlImports ;; QT_INSTALL_IMPORTS) key=Imports ;;
          QT_INSTALL_TRANSLATIONS) key=Translations ;; QT_INSTALL_CONFIGURATION) key=Settings ;; QT_INSTALL_EXAMPLES) key=Examples ;;
          QT_HOST_PREFIX) key=HostPrefix ;; QT_HOST_DATA) key=HostData ;; QT_HOST_LIBS) key=HostLibraries ;;
          QT_HOST_LIBEXECS) key=HostLibraryExecutables ;; QMAKE_SPEC) key=HostSpec ;; QMAKE_XSPEC) key=TargetSpec ;;
          *) continue ;;
        esac
        printf '%s=%s\n' "$key" "$val"
      done
      printf 'Binaries=%s\nHostBinaries=%s\n' "$d" "$d"
    } > "$d/qt.conf"
  fi
  rm -f "$d/$q"
  cp "$real" "$d/$q"
  # (A script, not a link: qmake looks for qt.conf beside the path it's run by. And each tool
  # named for qmake's qtPrepareTool, which nixpkgs' qmake looks for in qtbase's bin alone:
  # lrelease for CONFIG += lrelease. A project's qmake runs again with what it was given.)
  local tools=""
  for f in "$d"/*; do
    case ${f##*/} in qmake*|qt.conf) continue ;; esac
    tools="$tools QT_TOOL.${f##*/}.binary=$f"
  done
  printf '#!%s\ncase "${1-}" in -query|-install|-set|-unset|-v|-version|-help|--help) exec %s "$@" ;; esac\nexec %s "$@"%s\n' "$BASH" "$d/$q" "$d/$q" "$tools" > "/build/.nami-bin/$q"
  chmod +x "/build/.nami-bin/$q"
}
for q in qmake qmake6 qmake-qt5 qmake-qt6; do nami_qt_tools "$q"; done
# DocBook's stylesheets and DTDs by their web addresses (gtk-doc's, xmlto's, a man page's
# xsltproc), as /etc/xml/catalog finds them on Arch: every XML catalog the build has.
for p in "${pkgsBuildHost[@]}" "${pkgsHostTarget[@]}" $nativeBuildInputs $buildInputs; do
  for c in "$p"/xml/*/catalog.xml "$p"/xml/*/*/catalog.xml "$p"/share/xml/*/catalog.xml "$p"/share/xml/*/*/catalog.xml; do
    [ -f "$c" ] || continue
    case " ${XML_CATALOG_FILES:-} " in *" $c "*) ;; *) XML_CATALOG_FILES="${XML_CATALOG_FILES:+$XML_CATALOG_FILES }$c" ;; esac
  done
done
[ -n "${XML_CATALOG_FILES:-}" ] && export XML_CATALOG_FILES
# Arch's /usr/include, for a build that names a library's headers by their folder there
# (Skia's -I/usr/include/harfbuzz, a Makefile's /usr/include/freetype2): each of the build's
# libraries' header folders, the first of each name. The compilers' wrappers let such paths
# through: there's nothing else under /usr in the sandbox.
export NIX_ENFORCE_PURITY=0
mkdir -p /usr/include 2>/dev/null
# (nixpkgs' perl names /no-such-path/include in the flags it gives an embedding (ExtUtils::Embed):
# there, empty, for a build that turns a missing folder into an error.)
mkdir -p /no-such-path/include /no-such-path/lib 2>/dev/null
for p in $buildInputs $nativeBuildInputs; do
  [ -d "$p/include" ] || continue
  for e in "$p"/include/*; do
    [ -e "$e" ] && [ ! -e "/usr/include/${e##*/}" ] && ln -s "$e" "/usr/include/${e##*/}" 2>/dev/null
  done
done
true
# The time zones at /usr/share/zoneinfo, as glibc's tzdata has them on Arch (a prebuilt
# program's Python that asks for UTC as it runs in the build).
for p in $nativeBuildInputs; do
  if [ -d "$p/share/zoneinfo" ] && [ ! -e /usr/share/zoneinfo ]; then
    mkdir -p /usr/share 2>/dev/null && ln -s "$p/share/zoneinfo" /usr/share/zoneinfo 2>/dev/null
    export TZDIR="$p/share/zoneinfo"
  fi
done
# libclang for bindgen (a Rust crate's build that reads C headers), as nixpkgs' bindgenHook
# gives it: where libclang is, and the C library's headers and the libraries' (-isystem).
for p in "${pkgsBuildHost[@]}" "${pkgsHostTarget[@]}" $nativeBuildInputs $buildInputs; do
  if [ -z "${LIBCLANG_PATH:-}" ] && nami_any "$p"/lib/libclang.so*; then
    export LIBCLANG_PATH="$p/lib"
  fi
done
if [ -n "${LIBCLANG_PATH:-}" ] && [ -z "${BINDGEN_EXTRA_CLANG_ARGS:-}" ]; then
  export BINDGEN_EXTRA_CLANG_ARGS="$(cat "$NIX_CC/nix-support/libc-cflags" 2>/dev/null) ${NIX_CFLAGS_COMPILE:-}"
fi
# And Arch's /usr/bin, for the programs PKGBUILDs name by their full path (/usr/bin/perl,
# /usr/bin/gradle): each of the build's programs, the first on PATH of each name.
IFS=: read -ra nami_path <<< "$PATH"
for d in "${nami_path[@]}"; do
  [ -d "$d" ] && [ "$d" != /usr/bin ] || continue
  for f in "$d"/*; do
    [ -x "$f" ] && [ ! -e "/usr/bin/${f##*/}" ] && ln -s "$f" "/usr/bin/${f##*/}" 2>/dev/null
  done
done
true
# Python's install paths as Arch's (/usr/lib/python3.X/site-packages, /usr/bin), not its own
# folder in the store: where `python -m installer --destdir` puts a package, and what a
# PKGBUILD that asks sysconfig or site for them gets. (Python reads usercustomize from the
# user's site folder as it starts; paths asked for with a prefix of their own are as they were.)
if pyv=$(python3 -c 'import sys; print("%d.%d" % sys.version_info[:2])' 2>/dev/null); then
  unset PYTHONNOUSERSITE
  mkdir -p "$HOME/.local/lib/python$pyv/site-packages"
  cat > "$HOME/.local/lib/python$pyv/site-packages/usercustomize.py" <<'NAMI_EOF'
import site, sys, sysconfig
_prefixes = sorted({sys.prefix, sys.base_prefix, sys.exec_prefix, sys.base_exec_prefix}, key=len, reverse=True)
_keys = ("purelib", "platlib", "scripts", "data")
def _arch(p):
    for pre in _prefixes:
        if isinstance(p, str) and pre and pre != "/usr" and (p == pre or p.startswith(pre + "/")):
            return "/usr" + p[len(pre):]
    return p
def _vars(a, k):
    return k.get("vars", a[1] if len(a) > 1 else None)
_get_path, _get_paths, _getsitepackages = sysconfig.get_path, sysconfig.get_paths, site.getsitepackages
def get_path(name, *a, **k):
    p = _get_path(name, *a, **k)
    return _arch(p) if name in _keys and _vars(a, k) is None else p
def get_paths(*a, **k):
    d = _get_paths(*a, **k)
    return {n: (_arch(p) if n in _keys else p) for n, p in d.items()} if _vars(a, k) is None else d
def getsitepackages(prefixes=None):
    return [_arch(p) for p in _getsitepackages()] if prefixes is None else _getsitepackages(prefixes)
sysconfig.get_path, sysconfig.get_paths, site.getsitepackages = get_path, get_paths, getsitepackages
NAMI_EOF
  # And Arch's /usr/lib/python3.X/site-packages: every Python package the build has, there and
  # importable by that Python (a .pth in its user site), as each installed one is on Arch.
  d=/usr/lib/python$pyv/site-packages
  mkdir -p "$d" 2>/dev/null
  # (A folder two packages have, a namespace package as sphinxcontrib, made a folder of both's.)
  nami_merge() { # from, to, levels left
    local e t
    for e in "$1"/*; do
      [ -e "$e" ] || continue
      t="$2/${e##*/}"
      if [ ! -e "$t" ] && [ ! -L "$t" ]; then
        ln -s "$e" "$t" 2>/dev/null
      elif [ "$3" -gt 0 ] && [ -d "$e" ] && [ -d "$t" ]; then
        if [ -L "$t" ]; then
          local was; was=$(readlink "$t")
          rm "$t" && mkdir "$t" && nami_merge "$was" "$t" 0
        fi
        nami_merge "$e" "$t" $(( $3 - 1 ))
      fi
    done
  }
  for p in "${pkgsBuildHost[@]}" "${pkgsHostTarget[@]}" $nativeBuildInputs $buildInputs; do
    [ -d "$p/lib/python$pyv/site-packages" ] && nami_merge "$p/lib/python$pyv/site-packages" "$d" 2
  done
  echo "$d" > "$HOME/.local/lib/python$pyv/site-packages/nami-arch-site.pth"
fi
# Arch's /usr/lib, for programs that come built and run in the build (an AppImage unpacking
# itself, a prebuilt CLI making its docs): the loader looks in one folder of its nixpkgs
# libraries (one: some programs refuse a long LD_LIBRARY_PATH).
mkdir -p /build/.nami-lib
for d in $namiRunLibs; do
  for f in "$d"/lib/*.so*; do
    # (Not Qt's: Qt finds its own folder from where its library was loaded, and a Qt tool
    # the build runs (qtpaths, for KDE's CMake modules) would find this one.)
    case ${f##*/} in libQt[56]*) continue ;; esac
    [ -e "$f" ] && [ ! -e "/build/.nami-lib/${f##*/}" ] && ln -s "$f" "/build/.nami-lib/${f##*/}"
  done
  # (And GIO's modules, as in /usr/lib/gio/modules: glib-networking's TLS for a build that checks.)
  [ -d "$d/lib/gio/modules" ] && GIO_EXTRA_MODULES="${GIO_EXTRA_MODULES:+$GIO_EXTRA_MODULES:}$d/lib/gio/modules"
done
export LD_LIBRARY_PATH="/build/.nami-lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
[ -n "${GIO_EXTRA_MODULES:-}" ] && export GIO_EXTRA_MODULES
# What its build would download, fetched before it (prefetch.rs): where its tools look.
[ -f /build/.prefetched.sh ] && source /build/.prefetched.sh
cd "$startdir"
shopt -s extglob
source ./PKGBUILD
for f in prepare build; do
  if declare -F "$f" >/dev/null; then
    echo "nami: running $f()"
    cd "$srcdir"
    "$f"
  fi
done
echo "nami: running the package function, as root (fakeroot)"
startdir=$startdir srcdir=$srcdir fakeroot -- bash -e /build/.package.sh
"#;

const PACKAGE: &str = r#"set -o pipefail
umask 0022
shopt -s extglob
export -n startdir srcdir
pkgdir="$out"
cd "$startdir"
source ./PKGBUILD
if declare -F "package_$NAMI_PKGNAME" >/dev/null; then
  # The packages before it first, as makepkg makes them in order: one may leave files in
  # $srcdir for the next (libsoup's docs, moved aside for libsoup-docs).
  for p in "${pkgname[@]}"; do
    [ "$p" = "$NAMI_PKGNAME" ] && break
    declare -F "package_$p" >/dev/null || continue
    echo "nami: running package_$p first, as makepkg does"
    ( pkgdir="/build/.nami-pkgdir/$p"; mkdir -p "$pkgdir"; pkgname="$p"; cd "$srcdir" && "package_$p" ) || echo "nami: package_$p failed; going on with package_$NAMI_PKGNAME"
  done
  pkgname="$NAMI_PKGNAME"
  cd "$srcdir"
  "package_$NAMI_PKGNAME"
else
  cd "$srcdir"
  package
fi
"#;

/// Job 1: the PKGBUILD's functions; its output is the $pkgdir they made.
/// `run_libs`: nixpkgs' libraries it depends on (their lib outputs), where the programs it
/// runs that come built (an AppImage it unpacks, a CLI it runs for its docs) find them.
#[allow(clippy::too_many_arguments)]
pub fn makepkg(builder: &Builder, index: &Index, pkgname: &str, version: &str, aurdir: &str, sources: &[SrcFile], deps: &[String], run_libs: &[String], tools: &[String], pre: &super::prefetch::Prefetched) -> Result<Built> {
    let store = builder.store();
    let stdenv = attr_path(index, "stdenv")?;
    let mut native: Vec<String> = Vec::new();
    // makepkg's tools, and base-devel's, which PKGBUILDs take as there (gettext's msgfmt, pkg-config, the autotools),
    // and Python, which an Arch build root has with nearly any package (CMake's FindPython3 in a vendored library),
    // and glibc's tzdata (/usr/share/zoneinfo).
    for t in ["libarchive", "file", "fakeroot", "gnupatch", "which", "zstd", "unzip", "xz", "bzip2", "gettext", "pkg-config", "autoconf", "automake", "libtool", "bison", "flex", "gnum4", "curl", "dbus", "perl", "python3"] {
        native.push(tool_path(index, t)?);
    }
    native.push(attr_path(index, "tzdata")?);
    if sources.iter().any(|s| s.git.is_some()) {
        native.push(tool_path(index, "git")?);
    }
    native.extend(tools.iter().cloned());
    let out = crate::build::placeholder("out");
    let name = format!("{pkgname}-{version}-pkgdir");
    let mut env = crate::build::build_env(&recipe(pkgname, version), &out, &stdenv, None, &[], deps, &native)?;
    env.insert("aurdir".into(), aurdir.into());
    env.insert("NAMI_PKGNAME".into(), pkgname.into());
    env.insert("NIX_BUILD_CORES".into(), build_jobs().to_string());
    env.insert("namiRunLibs".into(), run_libs.join(" "));
    // (Tab-separated, `-` for none: read splits on runs of tabs.)
    let listed: String = sources.iter().map(|s| format!("{}\t{}\t{}\t{}\t{}\t{}\n", s.name, s.path, u8::from(s.extract), s.git.as_deref().unwrap_or("-"), s.url.as_deref().unwrap_or("-"), u8::from(s.submodule))).collect();
    store.realise(std::slice::from_ref(&stdenv))?;
    let shell = crate::build::stdenv_shell(store, &stdenv)?;
    let mut inputs: Vec<String> = deps.iter().chain(run_libs).chain(&native).cloned().collect();
    inputs.push(stdenv);
    inputs.push(aurdir.to_string());
    inputs.extend(sources.iter().filter(|s| s.path.starts_with(crate::store::STORE_DIR)).map(|s| s.path.clone()));
    inputs.extend(pre.inputs.iter().cloned());
    let mut files = vec![(".builder.sh".into(), RUNNER.into()), (".package.sh".into(), PACKAGE.into()), (".sources".into(), listed)];
    if !pre.script.is_empty() {
        files.push((".prefetched.sh".into(), pre.script.clone()));
    }
    files.extend(pre.files.iter().cloned());
    inputs.sort();
    inputs.dedup();
    builder.run(Job {
        name,
        outputs: vec!["out".into()],
        command: vec![shell, "-e".into(), "/build/.builder.sh".into()],
        env,
        files,
        inputs,
    })
}

/// How many jobs a PKGBUILD's build runs at once: a core each, as long as each has 2 GiB of
/// the memory nami may use (its cgroup's limit, else the computer's), as a C++ compiler or a
/// linker can take. (A container of 8 GiB on 16 cores: 4.)
pub(crate) fn build_jobs() -> usize {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    jobs_for(cores, memory_limit())
}

fn jobs_for(cores: usize, memory: Option<u64>) -> usize {
    match memory {
        Some(bytes) => cores.min((bytes / (2 << 30)) as usize).max(1),
        None => cores,
    }
}

/// The memory this process may use: its cgroup's memory.max (and its parents'), or the
/// computer's total.
fn memory_limit() -> Option<u64> {
    let total = fs::read_to_string("/proc/meminfo").ok().and_then(|m| {
        m.lines().find_map(|l| l.strip_prefix("MemTotal:")).and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok()).map(|kb| kb * 1024)
    });
    let group = fs::read_to_string("/proc/self/cgroup").ok().and_then(|c| c.lines().find_map(|l| l.strip_prefix("0::").map(str::to_string)));
    let mut limit = total;
    if let Some(group) = group {
        let mut dir = Path::new("/sys/fs/cgroup").join(group.trim_start_matches('/'));
        loop {
            if let Some(max) = fs::read_to_string(dir.join("memory.max")).ok().and_then(|v| v.trim().parse::<u64>().ok()) {
                limit = Some(limit.map_or(max, |l| l.min(max)));
            }
            if dir == Path::new("/sys/fs/cgroup") || !dir.pop() {
                break;
            }
        }
    }
    limit
}

/// .pc files say `prefix=/usr`: their package's folder, as the build fills it in.
const PC_FIXUP: &str = r#"for pc in "$out"/lib/pkgconfig/*.pc "$out"/share/pkgconfig/*.pc; do
  [ -f "$pc" ] && [ ! -L "$pc" ] && sed -i -e "s|^prefix=/usr\$|prefix=$out|" -e "s|^exec_prefix=/usr\$|exec_prefix=$out|" "$pc"
done
"#;

/// Job 2: files laid out at `src` (a store path) made to run here: autoPatchelf to `deps`'
/// libraries, paths into /usr redirected. `strip`: unless the PKGBUILD says `!strip`.
/// `runtime`: the packages it names to run with (store paths): each one's lib folder goes in
/// the RUNPATH of its programs and libraries, with every folder of `deps` (and what they need)
/// that has a library its files name, for what they load as they run (dlopen.rs).
/// `unfound`: libraries known to be nowhere (said already): autoPatchelf leaves what it can't
/// find as it is, rather than stopping.
#[allow(clippy::too_many_arguments)]
pub fn fixup(builder: &Builder, index: &Index, name: &str, version: &str, src: &str, redirects: &[String], deps: &[String], runtime: &[String], strip: bool, unfound: &[String]) -> Result<Built> {
    let store = builder.store();
    let stdenv = attr_path(index, "stdenv")?;
    // The libraries are only looked in, never set up: their packages' setup hooks aren't run
    // (two Qts' would refuse each other, as Chrome's Qt 5 and Qt 6 parts need). Where to look:
    // every lib folder in what they need, as their RUNPATHs would find them.
    store.realise(deps)?;
    // Its own dependencies' first: where a library is in two, theirs is the one.
    let lib_dirs = crate::dlopen::lib_dirs(store, deps)?;
    let mut hooks = Vec::new();
    if !redirects.is_empty() {
        hooks.push(attr_path(index, "libredirect")?);
    }
    let build_deps = vec![attr_path(index, "autoPatchelfHook")?];
    let out = crate::build::placeholder("out");
    let mut env = crate::build::build_env(&recipe(name, version), &out, &stdenv, Some(src), &[], &hooks, &build_deps)?;
    env.insert("dontConfigure".into(), "1".into());
    env.insert("dontBuild".into(), "1".into());
    env.insert("installPhase".into(), "runHook preInstall\nmkdir -p $out\ncp -a . $out/\nrunHook postInstall\n".into());
    env.insert("namiLibDirs".into(), lib_dirs.join(" "));
    // What its programs and libraries load as they run: a winit program's libwayland-client,
    // libxkbcommon and libEGL, Electron's ANGLE's libEGL.
    crate::dlopen::add(&mut env, &crate::dlopen::folders(store, &store.phys(src), runtime, &lib_dirs)?);
    // What its programs say they may dlopen (.note.dlopen: Steam's API, an old GLES) is looked
    // for too, but one not found isn't missing: the program runs without it.
    // (And what its files for Android or musl, carried along, link: not run here.)
    let optional = if unfound.is_empty() { dlopen_sonames(&store.phys(src))?.into_iter().chain(foreign_needed(&store.phys(src))?).collect() } else { Vec::new() };
    let ignore = if !unfound.is_empty() {
        "autoPatchelfIgnoreMissingDeps=('*')\n".to_string()
    } else if !optional.is_empty() {
        format!("autoPatchelfIgnoreMissingDeps=({})\n", optional.iter().map(|s| format!("'{}'", s.replace('\'', ""))).collect::<Vec<_>>().join(" "))
    } else {
        String::new()
    };
    env.insert("preFixup".into(), format!("{ignore}for d in $namiLibDirs; do addAutoPatchelfSearchPath \"$d\"; done\n{}{PC_FIXUP}", crate::build::deb_fixup(redirects)));
    if !strip {
        env.insert("dontStrip".into(), "1".into());
    }
    store.realise(std::slice::from_ref(&stdenv))?;
    let shell = crate::build::stdenv_shell(store, &stdenv)?;
    let mut inputs: Vec<String> = deps.iter().chain(&hooks).chain(&build_deps).cloned().collect();
    inputs.push(stdenv);
    inputs.push(src.to_string());
    inputs.sort();
    inputs.dedup();
    builder.run(Job {
        name: format!("{name}-{version}"),
        outputs: vec!["out".into()],
        command: vec![shell, "-e".into(), "/build/.builder.sh".into()],
        env,
        files: vec![(".builder.sh".into(), "source \"$stdenv/setup\"\ngenericBuild\n".into())],
        inputs,
    })
}

/// A package built on Arch Linux (onarch.rs), its files at `src` with Arch's libraries in
/// arch/lib: each program set to Arch's loader there, and every program and library to look
/// in arch/lib first (where it looked in /usr/lib). Nothing of nixpkgs' goes into it.
const ARCH_LAYOUT: &str = r#"source "$stdenv/setup"
set +u
mkdir -p "$out"
cp -a "$src"/. "$out"/
chmod -R u+w "$out"
L="$out/arch/lib"
elf=$(printf '\177ELF')
find "$out" -type f | while IFS= read -r f; do
  [ "$(head -c4 "$f")" = "$elf" ] || continue
  case "$f" in "$L"/ld-linux-x86-64.so.2) continue ;; esac
  if patchelf --print-interpreter "$f" >/dev/null 2>&1; then
    patchelf --set-interpreter "$L/ld-linux-x86-64.so.2" "$f" || true
  fi
  rp=$(patchelf --print-rpath "$f" 2>/dev/null) || continue
  rp=$(printf '%s' "$rp" | sed "s|/usr/lib|$L|g")
  patchelf --set-rpath "$L${rp:+:$rp}" "$f" 2>/dev/null || true
done
"#;

pub fn arch_layout(builder: &Builder, index: &Index, name: &str, version: &str, src: &str) -> Result<Built> {
    let store = builder.store();
    let stdenv = attr_path(index, "stdenv")?;
    let patchelf = tool_path(index, "patchelf")?;
    let out = crate::build::placeholder("out");
    let mut env = crate::build::build_env(&recipe(name, version), &out, &stdenv, Some(src), &[], &[], std::slice::from_ref(&patchelf))?;
    env.insert("src".into(), src.into());
    store.realise(std::slice::from_ref(&stdenv))?;
    let shell = crate::build::stdenv_shell(store, &stdenv)?;
    let mut inputs = vec![stdenv, patchelf, src.to_string()];
    inputs.sort();
    builder.run(Job {
        name: format!("{name}-{version}-arch"),
        outputs: vec!["out".into()],
        command: vec![shell, "-e".into(), "/build/.builder.sh".into()],
        env,
        files: vec![(".builder.sh".into(), ARCH_LAYOUT.into())],
        inputs,
    })
}

/// What a program or library in the files at `dir` links: soname -> the files that need it.
pub fn needed(dir: &Path) -> Result<BTreeMap<String, Vec<String>>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    each_elf(dir, &mut |rel, l| {
        for n in l.needed.iter().filter(|n| !n.is_empty()) {
            out.entry(n.clone()).or_default().push(rel.to_string());
        }
    })?;
    Ok(out)
}

/// The files in `dir` its programs load as they start: the programs, and the libraries of its
/// own they link, all the way down (by name). Empty when it has no programs. What's left is
/// loaded later, if at all: plugins, modules, another system's libraries.
pub fn loaded_by_programs(dir: &Path) -> Result<std::collections::BTreeSet<String>> {
    let mut files: Vec<(String, crate::elf::Linking)> = Vec::new();
    each_elf(dir, &mut |rel, l| {
        files.push((rel.to_string(), crate::elf::Linking { needed: l.needed.clone(), soname: l.soname.clone(), program: l.program, ..Default::default() }));
    })?;
    let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, (rel, l)) in files.iter().enumerate() {
        let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
        by_name.entry(name).or_default().push(i);
        if let Some(s) = &l.soname {
            by_name.entry(s.clone()).or_default().push(i);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut stack: Vec<usize> = files.iter().enumerate().filter(|(_, (_, l))| l.program).map(|(i, _)| i).collect();
    while let Some(i) = stack.pop() {
        if !seen.insert(i) {
            continue;
        }
        for n in &files[i].1.needed {
            stack.extend(by_name.get(n).into_iter().flatten().copied());
        }
    }
    Ok(seen.into_iter().map(|i| files[i].0.clone()).collect())
}

/// How many files and links are in `dir`, folders aside.
pub fn own_files(dir: &Path) -> Result<usize> {
    let mut n = 0;
    walk(dir, dir, &mut |_, _, meta| {
        if !meta.is_dir() {
            n += 1;
        }
    })?;
    Ok(n)
}

/// The library files the package has itself, by name.
/// Links count by their names; a file only when it's a library for this computer (one for
/// Windows or another machine of the same name, as games carry, isn't one a program here loads).
/// Android's libraries (bionic's, unversioned, and its log): glibc's are always versioned, so
/// an ELF file that names one is for Android.
const ANDROID: &[&str] = &["libc.so", "libdl.so", "libm.so", "liblog.so"];

/// What the ELF files in `dir` for another system (Android's, musl's) link: never loaded here.
fn foreign_needed(dir: &Path) -> Result<Vec<String>> {
    let mut out = std::collections::BTreeSet::new();
    let mut files = Vec::new();
    walk(dir, dir, &mut |_, p, meta| {
        if meta.is_file() && meta.len() >= 64 {
            files.push(p.to_path_buf());
        }
    })?;
    for p in files {
        let mut head = [0u8; 4];
        if !(fs::File::open(&p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && &head == b"\x7fELF") {
            continue;
        }
        if let Some(l) = crate::elf::linking(&fs::read(&p)?)
            && is_foreign(&l)
        {
            out.extend(l.needed);
        }
    }
    Ok(out.into_iter().collect())
}

/// An ELF file for Android (bionic's unversioned libc.so) or musl.
fn is_foreign(l: &crate::elf::Linking) -> bool {
    l.needed.iter().any(|n| ANDROID.contains(&n.as_str()) || n.starts_with("libc.musl-"))
}

/// The libraries the programs and libraries in `dir` say they may dlopen (`.note.dlopen`).
pub fn dlopen_sonames(dir: &Path) -> Result<Vec<String>> {
    let mut out = std::collections::BTreeSet::new();
    let mut files = Vec::new();
    walk(dir, dir, &mut |_, p, meta| {
        if meta.is_file() && meta.len() >= 64 {
            files.push(p.to_path_buf());
        }
    })?;
    for p in files {
        let mut head = [0u8; 4];
        if fs::File::open(&p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && &head == b"\x7fELF" {
            out.extend(crate::elf::dlopen_notes(&fs::read(&p)?).into_iter().flatten());
        }
    }
    Ok(out.into_iter().collect())
}

pub fn own_libraries(dir: &Path) -> Result<std::collections::BTreeSet<String>> {
    let mut out = std::collections::BTreeSet::new();
    walk(dir, dir, &mut |_, p, meta| {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !name.contains(".so") {
            return;
        }
        let ours = meta.file_type().is_symlink()
            || (meta.is_file() && {
                let mut head = [0u8; 20];
                fs::File::open(p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && &head[..4] == b"\x7fELF" && head[0x12..0x14] == MACHINE
            });
        if ours {
            out.insert(name);
        }
    })?;
    Ok(out)
}

fn walk(root: &Path, dir: &Path, f: &mut dyn FnMut(&str, &Path, &fs::Metadata)) -> Result<()> {
    for e in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let e = e?;
        let p = e.path();
        let meta = p.symlink_metadata()?;
        let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
        f(&rel, &p, &meta);
        if meta.is_dir() {
            walk(root, &p, f)?;
        }
    }
    Ok(())
}

/// This computer's e_machine, little-endian: EM_AARCH64 or EM_X86_64.
const MACHINE: [u8; 2] = if crate::arch::ARM { [183, 0] } else { [62, 0] };

fn each_elf(dir: &Path, f: &mut dyn FnMut(&str, &crate::elf::Linking)) -> Result<()> {
    let mut found = Vec::new();
    walk(dir, dir, &mut |rel, p, meta| {
        if meta.is_file() && meta.len() >= 64 {
            found.push((rel.to_string(), p.to_path_buf()));
        }
    })?;
    for (rel, p) in found {
        let mut head = [0u8; 4];
        let is_elf = fs::File::open(&p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && &head == b"\x7fELF";
        if !is_elf {
            continue;
        }
        let data = fs::read(&p)?;
        // Another computer's program (an Android agent's arm64 library in an IDE): not run here,
        // so not checked.
        if data.get(0x12..0x14) != Some(&MACHINE[..]) {
            continue;
        }
        if let Some(l) = crate::elf::linking(&data) {
            // Android's (bionic: an unversioned libc.so, libdl.so, libm.so; glibc's are always
            // versioned) and musl's: for another system, carried along (an IDE's emulator
            // agents, an SDK's), not run here.
            if is_foreign(&l) {
                continue;
            }
            f(&rel, &l);
        }
    }
    Ok(())
}

/// Every library a program or library in `out` (a store path) needs that can't be found where
/// it looks (its RUNPATH, `$ORIGIN` its own folder), glibc's aside: (library, the file that
/// needs it). Empty: everything resolves.
pub fn unresolved(store: &Store, out: &str) -> Result<Vec<(String, String)>> {
    let root = store.phys(out);
    let mut missing = Vec::new();
    each_elf(&root, &mut |rel, l| {
        let here = Path::new(out).join(rel);
        let origin = here.parent().map(|p| p.display().to_string()).unwrap_or_default();
        let dirs: Vec<String> = l.runpath.as_deref().or(l.rpath.as_deref()).unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(|d| d.replace("${ORIGIN}", &origin).replace("$ORIGIN", &origin)).collect();
        for n in &l.needed {
            // (No name, as an ELF file read wrong would give, isn't a library to look for.)
            if n.is_empty() || is_glibc(n) {
                continue;
            }
            // A library named by its path (`$ORIGIN/../lib/libpython3.12.so.1.0`): that file.
            if n.contains('/') {
                let p = normalize(&n.replace("${ORIGIN}", &origin).replace("$ORIGIN", &origin));
                if !(p.starts_with(crate::store::STORE_DIR) && store.phys(&p).exists()) {
                    missing.push((n.clone(), rel.to_string()));
                }
                continue;
            }
            let found = dirs.iter().any(|d| {
                let d = normalize(d);
                d.starts_with(crate::store::STORE_DIR) && store.phys(&d).join(n).exists()
            });
            if !found {
                missing.push((n.clone(), rel.to_string()));
            }
        }
    })?;
    missing.sort();
    missing.dedup();
    Ok(missing)
}

/// glibc's own libraries: the loader finds them beside itself.
pub fn is_glibc(soname: &str) -> bool {
    crate::recipe::soname_package(soname) == Some(None)
}

fn normalize(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            x => out.push(x),
        }
    }
    format!("/{}", out.join("/"))
}

/// Whether a library `soname` is in one of `paths`' lib folders (store paths, here).
pub fn has_library(store: &Store, paths: &[String], soname: &str) -> bool {
    paths.iter().any(|p| ["lib", "lib64"].iter().any(|l| store.phys(p).join(l).join(soname).exists()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_by_memory() {
        let gib = 1u64 << 30;
        assert_eq!(jobs_for(16, Some(8 * gib)), 4, "a container of 8 GiB");
        assert_eq!(jobs_for(8, Some(64 * gib)), 8, "a core each, with room");
        assert_eq!(jobs_for(4, Some(gib)), 1, "at least one");
        assert_eq!(jobs_for(12, None), 12);
        assert!(build_jobs() >= 1);
    }

    #[test]
    fn origin_and_dots_in_a_runpath() {
        assert_eq!(normalize("/nix/store/abc-x/bin/../lib"), "/nix/store/abc-x/lib");
        assert_eq!(normalize("/nix/store/abc-x/./lib/"), "/nix/store/abc-x/lib");
        assert!(is_glibc("libc.so.6") && is_glibc("libm.so.6") && !is_glibc("libgtk-3.so.0"));
    }

    /// A 64-bit ELF program that needs `needed`, with RUNPATH `runpath`: what [`unresolved`] reads.
    fn program(needed: &[&str], runpath: &str) -> Vec<u8> {
        let mut strtab = vec![0u8];
        let at = |s: &str, t: &mut Vec<u8>| {
            let o = t.len() as u64;
            t.extend_from_slice(s.as_bytes());
            t.push(0);
            o
        };
        let needs: Vec<u64> = needed.iter().map(|n| at(n, &mut strtab)).collect();
        let rp = at(runpath, &mut strtab);
        let (ph, n_ph) = (64usize, 3usize);
        let str_off = ph + 56 * n_ph;
        let dyn_off = (str_off + strtab.len() + 7) & !7;
        let mut dynamic: Vec<(u64, u64)> = needs.iter().map(|o| (1, *o)).collect();
        dynamic.extend([(5, str_off as u64), (29, rp), (0, 0)]);
        let total = dyn_off + 16 * dynamic.len();
        let mut f = vec![0u8; total];
        f[..8].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1, 1, 0]);
        f[0x12..0x14].copy_from_slice(&MACHINE);
        f[0x20..0x28].copy_from_slice(&(ph as u64).to_le_bytes());
        f[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
        f[0x38..0x3a].copy_from_slice(&(n_ph as u16).to_le_bytes());
        for (i, (kind, off, size)) in [(1u32, 0usize, total), (2, dyn_off, 16 * dynamic.len()), (3, 0, 0)].into_iter().enumerate() {
            let h = ph + 56 * i;
            f[h..h + 4].copy_from_slice(&kind.to_le_bytes());
            f[h + 8..h + 16].copy_from_slice(&(off as u64).to_le_bytes());
            f[h + 16..h + 24].copy_from_slice(&(off as u64).to_le_bytes());
            f[h + 32..h + 40].copy_from_slice(&(size as u64).to_le_bytes());
        }
        f[str_off..str_off + strtab.len()].copy_from_slice(&strtab);
        for (i, (tag, val)) in dynamic.iter().enumerate() {
            let d = dyn_off + 16 * i;
            f[d..d + 8].copy_from_slice(&tag.to_le_bytes());
            f[d + 8..d + 16].copy_from_slice(&val.to_le_bytes());
        }
        f
    }

    #[test]
    fn a_library_nobody_has_is_named() {
        // A fake store: one ELF program that needs a library its RUNPATH has, one it doesn't,
        // and glibc's.
        let root = std::env::temp_dir().join(format!("nami-aur-check-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct_readonly(&root).unwrap();
        let out = "/nix/store/00000000000000000000000000000000-app-1";
        let lib = "/nix/store/11111111111111111111111111111111-libfoo-1";
        fs::create_dir_all(store.phys(out).join("bin")).unwrap();
        fs::create_dir_all(store.phys(lib).join("lib")).unwrap();
        fs::write(store.phys(lib).join("lib/libfoo.so.1"), b"x").unwrap();
        fs::write(store.phys(out).join("bin/app"), program(&["libfoo.so.1", "libbar.so.2", "libc.so.6"], &format!("{lib}/lib:$ORIGIN/../lib"))).unwrap();
        assert_eq!(unresolved(&store, out).unwrap(), [("libbar.so.2".to_string(), "bin/app".to_string())]);
        // In the package's own lib, through $ORIGIN: found.
        fs::create_dir_all(store.phys(out).join("lib")).unwrap();
        fs::write(store.phys(out).join("lib/libbar.so.2"), b"x").unwrap();
        assert!(unresolved(&store, out).unwrap().is_empty());
        // Another processor's library beside it, needing what nothing here has: not this computer's.
        let mut other = program(&["libaaudio.so"], "");
        other[0x12..0x14].copy_from_slice(&if crate::arch::ARM { 62u16 } else { 183 }.to_le_bytes());
        fs::write(store.phys(out).join("lib/libagent.so"), other).unwrap();
        assert!(unresolved(&store, out).unwrap().is_empty());
        assert!(!needed(&store.phys(out)).unwrap().contains_key("libaaudio.so"));
        // One named by its path, from $ORIGIN: there, or said.
        fs::write(store.phys(out).join("bin/py"), program(&["$ORIGIN/../lib/libbar.so.2", "$ORIGIN/../lib/libnone.so.1"], "")).unwrap();
        assert_eq!(unresolved(&store, out).unwrap(), [("$ORIGIN/../lib/libnone.so.1".to_string(), "bin/py".to_string())]);
        fs::remove_file(store.phys(out).join("bin/py")).unwrap();
        // An Android program for x86_64 (bionic's libc.so): another system's.
        fs::write(store.phys(out).join("lib/libandroid-agent.so"), program(&["libc.so", "libaaudio.so"], "")).unwrap();
        assert!(unresolved(&store, out).unwrap().is_empty());
        fs::remove_file(store.phys(out).join("lib/libandroid-agent.so")).unwrap();
        assert_eq!(needed(&store.phys(out)).unwrap().keys().cloned().collect::<Vec<_>>(), ["libbar.so.2", "libc.so.6", "libfoo.so.1"]);
        assert!(!own_libraries(&store.phys(out)).unwrap().contains("libbar.so.2"), "not an ELF library: not one that loads");
        fs::write(store.phys(out).join("lib/libown.so.1"), program(&[], "")).unwrap();
        assert!(own_libraries(&store.phys(out)).unwrap().contains("libown.so.1"));
        assert!(has_library(&store, &[lib.to_string()], "libfoo.so.1") && !has_library(&store, &[lib.to_string()], "libbar.so.2"));
        fs::remove_dir_all(&root).unwrap();
    }
}
