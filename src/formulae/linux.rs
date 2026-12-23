//! A bottle on Linux. Homebrew builds its Linux bottles against a recent glibc and asks for
//! their loader at `<prefix>/lib/ld.so`, which `brew` links to the system's, or to its own glibc
//! where the system's is too old. nami links it to nixpkgs' glibc from the catalog, with GCC's
//! runtime libraries beside it (every bottle looks in `<prefix>/lib` last), so a bottle runs the
//! same on any distribution, namiOS too. A formula's store path names both
//! (`share/nami/formula-runtime`), so cleaning up keeps them while a formula needs them.
//!
//! Some bottles look for another formula's libraries in `<prefix>/lib` alone, where `brew link`
//! has them, so nami links a keg's there too ([`link_libraries`]).
//!
//! The placeholders in an ELF file are in its loader's path and its RPATH, and /home/linuxbrew
//! is longer than they are: nixpkgs' patchelf writes the new ones.
//!
//! A prefix `brew` set up keeps its own loader and libraries: nami only adds kegs there.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{ensure, Context, Result};

use super::{relocate, Prefix};
use crate::store::{base_name, Store, STORE_DIR};

/// In a formula's store path: the glibc and the GCC libraries its bottles run with.
pub const RUNTIME_FILE: &str = "share/nami/formula-runtime";

struct Tools {
    glibc: String,
    gcc: String,
    patchelf: PathBuf,
}

/// What pouring takes on Linux, fetched when a bottle is first poured.
pub struct Linux<'a> {
    store: &'a Store,
    tools: OnceCell<Tools>,
}

impl<'a> Linux<'a> {
    pub fn new(store: &'a Store) -> Linux<'a> {
        Linux { store, tools: OnceCell::new() }
    }

    pub fn store(&self) -> &'a Store {
        self.store
    }

    fn tools(&self) -> Result<&Tools> {
        if let Some(t) = self.tools.get() {
            return Ok(t);
        }
        let index = crate::index::Index::load(self.store).context("Homebrew's bottles run with glibc from nami's catalog")?;
        let path = |attr: &str, output: &str| -> Result<String> { index.get(attr)?.outputs.get(output).cloned().flatten().with_context(|| format!("the catalog has no {attr} ({output})")) };
        let (glibc, gcc, patchelf) = (path("glibc", "out")?, path("gcc-unwrapped", "lib")?, path("patchelf", "out")?);
        self.store.realise(&[glibc.clone(), gcc.clone(), patchelf.clone()]).context("fetching what Homebrew's bottles run with")?;
        Ok(self.tools.get_or_init(|| Tools { patchelf: self.store.phys(&patchelf).join("bin/patchelf"), glibc, gcc }))
    }

    /// `<prefix>/lib/ld.so` and GCC's libraries there, before anything in the prefix runs.
    pub fn link_runtime(&self, px: &Prefix) -> Result<()> {
        let t = self.tools()?;
        link(px, &t.glibc, &t.gcc, false)
    }

    /// The glibc and GCC libraries, as a formula's store path names them.
    pub fn runtime(&self) -> Result<[String; 2]> {
        let t = self.tools()?;
        Ok([t.glibc.clone(), t.gcc.clone()])
    }

