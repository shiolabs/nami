//! What a prebuilt package's programs and libraries load as they run (dlopen) rather than
//! link, and where they find it. Every prebuilt path (an AUR package's files, an Arch package
//! pulled in for one, a .deb recipe) puts the same folders on the RUNPATH of all its ELF
//! files, its libraries as well as its programs: glibc's dlopen looks in the RUNPATH of the
//! file that calls it, not the program's. (Electron's ANGLE, its libGLESv2.so, opens
//! libEGL.so.1; a winit program opens libwayland-client.so.0 itself.)
//!
//! The folders: the lib folder of each package it names to run with, and for each library its
//! files spell out by name (`libwayland-client.so.0`) and don't have themselves, the first of
//! the folders it was built against that has it: what Arch or Ubuntu would have installed
//! along with its dependencies, in /usr/lib, where its dlopen would find it.
//!
//! They go in autoPatchelfHook's `appendRunpaths`, which it puts on every ELF file it patches
//! (its `runtimeDependencies` go on programs alone).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use crate::store::Store;

/// This computer's ELF machine (e_machine, little-endian): what its programs are built for.
const MACHINE: [u8; 2] = if crate::arch::ARM { [183, 0] } else { [62, 0] };

/// What the ELF files in `dir` for this computer spell out as library names, less the
/// libraries the package has itself (by file name) and glibc's.
pub fn spelled_out(dir: &Path) -> Result<BTreeSet<String>> {
    let mut own = BTreeSet::new();
    let mut files = Vec::new();
    walk(dir, &mut |p, meta| {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.contains(".so") {
            own.insert(name);
        }
        if meta.is_file() && meta.len() >= 64 {
            files.push(p.to_path_buf());
        }
    })?;
    let mut out = BTreeSet::new();
    for p in files {
        let mut head = [0u8; 20];
        let ok = fs::File::open(&p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok();
        if !ok || &head[..4] != b"\x7fELF" || head[0x12..0x14] != MACHINE {
            continue;
        }
        let data = fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
        out.extend(crate::elf::mentioned_libraries(&data));
    }
    Ok(out.into_iter().filter(|s| !own.contains(s) && !is_glibc(s)).collect())
}

/// glibc's own libraries: the loader has them beside itself.
fn is_glibc(soname: &str) -> bool {
    crate::recipe::soname_package(soname) == Some(None)
}

/// The folders for the RUNPATH of every program and library in a prebuilt package's files at
/// `files`: the lib folder of each of `named` (store paths it runs with, there already), then,
/// for each library its files spell out ([`spelled_out`]), the first of `looked_in` (lib
/// folders, store paths, there already; the package's own dependencies' first) that has it.
pub fn folders(store: &Store, files: &Path, named: &[String], looked_in: &[String]) -> Result<Vec<String>> {
    let spelled = spelled_out(files)?;
    let named: Vec<String> = named.iter().map(|p| format!("{p}/lib")).filter(|d| store.phys(d).is_dir()).collect();
    // (glibc's own folder aside: the loader looks there anyway, last.)
    let listed: Vec<(String, BTreeSet<String>)> = looked_in.iter().map(|d| (d.clone(), names_in(&store.phys(d)))).filter(|(_, names)| !names.contains("libc.so.6")).collect();
    Ok(pick(&spelled, &named, &listed))
}

/// The library names in a folder.
fn names_in(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains(".so")).collect()
}

/// `named` (lib folders), then for each of `spelled` the first folder of `listed` (a folder and
/// the library names in it) that has it, once each, in that order.
fn pick(spelled: &BTreeSet<String>, named: &[String], listed: &[(String, BTreeSet<String>)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in named {
        if !out.contains(d) {
            out.push(d.clone());
        }
    }
    for s in spelled {
        if let Some((d, _)) = listed.iter().find(|(_, names)| names.contains(s))
            && !out.contains(d)
        {
            out.push(d.clone());
        }
    }
    out
}

/// Of `offered` (a package that may be used, by name, and its store path), those that have a
/// library its files spell out (`spelled`: a library's package's store path, and that library)
/// and aren't in `have` (store paths), once each: (name, store path, library).
pub fn optional(offered: &[(String, String)], spelled: &BTreeMap<String, String>, have: &[String]) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for (name, path) in offered {
        if let Some(soname) = spelled.get(path)
            && !have.contains(path)
            && !out.iter().any(|(_, p, _)| p == path)
        {
            out.push((name.clone(), path.clone(), soname.clone()));
        }
    }
    out
}

