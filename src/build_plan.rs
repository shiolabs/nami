//! A build's plan: the exact job a package file comes to, before anything's built. Its inputs,
//! commands, variables and files are all there is to a build, and where the result goes is a hash
//! of them ([`Job`]): the same plan is the same path, on any computer. `nami build --plan` shows
//! it, `--plan --json` is it as a file, `nami build <that file>` builds it, `--compare` says what's
//! different in two, and `--check` builds again to see that the same comes out.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use crate::build::Job;
use crate::store::{base_name, Store};

const FORMAT: u32 = 1;

/// The builds a package comes to, those it needs of its own first; and where their sources are from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    #[serde(rename = "nami-build-plan")]
    pub format: u32,
    pub system: String,
    /// The package itself is the last.
    pub builds: Vec<Build>,
    pub downloads: Vec<Download>,
    /// Inputs made on the computer that planned it (a source folder, a language's own packages put
    /// together), which nothing here says how to get.
    #[serde(rename = "made-here")]
    pub made_here: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Build {
    /// Each output's name, and the path it gets: what the rest hashes to.
    pub becomes: BTreeMap<String, String>,
    #[serde(flatten)]
    pub job: Job,
}

/// A file a build takes, by its sha256.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub path: String,
    pub url: String,
    pub name: String,
    pub sha256: String,
}

/// What was fetched while planning. (One plan a process; a language's downloads come side by side.)
static FETCHED: Mutex<Vec<Download>> = Mutex::new(Vec::new());

pub fn note_download(path: &str, url: &str, name: &str, sha256: &str) {
    let mut all = FETCHED.lock().unwrap_or_else(|e| e.into_inner());
    if !all.iter().any(|d| d.path == path) {
        all.push(Download { path: path.into(), url: url.into(), name: name.into(), sha256: sha256.into() });
    }
}

impl Plan {
    /// `jobs` as a plan. `known`: whether a store path is one the catalog or a cache has.
    pub fn of(jobs: Vec<Job>, known: impl Fn(&str) -> bool) -> Result<Plan> {
        let builds: Vec<Build> = jobs.into_iter().map(|job| Ok(Build { becomes: job.output_paths()?, job })).collect::<Result<_>>()?;
        let inputs: BTreeSet<&String> = builds.iter().flat_map(|b| &b.job.inputs).collect();
        let built: BTreeSet<&String> = builds.iter().flat_map(|b| b.becomes.values()).collect();
        let fetched = FETCHED.lock().unwrap_or_else(|e| e.into_inner());
        let downloads: Vec<Download> = fetched.iter().filter(|d| inputs.contains(&d.path)).cloned().collect();
        let made_here = inputs.iter().filter(|p| !built.contains(*p) && !downloads.iter().any(|d| d.path == ***p) && !known(p)).map(|p| p.to_string()).collect();
        Ok(Plan { format: FORMAT, system: crate::cross::system().into(), builds, downloads, made_here })
    }

    pub fn top(&self) -> Result<&Build> {
        self.builds.last().context("this build plan has no builds")
    }

    /// A plan file's text. Its paths are worked out again: one that was changed by hand, or that
    /// this nami would build otherwise, isn't built as if it were the same.
    pub fn read(text: &str) -> Result<Plan> {
        let plan: Plan = serde_json::from_str(text).context("this isn't a build plan")?;
        ensure!(plan.format == FORMAT, "this build plan is in format {}, and this nami knows {FORMAT}: `nami self-update` gets a newer one", plan.format);
        ensure!(plan.system == crate::cross::system(), "this build plan is for {}, and this computer is {}", plan.system, crate::cross::system());
        for b in &plan.builds {
            b.job.check_inputs()?;
            let now = b.job.output_paths()?;
            ensure!(now == b.becomes, "{}: what this plan says to build isn't what it says it becomes: it was changed, or made by a nami that builds in another way", b.job.name);
        }
        plan.top()?;
        Ok(plan)
    }

