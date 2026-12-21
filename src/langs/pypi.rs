//! `pypi:<name>`: a Python tool from PyPI in an environment of its own, as pipx and `uv tool`
//! make one. uv (from nixpkgs) resolves it and what it needs into wheels, each with its
//! sha256 (`uv pip compile --no-build`, as pylock.toml), for nixpkgs' Python. The build makes
//! a venv with that Python, installs the wheels into it offline, and links the package's own
//! programs (its console scripts, and the programs its wheel carries) into bin.
//!
//! Wheels only: a package PyPI has only as source code (an sdist) would run its build code to
//! be resolved at all, so it's refused, named.

use std::fs;

use anyhow::{bail, Context, Result};

use super::{host_command, run_host, Cx, Job, Lang, Resolved, Scratch, Spec};
use crate::prefetch::{Check, Elves, File};

pub const INDEX: &str = "https://pypi.org/simple";
const JSON: &str = "https://pypi.org/pypi";

/// PyPI's simple index: NAMI_PYPI_INDEX for tests (a stand-in served on this computer).
fn index_url() -> String {
    std::env::var("NAMI_PYPI_INDEX").ok().filter(|s| s.starts_with("http")).unwrap_or_else(|| INDEX.to_string())
}

/// PEP 503's name: lower case, runs of `-_.` one `-`.
pub fn normalize(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if "-_.".contains(c) {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// A wheel's file name, as its tags: (python, abi, platform), each a set.
pub fn wheel_tags(file: &str) -> Option<(Vec<String>, Vec<String>, Vec<String>)> {
    let stem = file.strip_suffix(".whl")?;
    let parts: Vec<&str> = stem.split('-').collect();
    if parts.len() < 5 {
        return None;
    }
    let n = parts.len();
    let set = |s: &str| s.split('.').map(String::from).collect::<Vec<_>>();
    Some((set(parts[n - 3]), set(parts[n - 2]), set(parts[n - 1])))
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        _ => "x86_64",
    }
}

/// This Mac's macOS version (None on Linux), asked once.
fn macos() -> Option<(u32, u32)> {
    static V: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *V.get_or_init(crate::casks::macos_version)
}

/// Whether a wheel's platform tag runs here: Linux's (manylinux, linux) for this processor; on
/// a Mac (`mac`: its macOS version), macOS's for this processor (or both, universal2) and a
/// macOS no newer than this one.
pub fn platform_fits(tag: &str, mac: Option<(u32, u32)>, arch: &str) -> bool {
    if tag == "any" {
        return true;
    }
    let Some(here) = mac else {
        return (tag.starts_with("manylinux") || tag.starts_with("linux_")) && tag.ends_with(arch);
    };
    let Some(rest) = tag.strip_prefix("macosx_") else { return false };
    let mut parts = rest.splitn(3, '_');
    let (Some(major), Some(minor), Some(cpu)) = (parts.next(), parts.next(), parts.next()) else { return false };
    let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>()) else { return false };
    let cpus: &[&str] = if arch == "aarch64" { &["arm64", "universal2"] } else { &["x86_64", "intel", "universal2", "universal"] };
    cpus.contains(&cpu) && (major, minor) <= here
}

/// How well a wheel fits: None when it's for another kind of computer; else higher for one
/// built for this one (its own platform, then CPython's ABI, then the stable ABI).
pub fn wheel_score(file: &str) -> Option<i32> {
    wheel_score_on(file, macos(), arch())
}

fn wheel_score_on(file: &str, mac: Option<(u32, u32)>, arch: &str) -> Option<i32> {
    let (py, abi, plat) = wheel_tags(file)?;
    let plat_ok = plat.iter().any(|p| platform_fits(p, mac, arch));
    if !plat_ok || !py.iter().any(|p| p.starts_with("py3") || p.starts_with("cp3") || p == "py2.py3") {
        return None;
    }
    let mut score = 0;
    if !plat.iter().any(|p| p == "any") {
        score += 100;
    }
    if abi.iter().any(|a| a.starts_with("cp3")) {
        score += 20;
    } else if abi.iter().any(|a| a == "abi3") {
        score += 10;
    }
    Some(score)
}

