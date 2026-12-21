//! `gem:<name>`: a Ruby program from RubyGems, as `gem install` installs one. bundler (from
//! nixpkgs) resolves it and what it needs once (`bundle lock`, nothing run); each gem is held
//! to the checksum RubyGems' index gives. The build installs them all offline with Ruby from
//! nixpkgs (`gem install --local`), compiling native extensions there, and wraps the gem's
//! programs so they find their gems. A gem with a native extension runs its extconf.rb as it's
//! built, so `nami install` asks first.

use std::io::Read;

use anyhow::{Context, Result};

use super::{host_command, run_host, Cx, Job, Lang, Resolved, Scratch, Spec};
use crate::prefetch::{Check, File};

pub const SITE: &str = "https://rubygems.org";

/// Gemfile.lock's gems: (name, version, platform), `ruby` for a plain one.
pub fn read_lock(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut in_specs = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            in_specs = false;
            continue;
        }
        if line.trim() == "specs:" {
            in_specs = true;
            continue;
        }
        // A gem is four spaces in; what it needs, six.
        if !in_specs || !line.starts_with("    ") || line.starts_with("      ") {
            continue;
        }
        let Some((name, rest)) = line.trim().split_once(" (") else { continue };
        let v = rest.trim_end_matches(')');
        let (version, platform) = split_platform(v);
        out.push((name.to_string(), version.to_string(), platform.to_string()));
    }
    out
}

/// `1.16.0-x86_64-linux-gnu` -> (`1.16.0`, `x86_64-linux-gnu`); `1.2.3` -> (`1.2.3`, `ruby`).
fn split_platform(v: &str) -> (&str, &str) {
    match v.split_once('-') {
        Some((ver, plat)) if plat.contains("linux") || plat.contains("darwin") || plat.contains("mingw") || plat.contains("java") || plat.contains("mswin") => (ver, plat),
        _ => (v, "ruby"),
    }
}

fn platform_here(p: &str) -> bool {
    if p == "ruby" {
        return true;
    }
    let arch = std::env::consts::ARCH;
    let os = if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    p.starts_with(&format!("{arch}-{os}")) && !p.contains("musl") || (os == "darwin" && p.starts_with("arm64-darwin") && arch == "aarch64")
}

/// A gem's address on RubyGems.
pub fn gem_url(name: &str, version: &str, platform: &str) -> String {
    let file = if platform == "ruby" { format!("{name}-{version}.gem") } else { format!("{name}-{version}-{platform}.gem") };
    format!("{SITE}/downloads/{file}")
}

/// The compact index's checksum (sha256) for one version of a gem.
pub fn index_checksum(info: &str, version: &str, platform: &str) -> Option<String> {
    let want = if platform == "ruby" { version.to_string() } else { format!("{version}-{platform}") };
    info.lines().find_map(|l| {
        let (head, rest) = l.split_once(' ')?;
        if head != want {
            return None;
        }
        rest.split('|').nth(1)?.split(',').find_map(|kv| kv.strip_prefix("checksum:")).map(String::from)
    })
}

