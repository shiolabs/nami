//! `dotnet:<id>`: a .NET tool from NuGet, as `dotnet tool install -g` installs one. NuGet's
//! catalog says the package's sha512 and that it's a tool (its package type is DotnetTool); a
//! tool's package carries every assembly it needs, so it's one file. The build installs it with
//! `dotnet tool install` from a folder holding only that package, with the .NET SDK from
//! nixpkgs of the version the tool is built for, and wraps each of its commands to run on
//! nixpkgs' .NET runtime of that version. Nothing of the package runs as it's installed.

use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context, Result};

use super::{Cx, Job, Lang, Resolved, Spec};
use crate::prefetch::File;

pub const FLAT: &str = "https://api.nuget.org/v3-flatcontainer";
const REGISTRATION: &str = "https://api.nuget.org/v3/registration5-gz-semver2";
const SEARCH: &str = "https://azuresearch-usnc.nuget.org/query";

/// The .NET versions a tool can be built and run with: those nixpkgs has an SDK and a runtime of.
const MAJORS: std::ops::RangeInclusive<u32> = 6..=12;

/// A package's address on NuGet.
pub fn package_url(id: &str, version: &str) -> String {
    let (id, v) = (id.to_lowercase(), version.to_lowercase());
    format!("{FLAT}/{id}/{v}/{id}.{v}.nupkg")
}

/// A JSON answer that may come gzipped (NuGet's registration pages do, always).
fn get_json_gz(store: &crate::store::Store, url: &str) -> Result<Option<serde_json::Value>> {
    use std::io::Read;
    let r = match store.http().get(url).timeout(std::time::Duration::from_secs(30)).call() {
        Ok(r) => r,
        Err(crate::net::Error::Status(404 | 410, _)) => return Ok(None),
        Err(e) => bail!("asking {url}: {e}"),
    };
    let mut data = Vec::new();
    r.into_reader().take(64 << 20).read_to_end(&mut data)?;
    if data.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&data[..]).take(256 << 20).read_to_end(&mut out)?;
        data = out;
    }
    Ok(Some(serde_json::from_slice(&data).with_context(|| format!("reading {url}"))?))
}

/// What NuGet's catalog says of one version: its sha512 (base64) and the frameworks it has a
/// tool for (`net8.0`), from where its DotnetToolSettings.xml are.
#[derive(Debug, PartialEq)]
pub struct Leaf {
    pub sha512: String,
    pub frameworks: Vec<String>,
}

