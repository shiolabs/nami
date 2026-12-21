//! `luarocks:<name>`: a Lua program from LuaRocks, as `luarocks install` installs one. nami
//! resolves it with LuaRocks' own rules: each rock's newest version that fits what's asked of
//! it, from the server's manifest for one Lua version (5.4, else the newest the rocks allow).
//! A rockspec is a Lua program: nixpkgs' Lua runs it to read it, with nothing in reach (no
//! functions, no files) and a cap on how long it runs. Each rock is its .src.rock; one LuaRocks
//! has only as a rockspec is the rockspec and the source archive it names (a git one isn't
//! taken). LuaRocks gives no checksums: nami.lock holds each file to the sha256 it had when it
//! was first fetched. The build serves the rocks as a local server and installs them with
//! nixpkgs' LuaRocks, offline. A rock built with make, cmake, commands or a build backend of
//! its own runs its code there, so `nami install` asks first.

use std::collections::BTreeMap;

use anyhow::{ensure, Context, Result};

use super::{host_command, run_host, Cx, Job, Lang, Resolved, Scratch, Spec};
use crate::prefetch::{Check, File};

pub const SITE: &str = "https://luarocks.org";

/// The Lua versions nami builds rocks for, the one tried first first.
const LUAS: [&str; 4] = ["5.4", "5.3", "5.2", "5.1"];

/// nixpkgs' Lua and LuaRocks for a Lua version.
fn attrs(lua: &str) -> (String, String) {
    let n = lua.replace('.', "");
    (format!("lua{}", lua.replace('.', "_")), format!("lua{n}Packages.luarocks"))
}

// ---------- versions, as LuaRocks compares them ----------

/// A version, LuaRocks' way: its parts (a word's weight added to its number: `rc1` is just
/// below 1), and the rockspec's revision after the last `-`.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub parts: Vec<i64>,
    pub revision: Option<i64>,
    /// scm, dev and cvs: what a repository has now, never taken as the newest.
    pub moving: bool,
}

pub fn parse_version(v: &str) -> Version {
    let v = v.trim();
    let (main, revision) = match v.rsplit_once('-') {
        Some((m, r)) if !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()) => (m, r.parse().ok()),
        _ => (v, None),
    };
    let weight = |w: &str| -> i64 {
        match w {
            "dev" => 120_000_000,
            "scm" => 110_000_000,
            "cvs" => 100_000_000,
            "rc" => -1000,
            "pre" => -10_000,
            "beta" => -100_000,
            "alpha" => -1_000_000,
            _ => 0,
        }
    };
    let mut parts = Vec::new();
    let mut moving = false;
    for p in main.split(['.', '_', '-']) {
        let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
        let word: String = p[digits.len()..].chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_lowercase();
        let tail: String = p[digits.len() + word.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            parts.push(digits.parse().unwrap_or(0));
        }
        if !word.is_empty() {
            moving |= ["dev", "scm", "cvs"].contains(&word.as_str());
            parts.push(weight(&word) + tail.parse::<i64>().unwrap_or(0));
        }
    }
    Version { parts, revision, moving }
}

pub fn compare(a: &Version, b: &Version) -> std::cmp::Ordering {
    let n = a.parts.len().max(b.parts.len());
    for i in 0..n {
        let (x, y) = (a.parts.get(i).copied().unwrap_or(0), b.parts.get(i).copied().unwrap_or(0));
        if x != y {
            return x.cmp(&y);
        }
    }
    a.revision.unwrap_or(0).cmp(&b.revision.unwrap_or(0))
}

/// One condition of a dependency: `>= 1.6.3`, `~> 1.2` (1.2 and its 1.2.x), `== 1.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint {
    pub op: String,
    pub version: String,
}

impl Constraint {
    pub fn holds(&self, v: &str) -> bool {
        let (have, want) = (parse_version(v), parse_version(&self.version));
        let ord = compare(&have, &want);
        use std::cmp::Ordering::*;
        match self.op.as_str() {
            ">=" => ord != Less,
            ">" => ord == Greater,
            "<=" => ord != Greater,
            "<" => ord == Less,
            "~=" => ord != Equal,
            "~>" => have.parts.len() >= want.parts.len() && have.parts[..want.parts.len()] == want.parts[..] && want.revision.is_none_or(|r| have.revision == Some(r)),
            // `==`, and a bare version: that version (a revision only when it's given).
            _ => have.parts.iter().copied().chain(std::iter::repeat(0)).take(have.parts.len().max(want.parts.len())).eq(want.parts.iter().copied().chain(std::iter::repeat(0)).take(have.parts.len().max(want.parts.len()))) && want.revision.is_none_or(|r| have.revision == Some(r)),
        }
    }
}

