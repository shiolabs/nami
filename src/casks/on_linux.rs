//! A cask on Linux. Homebrew has casks with a version for Linux: command-line programs, fonts
//! and AppImages. nami downloads what the cask names, held to its sha256, and lays it out as a
//! store path of its own, so undo and rollback switch it as any package:
//!
//! - its download, whole, in `opt/<token>`, with its commands in `bin`;
//! - an AppImage unpacked there, so it needs no FUSE, with its menu entry and icon;
//! - fonts in `share/fonts`; manual pages and shells' completions where shells look.
//!
//! Its programs are patched, in nami's build sandbox, to a current glibc and the libraries they
//! link from nixpkgs (as an AUR package's are), so they run the same on any distribution. A
//! library nixpkgs hasn't got stops the install, by name.
//!
//! Nothing of a cask runs as it's installed. Steps that only edit its menu entry or make a file
//! executable are done by nami itself; a cask with others is refused, naming them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;

use super::{file_name, inside, option, AppPart, Cask, Installed, Plan, Platform, Program, Wanted, Wrap};
use crate::build::Builder;
use crate::index::Index;
use crate::store::{base_name, Store};

/// Stands for the finished package in a file the cask edits; the build writes its path there.
const HERE: &str = "@nami-package@";

/// An AppImage: its file in the download, its name in the menu, the commands that start it.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub file: AppPart,
    pub commands: Vec<String>,
}

/// A line of a text file in the download changed as the cask says (`inreplace`).
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub file: String,
    /// The text to replace; with `line`, the start of a line replaced whole.
    pub before: String,
    pub after: String,
    pub line: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parts {
    pub images: Vec<Image>,
    /// Menu entries (`.desktop`) in the download.
    pub menu: Vec<String>,
    /// Manual pages and completions: the file, and its place in the package. One the download
    /// hasn't got is left out.
    pub share: Vec<(String, String)>,
    pub edits: Vec<Edit>,
}

/// Whether the cask has a version for this computer; else why not.
pub fn has_version(c: &Cask, here: &Platform) -> std::result::Result<(), String> {
    let name = c.shown();
    let only_mac = c.artifacts.iter().filter_map(Value::as_object).any(|o| ["app", "suite", "pkg"].iter().any(|k| o.contains_key(*k)));
    match (&c.supported_platforms, here.tag()) {
        (Some(have), Some(tag)) if have.contains(&tag) => {}
        (Some(have), _) if have.iter().any(|t| t.ends_with("_linux")) => {
            return Err(format!("{name} has no version for {} Linux: Homebrew's cask has one for {} alone", if here.arm { "ARM" } else { "x86_64" }, if here.arm { "x86_64" } else { "ARM" }));
        }
        (Some(_), _) => return Err(format!("{name} is a Mac app: its cask has no version for Linux")),
        (None, _) => {}
    }
    if only_mac {
        return Err(format!("{name} is a Mac app: its cask has no version for Linux"));
    }
    Ok(())
}

fn fill(s: &str, staged: &str, arch: &str) -> Option<String> {
    let s = s.replace("{{HOMEBREW_PREFIX}}/bin/", "").replace("{{staged_path}}", staged).replace("{{arch}}", arch);
    (!s.contains("{{") && !s.contains('\n')).then_some(s)
}

