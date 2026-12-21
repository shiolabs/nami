//! Building on a Mac: the catalog's unfree packages, which cache.nixos.org has no build of
//! (Hydra builds none). Most are the maker's own download, unpacked and copied into place:
//! antigravity-cli, 1Password's CLI. The catalog gives their build definitions
//! (index/in-container.sh), as x86_64 Linux's, and they're built here, one step at a time,
//! as on Linux (`Builder::build_closure`).
//!
//! Linux's builds see a /nix/store of their own (bubblewrap). macOS can't give a process a
//! file system of its own, so a step is built as Nix builds on a Mac: in the open, at the
//! paths it names. Not in /nix/store itself, which only root writes: in a folder of its own
//! with a name of the same length, /nix/b<4 hex digits>, so `/nix/store/<hash>-agy` becomes
//! `/nix/b1f3e/<hash>-agy` everywhere the step says it (its environment, its command, its
//! .attrs files). What it made is put back byte for byte (the names are the same length, so
//! nothing moves in a binary), a Mach-O file whose bytes changed is signed again (ad hoc, as
//! nixpkgs' own are), and it goes into the store as on Linux (`Builder::finish_outputs`).
//!
//! Each step runs as `nobody`, never root, in sandbox-exec: it writes only to its folder,
//! reads nobody's home or other disks, has no network but for a download whose result is
//! checked against its hash (a fixed-output step), and opens no app.

use super::*;
use std::os::unix::process::CommandExt;

/// /nix/store's length: a step's folder must have it, so its paths keep their length.
const STORE_LEN: usize = STORE_DIR.len();

impl Builder<'_> {
    pub(super) fn sandbox_mac(&self, job: &Job, outputs: &BTreeMap<String, String>, fixed: Option<(&str, &str)>, nix_outputs: bool) -> Result<()> {
        ensure!(crate::sys::euid() == 0, "{}: a Mac builds through nami's daemon, as root, which runs the build as nobody", job.name);
        let nobody = crate::sys::account_by_name("nobody").ok_or_else(|| anyhow!("this Mac has no user nobody to build as"))?;
        let closure = self.store.closure(&job.inputs)?;
        let first = outputs.values().next().cloned().unwrap_or_default();
        crate::say!("building {} -> {first}", job.name);

        let top = step_folder()?;
        let alias = top.display().to_string();
        let result = self.build_in(job, outputs, fixed, nix_outputs, &closure, &top, &alias, &nobody);
        if result.is_err() && self.keep_failed {
            crate::say!("build folder kept at {}", top.display());
        } else {
            let _ = remove_tree(&top);
        }
        result?;
        crate::say!("built {}", outputs.values().cloned().collect::<Vec<_>>().join(" "));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn build_in(&self, job: &Job, outputs: &BTreeMap<String, String>, fixed: Option<(&str, &str)>, nix_outputs: bool, closure: &std::collections::BTreeSet<String>, top: &Path, alias: &str, nobody: &crate::sys::Account) -> Result<()> {
        let build_dir = top.join("build");
        fs::create_dir(&build_dir)?;
        let renames = renames(outputs, alias, &build_dir.display().to_string());
        let mut job = job.clone();
        for (name, data) in &job.files {
            ensure!(!name.is_empty() && !name.contains('/') && name != "." && name != "..", "bad file name {name:?}");
            fs::write(build_dir.join(name), renamed(data, &renames))?;
        }
        job.env = job.env.iter().map(|(k, v)| (k.clone(), renamed_env(v, &renames))).collect();
        job.command = job.command.iter().map(|c| renamed_env(c, &renames)).collect();
        // nami's own builds (a package from PyPI, npm, Go) get their outputs made, as on Linux;
        // the catalog's make them themselves.
        if !nix_outputs {
            for path in outputs.values() {
                fs::create_dir(top.join(base_name(path)))?;
            }
        }
        chown_tree(top, nobody.uid, nobody.gid)?;

        // Both of its names: /nix is a link on a Mac (mac_store.rs), and the sandbox may match
        // a file by either.
        let real_top = fs::canonicalize(top)?;
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.arg("-p").arg(profile(&[top, &real_top], fixed.is_some())).args(&job.command);
        cmd.env_clear().envs(&job.env).current_dir(&build_dir).uid(nobody.uid).gid(nobody.gid).process_group(0);

        let log_path = crate::layout::cache(&self.store.var_dir()).join("logs").join(format!("{}.log", base_name(outputs.values().next().map(String::as_str).unwrap_or("build"))));
        fs::create_dir_all(log_path.parent().unwrap())?;
        let limit = build_timeout()?;
        let (status, tail, timed_out) = run_logged(cmd, &log_path, limit)?;
        let mut tmp_outs = BTreeMap::new();
        for (o, path) in outputs {
            tmp_outs.insert(o.clone(), top.join(base_name(path)));
        }
        let produced = tmp_outs.values().all(|t| t.symlink_metadata().is_ok());
        if !(status.success() && produced) {
            for line in &tail {
                crate::say!("  | {line}");
            }
            if timed_out {
                bail!("{} took longer than {}, so nami stopped it (NAMI_BUILD_TIMEOUT gives a build longer, like 6h); full log: {}", job.name, limit_said(limit), log_path.display());
            }
            if status.success() {
                bail!("{} built, but made no {} (full log: {})", job.name, outputs.keys().cloned().collect::<Vec<_>>().join(", "), log_path.display());
            }
            bail!("{} didn't build ({status}); full log: {}", job.name, log_path.display());
        }
        // What it made, as it'll be in the store: its paths back, signed again where that
        // changed a program, and root's.
        for t in tmp_outs.values() {
            put_back(t, alias)?;
            chown_tree(t, 0, 0)?;
        }
        self.finish_outputs(&job, outputs, closure, &tmp_outs, fixed)
    }
}

