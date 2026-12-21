//! `npm:<name>`: a Node.js tool from npm, as `npm install -g` installs one. npm (from nixpkgs)
//! resolves it once into a package-lock.json (`--package-lock-only`, nothing run); each package
//! for this computer is fetched and held to the lock's integrity. The build lays out
//! node_modules from those tarballs as the lock places them, and links the package's `bin`
//! programs, which run with Node.js from nixpkgs. Install scripts never run (npm's
//! `--ignore-scripts`): those a package has are said as it's installed.
//!
//! nami.lock lists each tarball; one not at node_modules/<its name> carries its place after a
//! `#` (`.../ms-2.1.3.tgz#node_modules/debug/node_modules/ms`).

use std::fs;

use anyhow::{Context, Result};

use super::{host_command, run_host, Cx, Job, Lang, Resolved, Scratch, Spec};
use crate::prefetch::Elves;

pub const REGISTRY: &str = "https://registry.npmjs.org";

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let node = cx.tool("nodejs")?;
    let scratch = Scratch::new("npm")?;
    let wanted = spec.version.clone().unwrap_or_else(|| "latest".into());
    let manifest = serde_json::json!({ "name": "nami-resolve", "version": "0.0.0", "private": true, "dependencies": { spec.name.clone(): wanted } });
    fs::write(scratch.path().join("package.json"), manifest.to_string())?;
    // Empty settings, yours and the computer's alike: only the registry's packages count.
    let (user_rc, global_rc) = (scratch.path().join("npmrc"), scratch.path().join("npmrc-global"));
    fs::write(&user_rc, "")?;
    fs::write(&global_rc, "")?;
    let mut cmd = host_command(cx, &node.join("bin/npm"), std::slice::from_ref(&node), &scratch)?;
    cmd.args(["install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund", "--registry", &format!("{REGISTRY}/")]);
    cmd.env("npm_config_cache", scratch.path().join("npm-cache")).env("npm_config_userconfig", &user_rc).env("npm_config_globalconfig", &global_rc).env("npm_config_update_notifier", "false");
    run_host(cmd, "npm install --package-lock-only")?;
    let lock = fs::read_to_string(scratch.path().join("package-lock.json")).context("npm wrote no package-lock.json")?;
    let v: serde_json::Value = serde_json::from_str(&lock)?;
    let root = format!("node_modules/{}", spec.name);
    let version = v["packages"][&root]["version"].as_str().with_context(|| format!("npm's lock has no {}", spec.name))?.to_string();
    let (files, scripts) = crate::prefetch::npm_files(&lock)?;
    let mut notes = Vec::new();
    if !scripts.is_empty() {
        notes.push(format!("leaves out the install scripts of {} (npm's --ignore-scripts): nami runs none", scripts.join(", ")));
    }
    let count = files.len();
    Ok(Resolved { version, files: files.into_iter().map(|(_, f)| f).collect(), notes, count, ..Default::default() })
}

/// The package's programs, from its package.json's `bin`, linked into bin.
const BINS: &str = r#"mkdir -p "$out/bin"
pkg="$out/lib/node_modules/$NAMI_PACKAGE"
node -e '
const p = require(process.argv[1] + "/package.json");
let b = p.bin;
if (typeof b === "string") b = { [p.name.split("/").pop()]: b };
for (const [k, v] of Object.entries(b || {})) console.log(k + "\t" + v);
' "$pkg" > $NIX_BUILD_TOP/.bins
if [ ! -s $NIX_BUILD_TOP/.bins ]; then
  echo "nami: $NAMI_PACKAGE has no programs to run (its package.json names no bin): it's a library"
  exit 1
fi
while IFS=$'\t' read -r name target; do
  target=${target#./}
  case "/$target/" in */../*) echo "nami: leaving out $name: $target is outside the package"; continue ;; esac
  name=${name##*/}
  chmod +x "$pkg/$target"
  ln -sf "../lib/node_modules/$NAMI_PACKAGE/$target" "$out/bin/$name"
done < $NIX_BUILD_TOP/.bins
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let place_of = |f: &crate::prefetch::File| -> Result<String> {
        let place = crate::prefetch::npm_place(&f.url).with_context(|| format!("{what}: where {} goes", f.url))?;
        anyhow::ensure!(place.starts_with("node_modules/") && !place.split('/').any(|p| p.is_empty() || p == ".." || p == "."), "{what}: {place} isn't in node_modules");
        Ok(place)
    };
    let root = format!("node_modules/{}", spec.name);
    let mut rows = Vec::new();
    for f in &r.files {
        let place = place_of(f)?;
        rows.push(vec![crate::prefetch::npm_rel(&place), place]);
    }
    anyhow::ensure!(rows.iter().any(|r| r[1] == root), "{what}: nami.lock has no {}", spec.name);
    let rel = |f: &crate::prefetch::File| -> Result<String> { Ok(crate::prefetch::npm_rel(&place_of(f)?)) };
    let (set, items) = super::fetch_set(cx, &format!("npm-{}-{}-packages", spec.short(), r.version), r, &rel, &|_| Vec::new())?;
    let mut elves = Elves::default();
    for i in &items {
        elves.add_tar_gz(&fs::read(cx.store.phys(&set).join(&i.rel))?).with_context(|| format!("reading {}", i.file.url))?;
    }
    let libs = crate::prefetch::libraries(cx.store, cx.index, &what, &elves)?;
    let script = format!("export HOME=$NIX_BUILD_TOP/home root=\"$out/lib\"\n{}{BINS}", crate::prefetch::NPM_TREE_SH);
    let mut job = Job::new(&format!("npm-{}", spec.short()), &r.version, &script);
    job.tools = vec!["nodejs".into()];
    // Node.js on the programs' #! lines (patchShebangs finds it among these).
    job.libs = std::iter::once("nodejs".to_string()).chain(libs).collect();
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.files = vec![(".npm".into(), super::lines(&rows))];
    job.env.insert("NAMI_PACKAGE".into(), spec.name.clone());
    job.autopatch = elves.any;
    job.strip = false;
    job.run(cx)
}

// ---------- search and info ----------

pub fn search(store: &crate::store::Store, q: &str, limit: usize) -> Result<Vec<crate::query::Item>> {
    let q: String = q.trim().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let Some(v) = super::get_json(store, &format!("{REGISTRY}/-/v1/search?text={q}&size={}", limit.min(100)))? else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for o in v["objects"].as_array().into_iter().flatten() {
        let p = &o["package"];
        let (Some(name), Some(version)) = (p["name"].as_str(), p["version"].as_str()) else { continue };
        let s = |k: &str| p[k].as_str().map(String::from);
        let homepage = p["links"]["homepage"].as_str().or(p["links"]["repository"].as_str()).or(p["links"]["npm"].as_str()).map(String::from);
        out.push(super::item(Lang::Npm, name, version, s("description"), homepage, s("license"), false));
    }
    Ok(out)
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let name = spec.name.replace('/', "%2F");
    let at = spec.version.clone().unwrap_or_else(|| "latest".into());
    let Some(p) = super::get_json(store, &format!("{REGISTRY}/{name}/{at}"))? else { return Ok(None) };
    let s = |k: &str| p[k].as_str().map(String::from);
    let homepage = s("homepage").or_else(|| p["repository"]["url"].as_str().map(String::from));
    let license = s("license").or_else(|| p["license"]["type"].as_str().map(String::from));
    Ok(Some(super::item(Lang::Npm, &spec.name, &s("version").unwrap_or_default(), s("description"), homepage, license, false)))
}