impl Parts {
    /// One artifact of a cask on Linux. True when it's dealt with here; else it's planned as a
    /// Mac's is (programs, fonts).
    pub fn take(&mut self, name: &str, token: &str, version: &str, kind: &str, list: &[Value]) -> std::result::Result<bool, String> {
        let first = list.first().and_then(Value::as_str);
        let odd = |what: &str, p: &str| format!("nami can't install {name}: its {what} is somewhere nami doesn't go ({p})");
        match kind {
            "app_image" => {
                let Some(file) = first else { return Ok(true) };
                if !inside(file) {
                    return Err(odd("AppImage", file));
                }
                let target = file_name(option(list, "target").unwrap_or(file));
                self.images.push(Image { file: AppPart { source: file.to_string(), target }, commands: Vec::new() });
            }
            // Beside its programs, a menu entry; what else a cask puts in a person's folders isn't.
            "artifact" => {
                let (Some(file), Some(to)) = (first, option(list, "target")) else { return Ok(true) };
                if !inside(file) {
                    return Err(odd("file", file));
                }
                if to.ends_with(".desktop") && to.contains("/share/applications/") {
                    self.menu.push(file.to_string());
                } else if !to.contains("/share/icons/") {
                    return Err(format!("nami can't install {name} yet: it puts {} in {}, which nami doesn't do on Linux", file_name(file), Path::new(to).parent().unwrap_or(Path::new(to)).display()));
                }
            }
            "manpage" | "bash_completion" | "zsh_completion" | "fish_completion" => {
                let Some(file) = first.filter(|f| inside(f)) else { return Ok(true) };
                let (leaf, stem) = (file_name(file), file_name(token));
                let bare = |ext: &str| leaf.strip_suffix(ext).unwrap_or(&leaf).to_string();
                let to = match kind {
                    "manpage" => {
                        let section = leaf.trim_end_matches(".gz").rsplit('.').next().and_then(|s| s.chars().next()).filter(char::is_ascii_digit);
                        section.map(|s| format!("share/man/man{s}/{leaf}"))
                    }
                    "bash_completion" => Some(format!("share/bash-completion/completions/{}", bare(".bash"))),
                    "zsh_completion" => Some(format!("share/zsh/site-functions/_{}", bare(".zsh").trim_start_matches('_'))),
                    _ => Some(format!("share/fish/vendor_completions.d/{}.fish", bare(".fish"))),
                };
                let _ = stem;
                if let Some(to) = to {
                    self.share.push((file.to_string(), to));
                }
            }
            "preflight_steps" | "postflight_steps" => {
                for s in list.iter().flat_map(|l| l.get("steps").and_then(Value::as_array).cloned().unwrap_or_default()) {
                    self.step(name, version, &s)?;
                }
            }
            "preflight" | "postflight" => return Err(format!("nami can't install {name} on Linux yet: it runs Ruby from its file as it's installed ({kind})")),
            "installer" => return Err(format!("nami can't install {name}: it runs its developer's own installer")),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A step nami does itself: a text edit in its download, or a file made executable (its
    /// programs are, anyway).
    fn step(&mut self, name: &str, version: &str, s: &Value) -> std::result::Result<(), String> {
        let kind = s.get("type").and_then(Value::as_str).unwrap_or("a step");
        let refused = || format!("nami can't install {name} on Linux yet: it runs steps as it's installed ({kind})");
        let staged = |p: &Value| p.get("base").and_then(Value::as_str) == Some("staged_path");
        let arch = if crate::arch::ARM { "arm64" } else { "x86_64" };
        let word = |k: &str| s.get(k).and_then(Value::as_str).and_then(|t| fill(t, HERE, arch));
        let _ = version;
        match kind {
            "set_permissions" if s.get("paths").and_then(Value::as_array).is_some_and(|l| l.iter().all(staged)) => Ok(()),
            // A Mac's download mark taken off: Linux has none.
            "run" if s.get("command").and_then(|c| c.get("path")).and_then(Value::as_str) == Some("/usr/bin/xattr") => Ok(()),
            "inreplace" => {
                let at = s.get("path").filter(|p| staged(p)).and_then(|p| p.get("path")).and_then(Value::as_str).and_then(|p| fill(p, "", arch));
                let (Some(file), Some(before), Some(after)) = (at.filter(|p| inside(p)), word("before"), word("after")) else { return Err(refused()) };
                if s.get("regexp").and_then(Value::as_bool) != Some(true) {
                    self.edits.push(Edit { file, before, after, line: false });
                    return Ok(());
                }
                // (`^Exec=.+$`: a line by how it starts. No other pattern is read.)
                match before.strip_prefix('^').and_then(|b| b.strip_suffix(".+$").or_else(|| b.strip_suffix(".*$"))) {
                    Some(start) if start.chars().all(|c| c.is_ascii_alphanumeric() || "=- ".contains(c)) && !after.contains('\\') => {
                        self.edits.push(Edit { file, before: start.to_string(), after, line: true });
                        Ok(())
                    }
                    _ => Err(refused()),
                }
            }
            _ => Err(refused()),
        }
    }

    /// Each AppImage's commands: the cask's `binary` lines of the same file, else the cask's name.
    pub fn name_images(&mut self, token: &str, programs: &mut Vec<Program>) {
        for i in &mut self.images {
            i.commands = programs.iter().filter(|p| p.source == i.file.source && p.wrapper.is_none()).map(|p| p.name.clone()).collect();
            programs.retain(|p| p.source != i.file.source || p.wrapper.is_some());
            if i.commands.is_empty() {
                i.commands.push(file_name(token));
            }
        }
    }
}

/// What a cask puts in place on Linux, a line each.
pub fn effects(plan: &Plan, system: bool) -> Vec<String> {
    let path = if system { "everyone's PATH" } else { "your PATH" };
    let mut out = Vec::new();
    for i in &plan.linux.images {
        let app = i.file.target.trim_end_matches(".AppImage");
        out.push(format!("puts {app} in the app menu, unpacked from its AppImage, and the command {} in {path}", crate::tell::and_list(&i.commands)));
    }
    for p in &plan.programs {
        out.push(match &p.wrapper {
            Some(w) => format!("puts the command {} in {path}: a script that runs {}{}", p.name, p.source, w.shown()),
            None => format!("puts the program {} in {path}", p.name),
        });
    }
    if !plan.linux.menu.is_empty() {
        out.push("puts its entry in the app menu".into());
    }
    match plan.fonts.len() {
        0 => {}
        1 => out.push(format!("adds the font {}", file_name(&plan.fonts[0]))),
        n => out.push(format!("adds {n} fonts")),
    }
    out
}

// ---------- Installing ----------

fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// What a download is, when it isn't an archive: the file itself, by the name its address ends in.
fn naked_name(url: &str) -> String {
    let last = url.split(['?', '#']).next().unwrap_or(url).rsplit('/').next().unwrap_or("download");
    crate::recipe::upstream::url_decode(last)
}

/// The download laid out in `to`: unpacked, or the one file it is.
fn lay_out(plan: &Plan, naked: bool, file: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    let kind = super::kind_of(file)?;
    if !naked && matches!(kind, super::Kind::Zip | super::Kind::Tar) {
        let data = std::fs::read(file)?;
        let archive = crate::archive::unpack_bytes(&data, to, false);
        if archive.is_ok() || kind == super::Kind::Zip {
            return archive.with_context(|| format!("unpacking {}'s download", plan.name));
        }
        // (A single file, compressed: `tool.gz`.)
        let _ = crate::store::remove_tree(to);
        std::fs::create_dir_all(to)?;
        let name = naked_name(&plan.url);
        if let Some(stem) = name.strip_suffix(".gz") {
            let mut f = std::fs::File::create(to.join(stem))?;
            std::io::copy(&mut std::io::Read::take(flate2::read::GzDecoder::new(&data[..]), super::MAX_DOWNLOAD), &mut f)?;
            return Ok(());
        }
        return archive.with_context(|| format!("unpacking {}'s download", plan.name));
    }
    ensure!(!matches!(kind, super::Kind::Dmg | super::Kind::Pkg), "{}'s download is for a Mac", plan.name);
    // The name the cask's parts call it by; the address may end in another.
    let name = naked_name(&plan.url);
    let named: Vec<&str> = plan.sources().collect();
    let name = if !named.contains(&name.as_str()) && let [one] = named[..] && !one.contains('/') { one.to_string() } else { name };
    ensure!(inside(&name) && !name.contains('/'), "{}'s download has a name nami doesn't use ({name:?})", plan.name);
    let mut head = [0u8; 6];
    let _ = std::fs::File::open(file).and_then(|mut f| std::io::Read::read(&mut f, &mut head));
    ensure!(naked || head != *b"7z\xbc\xaf\x27\x1c", "{}'s download is a 7z archive, which nami doesn't unpack", plan.name);
    std::fs::copy(file, to.join(name))?;
    Ok(())
}

/// An AppImage's files, unpacked with nixpkgs' unsquashfs: nothing in it runs.
fn unpack_image(cx: &crate::langs::Cx, plan: &Plan, image: &Path, to: &Path) -> Result<()> {
    let offset = crate::foreign::appimage_offset(image).with_context(|| format!("{}'s AppImage isn't one nami can read", plan.name))?;
    let unsquashfs = cx.tool("squashfs-tools")?.join("bin/unsquashfs");
    let out = Command::new(unsquashfs).arg("-o").arg(offset.to_string()).args(["-no-xattrs", "-q", "-n", "-f", "-d"]).arg(to).arg(image).stdin(Stdio::null()).output().context("running unsquashfs")?;
    ensure!(out.status.success(), "{}'s AppImage couldn't be unpacked: {}", plan.name, String::from_utf8_lossy(&out.stderr).trim());
    ensure!(to.join("AppRun").symlink_metadata().is_ok(), "{}'s AppImage has no AppRun, the program that starts it", plan.name);
    Ok(())
}

/// A menu entry that starts `command`: each `Exec=` keeps its arguments, and its icon is `icon`.
fn menu_entry(text: &str, command: &str, icon: Option<&str>) -> String {
    let mut out = String::new();
    for l in text.lines() {
        if l.starts_with("TryExec=") {
            continue;
        }
        if let Some(v) = l.strip_prefix("Exec=") {
            let rest = match v.strip_prefix('"') {
                Some(r) => r.split_once('"').map_or("", |(_, r)| r),
                None => v.find(' ').map_or("", |i| &v[i..]),
            };
            out += &format!("Exec={command}{rest}\n");
        } else if let (true, Some(i)) = (l.starts_with("Icon="), icon) {
            out += &format!("Icon={i}\n");
        } else {
            out += l;
            out.push('\n');
        }
    }
    out
}

fn is_text_of(p: &Path) -> Option<String> {
    let m = p.metadata().ok().filter(|m| m.is_file() && m.len() < 1 << 20)?;
    let _ = m;
    std::fs::read_to_string(p).ok()
}

/// The commands that lay the package out from its files (at `$files`), and the scripts it has.
struct Layout {
    script: String,
    files: Vec<(String, String)>,
}

impl Layout {
    fn add_file(&mut self, to: &str, text: String, mode: &str) {
        let n = format!("nami-{}", self.files.len());
        self.script += &format!("install -Dm{mode} {} \"$out\"/{}\n", q(&format!("/build/{n}")), q(to));
        self.files.push((n, text));
    }
}

/// An AppImage's menu entry and icons, from its unpacked files at `dir` (`rel` in the package).
fn image_menu(l: &mut Layout, dir: &Path, rel: &str, command: &str) {
    let mut tops: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    tops.sort();
    let real = |p: &Path| std::fs::canonicalize(p).ok().filter(|r| std::fs::canonicalize(dir).is_ok_and(|d| r.starts_with(d)) && r.is_file());
    let Some((entry, text)) = tops.iter().filter(|p| p.extension().is_some_and(|e| e == "desktop")).find_map(|p| Some((p, is_text_of(&real(p)?)?))) else { return };
    let icon = text.lines().find_map(|l| l.strip_prefix("Icon=")).map(file_name).filter(|i| !i.is_empty());
    if let Some(i) = &icon {
        if dir.join("usr/share/icons/hicolor").is_dir() {
            l.script += &format!("mkdir -p \"$out/share/icons\"\ncp -RL --no-preserve=mode \"$out\"/{} \"$out/share/icons/\" || true\n", q(&format!("{rel}/usr/share/icons/hicolor")));
        }
        let shown = [format!("{i}.png"), format!("{i}.svg"), ".DirIcon".into()].iter().find_map(|n| real(&dir.join(n)));
        if let Some(pic) = shown {
            let svg = std::fs::read(&pic).is_ok_and(|d| d.trim_ascii_start().starts_with(b"<"));
            if let Ok(from) = pic.strip_prefix(std::fs::canonicalize(dir).unwrap_or_default()) {
                l.script += &format!("install -Dm644 \"$out\"/{} \"$out\"/{}\n", q(&format!("{rel}/{}", from.display())), q(&format!("share/pixmaps/{i}.{}", if svg { "svg" } else { "png" })));
            }
        }
    }
    let name = entry.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    l.add_file(&format!("share/applications/{name}"), menu_entry(&text, command, icon.as_deref()), "644");
}

/// The catalog's packages with the libraries the programs in `dir` link. One found nowhere
/// stops it when a program loads it as it starts; else it's said, and left.
fn libraries(store: &Store, index: &Index, what: &str, dir: &Path) -> Result<Vec<String>> {
    let mut elves = crate::prefetch::Elves::default();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d)?.flatten() {
            let (p, t) = (e.path(), e.file_type()?);
            if t.is_dir() {
                stack.push(p);
            } else if t.is_symlink() {
                if let Some(n) = p.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| n.contains(".so")) {
                    elves.own.insert(n);
                }
            } else {
                let mut head = [0u8; 4];
                if std::fs::File::open(&p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && head == *b"\x7fELF" {
                    elves.add(&p.strip_prefix(dir).unwrap_or(&p).to_string_lossy(), &std::fs::read(&p)?);
                }
            }
        }
    }
    let at_start = crate::aur::make::loaded_by_programs(dir)?;
    let mut mapper = crate::recipe::names::Mapper::new(store, index);
    let (mut attrs, mut hard, mut soft): (Vec<String>, Vec<String>, Vec<String>) = Default::default();
    for (soname, users) in elves.needed.iter().filter(|(s, _)| !elves.own.contains(*s) && !crate::prefetch::is_glibc(s)) {
        match mapper.soname(soname, &[]) {
            Some(None) => {}
            Some(Some(a)) if attrs.contains(&a) => {}
            Some(Some(a)) => attrs.push(a),
            None if at_start.is_empty() || users.iter().any(|u| at_start.contains(u)) => hard.push(format!("{soname} (needed by {})", users[0])),
            None => soft.push(soname.clone()),
        }
    }
    ensure!(hard.is_empty(), "{what} needs {}, which nixpkgs doesn't have; nothing was installed", crate::tell::and_list(&hard));
    if !soft.is_empty() {
        crate::say!("{what}: a part of it wants {}, which nixpkgs doesn't have; the rest runs without it", crate::tell::and_list(&soft));
    }
    // What its programs name to load as they run, of the libraries nami knows by name: a game
    // engine's fontconfig and Wayland, and .NET's ICU, whose version it finds by trying each.
    if elves.any {
        let spelled = crate::dlopen::spelled_out(dir)?;
        let known = spelled.iter().filter_map(|s| crate::recipe::soname_package(s).flatten());
        for a in known.chain(names_icu(dir)?.then(|| "icu".to_string())) {
            if !attrs.contains(&a) && mapper.has(&a) {
                attrs.push(a);
            }
        }
    }
    if elves.any && !attrs.iter().any(|a| a == "libgcc.lib") {
        attrs.push("libgcc.lib".into());
    }
    Ok(attrs)
}

/// The store path of `attr` with its libraries.
fn lib_path(index: &Index, attr: &str) -> Option<String> {
    let (base, output) = crate::build::split_output(index, attr);
    let pkg = index.get(base).ok()?;
    output.into_iter().chain(["lib", "out"]).find_map(|o| pkg.outputs.get(o).cloned().flatten())
}

/// Reads a tap's cask file nami can't read as data, by running it with Homebrew's cask code in
/// the build sandbox (no network, nothing of this computer to see). It must have been said yes
/// to. What it says is installed as any cask is; its own steps never run.
pub fn evaluate(store: &Store, text: &str, token: &str) -> Result<Value> {
    let index = Index::load(store).context("a cask's file is read with Ruby from nami's catalog")?;
    let builder = Builder::new(store, &index);
    let cx = crate::langs::Cx::new(&builder, &index);
    let library = crate::formulae::ruby::library(store)?;
    let script = "mkdir -p /build/scratch \"$out\"\nenv -i HOME=/build/scratch TMPDIR=/build/scratch LC_ALL=C.UTF-8 PATH=\"$PATH\" ruby --disable=gems,rubyopt -W0 /build/nami-cask.rb json \"$library/Library\" \"/build/$cask.rb\" /build/scratch \"$out/out.json\"\n";
    let mut j = crate::langs::Job::new(&format!("cask-{token}"), "read", script);
    j.tools = vec!["ruby_4_0".into()];
    j.files = vec![("nami-cask.rb".into(), super::ruby::DRIVER.into()), (format!("{token}.rb"), text.into())];
    j.env = BTreeMap::from([("library".to_string(), library.clone()), ("cask".into(), token.into())]);
    j.inputs = vec![library];
    let out = j.run(&cx).with_context(|| format!("Homebrew's cask code couldn't read {token}; nothing was installed"))?;
    let v: Value = serde_json::from_slice(&std::fs::read(store.phys(&out).join("out.json"))?).context("Homebrew's cask code made JSON nami can't read")?;
    ensure!(v.get("token").and_then(Value::as_str) == Some(token), "the file is a cask other than {token}");
    Ok(v)
}

/// `file`: the sha256 of its file, when that ran (`evaluate`): nami.lock keeps the yes to it.
pub fn install(store: &Store, w: &Wanted, _system: bool, v: Value, rev: Option<String>, file: Option<String>) -> Result<Installed> {
    let here = Platform::here();
    let cask = Cask::read(&v, &here)?;
    let mut plan = super::plan(&cask, &here).map_err(anyhow::Error::msg)?;
    plan.token = w.token.clone();
    for n in &plan.notes {
        crate::say!("warning: {n}");
    }
    let naked = cask.container.as_ref().and_then(|c| c.get("type")).and_then(Value::as_str).is_some_and(|t| t.trim_start_matches(':') == "naked");
    let work = super::work_dir()?.join(format!("{}-{}", super::store_name(&plan.token, "work"), std::process::id()));
    if work.symlink_metadata().is_ok() {
        crate::store::remove_tree(&work)?;
    }
    std::fs::create_dir_all(&work).with_context(|| format!("can't make {}", work.display()))?;
    let index = Index::load(store).context("a cask's programs run with libraries from nami's catalog")?;
    let builder = Builder::new(store, &index);
    let made = (|| -> Result<(String, String)> {
        let (file, sha) = super::download(&plan, &work.join("download"))?;
        let path = build(&crate::langs::Cx::new(&builder, &index), &plan, naked, &file, &work)?;
        Ok((path, sha))
    })();
    // For nami.lock and the keep: the download, and the cask as it was.
    let made = made.map(|(path, sha)| (path, vec![crate::lock::Download { url: plan.url.clone(), sha256: sha }], super::keep_definition(&plan, &v, &work)));
    let _ = crate::store::remove_tree(&work);
    let (path, mut downloads, definition) = made?;
    downloads.extend(definition);
    let name = super::entry_name(&plan.token, &plan.version);
    let entry = crate::profile::Entry { attr: w.listed.clone(), name: name.clone(), paths: vec![path.clone()] };
    Ok(Installed { entry, lock: crate::lock::Locked { name, paths: vec![path], rev, inputs: file.map(|f| format!("{}{f}", super::CASK_FILE)).into_iter().collect() }, downloads })
}

fn build(cx: &crate::langs::Cx, plan: &Plan, naked: bool, file: &Path, work: &Path) -> Result<String> {
    let store = cx.store;
    let top = work.join("files");
    let own = crate::build::sanitize(&file_name(&plan.token));
    lay_out(plan, naked, file, &top)?;
    let _ = std::fs::remove_file(file);
    if let Some(n) = &plan.nested {
        let inner = work.join("nested");
        lay_out(plan, false, &top.join(n), &inner).with_context(|| format!("unpacking {n}, in {}'s download", plan.name))?;
        crate::store::remove_tree(&top)?;
        std::fs::rename(&inner, &top)?;
    }
    // Where the finished package is, once the build fills it in.
    let out = crate::build::placeholder("out");
    let opt = format!("{out}/opt/{own}");
    let find = |rel: &str| super::within_download(&top, rel).filter(|f| f.is_file()).with_context(|| format!("{}'s download has no {rel}", plan.name));
    for e in &plan.linux.edits {
        let at = find(&e.file)?;
        let text = std::fs::read_to_string(&at).with_context(|| format!("reading {}", e.file))?;
        let after = e.after.replace(HERE, &format!("{HERE}/opt/{own}"));
        let new = if e.line {
            text.lines().map(|l| if l.starts_with(&e.before) { after.clone() } else { l.to_string() }).collect::<Vec<_>>().join("\n") + "\n"
        } else {
            text.replace(&e.before, &after)
        };
        std::fs::write(&at, new)?;
    }
    let mut l = Layout { script: format!("{AUTO_PATCHELF}mkdir -p \"$out/opt\"\ncp -R --no-preserve=ownership \"$files\" \"$out\"/opt/{own}\nchmod -R u+w \"$out\"\n"), files: Vec::new() };
    let mut gtk = false;
    for i in &plan.linux.images {
        let image = find(&i.file.source)?;
        let rel = format!("{}.unpacked", i.file.source);
        unpack_image(cx, plan, &image, &top.join(&rel))?;
        let _ = std::fs::remove_file(&image);
        gtk = true;
        let command = i.commands.first().cloned().unwrap_or_else(|| own.clone());
        for c in &i.commands {
            // (`$0` as an AppImage's own runtime gives it, and where it is.)
            l.add_file(&format!("bin/{c}"), format!("#!/bin/sh\n@gtk@export APPDIR={0}\nexec {0}/AppRun \"$@\"\n", q(&format!("{opt}/{rel}"))), "755");
        }
        image_menu(&mut l, &top.join(&rel), &format!("opt/{own}/{rel}"), &command);
    }
    for p in &plan.programs {
        let to = format!("bin/{}", p.name);
        let wrap = |program: &str, w: &Wrap| super::wrapper_script(program, w, Path::new(&opt));
        match &p.wrapper {
            Some(w) if p.system => l.add_file(&to, wrap(&p.source, w), "755"),
            other => {
                let at = find(&p.source)?;
                let mut head = [0u8; 4];
                let _ = std::fs::File::open(&at).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head));
                ensure!(![[0xcf, 0xfa, 0xed, 0xfe], [0xca, 0xfe, 0xba, 0xbe]].contains(&head), "{}'s program {} is a Mac's; nothing was installed", plan.name, p.source);
                l.script += &format!("chmod +x \"$out\"/{}\n", q(&format!("opt/{own}/{}", p.source)));
                match other {
                    Some(w) => l.add_file(&to, wrap(&format!("{opt}/{}", p.source), w), "755"),
                    None => l.script += &format!("mkdir -p \"$out/bin\"\nln -s {} \"$out\"/{}\n", q(&format!("../opt/{own}/{}", p.source)), q(&to)),
                }
            }
        }
    }
    for f in &plan.fonts {
        find(f)?;
        l.script += &format!("install -Dm644 \"$out\"/{} \"$out\"/{}\n", q(&format!("opt/{own}/{f}")), q(&format!("share/fonts/{own}/{}", file_name(f))));
    }
    for (f, to) in plan.linux.share.iter().filter(|(f, _)| super::within_download(&top, f).is_some_and(|p| p.is_file())) {
        l.script += &format!("install -Dm644 \"$out\"/{} \"$out\"/{}\n", q(&format!("opt/{own}/{f}")), q(to));
    }
    for m in &plan.linux.menu {
        let text = std::fs::read_to_string(find(m)?)?.replace(HERE, &out);
        // (`share/applications/x.desktop` in the download has its icons beside it.)
        if let Some(share) = m.strip_suffix(&format!("/applications/{}", file_name(m)))
            && top.join(share).join("icons").is_dir()
        {
            l.script += &format!("mkdir -p \"$out/share\"\ncp -RL --no-preserve=mode \"$out\"/{} \"$out/share/\"\n", q(&format!("opt/{own}/{share}/icons")));
        }
        l.add_file(&format!("share/applications/{}", file_name(m)), text, "644");
    }
    // Fonts alone need none of the download beside them.
    if plan.programs.is_empty() && plan.linux.images.is_empty() {
        l.script += &format!("rm -rf \"$out\"/opt/{own}\nrmdir \"$out/opt\"\n");
    }
    let libs = libraries(store, cx.index, &plan.name, &top)?;
    let mut env = BTreeMap::new();
    let lib_paths: Vec<String> = libs.iter().filter_map(|a| lib_path(cx.index, a)).collect();
    if !lib_paths.is_empty() {
        store.realise(&lib_paths)?;
        // What its programs load as they run: Electron's libEGL, a toolkit's Wayland.
        let dirs = crate::dlopen::lib_dirs(store, &lib_paths)?;
        let icu: Vec<String> = libs.iter().filter(|a| *a == "icu").filter_map(|a| lib_path(cx.index, a)).collect();
        crate::dlopen::add(&mut env, &crate::dlopen::folders(store, &top, &icu, &dirs)?);
    }
    // GTK's file chooser stops an app that can't find its settings' schemas.
    let mut schemas = Vec::new();
    if gtk && libs.iter().any(|a| crate::build::split_output(cx.index, a).0 == "gtk3") {
        for a in ["gtk3", "gsettings-desktop-schemas"] {
            if let Some(p) = lib_path(cx.index, a) {
                schemas.push((p.clone(), format!("{p}/share/gsettings-schemas/{}", base_name(&p).get(33..).unwrap_or_default())));
            }
        }
    }
    let data = if schemas.is_empty() { String::new() } else { format!("export XDG_DATA_DIRS=\"${{XDG_DATA_DIRS:-/usr/local/share:/usr/share}}:{}\"\n", schemas.iter().map(|(_, d)| d.as_str()).collect::<Vec<_>>().join(":")) };
    for (_, text) in &mut l.files {
        *text = text.replace("@gtk@", &data);
    }
    let files = store.add_path(&top, &format!("{}-files", super::store_name(&plan.token, &plan.version)))?;
    env.insert("files".into(), files.clone());
    env.insert("dontWrapQtApps".into(), "1".into());
    // Firefox's library (Zotero's, Thunderbird's) finds a part of itself at a fixed place,
    // which only the newer patchelf can leave alone, as nixpkgs' firefox-bin has it do.
    let firefox = has_file(&top, "libxul.so");
    if firefox {
        env.insert("patchelfFlags".into(), "--no-clobber-old-sections".into());
    }
    let mut job = crate::langs::Job::new(&format!("cask-{}", plan.token.replace('/', "-")), &plan.version, &l.script);
    job.libs = libs;
    job.inputs = std::iter::once(files).chain(schemas.into_iter().map(|(p, _)| p)).collect();
    job.files = l.files;
    job.env = env;
    job.autopatch = true;
    if firefox {
        job.tools.push("patchelfUnstable".into());
    }
    job.strip = false; // a program may carry its code after its own end (Bun's, an AppImage's)
    let path = job.run(cx).with_context(|| format!("making {}'s programs run here; nothing was installed", plan.name))?;
    check(store, plan, &path)?;
    Ok(path)
}