    pub fn is_file(path: &Path) -> bool {
        path.is_file() && !crate::oldnames::has_nami_extension(path) && std::fs::read_to_string(path).is_ok_and(|t| t.contains("\"nami-build-plan\""))
    }

    /// For a person: what it becomes, from what, with what.
    pub fn said(&self, there: impl Fn(&str) -> bool) -> Result<String> {
        let top = self.top()?;
        let mut out = format!("{} · {}\n", top.job.name, self.system);
        let row = |out: &mut String, k: &str, v: &str| *out += &format!("  {k:<9} {v}\n");
        for (i, path) in top.becomes.values().enumerate() {
            row(&mut out, if i == 0 { "becomes" } else { "" }, &format!("{path}{}", if there(path) { " (there already)" } else { "" }));
        }
        for (i, d) in self.downloads.iter().enumerate() {
            row(&mut out, if i == 0 { "from" } else { "" }, &format!("{} (sha256 {})", d.url, &d.sha256[..d.sha256.len().min(12)]));
        }
        for (i, p) in self.made_here.iter().enumerate() {
            row(&mut out, if i == 0 && self.downloads.is_empty() { "from" } else { "" }, &format!("{} (made on this computer)", named(p)));
        }
        let first: Vec<&str> = self.builds[..self.builds.len() - 1].iter().map(|b| b.job.name.as_str()).collect();
        if !first.is_empty() {
            row(&mut out, "after", &first.join(", "));
        }
        let known: BTreeSet<&str> = self.downloads.iter().map(|d| d.path.as_str()).chain(self.made_here.iter().map(String::as_str)).chain(self.builds.iter().flat_map(|b| b.becomes.values().map(String::as_str))).collect();
        let mut needs: Vec<String> = top.job.inputs.iter().filter(|p| !known.contains(p.as_str())).map(|p| named(p).to_string()).collect();
        needs.sort();
        needs.dedup();
        if !needs.is_empty() {
            row(&mut out, "with", &needs.join(", "));
        }
        Ok(out)
    }
}

/// `openssl-3.0.2-dev` of `/nix/store/<hash>-openssl-3.0.2-dev`.
fn named(path: &str) -> &str {
    base_name(path).get(33..).unwrap_or(path)
}

/// A store path's name without its version, and that: `openssl-dev`, `3.0.2`.
fn parts(path: &str) -> (String, String) {
    let n = named(path);
    let Some(at) = n.match_indices('-').map(|(i, _)| i).find(|i| n[i + 1..].starts_with(|c: char| c.is_ascii_digit())) else { return (n.into(), String::new()) };
    let rest = &n[at + 1..];
    let (version, output) = match rest.rsplit_once('-') {
        Some((v, o)) if ["dev", "bin", "lib", "man", "doc", "out"].contains(&o) => (v, format!("-{o}")),
        _ => (rest, String::new()),
    };
    (format!("{}{output}", &n[..at]), version.into())
}