/// Whether a .gem has a native extension: its metadata's `extensions:` names one.
pub fn has_extension(gem: &[u8]) -> Result<bool> {
    let mut found = false;
    crate::deb::each_entry(gem, |e, r| {
        if e.path == "metadata.gz" {
            let mut text = String::new();
            flate2::read::GzDecoder::new(r).take(16 << 20).read_to_string(&mut text)?;
            let mut lines = text.lines().skip_while(|l| !l.starts_with("extensions:"));
            if let Some(first) = lines.next() {
                let inline = first.trim_start_matches("extensions:").trim();
                found = if inline.is_empty() { lines.next().is_some_and(|l| l.trim_start().starts_with("- ")) } else { inline != "[]" };
            }
        }
        Ok(())
    })?;
    Ok(found)
}

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let store = cx.store;
    let bundler = cx.tool("bundler")?;
    let ruby = cx.tool("ruby")?;
    let scratch = Scratch::new("gem")?;
    let wanted = match &spec.version {
        Some(v) => format!("gem {:?}, \"= {v}\"\n", spec.name),
        None => format!("gem {:?}\n", spec.name),
    };
    std::fs::write(scratch.path().join("Gemfile"), format!("source \"{SITE}\"\n{wanted}"))?;
    let mut cmd = host_command(cx, &bundler.join("bin/bundle"), &[bundler.clone(), ruby], &scratch)?;
    cmd.args(["lock", "--lockfile", "Gemfile.lock"]);
    let s = scratch.path();
    cmd.env("BUNDLE_GEMFILE", s.join("Gemfile")).env("BUNDLE_USER_HOME", s.join("bundle")).env("BUNDLE_APP_CONFIG", s.join(".bundle")).env("GEM_HOME", s.join("gems")).env("GEM_PATH", s.join("gems"));
    run_host(cmd, "bundle lock")?;
    let lock = std::fs::read_to_string(s.join("Gemfile.lock")).context("bundler wrote no Gemfile.lock")?;
    let mut gems = read_lock(&lock);
    // One of each: this computer's build, else the plain one.
    gems.sort_by_key(|(n, _, p)| (n.clone(), p == "ruby"));
    let mut seen = std::collections::BTreeSet::new();
    gems.retain(|(n, _, p)| platform_here(p) && seen.insert(n.clone()));
    let version = gems.iter().find(|(n, ..)| *n == spec.name).map(|(_, v, _)| v.clone()).with_context(|| format!("bundler's resolution has no {}", spec.name))?;
    let mut files = Vec::new();
    let mut native = Vec::new();
    for (name, v, platform) in &gems {
        let info = super::get_text(store, &format!("{SITE}/info/{name}"))?.with_context(|| format!("RubyGems has no {name}"))?;
        let sum = index_checksum(&info, v, platform).with_context(|| format!("RubyGems' index has no checksum for {name} {v}"))?;
        let url = gem_url(name, v, platform);
        // Read for what it runs as it's built: fetched again, by its sha256, for the build.
        let mut data = Vec::new();
        store.http().get(&url).call().map_err(|e| anyhow::anyhow!("fetching {url}: {e}"))?.into_reader().take(1 << 30).read_to_end(&mut data)?;
        let got = crate::prefetch::hex(&<sha2::Sha256 as sha2::Digest>::digest(&data));
        anyhow::ensure!(got == sum, "{url} isn't the gem RubyGems' index names (its sha256 is {got}, not {sum})");
        if platform == "ruby" && has_extension(&data)? {
            native.push(name.clone());
        }
        files.push(File { url: url.clone(), name: super::file_name(&url), sha256: Some(sum), check: Check::None });
    }
    let runs = if native.is_empty() {
        Vec::new()
    } else {
        vec![format!("compiles the native extension of {} in nami's build sandbox (no network): its extconf.rb and Makefile run there", native.join(", "))]
    };
    let count = files.len();
    Ok(Resolved { version, files, runs, count, ..Default::default() })
}