/// nixpkgs' auto-patchelf stops at a program that may load either of two libraries when neither
/// is there (Godot's): it takes a file's name of the words it says of them. Taken right here.
const AUTO_PATCHELF: &str = r#"if [ -n "$(command -v auto-patchelf)" ]; then
  mkdir -p /build/nami-tools
  sed 's/fnmatch(dep\.name\.name,/fnmatch(Path(dep.name).name,/' "$(command -v auto-patchelf)" > /build/nami-tools/auto-patchelf
  chmod +x /build/nami-tools/auto-patchelf
  export PATH="/build/nami-tools:$PATH"
fi
"#;

/// Whether a program in `dir` loads ICU by a name it makes (`libicuuc.so.` and a number).
fn names_icu(dir: &Path) -> Result<bool> {
    for e in std::fs::read_dir(dir)?.flatten() {
        let (p, t) = (e.path(), e.file_type()?);
        if t.is_dir() {
            if names_icu(&p)? {
                return Ok(true);
            }
        } else if t.is_file() {
            let data = std::fs::read(&p)?;
            if data.starts_with(b"\x7fELF") && data.windows(8).any(|w| w == b"libicuuc") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn has_file(dir: &Path, name: &str) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| match e.file_type() {
        Ok(t) if t.is_dir() => has_file(&e.path(), name),
        _ => e.file_name() == *name,
    })
}

/// After the build: every library a program loads as it starts is found.
fn check(store: &Store, plan: &Plan, path: &str) -> Result<()> {
    let at_start = crate::aur::make::loaded_by_programs(&store.phys(path))?;
    let missing: Vec<String> = crate::prefetch::unresolved(store, path)?.into_iter().filter(|(_, f)| at_start.is_empty() || at_start.contains(f)).map(|(l, f)| format!("{l} (needed by {f})")).collect();
    if !missing.is_empty() {
        bail!("{} can't run here: {} can't be found; nothing was installed", plan.name, crate::tell::and_list(&missing));
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    use super::*;
    use serde_json::json;

    const X86: Platform = Platform { arm: false, macos: (0, 0), linux: true };

    fn planned(v: Value) -> std::result::Result<Plan, String> {
        super::super::plan(&Cask::read(&v, &X86).unwrap(), &X86)
    }

    fn cask(artifacts: Value) -> Value {
        json!({"token": "x", "name": ["X"], "version": "1.0", "url": "https://example.org/mac.dmg", "sha256": "0".repeat(64),
            "artifacts": [{"app": ["X.app"]}], "supported_platforms": ["arm64_tahoe", "x86_64_linux"], "depends_on": {"macos": {">=": ["14"]}}, "auto_updates": true,
            "variations": {"x86_64_linux": {"url": "https://example.org/linux.tar.gz", "artifacts": artifacts}}})
    }

    #[test]
    fn a_command_line_tool() {
        let p = planned(cask(json!([{"binary": ["bin/x"], "target": "$HOMEBREW_PREFIX/bin/x"}, {"manpage": ["x.1"]}, {"zsh_completion": ["c/_x"]}, {"zap": []}]))).unwrap();
        assert_eq!((p.url.as_str(), p.auto_updates, p.programs[0].name.as_str()), ("https://example.org/linux.tar.gz", false, "x"));
        assert_eq!(p.linux.share, [("x.1".to_string(), "share/man/man1/x.1".to_string()), ("c/_x".into(), "share/zsh/site-functions/_x".into())]);
        assert_eq!(effects(&p, false), ["puts the program x in your PATH"]);
    }

    #[test]
    fn an_appimage_and_its_command() {
        let p = planned(cask(json!([{"app_image": ["X-1.0.AppImage", {"target": "X.AppImage"}]}, {"binary": ["X-1.0.AppImage", {"target": "xx"}]}]))).unwrap();
        assert!(p.programs.is_empty());
        assert_eq!(p.linux.images[0].commands, ["xx"]);
        let p = planned(cask(json!([{"app_image": ["X-1.0.AppImage"]}]))).unwrap();
        assert_eq!(p.linux.images[0].commands, ["x"]);
        assert_eq!(effects(&p, false), ["puts X-1.0 in the app menu, unpacked from its AppImage, and the command x in your PATH"]);
    }

    #[test]
    fn a_macs_app_is_refused() {
        let mut v = cask(json!([]));
        v["supported_platforms"] = json!(["arm64_tahoe"]);
        assert!(planned(v.clone()).unwrap_err().contains("is a Mac app"));
        v["supported_platforms"] = json!(["arm64_linux"]);
        assert!(planned(v).unwrap_err().contains("no version for x86_64 Linux"));
    }

    #[test]
    fn the_steps_nami_does_itself() {
        let step = |s: Value| cask(json!([{"preflight_steps": [{"steps": [s]}]}, {"artifact": ["a/x.desktop", {"target": "~/.local/share/applications/x.desktop"}]}, {"binary": ["a/x"]}]));
        let path = json!({"base": "staged_path", "path": "a/x.desktop"});
        let p = planned(step(json!({"type": "inreplace", "path": path, "regexp": true, "before": "^Exec=.+$", "after": "Exec={{staged_path}}/a/x %U"}))).unwrap();
        assert_eq!(p.linux.edits, [Edit { file: "a/x.desktop".into(), before: "Exec=".into(), after: format!("Exec={HERE}/a/x %U"), line: true }]);
        assert_eq!(p.linux.menu, ["a/x.desktop"]);
        assert!(planned(step(json!({"type": "inreplace", "path": path, "regexp": true, "before": "(a|b)+", "after": "c"}))).is_err());
        assert!(planned(step(json!({"type": "run", "command": {"path": "/bin/sh"}}))).unwrap_err().contains("runs steps"));
    }

    #[test]
    fn a_menu_entry_starts_the_command() {
        let t = "[Desktop Entry]\nExec=AppRun --no-sandbox %U\nTryExec=x\nIcon=a/b.png\n[Desktop Action n]\nExec=\"/opt/X y/x\" --new\n";
        assert_eq!(menu_entry(t, "x", Some("b")), "[Desktop Entry]\nExec=x --no-sandbox %U\nIcon=b\n[Desktop Action n]\nExec=x --new\n");
    }

    #[test]
    fn a_goreleaser_cask_from_a_tap() {
        let text = "cask \"t\" do\n  postflight do\n    if OS.mac?\n      system_command \"/usr/bin/xattr\"\n    end\n  end\n  version \"2.0\"\n  on_macos do\n    url \"https://e.org/mac.zip\"\n    sha256 \"a\"\n  end\n  on_linux do\n    on_intel do\n      sha256 \"SHA\"\n      url \"https://e.org/#{version}/t_Linux_x86_64.tar.gz\"\n    end\n    on_arm do\n      url \"arm\"\n    end\n  end\n  name \"t\"\n  binary \"t\"\nend\n".replace("SHA", &"b".repeat(64));
        let v = super::super::tap::read(&text, "t", &X86).unwrap();
        assert_eq!(planned(v).unwrap().url, "https://e.org/2.0/t_Linux_x86_64.tar.gz");
        let mac = "cask \"t\" do\n  version \"1\"\n  sha256 \"x\"\n  url \"https://e.org/t.dmg\"\n  app \"T.app\"\n  qlplugin Dir[\"x\"]\nend\n";
        assert!(planned(super::super::tap::read(mac, "t", &X86).unwrap()).unwrap_err().contains("is a Mac app"));
    }
}