/// What's different in `now` from `was`, a line each; none: the same build.
pub fn compare(was: &Job, now: &Job) -> Vec<String> {
    let mut out = Vec::new();
    if was.name != now.name {
        out.push(format!("{} is now {}", was.name, now.name));
    }
    let of = |j: &Job| -> BTreeMap<String, Vec<(String, String)>> {
        let mut m: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for p in j.inputs.iter().collect::<BTreeSet<_>>() {
            let (name, version) = parts(p);
            m.entry(name).or_default().push((version, p.clone()));
        }
        m
    };
    let (a, b) = (of(was), of(now));
    // (Where one path only took another's place, the lines that name it say nothing more.)
    let mut moved: Vec<(String, String)> = Vec::new();
    for (name, w) in &a {
        let Some(n) = b.get(name) else {
            out.push(format!("no longer uses {name}{}", w.iter().map(|(v, _)| format!(" {v}")).collect::<String>()));
            continue;
        };
        for ((v1, p1), (v2, p2)) in w.iter().zip(n).filter(|(x, y)| x.1 != y.1) {
            moved.push((p1.clone(), p2.clone()));
            out.push(if v1 != v2 { format!("{name} {v1} is now {v2}") } else { format!("{name}{} is another build of the same version", if v1.is_empty() { String::new() } else { format!(" {v1}") }) });
        }
    }
    for (name, n) in b.iter().filter(|(name, _)| !a.contains_key(*name)) {
        out.push(format!("also uses {name}{}", n.iter().map(|(v, _)| format!(" {v}")).collect::<String>()));
    }
    let same = |x: &str, y: &str| x == y || moved.iter().fold(x.to_string(), |s, (from, to)| s.replace(from.as_str(), to)) == y;
    let short = |s: &str| {
        let line = s.lines().next().unwrap_or_default();
        let cut: String = line.chars().take(60).collect();
        if cut.len() < s.trim_end().len() { format!("{cut}…") } else { cut }
    };
    for (k, v) in &was.env {
        match now.env.get(k) {
            None => out.push(format!("{k} isn't set any more (it was {})", short(v))),
            Some(n) if !same(v, n) && !(k == "name" || k == "version" || k == "pname") => out.push(if v.contains('\n') || n.contains('\n') { format!("{k} changed") } else { format!("{k} was {}, and is {}", short(v), short(n)) }),
            _ => {}
        }
    }
    for (k, v) in now.env.iter().filter(|(k, _)| !was.env.contains_key(*k)) {
        out.push(format!("{k} is set, to {}", short(v)));
    }
    let files = |j: &Job| j.files.iter().cloned().collect::<BTreeMap<String, String>>();
    let (fa, fb) = (files(was), files(now));
    for name in fa.keys().chain(fb.keys()).collect::<BTreeSet<_>>() {
        let what = if name == ".tested.sh" { "its tests".to_string() } else { format!("the build's own {name}") };
        match (fa.get(name), fb.get(name)) {
            (Some(x), Some(y)) if !same(x, y) => out.push(format!("{what} changed")),
            (None, Some(_)) => out.push(format!("{what} {} new", if what.ends_with('s') { "are" } else { "is" })),
            (Some(_), None) => out.push(format!("{what} {} gone", if what.ends_with('s') { "are" } else { "is" })),
            _ => {}
        }
    }
    if was.outputs != now.outputs {
        out.push(format!("its outputs were {}, and are {}", was.outputs.join(", "), now.outputs.join(", ")));
    }
    if out.is_empty() && serde_json::to_string(was).ok() != serde_json::to_string(now).ok() {
        out.push("the same parts in another order".into());
    }
    out
}

fn kept_dir(store: &Store) -> PathBuf {
    crate::layout::cache(&store.var_dir()).join("plans")
}

/// Kept beside what was built, to say later what changed, or how a path was made.
pub fn keep(store: &Store, job: &Job) {
    let Ok(outs) = job.output_paths() else { return };
    let dir = kept_dir(store);
    let Some(first) = outs.values().next() else { return };
    if std::fs::create_dir_all(&dir).is_ok() && let Ok(text) = serde_json::to_vec(&Build { becomes: outs.clone(), job: job.clone() }) {
        let _ = crate::store::write_atomic(&dir.join(format!("{}.json", base_name(first))), &text);
    }
}

/// How `path` was built here, when it was.
pub fn kept(store: &Store, path: &str) -> Option<Job> {
    let one = |f: &Path| -> Option<Build> { serde_json::from_slice(&std::fs::read(f).ok()?).ok() };
    let dir = kept_dir(store);
    one(&dir.join(format!("{}.json", base_name(path)))).or_else(|| std::fs::read_dir(&dir).ok()?.flatten().filter_map(|e| one(&e.path())).find(|b| b.becomes.values().any(|p| p == path))).map(|b| b.job)
}