/// /nix/b<4 hex digits>, new, root's: as long as /nix/store.
fn step_folder() -> Result<PathBuf> {
    let parent = Path::new(STORE_DIR).parent().unwrap_or(Path::new("/nix"));
    let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    for i in 0..256u32 {
        let d = Sha256::digest(format!("{now} {} {i}", std::process::id()));
        let p = parent.join(format!("b{:02x}{:02x}", d[0], d[1]));
        debug_assert_eq!(p.display().to_string().len(), STORE_LEN);
        match fs::create_dir(&p) {
            Ok(()) => {
                fs::set_permissions(&p, fs::Permissions::from_mode(0o755))?;
                return Ok(p);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("making {}", p.display())),
        }
    }
    bail!("no free folder for a build in {}", parent.display())
}

/// What a step's paths become: each output's /nix/store path its own folder's, and Linux's
/// /build (nix_env) the folder it's built in.
fn renames(outputs: &BTreeMap<String, String>, alias: &str, build_dir: &str) -> Vec<(String, String)> {
    let mut r: Vec<(String, String)> = outputs.values().map(|p| (p.clone(), format!("{alias}{}", &p[STORE_LEN..]))).collect();
    r.push(("/build".to_string(), build_dir.to_string()));
    r
}

/// A file's text with each output's path renamed (Linux's /build isn't in the files the
/// catalog's steps get, but for NIX_ATTRS_*'s values, which are the environment's).
fn renamed(text: &str, renames: &[(String, String)]) -> String {
    let mut t = text.to_string();
    for (from, to) in renames.iter().filter(|(f, _)| f != "/build") {
        t = t.replace(from.as_str(), to);
    }
    t
}

/// A value of the environment or the command: the outputs' paths renamed, and /build (whole,
/// or at its start: /build/.attrs.json) the step's own folder.
fn renamed_env(v: &str, renames: &[(String, String)]) -> String {
    let mut t = renamed(v, renames);
    if let Some((_, dir)) = renames.iter().find(|(f, _)| f == "/build") {
        if t == "/build" {
            t = dir.clone();
        } else if let Some(rest) = t.strip_prefix("/build/") {
            t = format!("{dir}/{rest}");
        }
    }
    t
}