/// `luafilesystem >= 1.6.3, < 2`: the rock's name and its conditions.
pub fn parse_dependency(dep: &str) -> Option<(String, Vec<Constraint>)> {
    let dep = dep.trim();
    let name_end = dep.find(|c: char| c.is_whitespace() || "<>=~".contains(c)).unwrap_or(dep.len());
    let name = dep[..name_end].trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for part in dep[name_end..].split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let op_len = part.find(|c: char| !"<>=~".contains(c)).unwrap_or(part.len());
        let (op, v) = part.split_at(op_len);
        let op = if op.is_empty() { "==" } else { op };
        ensure_op(op)?;
        out.push(Constraint { op: op.to_string(), version: v.trim().to_string() });
    }
    Some((name, out))
}

fn ensure_op(op: &str) -> Option<()> {
    [">=", ">", "<=", "<", "==", "~=", "~>"].contains(&op).then_some(())
}

/// The newest of `versions` that holds to every condition: not a scm or dev one, unless only
/// that one could be (it's asked for by name).
pub fn newest<'a>(versions: impl IntoIterator<Item = &'a String>, conditions: &[Constraint]) -> Option<String> {
    let fits: Vec<&String> = versions.into_iter().filter(|v| conditions.iter().all(|c| c.holds(v))).collect();
    let pick = |moving: bool| fits.iter().filter(|v| parse_version(v).moving == moving).max_by(|a, b| compare(&parse_version(a), &parse_version(b))).map(|v| v.to_string());
    pick(false).or_else(|| pick(true))
}

// ---------- the manifest and rockspecs ----------

/// The server's manifest for one Lua version: each rock's versions, and which have a .src.rock.
pub fn read_manifest(v: &serde_json::Value) -> BTreeMap<String, BTreeMap<String, bool>> {
    let mut out = BTreeMap::new();
    for (name, versions) in v["repository"].as_object().into_iter().flatten() {
        let mut vs = BTreeMap::new();
        for (ver, arches) in versions.as_object().into_iter().flatten() {
            let arches: Vec<&str> = arches.as_array().into_iter().flatten().filter_map(|a| a["arch"].as_str()).collect();
            if arches.contains(&"src") || arches.contains(&"rockspec") {
                vs.insert(ver.clone(), arches.contains(&"src"));
            }
        }
        if !vs.is_empty() {
            out.insert(name.clone(), vs);
        }
    }
    out
}

/// What nami reads of a rockspec, from what the reader below prints: a `key<TAB>value` line each.
#[derive(Debug, Default, PartialEq)]
pub struct Rockspec {
    pub package: String,
    pub version: String,
    pub source: String,
    pub summary: String,
    pub homepage: String,
    pub license: String,
    pub dependencies: Vec<String>,
    pub build_type: String,
    pub programs: Vec<String>,
    pub hooks: Vec<String>,
    /// Whether it builds C modules (`builtin` with sources).
    pub c_modules: bool,
}

pub fn read_rockspec_lines(text: &str) -> Rockspec {
    let mut r = Rockspec::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('\t') else { continue };
        let v = v.to_string();
        match k {
            "package" => r.package = v,
            "version" => r.version = v,
            "source" => r.source = v,
            "summary" => r.summary = v,
            "homepage" => r.homepage = v,
            "license" => r.license = v,
            "dependencies" | "build_dependencies" => r.dependencies.push(v),
            "build_type" => r.build_type = v,
            "bin" => r.programs.push(v),
            "hook" => r.hooks.push(v),
            "c" => r.c_modules = true,
            _ => {}
        }
    }
    if r.build_type.is_empty() {
        r.build_type = "builtin".into();
    }
    r
}