/// `folders` into a build's environment for autoPatchelfHook, after any the package file put
/// there itself.
pub fn add(env: &mut BTreeMap<String, String>, folders: &[String]) {
    if folders.is_empty() {
        return;
    }
    let v = env.entry("appendRunpaths".into()).or_default();
    for d in folders {
        if !v.split_whitespace().any(|have| have == d) {
            if !v.is_empty() {
                v.push(' ');
            }
            v.push_str(d);
        }
    }
}

/// The lib folders of `deps` (store paths, there already) and of everything they need, as a
/// loader would look: each of `deps` first, in order, then the rest.
pub fn lib_dirs(store: &Store, deps: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let closure = store.closure(deps)?;
    let firsts = deps.iter().map(|d| crate::store::base_name(d).to_string());
    for base in firsts.chain(closure) {
        let p = format!("{}/{base}", crate::store::STORE_DIR);
        for l in ["lib", "lib64"] {
            let d = format!("{p}/{l}");
            if store.phys(&p).join(l).is_dir() && !out.contains(&d) {
                out.push(d);
            }
        }
    }
    Ok(out)
}

fn walk(dir: &Path, f: &mut dyn FnMut(&Path, &fs::Metadata)) -> Result<()> {
    for e in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let p = e?.path();
        let meta = p.symlink_metadata()?;
        f(&p, &meta);
        if meta.is_dir() {
            walk(&p, f)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn picks_what_it_spells_out_from_the_first_folder_that_has_it() {
        let listed = vec![
            ("/nix/store/a-gtk3/lib".to_string(), set(&["libgtk-3.so.0"])),
            ("/nix/store/b-wayland/lib".to_string(), set(&["libwayland-client.so.0", "libwayland-egl.so.1"])),
            ("/nix/store/c-libglvnd/lib".to_string(), set(&["libEGL.so.1", "libGL.so.1"])),
            ("/nix/store/d-other-wayland/lib".to_string(), set(&["libwayland-client.so.0"])),
        ];
        let named = vec!["/nix/store/e-libnotify/lib".to_string()];
        let spelled = set(&["libEGL.so.1", "libwayland-client.so.0", "libwayland-egl.so.1", "libnowhere.so.3"]);
        // What it names first; then each folder once, the first that has a library (wayland's,
        // not the other's); one nowhere is left (it runs without it, as it would on Arch).
        assert_eq!(pick(&spelled, &named, &listed), ["/nix/store/e-libnotify/lib", "/nix/store/c-libglvnd/lib", "/nix/store/b-wayland/lib"]);
        assert!(pick(&set(&[]), &[], &listed).is_empty());
    }

    #[test]
    fn an_optional_library_only_when_its_files_name_it() {
        let x11 = "/nix/store/a-libxkbcommon".to_string();
        let pulse = "/nix/store/b-libpulseaudio".to_string();
        let keyring = "/nix/store/c-gnome-keyring".to_string();
        let spelled: BTreeMap<String, String> = [(x11.clone(), "libxkbcommon-x11.so.0".to_string()), (pulse.clone(), "libpulse.so.0".to_string())].into();
        let offered = vec![
            ("libxkbcommon-x11".to_string(), x11.clone()),
            // A program, not a library its files name: never.
            ("gnome-keyring".to_string(), keyring.clone()),
            ("libpulse".to_string(), pulse.clone()),
            // Two names for one package: once.
            ("libxkbcommon".to_string(), x11.clone()),
        ];
        assert_eq!(
            optional(&offered, &spelled, &[]),
            [("libxkbcommon-x11".to_string(), x11.clone(), "libxkbcommon-x11.so.0".to_string()), ("libpulse".to_string(), pulse.clone(), "libpulse.so.0".to_string())]
        );
        // One it names to run with already: not again.
        assert_eq!(optional(&offered, &spelled, std::slice::from_ref(&x11)).len(), 1);
        assert!(optional(&offered, &BTreeMap::new(), &[]).is_empty());
    }

    #[test]
    fn adds_after_what_the_package_file_has() {
        let mut env = BTreeMap::new();
        add(&mut env, &[]);
        assert!(!env.contains_key("appendRunpaths"));
        env.insert("appendRunpaths".to_string(), "/opt/own".to_string());
        add(&mut env, &["/nix/store/a/lib".into(), "/opt/own".into(), "/nix/store/b/lib".into()]);
        assert_eq!(env["appendRunpaths"], "/opt/own /nix/store/a/lib /nix/store/b/lib");
    }

    /// A 64-bit ELF header for this computer, then `text`: what [`spelled_out`] reads.
    fn elf(text: &str) -> Vec<u8> {
        let mut d = vec![0u8; 64];
        d[..4].copy_from_slice(b"\x7fELF");
        d[4] = 2;
        d[5] = 1;
        d[0x12..0x14].copy_from_slice(&MACHINE);
        d.extend_from_slice(text.as_bytes());
        d
    }

    #[test]
    fn spells_out_what_its_elf_files_name_less_its_own_and_glibc() {
        let root = std::env::temp_dir().join(format!("nami-dlopen-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("opt/app")).unwrap();
        // The program opens Wayland and EGL; its own library (ANGLE's kind) opens libEGL.so.1 and
        // its sibling; glibc's libdl isn't anyone's to add.
        fs::write(root.join("opt/app/app"), elf("\0libwayland-client.so.0\0libdl.so.2\0")).unwrap();
        fs::write(root.join("opt/app/libGLESv2.so"), elf("\0libEGL.so.1\0libvk_swiftshader.so\0")).unwrap();
        fs::write(root.join("opt/app/libvk_swiftshader.so"), elf("")).unwrap();
        // Not ELF, or another machine's: not read.
        fs::write(root.join("opt/app/notes.txt"), "libnotify.so.4").unwrap();
        let mut other = elf("\0libpulse.so.0\0");
        other[0x12] = 40;
        fs::write(root.join("opt/app/arm.so"), other).unwrap();
        assert_eq!(spelled_out(&root).unwrap(), set(&["libEGL.so.1", "libwayland-client.so.0"]));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn folders_from_a_store() {
        // A fake store: the package's files, a library it names to run with, one with a library
        // its own library names, one with data alone, and glibc's (which the loader looks in
        // anyway), with a library it names that isn't glibc's own.
        let root = std::env::temp_dir().join(format!("nami-dlopen-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct_readonly(&root).unwrap();
        let files = "/nix/store/00000000000000000000000000000000-app-1-files";
        let notify = "/nix/store/11111111111111111111111111111111-libnotify-1";
        let glvnd = "/nix/store/22222222222222222222222222222222-libglvnd-1";
        let data = "/nix/store/33333333333333333333333333333333-data-1";
        let glibc = "/nix/store/44444444444444444444444444444444-glibc-1";
        fs::create_dir_all(store.phys(files).join("opt/app")).unwrap();
        fs::write(store.phys(files).join("opt/app/libGLESv2.so"), elf("\0libEGL.so.1\0libmemusage.so\0")).unwrap();
        for (p, lib) in [(notify, "libnotify.so.4"), (glvnd, "libEGL.so.1"), (glibc, "libc.so.6"), (glibc, "libmemusage.so")] {
            fs::create_dir_all(store.phys(p).join("lib")).unwrap();
            fs::write(store.phys(p).join("lib").join(lib), b"x").unwrap();
        }
        fs::create_dir_all(store.phys(data).join("share")).unwrap();
        let got = folders(&store, &store.phys(files), &[notify.into(), data.into(), notify.into()], &[format!("{glibc}/lib"), format!("{notify}/lib"), format!("{glvnd}/lib")]).unwrap();
        assert_eq!(got, [format!("{notify}/lib"), format!("{glvnd}/lib")]);
        fs::remove_dir_all(&root).unwrap();
    }
}