/// The output's paths back: `alias` (the step's folder) to /nix/store, in every file and
/// link; a Mach-O file that changed is signed again, ad hoc.
fn put_back(path: &Path, alias: &str) -> Result<()> {
    let from = format!("{alias}/");
    let to = format!("{STORE_DIR}/");
    debug_assert_eq!(from.len(), to.len());
    walk(path, &mut |p, meta| {
        // A file of the step's with another name elsewhere (a hard link nobody made to a file of
        // root's) would be changed with it: canonicalize's modes, root's ownership.
        ensure!(meta.is_dir() || std::os::unix::fs::MetadataExt::nlink(meta) == 1, "{} has another name outside the build, which a package can't hold", p.display());
        if meta.file_type().is_symlink() {
            let target = fs::read_link(p)?;
            let t = target.as_os_str().as_encoded_bytes();
            if let Some(new) = replaced(t, from.as_bytes(), to.as_bytes()) {
                fs::remove_file(p)?;
                std::os::unix::fs::symlink(unsafe { std::ffi::OsStr::from_encoded_bytes_unchecked(&new) }, p)?;
            }
        } else if meta.is_file() {
            let data = fs::read(p)?;
            if let Some(new) = replaced(&data, from.as_bytes(), to.as_bytes()) {
                let mode = meta.permissions().mode();
                fs::set_permissions(p, fs::Permissions::from_mode(mode | 0o200))?;
                fs::write(p, &new)?;
                fs::set_permissions(p, fs::Permissions::from_mode(mode))?;
                if is_mach_o(&new) {
                    sign_again(p)?;
                }
            }
        }
        Ok(())
    })
}

/// `data` with every `from` made `to` (the same length), or None when it has none.
fn replaced(data: &[u8], from: &[u8], to: &[u8]) -> Option<Vec<u8>> {
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    while i + from.len() <= data.len() {
        if &data[i..i + from.len()] == from {
            let o = out.get_or_insert_with(|| data.to_vec());
            o[i..i + from.len()].copy_from_slice(to);
            i += from.len();
        } else {
            i += 1;
        }
    }
    out
}

/// A Mach-O program or library: one architecture's, or a universal one (whose header
/// a Java class file shares: theirs has a version where a universal one counts its parts).
fn is_mach_o(data: &[u8]) -> bool {
    let Some(head) = data.get(..8) else { return false };
    let magic = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    match magic {
        0xfeedface | 0xfeedfacf | 0xcefaedfe | 0xcffaedfe => true,
        0xcafebabe => u32::from_be_bytes([head[4], head[5], head[6], head[7]]) < 32,
        _ => false,
    }
}