/// Reads a rockspec the way LuaRocks loads one: run in an environment with nothing in it, so it
/// reaches no function, file or program; stopped after ten million steps. Prints what nami
/// reads, `key<TAB>value` a line.
const READER: &str = r#"local f = assert(io.open(arg[1], "rb"))
local text = f:read("a")
f:close()
local env = {}
local chunk, err = load(text, "=rockspec", "t", env)
if not chunk then io.stderr:write(err, "\n") os.exit(1) end
debug.sethook(function() error("it runs too long") end, "", 10000000)
local ok, e = pcall(chunk)
debug.sethook()
if not ok then io.stderr:write(tostring(e), "\n") os.exit(1) end
local function out(k, v)
  if type(v) == "string" or type(v) == "number" then io.write(k, "\t", (tostring(v):gsub("[\t\r\n]+", " ")), "\n") end
end
local function tbl(t) return type(t) == "table" and t or {} end
out("package", env.package)
out("version", env.version)
out("source", tbl(env.source).url)
local d = tbl(env.description)
out("summary", d.summary)
out("homepage", d.homepage)
out("license", d.license)
for _, key in ipairs({ "dependencies", "build_dependencies" }) do
  local t = tbl(env[key])
  for _, x in ipairs(t) do out(key, x) end
  local p = tbl(t.platforms)
  for _, os in ipairs({ "unix", "@os@" }) do
    for _, x in ipairs(tbl(p[os])) do out(key, x) end
  end
end
local b = tbl(env.build)
local bp = tbl(tbl(b.platforms)["@os@"])
if next(bp) == nil then bp = tbl(tbl(b.platforms).unix) end
local btype = bp.type or b.type
if btype == nil and (b.modules or bp.modules) then btype = "builtin" end
out("build_type", btype or "builtin")
for _, m in ipairs({ tbl(b.modules), tbl(bp.modules) }) do
  for _, src in pairs(m) do
    if type(src) == "table" or (type(src) == "string" and src:match("%.c$")) then out("c", "yes") end
  end
end
for _, inst in ipairs({ tbl(b.install), tbl(bp.install) }) do
  for k, v in pairs(tbl(inst.bin)) do
    if type(k) == "string" then out("bin", k)
    elseif type(v) == "string" then out("bin", (v:match("([^/]+)$"):gsub("%.lua$", ""))) end
  end
end
for k in pairs(tbl(env.hooks)) do out("hook", k) end
"#;

/// A rockspec's text, read with nixpkgs' Lua (see READER).
fn read_rockspec(cx: &Cx, lua: &std::path::Path, scratch: &Scratch, text: &str, what: &str) -> Result<Rockspec> {
    let reader = scratch.path().join("read-rockspec.lua");
    if !reader.exists() {
        // LuaRocks' name for this computer's system, as rockspecs' platforms name it.
        std::fs::write(&reader, READER.replace("@os@", if crate::index::MAC { "macosx" } else { "linux" }))?;
    }
    let spec = scratch.path().join("rockspec");
    std::fs::write(&spec, text)?;
    let mut cmd = host_command(cx, std::path::Path::new("/bin/sh"), &[lua.to_path_buf()], scratch)?;
    // And no more than a gigabyte of memory.
    cmd.args(["-c", "ulimit -v 1048576; exec lua \"$0\" \"$1\""]).arg(&reader).arg(&spec);
    let out = run_host(cmd, &format!("reading {what}'s rockspec"))?;
    Ok(read_rockspec_lines(&out))
}

/// A rock's id, `luacheck-1.2.0-1`, and back: (name, version with its revision).
pub fn split_id(id: &str) -> Option<(String, String)> {
    let (rest, revision) = id.rsplit_once('-')?;
    let (name, version) = rest.rsplit_once('-')?;
    (!name.is_empty() && !version.is_empty() && revision.bytes().all(|b| b.is_ascii_digit())).then(|| (name.to_string(), format!("{version}-{revision}")))
}

/// What one of nami.lock's files is: a rock's .src.rock, its rockspec, or the source archive a
/// rockspec names (its rock's id after `#for=`); and the Lua it's built for, on the rock asked for.
#[derive(Debug, PartialEq)]
pub enum Piece {
    SrcRock(String),
    Rockspec(String),
    Source(String),
}

