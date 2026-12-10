// nami's examples (examples/packages, projects, services), built into nami
// as files `nami new` copies into your folders. nami reads none of them
// itself: what a computer or project uses is what's in your files. Whatever
// is there is built in: nami's public repo has no namiOS packages (namios,
// namios-*), and a missing folder is just empty. namiOS's own packages are
// beside nami/, in ../namios/packages (here, and where namiOS's public repo is
// checked out beside nami's): built in with nami's, as packages/<name>.
use std::fmt::Write;
use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// A nami file as nami writes it: `.nami.yaml`, whichever ending the example has.
fn current(rel: String) -> String {
    match rel.strip_suffix(".nami") {
        Some(stem) => format!("{stem}.nami.yaml"),
        None => rel,
    }
}

fn main() {
    // namiOS's part of nami (../namios/, src/nami_os.rs): built in when it's beside nami/,
    // here and where shiolabs/namios is checked out beside shiolabs/nami. nami's public repo
    // alone hasn't it; NAMI_WITHOUT_NAMIOS=1 builds what that builds.
    // A Mac's nami never has it, nor an ARM computer's: namiOS is an x86_64 Linux system
    // (docs/macos.md, docs/arm.md).
    println!("cargo::rustc-check-cfg=cfg(namios)");
    println!("cargo:rerun-if-env-changed=NAMI_WITHOUT_NAMIOS");
    let namios = Path::new("../namios/src/mod.rs");
    if namios.exists() {
        // (Only when it's here: a path that isn't would run this again at every build.)
        println!("cargo:rerun-if-changed=../namios/src/mod.rs");
        let linux = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux");
        let x86_64 = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "x86_64");
        if linux && x86_64 && std::env::var_os("NAMI_WITHOUT_NAMIOS").is_none_or(|v| v.is_empty() || v == "0") {
            println!("cargo:rustc-cfg=namios");
        }
    }
    let mut files = Vec::new();
    for d in ["packages", "projects", "services"] {
        let dir = Path::new("examples").join(d);
        println!("cargo:rerun-if-changed={}", dir.display());
        walk(&dir, &mut files);
    }
    files.sort();
    let namios_packages = Path::new("../namios/packages");
    let mut namios_files = Vec::new();
    // (Only when it's there, as namiOS's part: a path that isn't would run this again at every build.)
    if namios_packages.is_dir() {
        println!("cargo:rerun-if-changed={}", namios_packages.display());
        walk(namios_packages, &mut namios_files);
    }
    namios_files.sort();
    let mut code = String::from("pub(crate) const EXAMPLES: &[(&str, &[u8])] = &[\n");
    for f in files {
        let rel = current(f.strip_prefix("examples").unwrap().display().to_string());
        writeln!(code, "    ({rel:?}, include_bytes!({:?})),", f.canonicalize().unwrap().display().to_string()).unwrap();
    }
    for f in namios_files {
        let rel = current(f.strip_prefix("../namios").unwrap().display().to_string());
        writeln!(code, "    ({rel:?}, include_bytes!({:?})),", f.canonicalize().unwrap().display().to_string()).unwrap();
    }
    code.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("examples.rs"), code).unwrap();
    // This release's notes (docs/releases/<version>.md), for Updates' What's New
    // once it's installed (src/selfupdate.rs).
    let notes = Path::new("docs/releases").join(format!("{}.md", std::env::var("CARGO_PKG_VERSION").unwrap()));
    println!("cargo:rerun-if-changed=docs/releases");
    let code = match notes.canonicalize() {
        Ok(f) => format!("Some(include_str!({:?}))", f.display().to_string()),
        Err(_) => "None".to_string(),
    };
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("notes.rs"), code).unwrap();
}