/// The last build here of the package `job` is, when that was another build.
pub fn last(store: &Store, job: &Job) -> Option<(Job, std::time::SystemTime)> {
    let outs = job.output_paths().ok()?;
    let name = |n: &str| parts(&format!("/nix/store/{}-{n}", "0".repeat(32))).0;
    let mut all: Vec<(std::time::SystemTime, Build)> = std::fs::read_dir(kept_dir(store))
        .ok()?
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, serde_json::from_slice::<Build>(&std::fs::read(e.path()).ok()?).ok()?)))
        .filter(|(_, b)| name(&b.job.name) == name(&job.name))
        .collect();
    all.sort_by_key(|(t, _)| *t);
    let (when, newest) = all.pop()?;
    (newest.becomes != outs).then_some((newest.job, when))
}

/// What's in one of two trees and not the same in the other, by its path in them.
pub fn differences(a: &Path, b: &Path) -> Result<Vec<String>> {
    fn go(a: &Path, b: &Path, rel: &Path, out: &mut Vec<String>) -> Result<()> {
        let at = if rel.as_os_str().is_empty() { ".".to_string() } else { rel.display().to_string() };
        let (x, y) = (a.join(rel).symlink_metadata(), b.join(rel).symlink_metadata());
        let (x, y) = match (x, y) {
            (Ok(x), Ok(y)) => (x, y),
            (Ok(_), Err(_)) => { out.push(format!("{at}: only in the first")); return Ok(()) }
            (Err(_), Ok(_)) => { out.push(format!("{at}: only in the second")); return Ok(()) }
            (Err(e), Err(_)) => return Err(e.into()),
        };
        use std::os::unix::fs::PermissionsExt;
        if x.file_type() != y.file_type() {
            out.push(format!("{at}: another kind of file"));
        } else if x.is_symlink() {
            let (tx, ty) = (std::fs::read_link(a.join(rel))?, std::fs::read_link(b.join(rel))?);
            if tx != ty {
                out.push(format!("{at}: links to {}, and to {}", tx.display(), ty.display()));
            }
        } else if x.is_dir() {
            let names = |d: PathBuf| -> Result<BTreeSet<std::ffi::OsString>> { Ok(std::fs::read_dir(d)?.flatten().map(|e| e.file_name()).collect()) };
            for n in names(a.join(rel))?.union(&names(b.join(rel))?) {
                go(a, b, &rel.join(n), out)?;
            }
        } else {
            if (x.permissions().mode() ^ y.permissions().mode()) & 0o111 != 0 {
                out.push(format!("{at}: runs in one, and not in the other"));
            }
            if x.len() != y.len() {
                out.push(format!("{at}: {} bytes, and {}", x.len(), y.len()));
            } else {
                let (p, q) = (std::fs::read(a.join(rel))?, std::fs::read(b.join(rel))?);
                if let Some(i) = p.iter().zip(&q).position(|(p, q)| p != q) {
                    out.push(format!("{at}: differs from byte {i}"));
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(a, b, Path::new(""), &mut out)?;
    Ok(out)
}

/// The downloads of a plan this computer hasn't, fetched and checked against their sha256.
pub fn fetch(store: &Store, plan: &Plan) -> Result<()> {
    for d in &plan.downloads {
        if store.is_valid(base_name(&d.path)) {
            continue;
        }
        let want = crate::build::parse_sha256(&d.sha256)?;
        match crate::build::fetch_url(store, &d.url, &d.name, Some(&want))? {
            crate::build::Fetched::Ok { path, .. } => ensure!(path == d.path, "{}: it came to {path}, and the plan has it at {}", d.url, d.path),
            crate::build::Fetched::Mismatch { got } => bail!("{} isn't the file this plan was made with: its sha256 is {}, and the plan's is {}", d.url, crate::build::hex(&got), d.sha256),
        }
    }
    let outs: Vec<String> = plan.made_here.iter().filter(|p| !store.is_valid(base_name(p)) && !store.substitutable(std::slice::from_ref(p))).cloned().collect();
    ensure!(outs.is_empty(), "this plan has parts made on the computer that wrote it, which aren't here: {}. Share them with `nami push` from there, or build the package from its folder", outs.iter().map(|p| named(p)).collect::<Vec<_>>().join(", "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(c: char, name: &str) -> String {
        format!("/nix/store/{}-{name}", c.to_string().repeat(32))
    }

    fn job(inputs: &[String], env: &[(&str, &str)]) -> Job {
        Job { name: "tool-1.0".into(), outputs: vec!["out".into()], command: vec!["bash".into()], env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), files: vec![(".builder.sh".into(), "x\n".into())], inputs: inputs.to_vec() }
    }

    #[test]
    fn a_plan_is_the_build_it_says() {
        let src = at('a', "tool-1.0.tar.gz");
        note_download(&src, "https://example.org/tool-1.0.tar.gz", "tool-1.0.tar.gz", &"ab".repeat(32));
        let lib = Job { name: "mylib-2".into(), ..job(&[at('b', "gcc-15.2.0")], &[]) };
        let mine = lib.output_paths().unwrap()["out"].clone();
        let folder = at('c', "tool-1.0-source");
        let plan = Plan::of(vec![lib, job(&[src.clone(), mine, folder.clone(), at('b', "gcc-15.2.0")], &[("A", "1")])], |p| p.contains("gcc")).unwrap();
        assert_eq!((plan.downloads.len(), plan.made_here.as_slice()), (1, &[folder][..]));
        let text = serde_json::to_string_pretty(&plan).unwrap();
        let back = Plan::read(&text).unwrap();
        assert_eq!(back.top().unwrap().becomes, plan.top().unwrap().becomes);
        let said = plan.said(|_| false).unwrap();
        assert!(said.starts_with("tool-1.0 · ") && said.contains("from      https://example.org/tool-1.0.tar.gz (sha256 abababababab)") && said.contains("after     mylib-2") && said.contains("with      gcc-15.2.0"), "{said}");
        // Changed by hand: said, never built as the same.
        let e = Plan::read(&text.replace("\"A\": \"1\"", "\"A\": \"2\"")).unwrap_err().to_string();
        assert!(e.contains("isn't what it says it becomes"), "{e}");
        assert!(Plan::read("{}").is_err());
        assert!(Plan::read(&text.replace(crate::cross::system(), "riscv64-linux")).unwrap_err().to_string().contains("is for riscv64-linux"));
    }

    #[test]
    fn what_changed_is_said_once() {
        let (old, new) = (at('a', "openssl-3.0.1-dev"), at('b', "openssl-3.0.2-dev"));
        let (g1, g2) = (at('c', "glibc-2.44"), at('d', "glibc-2.44"));
        let was = job(&[old.clone(), g1.clone(), at('e', "zlib-1.3")], &[("SSL", &format!("{old}/lib")), ("FLAGS", "-O1"), ("GONE", "x")]);
        let mut now = job(&[new.clone(), g2, at('f', "pcre2-10.47")], &[("SSL", &format!("{new}/lib")), ("FLAGS", "-O2")]);
        now.files.push((".tested.sh".into(), "t\n".into()));
        assert_eq!(compare(&was, &now), [
            "glibc 2.44 is another build of the same version",
            "openssl-dev 3.0.1 is now 3.0.2",
            "no longer uses zlib 1.3",
            "also uses pcre2 10.47",
            "FLAGS was -O1, and is -O2",
            "GONE isn't set any more (it was x)",
            "its tests are new",
        ]);
        assert!(compare(&was, &was).is_empty());
    }

    #[test]
    fn two_results_file_by_file() {
        let d = std::env::temp_dir().join(format!("nami-differences-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for t in ["a", "b"] {
            std::fs::create_dir_all(d.join(t).join("bin")).unwrap();
            std::fs::write(d.join(t).join("bin/x"), if t == "a" { "one 1" } else { "one 2" }).unwrap();
            std::fs::write(d.join(t).join("same"), "s").unwrap();
            std::os::unix::fs::symlink(t, d.join(t).join("l")).unwrap();
        }
        std::fs::write(d.join("b/more"), "").unwrap();
        assert_eq!(differences(&d.join("a"), &d.join("b")).unwrap(), ["bin/x: differs from byte 4", "l: links to a, and to b", "more: only in the second"]);
        assert!(differences(&d.join("a"), &d.join("a")).unwrap().is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
