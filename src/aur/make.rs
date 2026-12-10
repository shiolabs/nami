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
const RUNNER: &str = r#"source "$stdenv/setup"
# stdenv's setup turns on nounset; PKGBUILDs are written for makepkg, which doesn't.
set +u
set -o pipefail
umask 0022
export HOME=/build/home startdir=/build/startdir srcdir=/build/src
mkdir -p "$HOME" "$startdir" "$srcdir"
cp -r --no-preserve=mode "$aurdir"/. "$startdir"/
export CARCH=x86_64 CHOST=x86_64-pc-linux-gnu MAKEFLAGS="-j$NIX_BUILD_CORES"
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
while IFS=$'\t' read -r name path extract commit; do
  [ -n "$name" ] || continue
  if [ -n "$commit" ]; then
    # A git source, as makepkg checks one out: the repo, at the pinned commit, on a branch makepkg.
    echo "nami: checking out $name at $commit"
    git clone --quiet --no-checkout "$path" "$srcdir/$name"
    git -C "$srcdir/$name" -c advice.detachedHead=false checkout --quiet -B makepkg "$commit"
    git -C "$srcdir/$name" config protocol.file.allow always
  elif [ "${path#/nix/store/}" != "$path" ] && [ -f "$path" ]; then
    # A file it fetched: a copy it can change, as makepkg's are (chmod +x on an AppImage).
    cp --no-preserve=mode "$path" "$srcdir/$name"
  else
    ln -sfn "$path" "$srcdir/$name"
  fi
done < /build/.sources
while IFS=$'\t' read -r name path extract commit; do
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
# And Arch's /usr/bin for the interpreters PKGBUILDs name by their full path (/usr/bin/perl).
for p in perl python3 python; do
  [ ! -e "/usr/bin/$p" ] && command -v "$p" >/dev/null && ln -s "$(command -v "$p")" "/usr/bin/$p" 2>/dev/null
done
true
# Arch's own helpers PKGBUILDs call: arch-meson, meson with Arch's defaults (its meson package's).
mkdir -p /build/.nami-bin
if command -v meson >/dev/null; then
  printf '#!/bin/sh\nexec meson setup --prefix /usr --libexecdir lib --sbindir bin --buildtype plain --auto-features enabled --wrap-mode nodownload -D b_pie=true -D python.bytecompile=1 "$@"\n' > /build/.nami-bin/arch-meson
  chmod +x /build/.nami-bin/arch-meson
fi
export PATH="/build/.nami-bin:$PATH"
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
fakeroot -- bash -e /build/.package.sh
"#;

const PACKAGE: &str = r#"set -o pipefail
umask 0022
shopt -s extglob
export pkgdir="$out"
cd "$startdir"
source ./PKGBUILD
if declare -F "package_$NAMI_PKGNAME" >/dev/null; then
  pkgname="$NAMI_PKGNAME"
  cd "$srcdir"
  "package_$NAMI_PKGNAME"
else
  cd "$srcdir"
  package
fi
"#;