/// The CPython a set of wheels is for (`python313` of `cp313`), when one is: else nixpkgs'
/// python3.
pub fn python_for(files: &[File], cx: &Cx) -> String {
    for f in files {
        let Some((_, abi, _)) = wheel_tags(&super::file_name(&f.url)) else { continue };
        if let Some(v) = abi.iter().find_map(|a| a.strip_prefix("cp3").map(|r| r.trim_end_matches(['t', 'm', 'd']).to_string())).filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit())) {
            let attr = format!("python3{v}");
            if cx.index.get(&attr).is_ok() {
                return attr;
            }
        }
    }
    "python3".to_string()
}

/// uv's pylock.toml: each package's version and its wheel for here.
pub fn read_pylock(text: &str) -> Result<Vec<(String, String, File)>> {
    read_pylock_on(text, macos(), arch())
}

fn read_pylock_on(text: &str, mac: Option<(u32, u32)>, arch: &str) -> Result<Vec<(String, String, File)>> {
    let v: toml::Value = toml::from_str(text).context("reading uv's pylock.toml")?;
    let mut out = Vec::new();
    let mut no_wheel = Vec::new();
    for p in v.get("packages").and_then(|p| p.as_array()).into_iter().flatten() {
        let name = p.get("name").and_then(|n| n.as_str()).context("a package with no name")?.to_string();
        let version = p.get("version").and_then(|n| n.as_str()).unwrap_or_default().to_string();
        let wheels = p.get("wheels").and_then(|w| w.as_array()).cloned().unwrap_or_default();
        let best = wheels
            .iter()
            .filter_map(|w| {
                let url = w.get("url")?.as_str()?.to_string();
                let sha = w.get("hashes")?.get("sha256")?.as_str()?.to_string();
                let file = super::file_name(&url);
                Some((wheel_score_on(&file, mac, arch)?, url, sha, file))
            })
            .max_by_key(|(s, ..)| *s);
        match best {
            Some((_, url, sha, file)) => out.push((name, version, File { url, name: file, sha256: Some(sha), check: Check::None })),
            None => no_wheel.push(format!("{name} {version}")),
        }
    }
    if !no_wheel.is_empty() {
        bail!("PyPI has no wheel of {} for this computer: nami installs Python packages from wheels only, for now", no_wheel.join(", "));
    }
    Ok(out)
}

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let python = cx.tool("python3")?;
    let uv = cx.tool("uv")?;
    let scratch = Scratch::new("pypi")?;
    let req = match &spec.version {
        Some(v) => format!("{}=={v}\n", spec.name),
        None => format!("{}\n", spec.name),
    };
    fs::write(scratch.path().join("requirements.in"), req)?;
    let mut cmd = host_command(cx, &uv.join("bin/uv"), &[uv.clone(), python.clone()], &scratch)?;
    cmd.args(["pip", "compile", "requirements.in", "--python"]).arg(python.join("bin/python3"));
    cmd.args(["--no-build", "--no-header", "--no-annotate", "--no-config", "--quiet", "--index-url", &index_url(), "-o", "pylock.toml"]);
    cmd.env("UV_CACHE_DIR", scratch.path().join("uv-cache")).env("UV_PYTHON_DOWNLOADS", "never").env("UV_NO_CONFIG", "1");
    if let Err(e) = run_host(cmd, "uv pip compile") {
        let said = format!("{e:#}");
        if said.contains("no usable wheels") || said.contains("building from source is disabled") {
            bail!("{said}\nnami installs Python packages from wheels only, for now: one PyPI has only as source code isn't built");
        }
        return Err(e);
    }
    let lock = fs::read_to_string(scratch.path().join("pylock.toml")).context("uv wrote no pylock.toml")?;
    let found = read_pylock(&lock)?;
    let version = found.iter().find(|(n, ..)| normalize(n) == normalize(&spec.name)).map(|(_, v, _)| v.clone()).with_context(|| format!("uv's resolution has no {}", spec.name))?;
    let count = found.len();
    Ok(Resolved { version, files: found.into_iter().map(|(.., f)| f).collect(), count, ..Default::default() })
}