pub fn piece(url: &str) -> Option<Piece> {
    let plain = crate::prefetch::plain_url(url);
    let frag = crate::prefetch::fragment(url).unwrap_or_default();
    if let Some(id) = frag.split('&').find_map(|f| f.strip_prefix("for=")) {
        return split_id(id).map(|_| Piece::Source(id.to_string()));
    }
    let file = plain.strip_prefix(&format!("{SITE}/"))?;
    if let Some(id) = file.strip_suffix(".src.rock") {
        return split_id(id).map(|_| Piece::SrcRock(id.to_string()));
    }
    file.strip_suffix(".rockspec").and_then(|id| split_id(id).map(|_| Piece::Rockspec(id.to_string())))
}

/// The Lua version nami.lock's files are for (`#lua=5.4` on the rock asked for).
pub fn lua_of(files: &[File]) -> Option<String> {
    files.iter().find_map(|f| crate::prefetch::fragment(&f.url)?.split('&').find_map(|x| x.strip_prefix("lua=")).map(String::from)).filter(|l| LUAS.contains(&l.as_str()))
}

/// What runs as a rock is built, said before it's installed.
pub fn what_runs(rocks: &[(String, Rockspec)]) -> Vec<String> {
    let mut out = Vec::new();
    let of = |pred: &dyn Fn(&Rockspec) -> bool| rocks.iter().filter(|(_, r)| pred(r)).map(|(n, _)| n.clone()).collect::<Vec<_>>();
    let said = |names: Vec<String>, what: &str, out: &mut Vec<String>| {
        if !names.is_empty() {
            out.push(format!("{what} {} in nami's build sandbox (no network)", names.join(", ")));
        }
    };
    said(of(&|r| r.build_type == "make"), "runs the Makefile of", &mut out);
    said(of(&|r| r.build_type == "cmake"), "runs cmake with the CMakeLists.txt of", &mut out);
    said(of(&|r| r.build_type == "command"), "runs the build commands of", &mut out);
    for (n, r) in rocks {
        if !["builtin", "module", "none", "make", "cmake", "command"].contains(&r.build_type.as_str()) {
            out.push(format!("builds {n} with its build backend (luarocks-build-{}, a rock's Lua code) in nami's build sandbox (no network)", r.build_type));
        }
    }
    said(of(&|r| !r.hooks.is_empty()), "runs the install hooks of", &mut out);
    out
}

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let scratch = Scratch::new("luarocks")?;
    let mut last = None;
    for lua in LUAS {
        if cx.index.get(&attrs(lua).0).is_err() || cx.index.get(&attrs(lua).1).is_err() {
            continue;
        }
        match resolve_for(cx, spec, lua, &scratch) {
            Ok(r) => return Ok(r),
            // Another Lua only when this one is what didn't fit.
            Err(e) if format!("{e:#}").contains("needs Lua") => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("nixpkgs has no Lua with LuaRocks")))
}

