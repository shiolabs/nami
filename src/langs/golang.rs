//! `go:<package>[@version]`: a Go program, as `go install <package>@<version>` builds one. The
//! module proxy says which module has the package and its version (the newest, else the one
//! asked for). go (from nixpkgs) fetches what it needs once, checked against go.sum and Go's
//! checksum database (`go install -n`: nothing's compiled), and nami.lock keeps each module
//! file by its sha256. The build reads them as a file:// proxy, with no network.
//! Built without cgo (CGO_ENABLED=0): a program that needs C libraries isn't built here.

use anyhow::{bail, Context, Result};

use super::{host_command, run_host, Cx, Job, Lang, Resolved, Scratch, Spec};

pub const PROXY: &str = "https://proxy.golang.org";

/// The module proxy: NAMI_GOPROXY for tests.
fn proxy() -> String {
    std::env::var("NAMI_GOPROXY").ok().filter(|s| s.starts_with("http")).map(|s| s.trim_end_matches('/').to_string()).unwrap_or_else(|| PROXY.to_string())
}

/// The module that has package `path` (the longest of its prefixes the proxy knows), and its
/// version: `version`, else the newest.
fn module_of(store: &crate::store::Store, path: &str, version: Option<&str>) -> Result<(String, String)> {
    let proxy = proxy();
    let parts: Vec<&str> = path.split('/').collect();
    for n in (2..=parts.len()).rev() {
        let module = parts[..n].join("/");
        let url = match version {
            Some(v) => crate::prefetch::go_url(&proxy, &module, v, "info"),
            None => format!("{proxy}/{}/@latest", crate::vendor::go_escape(&module)),
        };
        if let Some(v) = super::get_json(store, &url)? {
            let found = v["Version"].as_str().context("the proxy's answer has no version")?.to_string();
            return Ok((module, found));
        }
    }
    match version {
        Some(v) => bail!("Go's module proxy has no module with {path} at {v}"),
        None => bail!("Go's module proxy has no module with {path}"),
    }
}

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let (module, version) = module_of(cx.store, &spec.name, spec.version.as_deref())?;
    let go = cx.tool("go")?;
    let scratch = Scratch::new("go")?;
    let cache = scratch.path().join("mod");
    let mut cmd = host_command(cx, &go.join("bin/go"), std::slice::from_ref(&go), &scratch)?;
    cmd.args(["install", "-n", &format!("{}@{version}", spec.name)]);
    for (k, v) in [("GOPROXY", proxy()), ("GOTOOLCHAIN", "local".into()), ("CGO_ENABLED", "0".into()), ("GOFLAGS", String::new())] {
        cmd.env(k, v);
    }
    cmd.env("GOPATH", scratch.path().join("gopath")).env("GOMODCACHE", &cache).env("GOCACHE", scratch.path().join("gocache"));
    run_host(cmd, "go install -n").with_context(|| format!("{} at {version} (module {module})", spec.name))?;
    let items = crate::prefetch::go_files(&cache, &proxy())?;
    let count = items.iter().filter(|i| i.rel.ends_with(".zip")).count();
    let local = items.iter().filter_map(|i| Some((i.file.url.clone(), i.local.clone()?))).collect();
    let files = items.into_iter().map(|i| i.file).collect();
    Ok(Resolved { version, files, count, local, scratch: Some(scratch), ..Default::default() })
}

const SCRIPT: &str = r#"export HOME=$NIX_BUILD_TOP/home GOPATH=$NIX_BUILD_TOP/go GOMODCACHE=$NIX_BUILD_TOP/go/mod GOCACHE=$NIX_BUILD_TOP/go-cache
export GOPROXY="file://$set" GOSUMDB=off GONOSUMDB='*' GOTOOLCHAIN=local CGO_ENABLED=0 GOFLAGS=-trimpath
GOBIN="$out/bin" go install -ldflags='-s -w' "$NAMI_PACKAGE@$NAMI_VERSION"
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let base = format!("{}/", proxy());
    let rel = |f: &crate::prefetch::File| -> Result<String> { Ok(f.url.strip_prefix(&base).with_context(|| format!("{what}: {} isn't from {}", f.url, proxy()))?.to_string()) };
    let (set, _) = super::fetch_set(cx, &format!("go-{}-{}-modules", spec.short(), r.version), r, &rel, &crate::prefetch::go_proxy_extras)?;
    let mut job = Job::new(&format!("go-{}", spec.short()), r.version.trim_start_matches('v'), SCRIPT);
    job.tools = vec!["go".into()];
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.env.insert("NAMI_PACKAGE".into(), spec.name.clone());
    job.env.insert("NAMI_VERSION".into(), r.version.clone());
    // Go's linker signs a Mac's programs; strip would undo that (-s -w strips them already).
    job.strip = !crate::index::MAC;
    job.run(cx)
}

// ---------- search and info ----------

/// Go has no registry to search: a package found by its import path.
pub fn search(store: &crate::store::Store, q: &str) -> Result<Vec<crate::query::Item>> {
    let spec = Spec { lang: Lang::Go, name: q.trim().to_string(), version: None };
    if !super::valid_name(Lang::Go, &spec.name) {
        return Ok(Vec::new());
    }
    Ok(info(store, &spec)?.into_iter().collect())
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let (module, version) = match module_of(store, &spec.name, spec.version.as_deref()) {
        Ok(m) => m,
        Err(_) => return Ok(None),
    };
    let about = (module != spec.name).then(|| format!("in module {module}"));
    Ok(Some(super::item(Lang::Go, &spec.name, &version, about, Some(format!("https://pkg.go.dev/{}", spec.name)), None, false)))
}