/// The venv's builder: wheels in by their names, installed offline, the package's programs linked.
/// The venv is in a folder of the package's name, so two tools' venvs don't meet in a profile.
const SCRIPT: &str = r#"export HOME=$NIX_BUILD_TOP/home UV_CACHE_DIR=$NIX_BUILD_TOP/uv-cache UV_PYTHON_DOWNLOADS=never UV_NO_CONFIG=1
mkdir -p "$HOME" "$out/bin"
venv="$out/lib/pypi/$NAMI_PACKAGE"
mkdir -p "$out/lib/pypi"
"$NAMI_PYTHON" -m venv --without-pip "$venv"
uv pip install --python "$venv/bin/python" --offline --no-deps --no-index --no-cache --link-mode copy --compile-bytecode "$set"/*.whl
"$venv/bin/python" - "$NAMI_PACKAGE" > $NIX_BUILD_TOP/.programs <<'EOF'
import sys, importlib.metadata as m
d = m.distribution(sys.argv[1])
names = set()
for e in d.entry_points:
    if e.group in ("console_scripts", "gui_scripts"):
        names.add(e.name)
for f in d.files or []:
    p = str(f)
    if p.startswith("../../../bin/"):
        names.add(p.rsplit("/", 1)[1])
for n in sorted(names):
    print(n)
EOF
if [ ! -s $NIX_BUILD_TOP/.programs ]; then
  echo "nami: $NAMI_PACKAGE has no programs to run (no console scripts): it's a library"
  exit 1
fi
while IFS= read -r p; do
  ln -s "../lib/pypi/$NAMI_PACKAGE/bin/$p" "$out/bin/$p"
done < $NIX_BUILD_TOP/.programs
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let rel = |f: &crate::prefetch::File| -> Result<String> {
        let name = super::file_name(&f.url);
        anyhow::ensure!(name.ends_with(".whl") && wheel_tags(&name).is_some(), "{what}: {} isn't a wheel", f.url);
        Ok(name)
    };
    let (set, items) = super::fetch_set(cx, &format!("pypi-{}-{}-wheels", spec.short(), r.version), r, &rel, &|_| Vec::new())?;
    let mut elves = Elves::default();
    for i in &items {
        elves.add_zip(&fs::read(cx.store.phys(&set).join(&i.rel))?).with_context(|| format!("reading {}", i.rel))?;
    }
    let libs = crate::prefetch::libraries(cx.store, cx.index, &what, &elves)?;
    let python = python_for(&r.files, cx);
    let mut job = Job::new(&format!("pypi-{}", spec.short()), &r.version, SCRIPT);
    job.tools = vec![python.clone(), "uv".into()];
    job.libs = libs;
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.env.insert("NAMI_PYTHON".into(), format!("{}/bin/python3", cx.program_path(&python)?));
    job.env.insert("NAMI_PACKAGE".into(), spec.name.clone());
    job.autopatch = elves.any;
    job.strip = false;
    job.run(cx)
}

// ---------- search and info ----------

/// PyPI has no search to ask: its package of exactly that name.
pub fn search(store: &crate::store::Store, q: &str) -> Result<Vec<crate::query::Item>> {
    let spec = Spec { lang: Lang::Pypi, name: q.trim().to_string(), version: None };
    if !super::valid_name(Lang::Pypi, &spec.name) {
        return Ok(Vec::new());
    }
    Ok(info(store, &spec)?.into_iter().collect())
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let url = match &spec.version {
        Some(v) => format!("{JSON}/{}/{v}/json", spec.name),
        None => format!("{JSON}/{}/json", spec.name),
    };
    let Some(v) = super::get_json(store, &url)? else { return Ok(None) };
    let i = &v["info"];
    let s = |k: &str| i[k].as_str().map(str::trim).filter(|x| !x.is_empty()).map(String::from);
    let homepage = i["project_urls"].as_object().and_then(|u| ["Homepage", "homepage", "Home", "Source", "Repository"].iter().find_map(|k| u.get(*k)?.as_str().map(String::from))).or_else(|| s("home_page")).or_else(|| s("project_url"));
    let license = s("license_expression").or_else(|| s("license").filter(|l| l.len() <= 60 && !l.contains('\n')));
    let name = s("name").unwrap_or_else(|| spec.name.clone());
    Ok(Some(super::item(Lang::Pypi, &name, &s("version").unwrap_or_default(), s("summary"), homepage, license, false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_normalize() {
        assert_eq!(normalize("Charset_Normalizer"), "charset-normalizer");
        assert_eq!(normalize("zope.interface"), "zope-interface");
        assert_eq!(normalize("a__b"), "a-b");
    }

    #[test]
    fn the_wheel_for_here() {
        let native = format!("multidict-7.2.1-cp314-cp314-manylinux2014_{0}.manylinux_2_17_{0}.manylinux_2_28_{0}.whl", arch());
        let any = "multidict-7.2.1-py3-none-any.whl";
        let abi3 = format!("cryptography-44.0.0-cp39-abi3-manylinux_2_28_{}.whl", arch());
        // On Linux (a Mac's are a_macs_wheels).
        let wheel_score = |f: &str| wheel_score_on(f, None, arch());
        assert!(wheel_score(&native).unwrap() > wheel_score(&abi3).unwrap());
        assert!(wheel_score(&abi3).unwrap() > wheel_score(any).unwrap());
        assert_eq!(wheel_score("x-1.0-cp314-cp314-win_amd64.whl"), None);
        assert_eq!(wheel_score_on("x-1.0-cp314-cp314-macosx_11_0_arm64.whl", None, "aarch64"), None);
        assert_eq!(wheel_score("x-1.0-py2-none-any.whl"), None);
        assert_eq!(wheel_score("x-1.0.tar.gz"), None);
        assert_eq!(wheel_tags("ruff-0.17.6-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl").unwrap().2, ["manylinux_2_17_x86_64", "manylinux2014_x86_64"]);
        // A build tag (the sixth part) is read past.
        assert_eq!(wheel_tags("x-1.0-1-py3-none-any.whl").unwrap().0, ["py3"]);
    }

    #[test]
    fn a_macs_wheels() {
        let mac = Some((14, 5));
        let score = |f: &str, arch| wheel_score_on(f, mac, arch);
        assert!(score("x-1.0-cp313-cp313-macosx_11_0_arm64.whl", "aarch64").is_some());
        assert!(score("x-1.0-cp313-cp313-macosx_10_13_universal2.whl", "aarch64").is_some());
        assert!(score("x-1.0-cp313-cp313-macosx_10_13_universal2.whl", "x86_64").is_some());
        assert!(score("x-1.0-cp313-cp313-macosx_10_9_x86_64.whl", "x86_64").is_some());
        assert_eq!(score("x-1.0-cp313-cp313-macosx_10_9_x86_64.whl", "aarch64"), None);
        assert_eq!(score("x-1.0-cp313-cp313-macosx_11_0_arm64.whl", "x86_64"), None);
        // Built for a newer macOS than this one.
        assert_eq!(score("x-1.0-cp313-cp313-macosx_15_0_arm64.whl", "aarch64"), None);
        assert!(score("x-1.0-cp313-cp313-macosx_14_0_arm64.whl", "aarch64").is_some());
        assert_eq!(score("x-1.0-cp313-cp313-manylinux_2_28_aarch64.whl", "aarch64"), None);
        assert!(score("x-1.0-py3-none-any.whl", "aarch64").is_some());
        assert!(score("x-1.0-cp313-cp313-macosx_11_0_arm64.whl", "aarch64") > score("x-1.0-py3-none-any.whl", "aarch64"));
    }

    #[test]
    fn uvs_pylock_is_read() {
        let a = arch();
        let text = format!(
            r#"lock-version = "1.0"
created-by = "uv"

[[packages]]
name = "multidict"
version = "7.2.1"
wheels = [
    {{ url = "https://files.pythonhosted.org/packages/3b/8f/multidict-7.2.1-cp314-cp314-manylinux2014_{a}.manylinux_2_17_{a}.whl", size = 1, hashes = {{ sha256 = "{0}" }} }},
    {{ url = "https://files.pythonhosted.org/packages/9d/96/multidict-7.2.1-py3-none-any.whl", size = 1, hashes = {{ sha256 = "{1}" }} }},
]

[[packages]]
name = "ruff"
version = "0.17.6"
wheels = [{{ url = "https://files.pythonhosted.org/packages/be/48/ruff-0.17.6-py3-none-manylinux_2_17_{a}.manylinux2014_{a}.whl", hashes = {{ sha256 = "{2}" }} }}]
"#,
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64)
        );
        let got = read_pylock_on(&text, None, a).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].0.as_str(), got[0].1.as_str()), ("multidict", "7.2.1"));
        assert_eq!(got[0].2.sha256.as_deref(), Some("a".repeat(64).as_str()), "the native wheel, not the pure one");
        assert!(got[1].2.name.starts_with("ruff-0.17.6-py3-none-manylinux"));
        let only_sdist = "[[packages]]\nname = \"docopt\"\nversion = \"0.6.2\"\nsdist = { url = \"https://x/docopt-0.6.2.tar.gz\", hashes = { sha256 = \"00\" } }\n";
        let e = read_pylock(only_sdist).unwrap_err().to_string();
        assert!(e.contains("no wheel of docopt 0.6.2") && e.contains("wheels only"), "{e}");
    }
}