/// Job 1: the PKGBUILD's functions; its output is the $pkgdir they made.
#[allow(clippy::too_many_arguments)]
pub fn makepkg(builder: &Builder, index: &Index, pkgname: &str, version: &str, aurdir: &str, sources: &[SrcFile], deps: &[String], tools: &[String], pre: &super::prefetch::Prefetched) -> Result<Built> {
    let store = builder.store();
    let stdenv = attr_path(index, "stdenv")?;
    let mut native: Vec<String> = Vec::new();
    // makepkg's tools, and base-devel's, which PKGBUILDs take as there (gettext's msgfmt, pkg-config, the autotools).
    for t in ["libarchive", "file", "fakeroot", "gnupatch", "which", "zstd", "unzip", "xz", "bzip2", "gettext", "pkg-config", "autoconf", "automake", "libtool", "bison", "flex", "gnum4", "curl", "dbus", "perl"] {
        native.push(tool_path(index, t)?);
    }
    if sources.iter().any(|s| s.git.is_some()) {
        native.push(tool_path(index, "git")?);
    }
    native.extend(tools.iter().cloned());
    let out = crate::build::placeholder("out");
    let name = format!("{pkgname}-{version}-pkgdir");
    let mut env = crate::build::build_env(&recipe(pkgname, version), &out, &stdenv, None, &[], deps, &native)?;
    env.insert("aurdir".into(), aurdir.into());
    env.insert("NAMI_PKGNAME".into(), pkgname.into());
    let listed: String = sources.iter().map(|s| format!("{}\t{}\t{}\t{}\n", s.name, s.path, u8::from(s.extract), s.git.as_deref().unwrap_or_default())).collect();
    store.realise(std::slice::from_ref(&stdenv))?;
    let shell = crate::build::stdenv_shell(store, &stdenv)?;
    let mut inputs: Vec<String> = deps.iter().chain(&native).cloned().collect();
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

/// .pc files say `prefix=/usr`: their package's folder, as the build fills it in.
const PC_FIXUP: &str = r#"for pc in "$out"/lib/pkgconfig/*.pc "$out"/share/pkgconfig/*.pc; do
  [ -f "$pc" ] && [ ! -L "$pc" ] && sed -i -e "s|^prefix=/usr\$|prefix=$out|" -e "s|^exec_prefix=/usr\$|exec_prefix=$out|" "$pc"
done
"#;

/// Job 2: files laid out at `src` (a store path) made to run here: autoPatchelf to `deps`'
/// libraries, paths into /usr redirected. `strip`: unless the PKGBUILD says `!strip`.
/// `unfound`: libraries known to be nowhere (said already): autoPatchelf leaves what it can't
/// find as it is, rather than stopping.
#[allow(clippy::too_many_arguments)]
pub fn fixup(builder: &Builder, index: &Index, name: &str, version: &str, src: &str, redirects: &[String], deps: &[String], strip: bool, unfound: &[String]) -> Result<Built> {
    let store = builder.store();
    let stdenv = attr_path(index, "stdenv")?;
    // The libraries are only looked in, never set up: their packages' setup hooks aren't run
    // (two Qts' would refuse each other, as Chrome's Qt 5 and Qt 6 parts need). Where to look:
    // every lib folder in what they need, as their RUNPATHs would find them.
    store.realise(deps)?;
    // Its own dependencies' first: where a library is in two, theirs is the one.
    let mut lib_dirs: Vec<String> = Vec::new();
    let closure = store.closure(deps)?;
    let firsts = deps.iter().map(|d| crate::store::base_name(d).to_string());
    for base in firsts.chain(closure) {
        let p = format!("{}/{base}", crate::store::STORE_DIR);
        for l in ["lib", "lib64"] {
            let d = format!("{p}/{l}");
            if store.phys(&p).join(l).is_dir() && !lib_dirs.contains(&d) {
                lib_dirs.push(d);
            }
        }
    }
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
    if !unfound.is_empty() {
        // (One pattern: the hook reads it as a single word set by the environment.)
        env.insert("autoPatchelfIgnoreMissingDeps".into(), "*".into());
    }
    env.insert("preFixup".into(), format!("for d in $namiLibDirs; do addAutoPatchelfSearchPath \"$d\"; done\n{}{PC_FIXUP}", crate::build::deb_fixup(redirects)));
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
        for n in &l.needed {
            out.entry(n.clone()).or_default().push(rel.to_string());
        }
    })?;
    Ok(out)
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
                fs::File::open(p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && &head[..4] == b"\x7fELF" && head[0x12..0x14] == X86_64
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

/// e_machine, little-endian: EM_X86_64.
const X86_64: [u8; 2] = [62, 0];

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
        if data.get(0x12..0x14) != Some(&X86_64[..]) {
            continue;
        }
        if let Some(l) = crate::elf::linking(&data) {
            // Android's (bionic: an unversioned libc.so) and musl's: for another system, carried
            // along (an IDE's emulator agents), not run here.
            if l.needed.iter().any(|n| n == "libc.so" || n.starts_with("libc.musl-")) {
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
            if is_glibc(n) {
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
        f[0x12..0x14].copy_from_slice(&X86_64);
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
        // An arm64 library beside it, needing what nothing here has: not this computer's.
        let mut arm = program(&["libaaudio.so"], "");
        arm[0x12..0x14].copy_from_slice(&183u16.to_le_bytes());
        fs::write(store.phys(out).join("lib/libagent.so"), arm).unwrap();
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