/// An Apple silicon Mac runs only signed code: a program whose bytes changed is signed again,
/// ad hoc, as nixpkgs signs its own.
fn sign_again(p: &Path) -> Result<()> {
    let out = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(p).output().context("running codesign")?;
    ensure!(out.status.success(), "couldn't sign {} again: {}", p.display(), String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

fn chown_tree(path: &Path, uid: u32, gid: u32) -> Result<()> {
    walk(path, &mut |p, _| {
        std::os::unix::fs::lchown(p, Some(uid), Some(gid)).with_context(|| format!("giving {} to {uid}", p.display()))
    })
}

/// sandbox-exec's profile for a step: writes only to its folder; nothing read in anyone's
/// home or on other disks; the network only for a download (checked against its hash
/// after); no app opened, no launchd job, no sudo. The rest of macOS as it is: a step
/// uses its programs (/usr/bin/xcrun, the SDK) as Nix's own builds on a Mac do.
/// What a step may do. It writes only to its folder, and to the one file name Lua's own
/// temporary files have (os.tmpname: /tmp/lua_XXXXXX, built into Lua; LuaRocks reads every
/// command's output through one).
fn profile(top: &[&Path], network: bool) -> String {
    let q = |p: &Path| format!("(subpath \"{}\")", p.display().to_string().replace('\\', "\\\\").replace('"', "\\\""));
    let top = top.iter().map(|p| q(p)).collect::<Vec<_>>().join(" ");
    format!(
        "(version 1)
(allow default)
{net}
(deny file-write*)
(allow file-write* {top} (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\"))
(allow file-write* (regex #\"^(/private)?/tmp/lua_[A-Za-z0-9]+$\"))
(deny file-read* (subpath \"/Users\") (subpath \"/Volumes\") (subpath \"/private/var/root\"))
(allow file-read* {top})
(allow file-read-metadata)
(deny process-exec (literal \"/usr/bin/sudo\") (literal \"/bin/launchctl\") (literal \"/usr/bin/open\") (literal \"/usr/bin/osascript\"))
(deny mach-lookup (global-name \"com.apple.coreservices.launchservicesd\") (global-name \"com.apple.coreservices.appleevents\"))
(deny appleevent-send)
",
        net = if network { "" } else { "(deny network*)" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steps_paths_keep_their_length() {
        let outputs: BTreeMap<String, String> = [("out".to_string(), format!("{STORE_DIR}/0123456789abcdfghijklmnpqrsvwxyz-agy-1.2"))].into();
        let r = renames(&outputs, "/nix/b1f3e", "/nix/b1f3e/build");
        assert_eq!(r[0].1, "/nix/b1f3e/0123456789abcdfghijklmnpqrsvwxyz-agy-1.2");
        assert_eq!(r[0].0.len(), r[0].1.len());
        // The environment: an output's path anywhere in a value, /build whole or at its start.
        assert_eq!(renamed_env(&format!("{STORE_DIR}/0123456789abcdfghijklmnpqrsvwxyz-agy-1.2/bin"), &r), "/nix/b1f3e/0123456789abcdfghijklmnpqrsvwxyz-agy-1.2/bin");
        assert_eq!(renamed_env("/build", &r), "/nix/b1f3e/build");
        assert_eq!(renamed_env("/build/.attrs.json", &r), "/nix/b1f3e/build/.attrs.json");
        assert_eq!(renamed_env("/builder.sh", &r), "/builder.sh");
        assert_eq!(renamed_env("x /build", &r), "x /build");
        // .attrs.json: the outputs' paths, never /build.
        let attrs = format!("{{\"outputs\":{{\"out\":\"{STORE_DIR}/0123456789abcdfghijklmnpqrsvwxyz-agy-1.2\"}},\"d\":\"/build\"}}");
        assert_eq!(renamed(&attrs, &r), "{\"outputs\":{\"out\":\"/nix/b1f3e/0123456789abcdfghijklmnpqrsvwxyz-agy-1.2\"},\"d\":\"/build\"}");
    }

    #[test]
    fn what_was_made_gets_its_paths_back() {
        assert_eq!(replaced(b"a /nix/b1f3e/x and /nix/b1f3e/y", b"/nix/b1f3e/", b"/nix/store/").unwrap(), b"a /nix/store/x and /nix/store/y");
        assert!(replaced(b"nothing here", b"/nix/b1f3e/", b"/nix/store/").is_none());
        let dir = std::env::temp_dir().join(format!("nami-mac-build-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin/x"), "#!/nix/b1f3e/abc-bash/bin/bash\n").unwrap();
        std::os::unix::fs::symlink("/nix/b1f3e/abc-lib/lib/libz.dylib", dir.join("bin/l")).unwrap();
        fs::write(dir.join("bin/y"), "untouched").unwrap();
        put_back(&dir, "/nix/b1f3e").unwrap();
        assert_eq!(fs::read_to_string(dir.join("bin/x")).unwrap(), "#!/nix/store/abc-bash/bin/bash\n");
        assert_eq!(fs::read_link(dir.join("bin/l")).unwrap(), Path::new("/nix/store/abc-lib/lib/libz.dylib"));
        assert_eq!(fs::read_to_string(dir.join("bin/y")).unwrap(), "untouched");
        // A hard link to a file outside it: refused, never changed.
        fs::hard_link(dir.join("bin/y"), dir.join("bin/z")).unwrap();
        assert!(put_back(&dir, "/nix/b1f3e").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mach_o_is_told_from_a_java_class() {
        assert!(is_mach_o(&[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]));
        assert!(is_mach_o(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2]));
        assert!(!is_mach_o(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 61]));
        assert!(!is_mach_o(b"#!/bin/sh\n"));
        assert!(!is_mach_o(b"abc"));
    }

    #[test]
    fn the_steps_sandbox() {
        let p = profile(&[Path::new("/nix/b1f3e"), Path::new("/System/Volumes/Data/nami/nix/b1f3e")], false);
        assert!(p.contains("(deny network*)") && p.contains("(deny file-write*)\n(allow file-write* (subpath \"/nix/b1f3e\") (subpath \"/System/Volumes/Data/nami/nix/b1f3e\")"));
        assert!(p.contains("(deny file-read* (subpath \"/Users\")") && p.contains("/usr/bin/sudo"));
        // Lua's temporary files, nothing else of /tmp.
        assert!(p.contains("(allow file-write* (regex #\"^(/private)?/tmp/lua_[A-Za-z0-9]+$\"))"));
        // A download has the network.
        assert!(!profile(&[Path::new("/x")], true).contains("network"));
    }
}