fn resolve_for(cx: &Cx, spec: &Spec, lua: &str, scratch: &Scratch) -> Result<Resolved> {
    let store = cx.store;
    let manifest = super::get_json(store, &format!("{SITE}/manifest-{lua}.json"))?.with_context(|| format!("LuaRocks has no manifest for Lua {lua}"))?;
    let manifest = read_manifest(&manifest);
    // Rockspecs are read with Lua 5.4 (load with an environment of its own), whichever Lua builds.
    let lua_bin = cx.tool(&attrs("5.4").0)?;
    let root = spec.name.to_lowercase();
    ensure!(manifest.contains_key(&root), "LuaRocks has no rock called {} for Lua {lua} (needs Lua of another version, or isn't there)", spec.name);
    let mut wanted: BTreeMap<String, Vec<Constraint>> = BTreeMap::new();
    wanted.insert(root.clone(), spec.version.iter().map(|v| Constraint { op: "==".into(), version: v.clone() }).collect());
    let mut queue = vec![root.clone()];
    let mut chosen: BTreeMap<String, (String, Rockspec)> = BTreeMap::new();
    let mut order = Vec::new();
    while let Some(name) = queue.pop() {
        let conditions = wanted.get(&name).cloned().unwrap_or_default();
        if let Some((v, _)) = chosen.get(&name) {
            ensure!(conditions.iter().all(|c| c.holds(v)), "{name} {v} doesn't fit what another rock needs of it ({}): LuaRocks would install it the same way", conditions.iter().map(|c| format!("{} {}", c.op, c.version)).collect::<Vec<_>>().join(", "));
            continue;
        }
        let versions = manifest.get(&name).with_context(|| format!("LuaRocks has no rock called {name} for Lua {lua} (it needs Lua of another version, or isn't there)"))?;
        let v = newest(versions.keys(), &conditions).with_context(|| format!("LuaRocks has no {name} that fits {} for Lua {lua} (needs Lua of another version?)", conditions.iter().map(|c| format!("{} {}", c.op, c.version)).collect::<Vec<_>>().join(", ")))?;
        let id = format!("{name}-{v}");
        let text = super::get_text(store, &format!("{SITE}/{id}.rockspec"))?.with_context(|| format!("LuaRocks has no {id}.rockspec"))?;
        let rs = read_rockspec(cx, &lua_bin, scratch, &text, &id)?;
        for d in &rs.dependencies {
            let (dn, cs) = parse_dependency(d).with_context(|| format!("{id}: a dependency nami can't read: {d}"))?;
            if dn == "lua" {
                ensure!(cs.iter().all(|c| c.holds(lua)), "{id} needs Lua {}", cs.iter().map(|c| format!("{} {}", c.op, c.version)).collect::<Vec<_>>().join(", "));
                continue;
            }
            wanted.entry(dn.clone()).or_default().extend(cs);
            queue.push(dn);
        }
        order.push(name.clone());
        chosen.insert(name, (v, rs));
    }
    let (version, root_spec) = chosen.get(&root).map(|(v, r)| (v.clone(), r)).context("the rock asked for")?;
    if root_spec.build_type == "builtin" || root_spec.build_type == "module" {
        ensure!(!root_spec.programs.is_empty(), "{} has no programs to run (its rockspec installs no bin): it's a library", spec.name);
    }
    let mut files = Vec::new();
    for name in &order {
        let (v, rs) = &chosen[name];
        let id = format!("{name}-{v}");
        let lua_mark = if *name == root { format!("#lua={lua}") } else { String::new() };
        if manifest[name][v] {
            let url = format!("{SITE}/{id}.src.rock");
            files.push(File { url: format!("{url}{lua_mark}"), name: format!("{id}.src.rock"), sha256: None, check: Check::None });
            continue;
        }
        // Only a rockspec: it and the archive it names.
        let src = rs.source.trim();
        ensure!(src.starts_with("https://") || src.starts_with("http://"), "{id} is on LuaRocks only as a rockspec that fetches {src}: nami builds rocks from files it can pin by sha256 (a .src.rock, or an archive over http)");
        let url = format!("{SITE}/{id}.rockspec");
        files.push(File { url: format!("{url}{lua_mark}"), name: format!("{id}.rockspec"), sha256: None, check: Check::None });
        files.push(File { url: format!("{src}#for={id}"), name: super::file_name(src), sha256: None, check: Check::None });
    }
    let rocks: Vec<(String, Rockspec)> = order.iter().map(|n| (n.clone(), std::mem::take(&mut chosen.get_mut(n).unwrap().1))).collect();
    let runs = what_runs(&rocks);
    let mut notes = vec!["LuaRocks gives no checksums: nami.lock holds each rock to the sha256 it has now".to_string()];
    let top = cx.index.get(&root).ok().filter(|p| p.name.to_lowercase().contains(&root)).map(|_| root.clone());
    notes.extend(super::in_nixpkgs(cx.index, &top.into_iter().chain([format!("lua{}Packages.{root}", lua.replace('.', ""))]).collect::<Vec<_>>()));
    let count = order.len();
    Ok(Resolved { version, files, runs, notes, count, ..Default::default() })
}