    /// A keg made from its maker's download (made.rs): its programs run with the loader and
    /// libraries the bottles have, as they'd look in /lib and /usr/lib otherwise. A library that
    /// is in none of those stops it, by name.
    pub fn settle(&self, name: &str, dir: &Path, deps: &[String], px: &Prefix) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let mut elves = Vec::new();
        let mut own = std::collections::BTreeSet::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d)?.flatten() {
                let (p, t) = (e.path(), e.file_type()?);
                own.insert(e.file_name().to_string_lossy().into_owned());
                if t.is_dir() {
                    stack.push(p);
                } else if t.is_file() && starts_as_elf(&p) {
                    elves.push(p);
                } else if t.is_file() && starts_as_mach_o(&p) && (d == dir.join("bin") || d == dir.join("sbin")) {
                    anyhow::bail!("{name}'s download is for Macs");
                }
            }
        }
        let machine: [u8; 2] = if crate::arch::ARM { [183, 0] } else { [62, 0] };
        for p in elves {
            let data = std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
            let leaf = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let in_bin = p.parent().is_some_and(|d| d == dir.join("bin") || d == dir.join("sbin"));
            if data.get(0x12..0x14) != Some(&machine[..]) {
                ensure!(!in_bin, "{name}'s program {leaf} is for another kind of computer");
                continue;
            }
            // (No loader: a program that needs nothing, as Go makes them, or a library.)
            let interpreter = crate::elf::interpreter(&data);
            let Some(l) = crate::elf::linking(&data).filter(|l| !l.needed.is_empty()) else { continue };
            if l.needed.iter().any(|n| n.starts_with("libc.musl") || n.starts_with("ld-musl")) {
                continue;
            }
            let rpath = made_rpath(&l, deps, px);
            let dirs: Vec<&str> = rpath.split(':').filter(|d| !d.starts_with('$')).collect();
            let missing: Vec<&str> = l.needed.iter().map(String::as_str).filter(|n| !own.contains(*n) && !crate::prefetch::is_glibc(n) && !dirs.iter().any(|d| Path::new(d).join(n).exists())).collect();
            ensure!(missing.is_empty(), "{name}'s {leaf} needs {}, which none of the formulae it depends on has", crate::tell::and_list(&missing.iter().map(|m| m.to_string()).collect::<Vec<_>>()));
            let mode = p.metadata()?.permissions().mode();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode | 0o600))?;
            let mut patchelf = Command::new(&self.tools()?.patchelf);
            if interpreter.is_some() {
                patchelf.arg("--set-interpreter").arg(loader(px));
            }
            let out = patchelf.arg("--set-rpath").arg(&rpath).arg(&p).stdin(Stdio::null()).output().context("running patchelf")?;
            ensure!(out.status.success(), "patchelf couldn't change {}: {}", p.display(), String::from_utf8_lossy(&out.stderr).trim());
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode))?;
        }
        Ok(())
    }

    /// Every ELF file's loader and RPATH with their placeholders replaced.
    pub fn relocate(&self, dir: &Path, map: &[(&str, String)]) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d)?.flatten() {
                let (p, t) = (e.path(), e.file_type()?);
                if t.is_dir() {
                    stack.push(p);
                    continue;
                }
                if !t.is_file() || !starts_as_elf(&p) {
                    continue;
                }
                let data = std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
                let args = patches(&data, map);
                if args.is_empty() {
                    continue;
                }
                let mode = e.metadata()?.permissions().mode();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode | 0o600))?;
                let out = Command::new(&self.tools()?.patchelf).args(&args).arg(&p).stdin(Stdio::null()).output().context("running patchelf")?;
                ensure!(out.status.success(), "patchelf couldn't change {}: {}", p.display(), String::from_utf8_lossy(&out.stderr).trim());
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode))?;
                // A placeholder left would make it fail to start later: an error now.
                let now = std::fs::read(&p)?;
                ensure!(patches(&now, map).is_empty(), "{} still names {} after relocating", p.display(), relocate::PLACEHOLDER);
            }
        }
        Ok(())
    }
}

/// Where a program's RPATH looks for the libraries it links, in a keg made from its maker's
/// download: its own `$ORIGIN` ones first, then those of what it depends on, then the prefix's.
fn made_rpath(l: &crate::elf::Linking, deps: &[String], px: &Prefix) -> String {
    let own = l.runpath.as_deref().or(l.rpath.as_deref()).unwrap_or_default().split(':').filter(|d| d.starts_with("$ORIGIN") || d.starts_with("${ORIGIN}") || Path::new(d).starts_with(&px.root)).map(String::from);
    let kegs = deps.iter().map(|d| px.opt().join(d.rsplit('/').next().unwrap_or(d)).join("lib").display().to_string());
    let mut out: Vec<String> = Vec::new();
    for d in own.chain(kegs).chain([px.root.join("lib").display().to_string()]) {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out.join(":")
}

fn starts_as_mach_o(p: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && [[0xcf, 0xfa, 0xed, 0xfe], [0xca, 0xfe, 0xba, 0xbe]].contains(&head)
}

fn starts_as_elf(p: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == *b"\x7fELF"
}

/// patchelf's arguments for a file's loader and RPATH, where they have a placeholder.
fn patches(data: &[u8], map: &[(&str, String)]) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(i) = crate::elf::interpreter(data).filter(|i| i.contains(relocate::PLACEHOLDER)) {
        args.extend(["--set-interpreter".to_string(), relocate::replace_all(&i, map)]);
    }
    if let Some(l) = crate::elf::linking(data) {
        // RPATH stays RPATH: it holds for the libraries of its libraries too, RUNPATH doesn't.
        let (path, force) = match (l.runpath, l.rpath) {
            (Some(p), _) => (p, false),
            (None, Some(p)) => (p, true),
            (None, None) => return args,
        };
        if path.contains(relocate::PLACEHOLDER) {
            args.extend(force.then(|| "--force-rpath".to_string()));
            args.extend(["--set-rpath".to_string(), relocate::replace_all(&path, map)]);
        }
    }
    args
}