const SCRIPT: &str = r#"export HOME=$NIX_BUILD_TOP/home GEM_HOME="$out/lib/gems" GEM_PATH="$out/lib/gems"
mkdir -p "$HOME" "$out/lib/gems" "$out/bin"
gem install --local --no-document --ignore-dependencies --no-user-install --install-dir "$out/lib/gems" --bindir "$out/lib/gem-bin" "$set"/*.gem
rm -rf "$out/lib/gems/cache" "$out/lib/gems/doc"
ruby -rrubygems/package -e 'puts Gem::Package.new(ARGV[0]).spec.executables' "$set/$NAMI_GEM_FILE" > $NIX_BUILD_TOP/.programs
if [ ! -s $NIX_BUILD_TOP/.programs ]; then
  echo "nami: $NAMI_GEM has no programs to run: it's a library"
  exit 1
fi
while IFS= read -r p; do
  printf '#!%s\nexport GEM_PATH="%s" GEM_HOME="%s"\nexec "%s" "$@"\n' "$BASH" "$out/lib/gems" "$out/lib/gems" "$out/lib/gem-bin/$p" > "$out/bin/$p"
  chmod +x "$out/bin/$p"
done < $NIX_BUILD_TOP/.programs
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let mut root = None;
    for f in &r.files {
        let name = super::file_name(&f.url);
        let stem = name.trim_end_matches(".gem");
        if stem == format!("{}-{}", spec.name, r.version) || stem.starts_with(&format!("{}-{}-", spec.name, r.version)) {
            root = Some(name.clone());
        }
    }
    let root = root.with_context(|| format!("{what}: nami.lock has no {} {}", spec.name, r.version))?;
    let rel = |f: &crate::prefetch::File| -> Result<String> {
        let name = super::file_name(&f.url);
        anyhow::ensure!(name.ends_with(".gem"), "{what}: {} isn't a gem", f.url);
        Ok(name)
    };
    let (set, _) = super::fetch_set(cx, &format!("gem-{}-{}-gems", spec.short(), r.version), r, &rel, &|_| Vec::new())?;
    let mut job = Job::new(&format!("gem-{}", spec.short()), &r.version, SCRIPT);
    job.tools = vec!["ruby".into()];
    job.libs = vec!["ruby".into()];
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.env.insert("NAMI_GEM".into(), spec.name.clone());
    job.env.insert("NAMI_GEM_FILE".into(), root);
    job.run(cx)
}

// ---------- search and info ----------

fn item(g: &serde_json::Value) -> Option<crate::query::Item> {
    let name = g["name"].as_str()?;
    let version = g["version"].as_str()?;
    let s = |k: &str| g[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let license = g["licenses"].as_array().map(|l| l.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).filter(|l| !l.is_empty());
    Some(super::item(Lang::Gem, name, version, s("info"), s("homepage_uri").or_else(|| s("source_code_uri")).or_else(|| s("project_uri")), license, false))
}

pub fn search(store: &crate::store::Store, q: &str, limit: usize) -> Result<Vec<crate::query::Item>> {
    let q: String = q.trim().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let Some(v) = super::get_json(store, &format!("{SITE}/api/v1/search.json?query={q}"))? else { return Ok(Vec::new()) };
    Ok(v.as_array().into_iter().flatten().filter_map(item).take(limit).collect())
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let Some(v) = super::get_json(store, &format!("{SITE}/api/v1/gems/{}.json", spec.name))? else { return Ok(None) };
    let mut i = item(&v);
    if let (Some(i), Some(w)) = (i.as_mut(), &spec.version) {
        i.version = w.clone();
        i.name = format!("{}-{w}", spec.name);
    }
    Ok(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemfile_lock_is_read() {
        let lock = "GEM\n  remote: https://rubygems.org/\n  specs:\n    lolcat (100.0.1)\n      manpages (~> 0.6.1)\n      optimist (~> 3.0.0)\n      paint (~> 2.1)\n    manpages (0.6.1)\n    nokogiri (1.16.0-x86_64-linux)\n    nokogiri (1.16.0)\n    optimist (3.0.1)\n    paint (2.3.0)\n\nPLATFORMS\n  ruby\n  x86_64-linux\n\nDEPENDENCIES\n  lolcat\n\nBUNDLED WITH\n   2.7.2\n";
        let got = read_lock(lock);
        assert_eq!(got[0], ("lolcat".into(), "100.0.1".into(), "ruby".into()));
        assert_eq!(got[2], ("nokogiri".into(), "1.16.0".into(), "x86_64-linux".into()));
        assert_eq!(got.len(), 6, "what each gem needs isn't a gem line: {got:?}");
        assert_eq!(gem_url("nokogiri", "1.16.0", "x86_64-linux"), "https://rubygems.org/downloads/nokogiri-1.16.0-x86_64-linux.gem");
        assert_eq!(gem_url("lolcat", "100.0.1", "ruby"), "https://rubygems.org/downloads/lolcat-100.0.1.gem");
        assert_eq!(split_platform("1.0.0-rc1"), ("1.0.0-rc1", "ruby"));
    }

    #[test]
    fn the_index_checksum() {
        let info = format!("---\n100.0.0 manpages:~> 0.6.1|checksum:{},ruby:>= 0\n100.0.1 manpages:~> 0.6.1,paint:~> 2.1|checksum:{},ruby:>= 0\n1.16.0-x86_64-linux |checksum:{}\n", "a".repeat(64), "b".repeat(64), "c".repeat(64));
        assert_eq!(index_checksum(&info, "100.0.1", "ruby"), Some("b".repeat(64)));
        assert_eq!(index_checksum(&info, "1.16.0", "x86_64-linux"), Some("c".repeat(64)));
        assert_eq!(index_checksum(&info, "9", "ruby"), None);
    }
}