/// A catalog leaf, read: a tool's (its package type DotnetTool), or why it isn't one.
pub fn read_leaf(v: &serde_json::Value) -> Result<Leaf> {
    let id = v["id"].as_str().unwrap_or("it");
    let tool = v["packageTypes"].as_array().into_iter().flatten().any(|t| t["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("DotnetTool")));
    ensure!(tool, "{id} isn't a .NET tool (its package type isn't DotnetTool): `dotnet tool install` can't install it either");
    ensure!(v["packageHashAlgorithm"].as_str().is_some_and(|a| a.eq_ignore_ascii_case("SHA512")), "NuGet's catalog has no sha512 for {id}");
    let sha512 = v["packageHash"].as_str().filter(|h| !h.is_empty()).context("NuGet's catalog has no hash for it")?.to_string();
    let entries: Vec<String> = v["packageEntries"].as_array().into_iter().flatten().filter_map(|e| e["fullName"].as_str().map(String::from)).collect();
    let frameworks = tool_frameworks(&entries);
    if frameworks.is_empty() {
        let per_runtime = entries.iter().any(|e| e.starts_with("tools/") && e.ends_with("/DotnetToolSettings.xml"));
        if per_runtime {
            bail!("{id} is a .NET tool with a package for each kind of computer: nami installs tools that run on any (their tools/<framework>/any folder), for now");
        }
        bail!("{id}'s package has no tools/<framework>/any/DotnetToolSettings.xml: it isn't a tool `dotnet tool install` can install");
    }
    Ok(Leaf { sha512, frameworks })
}

/// The frameworks a tool's package has a build of that runs anywhere (`tools/net8.0/any/`).
pub fn tool_frameworks(entries: &[String]) -> Vec<String> {
    let mut out: Vec<String> = entries
        .iter()
        .filter_map(|e| {
            let rest = e.strip_prefix("tools/")?;
            let (tfm, rest) = rest.split_once('/')?;
            (rest == "any/DotnetToolSettings.xml").then(|| tfm.to_string())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// `net8.0` -> 8, `netcoreapp3.1` -> 3; a framework that isn't .NET (Core) none.
pub fn major_of(tfm: &str) -> Option<u32> {
    let v = tfm.strip_prefix("netcoreapp").or_else(|| tfm.strip_prefix("net"))?;
    let major = v.split('.').next()?;
    // `net48` is .NET Framework: it has no dot.
    if !v.contains('.') {
        return None;
    }
    major.parse().ok()
}

/// The framework to install and the .NET to do it with: the newest the tool has a build for
/// that a .NET in `have` runs, and the oldest of those that's at least its version.
pub fn pick(frameworks: &[String], have: &[u32]) -> Option<(String, u32)> {
    let newest = *have.iter().max()?;
    let (tfm, major) = frameworks.iter().filter_map(|f| Some((f.clone(), major_of(f)?))).filter(|(_, m)| *m <= newest).max_by_key(|(_, m)| *m)?;
    let runs_on = *have.iter().filter(|m| **m >= major).min()?;
    Some((tfm, runs_on))
}

/// The commands a DotnetToolSettings.xml names: (its name, its entry point), with Runner="dotnet".
pub fn read_settings(xml: &str) -> Result<Vec<(String, String)>> {
    let attr = |tag: &str, key: &str| -> Option<String> {
        let at = tag.find(&format!("{key}=\""))? + key.len() + 2;
        let end = tag[at..].find('"')?;
        Some(tag[at..at + end].replace("&amp;", "&"))
    };
    let mut out = Vec::new();
    for part in xml.split("<Command ").skip(1) {
        let tag = part.split('>').next().unwrap_or_default();
        let name = attr(tag, "Name").context("a command with no name in DotnetToolSettings.xml")?;
        let entry = attr(tag, "EntryPoint").context("a command with no entry point in DotnetToolSettings.xml")?;
        let runner = attr(tag, "Runner").unwrap_or_else(|| "dotnet".into());
        ensure!(runner == "dotnet", "its command {name} runs as {runner}: nami installs tools that run on the .NET runtime (Runner=\"dotnet\"), for now");
        ensure!(!name.contains('/') && !name.starts_with('.') && !entry.split(['/', '\\']).any(|p| p == ".."), "{name}: not a command nami can put in bin");
        out.push((name, entry.replace('\\', "/")));
    }
    ensure!(!out.is_empty(), "its DotnetToolSettings.xml names no command");
    Ok(out)
}

/// The .NET versions nixpkgs has both an SDK and a runtime of.
fn majors_here(cx: &Cx) -> Vec<u32> {
    MAJORS.filter(|m| cx.index.get(&format!("dotnet-sdk_{m}")).is_ok() && cx.index.get(&format!("dotnet-runtime_{m}")).is_ok()).collect()
}

/// The newest version NuGet lists as stable, and whether it's a tool.
fn newest(store: &crate::store::Store, id: &str) -> Result<String> {
    let v = super::get_json(store, &format!("{SEARCH}?q=packageid:{}&prerelease=false&semVerLevel=2.0.0&take=1", id.to_lowercase()))?.context("NuGet's search didn't answer")?;
    let hit = v["data"].as_array().into_iter().flatten().find(|d| d["id"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(id))).with_context(|| format!("NuGet has no package called {id}"))?;
    hit["version"].as_str().map(String::from).with_context(|| format!("NuGet lists no version of {id}"))
}

/// The version as NuGet has it (its versions are matched without regard to case).
fn listed_version(store: &crate::store::Store, id: &str, want: &str) -> Result<String> {
    let v = super::get_json(store, &format!("{FLAT}/{}/index.json", id.to_lowercase()))?.with_context(|| format!("NuGet has no package called {id}"))?;
    let versions: Vec<&str> = v["versions"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
    versions.iter().find(|x| x.eq_ignore_ascii_case(want)).map(|s| s.to_string()).with_context(|| format!("NuGet has no {id} {want}"))
}

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let store = cx.store;
    let version = match &spec.version {
        Some(v) => listed_version(store, &spec.name, v)?,
        None => newest(store, &spec.name)?,
    };
    let reg = get_json_gz(store, &format!("{REGISTRATION}/{}/{}.json", spec.name.to_lowercase(), version.to_lowercase()))?.with_context(|| format!("NuGet has no {} {version}", spec.name))?;
    let leaf_url = reg["catalogEntry"].as_str().context("NuGet's registration names no catalog entry")?;
    let leaf = super::get_json(store, leaf_url)?.with_context(|| format!("NuGet's catalog has no {leaf_url}"))?;
    let leaf = read_leaf(&leaf)?;
    let have = majors_here(cx);
    ensure!(
        pick(&leaf.frameworks, &have).is_some(),
        "{} {version} is built for {}, and nixpkgs has no .NET that runs it (it has .NET {})",
        spec.name,
        leaf.frameworks.join(", "),
        have.iter().map(|m| m.to_string()).collect::<Vec<_>>().join(", ")
    );
    let url = package_url(&spec.name, &version);
    let check = crate::prefetch::integrity(&format!("sha512-{}", leaf.sha512))?;
    let files = vec![File { url: url.clone(), name: super::file_name(&url), sha256: None, check }];
    let notes = super::in_nixpkgs(cx.index, &[spec.name.to_lowercase()]).into_iter().collect();
    Ok(Resolved { version, files, notes, count: 1, ..Default::default() })
}

const SCRIPT: &str = r#"export HOME=$NIX_BUILD_TOP/home DOTNET_CLI_HOME=$NIX_BUILD_TOP/home NUGET_PACKAGES=$NIX_BUILD_TOP/nuget-packages
export DOTNET_NOLOGO=1 DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_SKIP_FIRST_TIME_EXPERIENCE=1 DOTNET_GENERATE_ASPNET_CERTIFICATE=0 DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1
mkdir -p "$HOME" $NIX_BUILD_TOP/feed "$out/bin" "$out/lib"
cp "$set"/*.nupkg $NIX_BUILD_TOP/feed/
printf '<?xml version="1.0" encoding="utf-8"?>\n<configuration><packageSources><clear /><add key="nami" value="%s/feed" /></packageSources></configuration>\n' "$NIX_BUILD_TOP" > $NIX_BUILD_TOP/nuget.config
dotnet tool install "$NAMI_ID" --version "$NAMI_VERSION" --tool-path $NIX_BUILD_TOP/tools --configfile $NIX_BUILD_TOP/nuget.config
dir=$(find $NIX_BUILD_TOP/tools/.store -type d -path "*/tools/$NAMI_TFM/any" | head -1)
if [ -z "$dir" ]; then
  echo "nami: dotnet tool install put no $NAMI_TFM build of $NAMI_ID in its store"
  exit 1
fi
cp -r "$dir" "$out/lib/tool"
while IFS=$'\t' read -r name entry; do
  [ -f "$out/lib/tool/$entry" ] || { echo "nami: $NAMI_ID's command $name runs $entry, which its package doesn't have"; exit 1; }
  printf '#!%s\n%sexec "%s" "%s" "$@"\n' "$BASH" "$NAMI_ROLL" "$NAMI_DOTNET" "$out/lib/tool/$entry" > "$out/bin/$name"
  chmod +x "$out/bin/$name"
done < $NIX_BUILD_TOP/.commands
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let want = package_url(&spec.name, &r.version);
    ensure!(r.files.iter().any(|f| crate::prefetch::plain_url(&f.url) == want), "{what}: nami.lock has no {} {}", spec.name, r.version);
    let rel = |f: &File| -> Result<String> {
        let name = super::file_name(&f.url);
        ensure!(name.ends_with(".nupkg"), "{what}: {} isn't a NuGet package", f.url);
        Ok(name)
    };
    let (set, items) = super::fetch_set(cx, &format!("dotnet-{}-{}-package", spec.short(), r.version), r, &rel, &|_| Vec::new())?;
    let root = items.iter().find(|i| crate::prefetch::plain_url(&i.file.url) == want).context("the package")?;
    let files: BTreeMap<String, Vec<u8>> = crate::archive::zip_files(&std::fs::read(cx.store.phys(&set).join(&root.rel))?)?.into_iter().collect();
    let names: Vec<String> = files.keys().cloned().collect();
    let have = majors_here(cx);
    let frameworks = tool_frameworks(&names);
    let (tfm, major) = pick(&frameworks, &have).with_context(|| format!("{what}: it's built for {}, and nixpkgs has no .NET that runs it", frameworks.join(", ")))?;
    let settings = files.get(&format!("tools/{tfm}/any/DotnetToolSettings.xml")).context("its DotnetToolSettings.xml")?;
    let commands = read_settings(String::from_utf8_lossy(settings).trim_start_matches('\u{feff}')).with_context(|| what.clone())?;
    let runtime = format!("dotnet-runtime_{major}");
    let mut job = Job::new(&format!("dotnet-{}", spec.short()), &r.version, SCRIPT);
    job.tools = vec![format!("dotnet-sdk_{major}")];
    job.libs = vec![runtime.clone()];
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.env.insert("NAMI_ID".into(), spec.name.clone());
    job.env.insert("NAMI_VERSION".into(), r.version.clone());
    job.env.insert("NAMI_TFM".into(), tfm.clone());
    job.env.insert("NAMI_DOTNET".into(), format!("{}/bin/dotnet", cx.program_path(&runtime)?));
    // Built for an older .NET than the one it runs on: .NET runs it on a newer major when told.
    let roll = if major_of(&tfm) != Some(major) { "export DOTNET_ROLL_FORWARD=Major\n" } else { "" };
    job.env.insert("NAMI_ROLL".into(), roll.into());
    job.files = vec![(".commands".into(), super::lines(&commands.iter().map(|(n, e)| vec![n.clone(), e.clone()]).collect::<Vec<_>>()))];
    job.strip = false;
    job.run(cx)
}

// ---------- search and info ----------

fn item(d: &serde_json::Value) -> Option<crate::query::Item> {
    let id = d["id"].as_str()?;
    let version = d["version"].as_str()?;
    let s = |k: &str| d[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let license = s("licenseExpression");
    Some(super::item(Lang::Dotnet, id, version, s("description").or_else(|| s("summary")), s("projectUrl").or_else(|| Some(format!("https://www.nuget.org/packages/{id}"))), license, false))
}

/// NuGet's search, its tools alone (package type DotnetTool).
pub fn search(store: &crate::store::Store, q: &str, limit: usize) -> Result<Vec<crate::query::Item>> {
    let q: String = q.trim().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let Some(v) = super::get_json(store, &format!("{SEARCH}?q={q}&packageType=dotnettool&prerelease=false&semVerLevel=2.0.0&take={}", limit.min(100)))? else { return Ok(Vec::new()) };
    Ok(read_search(&v))
}

pub fn read_search(v: &serde_json::Value) -> Vec<crate::query::Item> {
    v["data"].as_array().into_iter().flatten().filter_map(item).collect()
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let Some(v) = super::get_json(store, &format!("{SEARCH}?q=packageid:{}&packageType=dotnettool&prerelease=false&semVerLevel=2.0.0&take=1", spec.name.to_lowercase()))? else { return Ok(None) };
    let mut i = read_search(&v).into_iter().find(|i| i.attr.eq_ignore_ascii_case(&format!("{}{}", Lang::Dotnet.prefix(), spec.name)));
    if let (Some(i), Some(w)) = (i.as_mut(), &spec.version) {
        i.version = w.clone();
        i.name = format!("{}-{w}", spec.name);
    }
    Ok(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(format!("{}/tests/fixtures/langs/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
    }

    #[test]
    fn the_catalog_leaf() {
        let leaf = read_leaf(&fixture("nuget-csharpier-1.4.2.json")).unwrap();
        assert_eq!(leaf.sha512, "wny7qh6k9cumUcwbx77iXny4T2MHIzZArOqk4YoiScsVSE1FwYK4VHXVSeI0Rud+6BK4G9Wkosmy0ozqYHacTw==");
        assert_eq!(leaf.frameworks, ["net10.0", "net11.0"]);
        assert_eq!(pick(&leaf.frameworks, &[8, 9, 10]), Some(("net10.0".into(), 10)));
        assert!(crate::prefetch::integrity(&format!("sha512-{}", leaf.sha512)).is_ok());
        let e = read_leaf(&fixture("nuget-newtonsoft.json-13.0.3.json")).unwrap_err().to_string();
        assert!(e.contains("isn't a .NET tool"), "{e}");
    }

    #[test]
    fn the_framework_and_the_dotnet() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(major_of("net8.0"), Some(8));
        assert_eq!(major_of("netcoreapp3.1"), Some(3));
        assert_eq!(major_of("net48"), None);
        assert_eq!(major_of("netstandard2.0"), None);
        assert_eq!(pick(&f(&["net8.0", "net9.0", "net10.0"]), &[8, 9, 10]), Some(("net10.0".into(), 10)));
        assert_eq!(pick(&f(&["net8.0", "net9.0", "net10.0"]), &[8, 9]), Some(("net9.0".into(), 9)));
        assert_eq!(pick(&f(&["net6.0"]), &[8, 9, 10]), Some(("net6.0".into(), 8)), "runs on the oldest newer one");
        assert_eq!(pick(&f(&["net11.0"]), &[8, 9, 10]), None);
        assert_eq!(pick(&f(&["netcoreapp2.1"]), &[]), None);
        let entries = f(&["CSharpier.nuspec", "tools/net8.0/any/DotnetToolSettings.xml", "tools/net8.0/any/CSharpier.dll", "tools/net9.0/linux-x64/DotnetToolSettings.xml"]);
        assert_eq!(tool_frameworks(&entries), ["net8.0"]);
    }

    #[test]
    fn dotnet_tool_settings() {
        let xml = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<DotNetCliTool Version=\"1\">\n  <Commands>\n    <Command Name=\"csharpier\" EntryPoint=\"CSharpier.dll\" Runner=\"dotnet\" />\n  </Commands>\n</DotNetCliTool>";
        assert_eq!(read_settings(xml.trim_start_matches('\u{feff}')).unwrap(), [("csharpier".to_string(), "CSharpier.dll".to_string())]);
        let two = "<DotNetCliTool><Commands><Command Name=\"dotnet-ef\" EntryPoint=\"tools\\dotnet-ef.dll\" Runner=\"dotnet\"/><Command Name=\"ef2\" EntryPoint=\"b.dll\"/></Commands></DotNetCliTool>";
        assert_eq!(read_settings(two).unwrap()[0].1, "tools/dotnet-ef.dll");
        assert_eq!(read_settings(two).unwrap().len(), 2);
        assert!(read_settings("<Commands><Command Name=\"x\" EntryPoint=\"x\" Runner=\"executable\"/></Commands>").unwrap_err().to_string().contains("Runner"));
        assert!(read_settings("<Commands><Command Name=\"x\" EntryPoint=\"../../x.dll\"/></Commands>").is_err());
        assert!(read_settings("<Commands></Commands>").is_err());
    }

    #[test]
    fn search_results() {
        let items = read_search(&fixture("nuget-search-csharpier.json"));
        assert_eq!(items[0].attr, "dotnet:CSharpier");
        assert_eq!(items[0].version, "1.4.2");
        assert_eq!(items[0].source.as_deref(), Some("dotnet"));
        assert!(items[0].description.as_deref().unwrap().contains("formatter"));
        assert_eq!(package_url("CSharpier", "1.4.2"), "https://api.nuget.org/v3-flatcontainer/csharpier/1.4.2/csharpier.1.4.2.nupkg");
    }
}