fn loader(px: &Prefix) -> PathBuf {
    px.root.join("lib/ld.so")
}

/// The glibc nami linked `<prefix>/lib/ld.so` to; None when there's no link, or it's brew's.
fn linked_glibc(px: &Prefix) -> Option<String> {
    let to = std::fs::read_link(loader(px)).ok()?;
    let base = to.strip_prefix(STORE_DIR).ok()?.components().next()?;
    Some(base.as_os_str().to_string_lossy().into_owned())
}

/// `2.44-79` of `<hash>-glibc-2.44-79`.
fn version(path: &str) -> Vec<u64> {
    let v = base_name(path).rsplit_once("glibc-").map_or("", |(_, v)| v);
    v.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// Links the loader and GCC's libraries, unless brew has its own there or, without `replace`,
/// nami's are of a newer glibc already: a bottle poured with that one may need it.
fn link(px: &Prefix, glibc: &str, gcc: &str, replace: bool) -> Result<()> {
    let ld = loader(px);
    if ld.symlink_metadata().is_ok() {
        let Some(now) = linked_glibc(px) else { return Ok(()) };
        if !replace && ld.exists() && version(&now) >= version(glibc) {
            return Ok(());
        }
    }
    let lib = px.root.join("lib");
    std::fs::create_dir_all(&lib).with_context(|| format!("can't make {}", lib.display()))?;
    for e in std::fs::read_dir(Path::new(gcc).join("lib")).with_context(|| format!("reading {gcc}"))?.flatten() {
        let n = e.file_name();
        if n.to_string_lossy().contains(".so.") && !n.to_string_lossy().ends_with(".py") {
            let to = lib.join(&n);
            if to.symlink_metadata().is_err() || std::fs::read_link(&to).is_ok_and(|t| t.starts_with(STORE_DIR)) {
                put_link(&e.path(), &to)?;
            }
        }
    }
    put_link(&Path::new(glibc).join("lib").join(crate::arch::LOADER_NAME), &ld)
}

/// A keg's own libraries linked in `<prefix>/lib`, through its `opt` link, so a newer keg's take
/// their place. Not a keg-only formula's, nor over what's there from brew or another formula.
pub fn link_libraries(k: &super::Keg, px: &Prefix) -> Result<()> {
    if k.keg_only {
        return Ok(());
    }
    let lib = px.root.join("lib");
    for e in std::fs::read_dir(px.keg(k).join("lib")).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !(n.ends_with(".so") || n.contains(".so.")) || !e.path().is_file() {
            continue;
        }
        let to = lib.join(&n);
        // (One left by a formula that went is no one's.)
        if to.symlink_metadata().is_ok() && (to.exists() || !ours(&to)) {
            continue;
        }
        put_link(&Path::new("../opt").join(&k.name).join("lib").join(&n), &to)?;
    }
    Ok(())
}

/// Whether a link in `<prefix>/lib` is one nami made: to the store, or through `opt`.
fn ours(link: &Path) -> bool {
    std::fs::read_link(link).is_ok_and(|t| t.starts_with(STORE_DIR) || t.starts_with("../opt"))
}