/// The build: the rocks as a local server (a .src.rock made for each that's a rockspec and its
/// archive), installed into the output's tree offline; the asked-for rock's programs linked.
const SCRIPT: &str = r#"export HOME=$NIX_BUILD_TOP/home TMPDIR=$NIX_BUILD_TOP/tmp
mkdir -p "$HOME" "$TMPDIR" $NIX_BUILD_TOP/server "$out/bin"
for f in "$set"/*.src.rock; do [ -e "$f" ] && cp "$f" $NIX_BUILD_TOP/server/; done
for spec in "$set"/*.rockspec; do
  [ -e "$spec" ] || continue
  id=$(basename "$spec" .rockspec)
  mkdir -p "$NIX_BUILD_TOP/mk/$id"
  cp "$spec" "$set/sources/$id"/* "$NIX_BUILD_TOP/mk/$id/"
  (cd "$NIX_BUILD_TOP/mk/$id" && zip -q "$NIX_BUILD_TOP/server/$id.src.rock" ./*)
done
luarocks-admin make-manifest $NIX_BUILD_TOP/server >/dev/null
tree="$out/lib/luarocks"
# The build environment's C compiler (LuaRocks says gcc, which a Mac's isn't).
luarocks --tree "$tree" --only-server $NIX_BUILD_TOP/server install --no-doc "$NAMI_ROCK" "$NAMI_VERSION" CC="${CC:-cc}" LD="${CC:-cc}"
lua - "$tree/lib/luarocks/rocks-$NAMI_LUA/$NAMI_ROCK/$NAMI_VERSION/rock_manifest" > $NIX_BUILD_TOP/.programs <<'EOF'
local e = {}
assert(loadfile(arg[1], "t", e))()
for k in pairs((e.rock_manifest or {}).bin or {}) do print(k) end
EOF
if [ ! -s $NIX_BUILD_TOP/.programs ]; then
  echo "nami: $NAMI_ROCK has no programs to run: it's a library"
  exit 1
fi
while IFS= read -r p; do
  ln -s "../lib/luarocks/bin/$p" "$out/bin/$p"
done < $NIX_BUILD_TOP/.programs
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let lua = lua_of(&r.files).with_context(|| format!("{what}: nami.lock doesn't say which Lua it's for"))?;
    let root = spec.name.to_lowercase();
    let root_id = format!("{root}-{}", r.version);
    let mut has_root = false;
    let rel = |f: &File| -> Result<String> {
        Ok(match piece(&f.url).with_context(|| format!("{what}: {} isn't a rock from LuaRocks", f.url))? {
            Piece::SrcRock(id) => format!("{id}.src.rock"),
            Piece::Rockspec(id) => format!("{id}.rockspec"),
            Piece::Source(id) => format!("sources/{id}/{}", super::file_name(&f.url)),
        })
    };
    for f in &r.files {
        if let Some(Piece::SrcRock(id) | Piece::Rockspec(id)) = piece(&f.url) {
            has_root |= id == root_id;
        }
    }
    ensure!(has_root, "{what}: nami.lock has no {root_id}");
    let (set, items) = super::fetch_set(cx, &format!("luarocks-{}-{}-rocks", spec.short(), r.version), r, &rel, &|_| Vec::new())?;
    // cmake, for a rock built with it.
    let mut cmake = false;
    for i in &items {
        let path = cx.store.phys(&set).join(&i.rel);
        let text = if i.rel.ends_with(".src.rock") {
            crate::archive::zip_files(&std::fs::read(&path)?)?.into_iter().filter(|(n, _)| n.ends_with(".rockspec")).map(|(_, d)| String::from_utf8_lossy(&d).into_owned()).collect()
        } else if i.rel.ends_with(".rockspec") {
            std::fs::read_to_string(&path)?
        } else {
            continue;
        };
        cmake |= text.contains("\"cmake\"") || text.contains("'cmake'");
    }
    let (lua_attr, luarocks_attr) = attrs(&lua);
    let mut job = Job::new(&format!("luarocks-{}", spec.short()), &r.version, SCRIPT);
    job.tools = vec![lua_attr.clone(), luarocks_attr, "unzip".into(), "zip".into()];
    if cmake {
        job.tools.push("cmake".into());
    }
    job.libs = vec![lua_attr];
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.env.insert("NAMI_ROCK".into(), root);
    job.env.insert("NAMI_VERSION".into(), r.version.clone());
    job.env.insert("NAMI_LUA".into(), lua);
    job.run(cx)
}

// ---------- search and info ----------

/// LuaRocks has no search to ask: the rocks of its manifest whose names have the words in them,
/// exactly that name first.
pub fn search(store: &crate::store::Store, q: &str, limit: usize) -> Result<Vec<crate::query::Item>> {
    let q = q.trim().to_lowercase();
    let Some(v) = super::get_json(store, &format!("{SITE}/manifest-5.4.json"))? else { return Ok(Vec::new()) };
    Ok(search_manifest(&read_manifest(&v), &q, limit))
}

pub fn search_manifest(m: &BTreeMap<String, BTreeMap<String, bool>>, q: &str, limit: usize) -> Vec<crate::query::Item> {
    let mut hits: Vec<(u8, &String)> = m.keys().filter(|n| n.contains(q)).map(|n| (if *n == q { 0 } else if n.starts_with(q) { 1 } else { 2 }, n)).collect();
    hits.sort();
    hits.into_iter()
        .take(limit)
        .filter_map(|(_, n)| {
            let v = newest(m[n].keys(), &[])?;
            Some(super::item(Lang::Luarocks, n, &v, None, Some(format!("{SITE}/modules?q={n}")), None, false))
        })
        .collect()
}

/// A rockspec's field, read without running it: `summary = "..."` (for `nami info`).
fn field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix(key) else { continue };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim();
        let q = rest.chars().next()?;
        if q == '"' || q == '\'' {
            return rest[1..].split(q).next().map(String::from);
        }
    }
    None
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let name = spec.name.to_lowercase();
    let Some(v) = super::get_json(store, &format!("{SITE}/manifest-5.4.json"))? else { return Ok(None) };
    let m = read_manifest(&v);
    let Some(versions) = m.get(&name) else { return Ok(None) };
    let version = match &spec.version {
        Some(w) if versions.contains_key(w) => w.clone(),
        Some(_) => return Ok(None),
        None => match newest(versions.keys(), &[]) {
            Some(v) => v,
            None => return Ok(None),
        },
    };
    let text = super::get_text(store, &format!("{SITE}/{name}-{version}.rockspec"))?.unwrap_or_default();
    let homepage = field(&text, "homepage").filter(|h| h.starts_with("http")).unwrap_or_else(|| format!("{SITE}/modules?q={name}"));
    Ok(Some(super::item(Lang::Luarocks, &name, &version, field(&text, "summary"), Some(homepage), field(&text, "license"), false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/langs/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn versions_compare_as_luarocks_does() {
        let lt = |a: &str, b: &str| compare(&parse_version(a), &parse_version(b)) == std::cmp::Ordering::Less;
        assert!(lt("1.9.0-1", "1.10.0-1"));
        assert!(lt("1.2.0-1", "1.2.0-2"));
        assert!(lt("2.0rc1-1", "2.0-1"));
        assert!(lt("2.0beta-1", "2.0rc1-1"));
        assert!(lt("1.9.0-1", "scm-1"));
        assert!(parse_version("scm-1").moving && parse_version("dev-1").moving && !parse_version("1.0-1").moving);
        let c = |s: &str| parse_dependency(s).unwrap();
        assert_eq!(c("luafilesystem >= 1.6.3"), ("luafilesystem".into(), vec![Constraint { op: ">=".into(), version: "1.6.3".into() }]));
        let (_, lua) = c("lua >= 5.1, < 5.5");
        assert!(lua.iter().all(|x| x.holds("5.4")) && !lua.iter().all(|x| x.holds("5.5")));
        let (_, pess) = c("penlight ~> 1.5");
        assert!(pess[0].holds("1.5.4-1") && !pess[0].holds("1.6.0-1") && !pess[0].holds("1.4-1"));
        let (n, bare) = c("Argparse 0.7");
        assert_eq!(n, "argparse");
        assert!(bare[0].holds("0.7.0-1") && bare[0].holds("0.7-2") && !bare[0].holds("0.7.1-1"));
        assert_eq!(c("argparse"), ("argparse".into(), vec![]));
        assert!(parse_dependency("x >> 1").is_none());
        let vs: Vec<String> = ["1.6.3-1", "1.9.0-1", "scm-1", "1.8.0-1"].map(String::from).to_vec();
        assert_eq!(newest(&vs, &[]), Some("1.9.0-1".into()));
        assert_eq!(newest(&vs, &c("x < 1.9").1), Some("1.8.0-1".into()));
        assert_eq!(newest(&vs, &c("x > 2").1), Some("scm-1".into()), "scm only when nothing else fits");
        assert_eq!(newest(&vs, &c("x == 1.7").1), None);
    }

    #[test]
    fn the_manifest() {
        let v: serde_json::Value = serde_json::from_str(&fixture("luarocks-manifest-5.4.json")).unwrap();
        let m = read_manifest(&v);
        assert_eq!(newest(m["luacheck"].keys(), &[]), Some("1.2.0-1".into()));
        assert!(m["luacheck"]["1.2.0-1"], "it has a .src.rock");
        assert!(!m.contains_key("windows-only"), "a rock with only binary rocks isn't one to build");
        let hits = search_manifest(&m, "luacheck", 5);
        assert_eq!(hits[0].attr, "luarocks:luacheck");
        assert_eq!(hits[0].source.as_deref(), Some("luarocks"));
    }

    #[test]
    fn rockspecs() {
        // What READER prints for luacheck 1.2.0-1's rockspec (a real one: locals, `..`, an if).
        let r = read_rockspec_lines(&fixture("luarocks-luacheck-1.2.0-1.read"));
        assert_eq!((r.package.as_str(), r.version.as_str(), r.build_type.as_str()), ("luacheck", "1.2.0-1", "builtin"));
        assert_eq!(r.dependencies, ["lua >= 5.1", "argparse >= 0.6.0", "luafilesystem >= 1.6.3"]);
        assert_eq!(r.programs, ["luacheck"]);
        assert_eq!(r.source, "git+https://github.com/lunarmodules/luacheck.git");
        assert!(!r.c_modules);
        let lfs = read_rockspec_lines("package\tLuaFileSystem\nversion\t1.9.0-1\nbuild_type\tbuiltin\nc\tyes\n");
        assert!(lfs.c_modules);
        let mk = read_rockspec_lines("package\tluasocket\nversion\t3.1.0-1\nbuild_type\tmake\nhook\tpost_install\n");
        let rocks = vec![("luacheck".to_string(), r), ("lfs".to_string(), lfs), ("luasocket".to_string(), mk), ("x".to_string(), read_rockspec_lines("build_type\trust\n"))];
        let runs = what_runs(&rocks);
        assert_eq!(runs.len(), 3, "{runs:?}");
        assert!(runs[0].starts_with("runs the Makefile of luasocket"));
        assert!(runs[1].contains("luarocks-build-rust"));
        assert!(runs[2].starts_with("runs the install hooks of luasocket"));
        assert!(what_runs(&rocks[..2]).is_empty(), "builtin rocks, C or Lua, run nothing of theirs");
        assert_eq!(field(&fixture("luarocks-luacheck-1.2.0-1.rockspec"), "summary").as_deref(), Some("A static analyzer and a linter for Lua"));
        assert_eq!(field(&fixture("luarocks-luacheck-1.2.0-1.rockspec"), "license").as_deref(), Some("MIT"));
    }

    #[test]
    fn lock_files() {
        assert_eq!(split_id("luacheck-1.2.0-1"), Some(("luacheck".into(), "1.2.0-1".into())));
        assert_eq!(split_id("lua-cjson-2.1.0.10-1"), Some(("lua-cjson".into(), "2.1.0.10-1".into())));
        assert_eq!(split_id("x"), None);
        assert_eq!(piece("https://luarocks.org/luacheck-1.2.0-1.src.rock#lua=5.4"), Some(Piece::SrcRock("luacheck-1.2.0-1".into())));
        assert_eq!(piece("https://luarocks.org/foo-1.0-1.rockspec"), Some(Piece::Rockspec("foo-1.0-1".into())));
        assert_eq!(piece("https://github.com/o/foo/archive/v1.0.tar.gz#for=foo-1.0-1"), Some(Piece::Source("foo-1.0-1".into())));
        assert_eq!(piece("https://example.com/foo.tar.gz"), None);
        let f = |u: &str| File { url: u.into(), name: String::new(), sha256: None, check: Check::None };
        assert_eq!(lua_of(&[f("https://luarocks.org/argparse-0.7.1-1.src.rock"), f("https://luarocks.org/luacheck-1.2.0-1.src.rock#lua=5.4")]).as_deref(), Some("5.4"));
        assert_eq!(lua_of(&[f("https://luarocks.org/x-1-1.src.rock#lua=9")]), None);
        assert_eq!(attrs("5.4"), ("lua5_4".into(), "lua54Packages.luarocks".into()));
    }
}