fn put_link(from: &Path, to: &Path) -> Result<()> {
    let tmp = to.with_file_name(format!(".{}.nami-link", to.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(from, &tmp)?;
    std::fs::rename(&tmp, to).with_context(|| format!("can't link {}", to.display()))
}

/// After a clean-up, or before kegs already there are used: a loader that went is linked to the
/// newest glibc a formula still here names. With no formula left, nami's links go.
pub fn mend(store: &Store, px: &Prefix) {
    // The libraries of kegs that went.
    for e in std::fs::read_dir(px.root.join("lib")).into_iter().flatten().flatten() {
        if std::fs::read_link(e.path()).is_ok_and(|t| t.starts_with("../opt")) && !e.path().exists() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    // No formula left at all: nami's links go.
    if std::fs::read_dir(px.cellar()).is_ok_and(|mut d| d.next().is_none()) {
        for e in std::fs::read_dir(px.root.join("lib")).into_iter().flatten().flatten() {
            if ours(&e.path()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        return;
    }
    let ld = loader(px);
    if ld.exists() || (ld.symlink_metadata().is_ok() && linked_glibc(px).is_none()) {
        return;
    }
    let mut found: Vec<(String, String)> = super::store_paths(store)
        .iter()
        .filter_map(|p| {
            let text = std::fs::read_to_string(p.join(RUNTIME_FILE)).ok()?;
            let mut l = text.lines().map(String::from);
            Some((l.next()?, l.next()?))
        })
        .filter(|(g, c)| Path::new(g).exists() && Path::new(c).exists())
        .collect();
    found.sort_by_key(|(g, _)| version(g));
    if let Some((glibc, gcc)) = found.pop()
        && let Err(e) = link(px, &glibc, &gcc, true)
    {
        crate::say!("warning: Homebrew's formulae have no loader: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// jq 1.8.2's bottle for x86_64_linux (its program's headers, dynamic section and strings):
    /// the loader and the RPATH have placeholders, nothing else does.
    #[test]
    fn jqs_linux_bottle_is_relocated() {
        let data = include_bytes!("../../tests/fixtures/formulae/jq-bin-head.elf");
        let map = relocate::placeholders("/home/linuxbrew/.linuxbrew", "/home/linuxbrew/.linuxbrew/Homebrew", true);
        let a = patches(data, &map);
        let p = "/home/linuxbrew/.linuxbrew";
        assert_eq!(a, [
            "--set-interpreter".to_string(),
            format!("{p}/lib/ld.so"),
            "--force-rpath".into(),
            "--set-rpath".into(),
            format!("{p}/Cellar/jq/1.8.2/lib:{p}/opt/gcc/lib/gcc/current:{p}/opt/oniguruma/lib:{p}/lib"),
        ]);
        assert!(patches(b"#!/bin/sh\n", &map).is_empty());
    }

    #[test]
    fn a_kegs_libraries_are_linked_in_lib() {
        let root = std::env::temp_dir().join(format!("nami-brew-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let px = Prefix { root: root.clone(), repository: root.clone() };
        let k = |keg_only| super::super::Keg { name: "luv".into(), version: "1.53".into(), url: String::new(), sha256: String::new(), cellar: String::new(), deps: Vec::new(), steps: Vec::new(), keg_only, made: Vec::new(), build: None };
        let keg = px.keg(&k(false));
        std::fs::create_dir_all(keg.join("lib/lua")).unwrap();
        for f in ["libluv.so.1", "libluv.a", "libz.so.1"] {
            std::fs::write(keg.join("lib").join(f), "").unwrap();
        }
        std::fs::create_dir_all(root.join("opt")).unwrap();
        std::os::unix::fs::symlink("../Cellar/luv/1.53", root.join("opt/luv")).unwrap();
        std::fs::create_dir_all(root.join("lib")).unwrap();
        std::fs::write(root.join("lib/libz.so.1"), "brew's").unwrap();
        link_libraries(&k(true), &px).unwrap();
        assert!(!root.join("lib/libluv.so.1").exists(), "keg-only");
        link_libraries(&k(false), &px).unwrap();
        assert_eq!(std::fs::read_link(root.join("lib/libluv.so.1")).unwrap(), Path::new("../opt/luv/lib/libluv.so.1"));
        assert!(root.join("lib/libluv.so.1").exists() && root.join("lib/libluv.a").symlink_metadata().is_err());
        assert_eq!(std::fs::read_to_string(root.join("lib/libz.so.1")).unwrap(), "brew's");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn brews_own_loader_stays() {
        let root = std::env::temp_dir().join(format!("nami-brew-ld-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let px = Prefix { root: root.clone(), repository: root.clone() };
        let gcc = root.join("gcc");
        std::fs::create_dir_all(gcc.join("lib")).unwrap();
        std::fs::write(gcc.join("lib/libgcc_s.so.1"), "").unwrap();
        std::fs::create_dir_all(root.join("lib")).unwrap();
        std::os::unix::fs::symlink("/lib64/ld-linux-x86-64.so.2", loader(&px)).unwrap();
        let (old, new) = ("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-glibc-2.42-10", "/nix/store/1123456789abcdfghijklmnpqrsvwxyz-glibc-2.44-79");
        let gcc = gcc.display().to_string();
        link(&px, new, &gcc, false).unwrap();
        assert_eq!(std::fs::read_link(loader(&px)).unwrap(), Path::new("/lib64/ld-linux-x86-64.so.2"));
        assert!(root.join("lib/libgcc_s.so.1").symlink_metadata().is_err());
        std::fs::remove_file(loader(&px)).unwrap();
        link(&px, new, &gcc, false).unwrap();
        assert_eq!(linked_glibc(&px).as_deref(), Some(base_name(new)));
        assert!(root.join("lib/libgcc_s.so.1").exists());
        assert!(version(new) > version(old));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
