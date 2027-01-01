//! `nami daemon`: lets users without root change the shared store, safely.
//! It offers only operations that can't plant something under a path another
//! user trusts: downloads only from caches root trusts, with signatures
//! checked; added files and build outputs get paths computed here from their
//! content (see `build::Job`). `run` lets admins, checked by the socket's
//! peer credentials, run a nami command that changes the system as root;
//! what changes system.nami or a password asks polkit first.
//!
//! Protocol: one JSON request line per connection; `{"log"}` lines while it
//! works, then one `{"ok"}` or `{"error"}`. Store requests are served one at
//! a time; one that has to wait is told what for (`Turns`).

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::build::{Builder, Job};
use crate::index::Index;
use crate::nar::HashingWriter;
use crate::profile::Profiles;
use crate::store::{base_name, valid_store_name, Store, STORE_DIR};

const MAX_NAR: u64 = 16 << 30;

/// Connections served at once, from one account and from all: past that, a
/// client that never finishes (or thousands of them) can't take every thread.
const MAX_PER_USER: usize = 16;
const MAX_CONNECTIONS: usize = 128;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Request {
    Realise { paths: Vec<String> },
    /// The store paths listed are what the archive may refer to.
    AddNar {
        name: String,
        size: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        references: Vec<String>,
    },
    Build {
        job: Job,
        /// Built again, and compared with what's there. (Left out when it isn't asked: a daemon from
        /// before it, still running, takes only the job.)
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        check: bool,
    },
    /// A cask's apps for root's casks folder (casks.rs, add_folder).
    AddCask { name: String, size: u64 },
    Replace { roots: Vec<String>, swaps: std::collections::BTreeMap<String, String> },
    EnsureGraphics,
    RefreshIndex,
    /// Users name a catalog package, never a derivation, so they can't make
    /// root build anything else.
    BuildCatalog { attr: String },
    /// The plain files (patches, scripts) a catalog package's build definition uses that no
    /// cache has, for a build that `extends` it: named by the package, as above.
    CatalogSources { attr: String },
    /// A package of a repository's flake, by its address, commit and name: the daemon downloads and
    /// reads the flake itself (as an account of its own), so nobody can name a path that isn't
    /// that build's.
    BuildFlake {
        repo: String,
        rev: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// For an admin; `stdin` carries `--password-stdin`'s passwords.
    Run {
        args: Vec<String>,
        cwd: String,
        #[serde(default)]
        stdin: Option<String>,
    },
}

pub const ADMIN_COMMANDS: &[&str] = &["install", "remove", "apply", "layers", "upgrade", "undo", "rollback", "gc", "self-update", "os-update", "system-init", "system-use", "update", "config", "new", "start-once", "package", "recipe", "deploy-server", "agents"];

pub fn serve(root: &Path) -> Result<()> {
    let store = Store::open_direct(root, false)?;
    crate::mac_shells::mend_here(root);
    crate::mac_certs::make_here(root);
    // In /run/nami (layout.rs), and at its old place in nami's folder a link to it, for
    // older programs (an older namiOS generation's).
    let socket = crate::layout::daemon_socket_at(root);
    let run = crate::layout::run_dir(root);
    if !run.is_dir() {
        fs::create_dir_all(&run).with_context(|| format!("making {}", run.display()))?;
        fs::set_permissions(&run, fs::Permissions::from_mode(0o755))?;
    }
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).with_context(|| format!("listening on {}", socket.display()))?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o666))?;
    if let Err(e) = crate::layout::link_old_socket(root) {
        eprintln!("nami daemon: no link to {} at its old place: {e}", socket.display());
    }
    eprintln!("nami daemon: listening on {}", socket.display());
    // A deploy this server didn't finish before it restarted goes back.
    let ours = root.to_path_buf();
    std::thread::spawn(move || crate::deploy::server::recover(&ours));
    // A thread per connection: a client that never asks holds up nobody, nor
    // does an admin's command, which locks the store itself.
    let turns = Turns::default();
    let slots = Slots::default();
    std::thread::scope(|s| {
        for conn in listener.incoming() {
            match conn {
                Ok(mut conn) => {
                    let Some(slot) = slots.take(peer_uid(&conn).unwrap_or(u32::MAX)) else {
                        let _ = writeln!(conn, "{}", json!({ "error": "nami's daemon is busy with too many requests at once; try again in a moment" }));
                        continue;
                    };
                    let (store, turns) = (&store, &turns);
                    s.spawn(move || {
                        let _slot = slot;
                        if let Err(e) = handle(store, turns, conn) {
                            eprintln!("nami daemon: {e:#}");
                        }
                    });
                }
                Err(e) => eprintln!("nami daemon: accept: {e}"),
            }
        }
    });
    Ok(())
}

/// How many connections each account has open.
#[derive(Default)]
struct Slots(Mutex<std::collections::HashMap<u32, usize>>);

struct Slot<'a>(&'a Slots, u32);

impl Slots {
    fn take(&self, uid: u32) -> Option<Slot<'_>> {
        let mut open = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if open.values().sum::<usize>() >= MAX_CONNECTIONS || open.get(&uid).copied().unwrap_or(0) >= MAX_PER_USER {
            return None;
        }
        *open.entry(uid).or_insert(0) += 1;
        Some(Slot(self, uid))
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut open = self.0 .0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = open.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.1);
            }
        }
    }
}

/// The store's requests go one at a time: they all hold the store lock
/// anyway, and log.rs' sink is one for the daemon, so output reaches the
/// right asker. Whoever waits is told what for.
#[derive(Default)]
struct Turns {
    turn: Mutex<()>,
    now: Mutex<String>,
}

impl Turns {
    fn take(&self, writer: &Arc<Mutex<UnixStream>>, what: String) -> std::sync::MutexGuard<'_, ()> {
        let turn = match self.turn.try_lock() {
            Ok(t) => t,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                let now = self.now.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let _ = writeln!(writer.lock().unwrap(), "{}", json!({ "log": waiting_line(&now) }));
                self.turn.lock().unwrap_or_else(|e| e.into_inner())
            }
        };
        *self.now.lock().unwrap_or_else(|e| e.into_inner()) = what;
        turn
    }
}

fn waiting_line(now: &str) -> String {
    format!("waiting for another nami to finish ({now}); this goes on once it's done")
}

fn doing(request: &Request) -> String {
    match request {
        Request::Realise { paths } => match paths.as_slice() {
            [one] => format!("downloading {}", base_name(one).get(33..).unwrap_or(one)),
            many => format!("downloading {} packages", many.len()),
        },
        Request::AddNar { name, .. } => format!("adding {name} to the store"),
        Request::AddCask { name, .. } => format!("keeping {} from Homebrew's casks", name.trim_start_matches("cask-")),
        Request::Build { job, check } => format!("{} {}", if *check { "checking" } else { "building" }, job.name),
        Request::BuildCatalog { attr } => format!("building {attr}"),
        Request::BuildFlake { repo, .. } => format!("building github:{repo}'s flake"),
        Request::CatalogSources { attr } => format!("adding what {attr} is built from"),
        Request::Replace { .. } => "putting a library in what uses it".into(),
        Request::RefreshIndex => "updating the catalog".into(),
        Request::EnsureGraphics => "setting up the graphics drivers".into(),
        Request::Run { args, .. } => format!("nami {}", args.first().map(String::as_str).unwrap_or_default()),
    }
}

fn handle(store: &Store, turns: &Turns, conn: UnixStream) -> Result<()> {
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut line = String::new();
    // The request comes at once; a client that sends none gives its place up.
    conn.set_read_timeout(Some(std::time::Duration::from_secs(60)))?;
    (&mut reader).take(1 << 24).read_line(&mut line)?;
    conn.set_read_timeout(None)?;
    let writer = Arc::new(Mutex::new(conn));
    let request: Request = match serde_json::from_str(&line) {
        Ok(r) => r,
        Err(e) => return reply(&writer, Err(anyhow::anyhow!("bad request: {e}"))),
    };

    if let Request::Run { args, cwd, stdin } = request {
        // The command locks the store itself, so it takes no turn.
        return run_for_admin(&conn_of(&writer), &writer, args, cwd, stdin);
    }

    let _turn = turns.take(&writer, doing(&request));
    // Who gave up while waiting (Ctrl-C) isn't served: nobody would see it.
    if gone(&conn_of(&writer)) {
        return Ok(());
    }
    let w = writer.clone();
    let guard = crate::log::redirect(Box::new(move |l: &str| {
        let _ = writeln!(w.lock().unwrap(), "{}", json!({ "log": l }));
    }));
    let result = (|| -> Result<Value> {
        let _lock = store.lock()?;
        store.reload_caches()?;
        match request {
            Request::Realise { paths } => {
                for p in &paths {
                    ensure!(p.starts_with(&format!("{STORE_DIR}/")) && valid_store_name(&base_name(p)[33.min(base_name(p).len())..]), "bad store path {p:?}");
                }
                store.realise(&paths)?;
                Ok(Value::Null)
            }
            Request::AddNar { name, size, references } => {
                ensure!(size <= MAX_NAR, "archive too large");
                let tmp = store.staging_dir()?.join(format!(".nami-daemon-add-{}.nar", std::process::id()));
                let mut w = HashingWriter::new(File::create(&tmp)?);
                let copied = std::io::copy(&mut (&mut reader).take(size), &mut w)?;
                let nar_hash = w.finish();
                let result = if copied == size {
                    store.add_nar_file(&tmp, &nar_hash, &name, &references)
                } else {
                    Err(anyhow::anyhow!("archive truncated"))
                };
                fs::remove_file(&tmp)?;
                Ok(Value::String(result?))
            }
            Request::AddCask { name, size } => {
                ensure!(size <= MAX_NAR, "archive too large");
                // On the Mac's own volume, not /nix.
                let dir = crate::casks::dir(store.root());
                fs::create_dir_all(&dir)?;
                let tmp = dir.join(format!(".nami-daemon-cask-{}.nar", std::process::id()));
                let mut w = HashingWriter::new(File::create(&tmp)?);
                let copied = std::io::copy(&mut (&mut reader).take(size), &mut w)?;
                let nar_hash = w.finish();
                let result = if copied == size { crate::casks::add_folder(store.root(), &tmp, &nar_hash, &name) } else { Err(anyhow::anyhow!("archive truncated")) };
                fs::remove_file(&tmp)?;
                Ok(Value::String(result?.display().to_string()))
            }
            Request::Build { job, check } => {
                job.check_inputs()?;
                let index = Index::load(store)?;
                let mut builder = Builder::new(store, &index);
                builder.check = check;
                let built = builder.run(job)?;
                Ok(serde_json::to_value(built.outputs)?)
            }
            Request::RefreshIndex => Ok(Value::from(Index::refresh(store)?)),
            Request::BuildCatalog { attr } => {
                let index = Index::load(store)?;
                Builder::new(store, &index).build_catalog(&attr)?;
                Ok(Value::Null)
            }
            Request::BuildFlake { repo, rev, name } => {
                flake_args_ok(&repo, &rev, name.as_deref())?;
                let index = Index::load(store)?;
                let (dir, sha, label) = crate::project::fetch_github(store, &format!("{repo}@{rev}"))?;
                ensure!(dir.join("flake.nix").is_file(), "github:{label} has no flake.nix");
                Ok(serde_json::to_value(crate::flake::build(&Builder::new(store, &index), name.as_deref(), &label, &sha)?)?)
            }
            Request::CatalogSources { attr } => {
                let index = Index::load(store)?;
                Builder::new(store, &index).add_definition_sources(&attr)?;
                Ok(Value::Null)
            }
            Request::Replace { roots, swaps } => {
                for p in roots.iter().chain(swaps.keys()).chain(swaps.values()) {
                    ensure!(p.starts_with(&format!("{STORE_DIR}/")) && base_name(p).len() > 33 && valid_store_name(&base_name(p)[33..]), "bad store path {p:?}");
                }
                Ok(serde_json::to_value(crate::replace::rewrite(store, &roots, &swaps)?)?)
            }
            Request::EnsureGraphics => {
                let index = Index::load(store)?;
                Profiles::system(store).enable_graphics(&index)?;
                Ok(Value::Null)
            }
            Request::Run { .. } => unreachable!(),
        }
    })();
    drop(guard);
    reply(&writer, result)
}

fn conn_of(writer: &Arc<Mutex<UnixStream>>) -> UnixStream {
    writer.lock().unwrap().try_clone().expect("socket")
}

fn peer_uid(conn: &UnixStream) -> Result<u32> {
    peer(conn).map(|(_, uid)| uid)
}

#[cfg(target_os = "linux")]
fn peer(conn: &UnixStream) -> Result<(u32, u32)> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`.
    let rc = unsafe { libc::getsockopt(conn.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len) };
    ensure!(rc == 0, "can't tell who is asking: {}", std::io::Error::last_os_error());
    Ok((cred.pid as u32, cred.uid))
}

/// macOS: the uid from getpeereid, the pid from LOCAL_PEERPID.
#[cfg(not(target_os = "linux"))]
fn peer(conn: &UnixStream) -> Result<(u32, u32)> {
    use std::os::fd::AsRawFd;
    let (mut uid, mut gid) = (u32::MAX, u32::MAX);
    // SAFETY: getpeereid writes the two ids.
    let rc = unsafe { libc::getpeereid(conn.as_raw_fd(), &mut uid, &mut gid) };
    ensure!(rc == 0 && uid != u32::MAX, "can't tell who is asking: {}", std::io::Error::last_os_error());
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `pid` (SOL_LOCAL = 0, LOCAL_PEERPID = 2).
    let _ = unsafe { libc::getsockopt(conn.as_raw_fd(), 0, 2, &mut pid as *mut _ as *mut libc::c_void, &mut len) };
    Ok((pid.max(0) as u32, uid))
}

/// An admin may only `nami config` system.nami, nothing else.
fn config_args_ok(args: &[String]) -> Result<()> {
    ensure!(args.get(1).is_some_and(|a| ["set", "unset", "add", "remove", "json", "write", "unlock", "get"].contains(&a.as_str())), "nami config changes system.nami this way, nothing else");
    let files: Vec<usize> = args.iter().enumerate().filter(|(_, a)| a.starts_with("--file")).map(|(i, _)| i).collect();
    ensure!(files.len() == 1 && args[files[0]] == "--file" && files[0] + 2 == args.len(), "nami config changes system.nami this way, nothing else");
    let canon = |p: &Path| fs::canonicalize(p).ok();
    let system = crate::config::system_file();
    ensure!(canon(Path::new(&args[files[0] + 1])).is_some_and(|f| Some(f) == canon(&system)), "only {} is changed this way", system.display());
    Ok(())
}

/// As root, `nami new` may only copy one of nami's packages into the
/// computer's folder, for a Settings add-on.
/// `owner/repo[/dir]`, a whole commit, and a package's name: what goes into the address Nix is
/// given, so nothing in it can say anything else.
fn flake_args_ok(repo: &str, rev: &str, name: Option<&str>) -> Result<()> {
    let plain = |s: &str| !s.is_empty() && !s.starts_with(['.', '-']) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b));
    ensure!(repo.split('/').count() >= 2 && repo.split('/').all(plain), "bad repository {repo:?}");
    ensure!(rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()), "bad commit {rev:?}");
    ensure!(name.is_none_or(plain), "bad package name {:?}", name.unwrap_or_default());
    Ok(())
}

fn new_args_ok(args: &[String]) -> Result<()> {
    const NO: &str = "nami new copies one of nami's packages into the computer's folder this way, nothing else";
    ensure!(args.len() == 4 && args[2] == "--from", "{NO}");
    let name = &args[3];
    ensure!(name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && crate::new::is_package(name), "{NO}");
    let canon = |p: &Path| fs::canonicalize(p).ok();
    let system = crate::config::system_file();
    ensure!(canon(Path::new(&args[1])).is_some_and(|d| system.parent().and_then(canon) == Some(d)), "{NO}");
    Ok(())
}

/// As root, `nami recipe` may only copy a recipe into the computer's packages/ folder and list
/// it in system.nami: `recipe fork <github:...packages/name or catalog name> --system [--json]`.
fn recipe_args_ok(args: &[String]) -> Result<()> {
    const NO: &str = "nami package copies a package into the computer's packages folder this way, nothing else";
    let rest: Vec<&str> = args[1..].iter().map(String::as_str).filter(|a| *a != "--json").collect();
    ensure!(rest.len() == 3 && rest[0] == "fork" && rest[2] == "--system", "{NO}");
    let what = rest[1];
    let catalog_name = what.starts_with(|c: char| c.is_ascii_alphanumeric()) && what.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    ensure!(crate::community::is_recipe_address(what) || catalog_name, "{NO}");
    Ok(())
}

/// The command as root nami gets it, with every file it names settled once,
/// here: resolved from the asker's folder (`cwd`), never the daemon's, and
/// handed on as the path that was checked. The computer's own file goes on as
/// `config::system_file()` itself, so nothing put in its place after the
/// check is what runs; `system-use` of a copy of it applies the computer's
/// file. `asks_password` decides on what this returns.
pub fn pinned(args: &[String], cwd: &Path) -> Result<Vec<String>> {
    pinned_in(args, cwd, &crate::config::system_file())
}

fn pinned_in(args: &[String], cwd: &Path, system: &Path) -> Result<Vec<String>> {
    let Some(first) = args.first().map(String::as_str) else { return Ok(Vec::new()) };
    match first {
        "apply" | "layers" => {
            let canon = |p: &Path| fs::canonicalize(p).ok();
            let (ours, folder) = (canon(system), system.parent().and_then(canon));
            let mut out = vec![first.to_string()];
            let mut words = args[1..].iter();
            while let Some(a) = words.next() {
                ensure!(!a.starts_with('-') || (a.starts_with("--") && a != "--"), "nami {first} doesn't take {a:?} this way: name the file itself");
                // A plan's hash is the flag's, not a file named.
                if a == "--plan-hash" {
                    out.push(format!("--plan-hash={}", words.next().map(String::as_str).unwrap_or_default()));
                    continue;
                }
                if a.starts_with("--") {
                    out.push(a.clone());
                    continue;
                }
                let found = canon(&Path::new(cwd).join(a));
                out.push(match found {
                    Some(f) if Some(&f) == ours.as_ref() || (first == "layers" && Some(&f) == folder.as_ref()) => system.display().to_string(),
                    Some(f) => f.to_str().map(String::from).unwrap_or_else(|| a.clone()),
                    // Not a file (a repo's address): it asks, as it is.
                    None => a.clone(),
                });
            }
            Ok(out)
        }
        "system-use" if same_as(args, system) => {
            let mut out = vec!["apply".to_string(), system.display().to_string()];
            out.extend(args.iter().filter(|a| ["--locked", "--upgrade", "--dry-run"].contains(&a.as_str())).cloned());
            Ok(out)
        }
        _ => Ok(args.to_vec()),
    }
}

/// What a command changes for everyone, in words for the password box; None
/// if it needs no password. Applying the computer's file as it is, updating
/// from where it already does and cleaning up need none: the file is as an
/// admin wanted it. Decided on `pinned`'s args.
pub fn asks_password(args: &[String]) -> Option<String> {
    let first = args.first()?.as_str();
    // (What was said yes to, `aur:x#approved=<commit>`, said by its name.)
    let named: Vec<&str> = args[1..].iter().map(String::as_str).filter(|a| !a.starts_with('-')).map(|a| a.split_once("#approved=").map_or(a, |(n, _)| n)).collect();
    let list = |v: &[&str]| match v {
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => "apps".to_string(),
    };
    match first {
        // Settings says what's changing: `nami config unlock <about>`.
        "config" if args.get(1).is_some_and(|a| a == "unlock") && args.get(2).is_some_and(|a| a != "--file" && !a.trim().is_empty()) => Some(args[2].trim().chars().take(200).collect()),
        // Never asked for on its own; see `unlocked`.
        "config" if args.get(1).is_some_and(|a| a == "get") => Some("Settings is showing this computer's settings.".into()),
        "config" => Some("A setting for everyone on this computer is changing.".into()),
        "install" => Some(format!("{} {} being installed on the system, for everyone on this computer.", list(&named), if named.len() == 1 { "is" } else { "are" })),
        "new" => Some(format!("{} is being set up on the system, for everyone on this computer.", args.last().map(String::as_str).unwrap_or("An app"))),
        "package" | "recipe" => Some(format!(
            "A copy of {} is being made on the system, for everyone on this computer.",
            args.get(2).map(|a| crate::community::folder_name(a).unwrap_or_else(|| a.clone())).unwrap_or_default()
        )),
        "agents" => Some(if args.last().is_some_and(|a| a == "off") { "Agents are asked for a password again before they change this computer." } else { "Agents will be able to change everything on this computer without a password." }.into()),
        "remove" => Some(format!("{} {} being removed from the system, for everyone on this computer.", list(&named), if named.len() == 1 { "is" } else { "are" })),
        // (Each step of one: a server that asks for a password can't be deployed to without root.)
        "deploy-server" => Some("This server's settings are changing, for everyone on it (nami deploy).".into()),
        "undo" | "rollback" => Some("This computer is going back to an earlier change, for everyone on it.".into()),
        "start-once" => Some("This computer is starting an earlier version, once, for everyone on it.".into()),
        // (An admin's first login applies the computer's own file before
        // there's a desktop to ask in: `pinned` makes that an `apply` of it.)
        "system-use" | "system-init" => Some("This computer's settings are changing, for everyone on it.".into()),
        "apply" if args.iter().any(|a| a == "--password-stdin") => Some("Someone's password on this computer is changing.".into()),
        "apply" if named.iter().any(|f| Path::new(f) != crate::config::system_file()) => Some("This computer's settings are changing, for everyone on it.".into()),
        // Root reads the file and writes its nami.lock beside it: only the computer's goes without.
        "layers" if named.len() != 1 || Path::new(named[0]) != crate::config::system_file() => Some("This computer's settings are changing, for everyone on it.".into()),
        // Where the catalog comes from and the keys it's checked with are the computer's trust.
        "update" if !args[1..].iter().all(|a| a == "--refresh" || a == "--json") => Some("Where this computer gets its apps is changing, for everyone on it.".into()),
        _ => None,
    }
}

/// What asks for the password whatever the rules for agents skip: a person's password, where the
/// catalog comes from and its keys, and those rules themselves.
fn always_asks(args: &[String]) -> bool {
    args.iter().any(|a| a == "--password-stdin") || matches!(args.first().map(String::as_str), Some("update" | "agents"))
}

/// For someone who isn't an admin: polkit asks for an admin's name and
/// password, for every command; Settings' Unlock is polkit keeping it a few
/// minutes. A read (`config get`) never asks, and works only while one is kept.
pub fn unlocked(args: &[String]) -> (String, bool) {
    if args.first().is_some_and(|a| a == "config") && args.get(1).is_some_and(|a| a == "get") {
        return (asks_password(args).unwrap_or_default(), false);
    }
    let about = match args.first().map(String::as_str) {
        Some("os-update" | "self-update" | "upgrade") => "Updates are being installed on the system, for everyone on this computer.".to_string(),
        _ => asks_password(args).unwrap_or_else(|| "This computer's settings are changing, for everyone on it.".into()),
    };
    (about, true)
}

fn same_as(args: &[String], system: &Path) -> bool {
    let Some(from) = args.iter().position(|a| a == "--from").and_then(|i| args.get(i + 1)).map(Path::new).filter(|p| p.is_absolute()) else { return false };
    let file = if from.is_dir() { crate::oldnames::find_in(from, crate::config::SYSTEM_FILE) } else { from.to_path_buf() };
    match (fs::read(&file), fs::read(system)) {
        (Ok(theirs), Ok(ours)) => theirs == ours,
        _ => false,
    }
}

/// Who polkit is asked about: the program that started nami (Settings, a
/// shell), as sudo goes by the terminal. One password then does for a whole
/// change, which may run several namis writing system.nami.
pub fn asker(pid: u32, uid: u32) -> u32 {
    use std::os::unix::fs::MetadataExt;
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let parent = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)).and_then(|p| p.parse::<u32>().ok());
    match parent {
        Some(p) if p > 1 && fs::metadata(format!("/proc/{p}")).is_ok_and(|m| m.uid() == uid) => p,
        _ => pid,
    }
}

/// The variables that say which agent asked, from the asking program's environment.
fn agent_env(pid: u32) -> Vec<(String, String)> {
    let environ = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    environ
        .split(|b| *b == 0)
        .filter_map(|kv| std::str::from_utf8(kv).ok()?.split_once('='))
        .filter(|(k, v)| crate::agents::PASSED_ON.contains(k) && v.len() <= 400)
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// With NAMI_NONINTERACTIVE set, nothing may wait on a password box.
fn noninteractive_peer(pid: u32) -> bool {
    let environ = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    environ.split(|b| *b == 0).filter_map(|kv| std::str::from_utf8(kv).ok()).filter_map(|kv| kv.strip_prefix("NAMI_NONINTERACTIVE=")).any(|v| !matches!(v.trim().to_lowercase().as_str(), "" | "0" | "false" | "no"))
}

fn gone(conn: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    #[cfg(target_os = "linux")]
    let (events, hup) = (libc::POLLRDHUP, libc::POLLRDHUP | libc::POLLHUP | libc::POLLERR);
    // No POLLRDHUP on macOS: readable with nothing to read is the other end gone.
    #[cfg(not(target_os = "linux"))]
    let (events, hup) = (libc::POLLIN, libc::POLLHUP | libc::POLLERR);
    let mut p = libc::pollfd { fd: conn.as_raw_fd(), events, revents: 0 };
    // SAFETY: one pollfd, not waited on.
    let n = unsafe { libc::poll(&mut p, 1, 0) };
    if n > 0 && p.revents & hup != 0 {
        return true;
    }
    #[cfg(not(target_os = "linux"))]
    if n > 0 && p.revents & libc::POLLIN != 0 {
        let mut b = 0u8;
        // SAFETY: peeks at one byte at most, not waited on.
        return unsafe { libc::recv(conn.as_raw_fd(), &mut b as *mut u8 as *mut libc::c_void, 1, libc::MSG_PEEK | libc::MSG_DONTWAIT) } == 0;
    }
    false
}

/// namiOS's policy (examples/packages/polkit), else polkit's own for running
/// something as root, which also asks for an admin's password.
pub const POLKIT_ACTION: &str = "org.namios.change-computer";
/// A computer whose policy is still tray's has only this one.
const OLD_POLKIT_ACTION: &str = "org.trayos.change-computer";
const POLKIT_ACTIONS: &[&str] = &["/run/current-system/sw/share/polkit-1/actions", "/usr/share/polkit-1/actions", "/etc/polkit-1/actions"];

pub fn polkit_tool(name: &str) -> Option<std::path::PathBuf> {
    system_program(name)
}

/// The computer's own program of that name, from its system folders, never
/// from a PATH someone else set.
pub fn system_program(name: &str) -> Option<std::path::PathBuf> {
    ["/run/current-system/sw/bin", "/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.is_file())
}

/// Ask polkit whether `pid` may: an admin's password, asked where they are.
/// Not `interactive`: only what polkit keeps of one given a moment ago.
/// Without polkit (a container, a server) admins are trusted as before, and
/// non-admins never are.
fn allowed(conn: &UnixStream, pid: u32, uid: u32, about: &str, admin: bool, interactive: bool) -> Result<()> {
    if uid == 0 {
        return Ok(());
    }
    const NO_POLKIT: &str = "This requires an administrator's name and password, and there's no polkit on this computer to ask for them.";
    let Some(pkcheck) = polkit_tool("pkcheck") else {
        ensure!(admin, "{NO_POLKIT}");
        return Ok(());
    };
    let has = |a: &str| POLKIT_ACTIONS.iter().any(|d| Path::new(d).join(format!("{a}.policy")).is_file());
    let action = [POLKIT_ACTION, OLD_POLKIT_ACTION].into_iter().find(|a| has(a)).unwrap_or("org.freedesktop.policykit.exec");
    // polkit tells the process from another that took its number by its start time.
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let start = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(19)).unwrap_or("0");
    let mut child = std::process::Command::new(pkcheck)
        .args(["--action-id", action, "--process", &format!("{pid},{start},{uid}")])
        .args(interactive.then_some("--allow-user-interaction"))
        // trayos.about too: tray-desktop's password box reads that one.
        .args(["--detail", "polkit.message", about, "--detail", "namios.about", about, "--detail", "trayos.about", about])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("asking polkit")?;
    // Nobody answering for 10 minutes is a no, as is the asker going away.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(600);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if std::time::Instant::now() > end || gone(conn) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    match status.and_then(|s| s.code()) {
        Some(0) => Ok(()),
        // polkit itself isn't running, even now pkcheck has asked D-Bus to
        // start it: nothing to ask with. (Told by its process, never by what
        // pkcheck says, which carries words the asker chose.)
        _ if !polkitd_in(Path::new("/proc")) => {
            ensure!(admin, "{NO_POLKIT}");
            Ok(())
        }
        _ if !admin && !interactive => bail!("That needs an administrator's name and password, given a moment ago."),
        _ if !admin => bail!("Not changed: that needs an administrator's name and password."),
        _ => bail!("Not changed: that needs an admin's password."),
    }
}

/// Whether polkit's daemon runs: a process called polkitd in `proc` (or a
/// wrapper's ".polkitd-wrapped", which the kernel cuts to 15 letters).
fn polkitd_in(proc: &Path) -> bool {
    fs::read_dir(proc)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .any(|e| fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim_end().trim_start_matches('.').starts_with("polkitd")))
}

fn run_for_admin(conn: &UnixStream, writer: &Arc<Mutex<UnixStream>>, args: Vec<String>, cwd: String, stdin: Option<String>) -> Result<()> {
    let send = |v: Value| {
        let _ = writeln!(writer.lock().unwrap(), "{v}");
    };
    let who = (|| -> Result<(String, Vec<String>)> {
        let uid = peer_uid(conn)?;
        let (name, gid) = crate::profile::user_by_uid(uid).ok_or_else(|| anyhow::anyhow!("no user with uid {uid}"))?;
        // namiOS's login screen sets up a computer from an image for anyone:
        // namiOS says who may (`nami first-person`).
        if let Some(allowed) = crate::nami_os::plugin().and_then(|os| os.daemon_allows(&args, uid, &name)) {
            allowed?;
            return Ok((name, args.clone()));
        }
        let admin = uid == 0 || crate::profile::is_admin_user(&name, gid);
        ensure!(args.first().is_some_and(|a| ADMIN_COMMANDS.contains(&a.as_str())), "only {} can run this way", ADMIN_COMMANDS.join(", "));
        // What's checked below is what runs.
        let args = pinned(&args, Path::new(&cwd))?;
        if args.first().is_some_and(|a| a == "config") {
            config_args_ok(&args)?;
        }
        if args.first().is_some_and(|a| a == "new") {
            new_args_ok(&args)?;
        }
        if args.first().is_some_and(|a| a == "agents") {
            ensure!(args.len() == 3 && args[1] == crate::agents::SKIP && matches!(args[2].as_str(), "on" | "off"), "nami agents changes {} this way, nothing else", crate::agents::SKIP);
        }
        if args.first().is_some_and(|a| a == "deploy-server") {
            crate::deploy::server::args_ok(&args)?;
        }
        if args.first().is_some_and(|a| a == "recipe" || a == "package") {
            recipe_args_ok(&args)?;
        }
        // Not an admin: polkit's auth_admin for every command; what it keeps
        // is the asking window's alone.
        let ask = if admin { asks_password(&args).map(|a| (a, true)) } else { Some(unlocked(&args)) };
        if let Some((about, interactive)) = ask {
            let (pid, uid) = peer(conn)?;
            if admin && !always_asks(&args) && crate::agents::skips_password(&agent_env(pid)) {
                eprintln!("nami daemon: no password asked: {} is on", crate::agents::SKIP);
                return Ok((name, args));
            }
            let interactive = interactive && !noninteractive_peer(pid);
            allowed(conn, asker(pid, uid), uid, &about, admin, interactive)?;
        }
        Ok((name, args))
    })();
    let (name, args) = match who {
        Ok(n) => n,
        Err(e) => {
            send(json!({ "error": format!("{e:#}") }));
            return Ok(());
        }
    };
    eprintln!("nami daemon: {name}: nami {}", args.join(" "));
    // Who asked, as the change records it: an agent's name, session and reason (crate::agents).
    let asked = peer(conn).map(|(pid, _)| agent_env(pid)).unwrap_or_default();
    let child = std::process::Command::new(own_program()?)
        .args(&args)
        .current_dir(&cwd)
        .env("NAMI_FOR", &name)
        .env_remove("NAMI_AGENT")
        .envs(asked)
        // Its output goes to the client plain; the client colours it.
        .env_remove("CLICOLOR_FORCE")
        .stdin(if stdin.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            send(json!({ "error": format!("starting nami: {e}") }));
            return Ok(());
        }
    };
    if let (Some(text), Some(input)) = (stdin, child.stdin.take()) {
        let _ = crate::pipe::Stdin::new(input).write_all(text.as_bytes());
    }
    let out = child.stdout.take().unwrap();
    let w = writer.clone();
    let t = std::thread::spawn(move || {
        for l in lossy_lines(out) {
            let _ = writeln!(w.lock().unwrap(), "{}", json!({ "out": l }));
        }
    });
    for l in lossy_lines(child.stderr.take().unwrap()) {
        send(json!({ "log": l }));
    }
    let _ = t.join();
    let code = child.wait().map(|s| s.code().unwrap_or(1)).unwrap_or(1);
    send(json!({ "exit": code }));
    Ok(())
}

fn reply(writer: &Arc<Mutex<UnixStream>>, result: Result<Value>) -> Result<()> {
    let msg = match result {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    };
    writeln!(writer.lock().unwrap(), "{msg}")?;
    Ok(())
}

pub mod client {
    use std::collections::BTreeMap;

    use super::*;

    fn request(socket: &Path, req: &Request, body: Option<&Path>) -> Result<Value> {
        let mut conn = UnixStream::connect(socket).with_context(|| format!("connecting to the nami daemon at {}", socket.display()))?;
        writeln!(conn, "{}", serde_json::to_string(req)?)?;
        if let Some(path) = body {
            std::io::copy(&mut File::open(path)?, &mut conn)?;
        }
        conn.flush()?;
        for line in BufReader::new(conn).lines() {
            let v: Value = serde_json::from_str(&line?)?;
            if let Some(l) = v.get("log").and_then(Value::as_str) {
                crate::say!("{l}");
            } else if let Some(e) = v.get("error") {
                bail!("{}", e.as_str().unwrap_or("daemon error"));
            } else if let Some(ok) = v.get("ok") {
                return Ok(ok.clone());
            }
        }
        bail!("the nami daemon closed the connection")
    }

    pub fn realise(socket: &Path, paths: &[String]) -> Result<()> {
        request(socket, &Request::Realise { paths: paths.to_vec() }, None).map(|_| ())
    }

    pub fn add_cask(socket: &Path, nar_file: &Path, name: &str) -> Result<String> {
        let size = fs::metadata(nar_file)?.len();
        let v = request(socket, &Request::AddCask { name: name.into(), size }, Some(nar_file))?;
        v.as_str().map(String::from).context("bad daemon reply")
    }

    pub fn add_nar(socket: &Path, nar_file: &Path, name: &str, references: &[String]) -> Result<String> {
        let size = fs::metadata(nar_file)?.len();
        let v = request(socket, &Request::AddNar { name: name.into(), size, references: references.to_vec() }, Some(nar_file))?;
        v.as_str().map(String::from).context("bad daemon reply")
    }

    /// `check`: built again, and compared with what's there.
    pub fn build(socket: &Path, job: &Job, check: bool) -> Result<BTreeMap<String, String>> {
        Ok(serde_json::from_value(request(socket, &Request::Build { job: job.clone(), check }, None)?)?)
    }

    pub fn replace(socket: &Path, roots: &[String], swaps: &BTreeMap<String, String>) -> Result<Vec<String>> {
        Ok(serde_json::from_value(request(socket, &Request::Replace { roots: roots.to_vec(), swaps: swaps.clone() }, None)?)?)
    }

    pub fn build_catalog(socket: &Path, attr: &str) -> Result<()> {
        request(socket, &Request::BuildCatalog { attr: attr.into() }, None).map(|_| ())
    }

    pub fn build_flake(socket: &Path, repo: &str, rev: &str, name: Option<&str>) -> Result<crate::flake::Built> {
        Ok(serde_json::from_value(request(socket, &Request::BuildFlake { repo: repo.into(), rev: rev.into(), name: name.map(String::from) }, None)?)?)
    }

    pub fn catalog_sources(socket: &Path, attr: &str) -> Result<()> {
        request(socket, &Request::CatalogSources { attr: attr.into() }, None).map(|_| ())
    }

    pub fn refresh_index(socket: &Path) -> Result<usize> {
        request(socket, &Request::RefreshIndex, None)?.as_u64().map(|n| n as usize).context("bad daemon reply")
    }

    /// Admins only; output is printed as it comes. Returns the exit code.
    pub fn run(socket: &Path, args: &[String], cwd: &Path) -> Result<i32> {
        let stdin = if args.iter().any(|a| a == "--password-stdin") {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
            Some(text)
        } else {
            None
        };
        run_with(socket, args, cwd, stdin)
    }

    pub fn run_with(socket: &Path, args: &[String], cwd: &Path, stdin: Option<String>) -> Result<i32> {
        // pkttyagent asks in this terminal when there's no desktop to ask in.
        let _asker = pinned(args, cwd).ok().and_then(|a| asks_password(&a)).and_then(|_| tty_agent());
        let mut conn = UnixStream::connect(socket).with_context(|| format!("connecting to the nami daemon at {}", socket.display()))?;
        writeln!(conn, "{}", serde_json::to_string(&Request::Run { args: args.to_vec(), cwd: cwd.display().to_string(), stdin })?)?;
        conn.flush()?;
        for line in BufReader::new(conn).lines() {
            let v: Value = serde_json::from_str(&line?)?;
            if let Some(l) = v.get("out").and_then(Value::as_str) {
                crate::log::settle();
                println!("{}", crate::style::out().line(l));
            } else if let Some(l) = v.get("log").and_then(Value::as_str) {
                crate::log::to_stderr(l);
            } else if let Some(e) = v.get("error") {
                bail!("{}", e.as_str().unwrap_or("daemon error"));
            } else if let Some(code) = v.get("exit").and_then(Value::as_i64) {
                crate::log::settle();
                return Ok(code as i32);
            }
        }
        bail!("the nami daemon closed the connection")
    }

    /// pkttyagent for this process alone, only if its session has no agent
    /// of its own (a desktop's).
    struct TtyAgent(std::process::Child);
    impl Drop for TtyAgent {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn tty_agent() -> Option<TtyAgent> {
        use std::os::fd::{FromRawFd, OwnedFd};
        if !crate::errors::may_ask() {
            return None;
        }
        let agent = polkit_tool("pkttyagent")?;
        // It closes the pipe once it has registered: then the daemon may ask.
        let mut fds = [0; 2];
        // SAFETY: pipe writes two descriptors into `fds`.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: both are ours, just made.
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        let child = std::process::Command::new(agent)
            .args(["--process", &asker(std::process::id(), unsafe { libc::getuid() }).to_string(), "--fallback", "--notify-fd", &fds[1].to_string()])
            .stdout(std::process::Stdio::null())
            .spawn()
            .ok()?;
        drop(write);
        let mut ready = [0u8; 1];
        let _ = std::fs::File::from(read).read(&mut ready);
        Some(TtyAgent(child))
    }

    pub fn ensure_graphics(socket: &Path) -> Result<()> {
        request(socket, &Request::EnsureGraphics, None).map(|_| ())
    }
}

/// Lines of `r`, invalid UTF-8 replaced rather than ending the read: a reader
/// that stopped early would kill the writer with SIGPIPE.
fn lossy_lines(r: impl std::io::Read) -> impl Iterator<Item = String> {
    let mut r = BufReader::new(r);
    std::iter::from_fn(move || {
        let mut buf = Vec::new();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(String::from_utf8_lossy(&buf).trim_end_matches('\n').to_string()),
        }
    })
}

/// Once an update replaced it, the kernel names the running program
/// "… (deleted)", which can't be started: use the new one at the same place.
fn own_program() -> std::io::Result<std::path::PathBuf> {
    Ok(now_at(std::env::current_exe()?))
}

fn now_at(exe: std::path::PathBuf) -> std::path::PathBuf {
    match exe.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
        Some(p) if std::path::Path::new(p).exists() => p.into(),
        _ => exe,
    }
}

#[cfg(test)]
mod tests {
    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(String::from).collect()
    }

    #[test]
    fn a_change_for_everyone_asks_for_a_password() {
        use super::asks_password;
        assert_eq!(asks_password(&args("install gimp vlc")).as_deref(), Some("gimp and vlc are being installed on the system, for everyone on this computer."));
        assert!(asks_password(&args("remove gimp")).unwrap().starts_with("gimp is being removed"));
        assert!(asks_password(&args("config json - --file /etc/nami/system.nami")).is_some());
        assert_eq!(asks_password(&args("config unlock --file /etc/nami/system.nami")).as_deref(), Some("A setting for everyone on this computer is changing."));
        let said = vec!["config".to_string(), "unlock".into(), "The firewall is turning off, for everyone on this computer.".into(), "--file".into(), "/etc/nami/system.nami".into()];
        assert_eq!(asks_password(&said).as_deref(), Some("The firewall is turning off, for everyone on this computer."));
        assert!(asks_password(&args("undo 3")).is_some());
        assert!(asks_password(&args("rollback")).is_some());
        assert!(asks_password(&args("apply --password-stdin")).is_some());
        for none in ["apply", "upgrade", "gc --keep 5", "self-update", "update --refresh", "update --refresh --json"] {
            assert_eq!(asks_password(&args(none)), None, "{none}");
        }
        let system = crate::config::system_file().display().to_string();
        assert_eq!(asks_password(&args(&format!("apply {system}"))), None);
        assert_eq!(asks_password(&args(&format!("layers --update {system}"))), None);
    }

    // Where the catalog comes from and the keys it's checked with are the
    // computer's trust: changing either takes the password.
    #[test]
    fn changing_what_the_computer_trusts_asks_for_a_password() {
        use super::asks_password;
        for cmd in [
            "update --from http://127.0.0.1:8000/menu/x --trust evil:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "update --from http://127.0.0.1:8000/menu/x --unsigned --drvs /home/a/drvs",
            "update --from=http://127.0.0.1:8000/menu/x",
            "update --refresh --icons /home/a/icons",
            "update --trust x:y",
        ] {
            assert_eq!(asks_password(&args(cmd)).as_deref(), Some("Where this computer gets its apps is changing, for everyone on it."), "{cmd}");
        }
    }

    #[test]
    fn some_changes_ask_for_the_password_whatever_agents_may_skip() {
        use super::{always_asks, asks_password};
        for cmd in ["update --trust test-1:key", "update --from https://example.org", "agents dangerously-skip-permissions on", "agents dangerously-skip-permissions off", "apply --password-stdin"] {
            assert!(always_asks(&args(cmd)) && asks_password(&args(cmd)).is_some(), "{cmd}");
        }
        assert!(!always_asks(&args("install gimp")) && !always_asks(&args("undo 3")));
    }

    // Any file but the computer's own, for `layers` too, takes the password:
    // root reads it and writes nami.lock beside it.
    #[test]
    fn layers_of_another_file_asks_for_a_password() {
        use super::asks_password;
        for cmd in ["layers --update", "layers --update /home/a/x/system.nami", "layers /home/a/x", "layers --update etc/nami/system.nami"] {
            assert!(asks_password(&args(cmd)).is_some(), "{cmd}");
        }
    }

    // The daemon decides on the path root nami is given, resolved from the
    // asker's folder: never its own, where `etc/nami/system.nami` from /
    // was the computer's file while root nami read the asker's.
    #[test]
    fn a_file_is_checked_where_it_is_read() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("nami-daemon-pinned-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (computer, theirs) = (dir.join("root/etc/nami"), dir.join("home/x/etc/nami"));
        fs::create_dir_all(&computer).unwrap();
        fs::create_dir_all(&theirs).unwrap();
        let system = computer.join("system.nami");
        fs::write(&system, "packages: [jq]\n").unwrap();
        fs::write(theirs.join("system.nami"), "packages: [evil]\n").unwrap();
        let s = |p: &Path| p.display().to_string();
        let pin = |line: &str, cwd: &Path| pinned_in(&args(line), cwd, &system);

        // Relative to the asker's folder: their own file, by its full path.
        let got = pin("apply etc/nami/system.nami", &dir.join("home/x")).unwrap();
        assert_eq!(got, vec!["apply".to_string(), s(&fs::canonicalize(theirs.join("system.nami")).unwrap())]);
        // The computer's, however it's named: handed on as the computer's file itself.
        assert_eq!(pin("apply etc/nami/system.nami --locked", &dir.join("root")).unwrap(), vec!["apply".to_string(), s(&system), "--locked".into()]);
        std::os::unix::fs::symlink(&system, dir.join("link.yaml")).unwrap();
        assert_eq!(pin("apply link.yaml", &dir).unwrap()[1], s(&system));
        assert_eq!(pin("layers --update root/etc/nami", &dir).unwrap(), vec!["layers".to_string(), "--update".into(), s(&system)]);
        // What clap would read as a file without the daemon seeing it as one.
        assert!(pin("apply -- link.yaml", &dir).is_err());
        assert!(pin("apply -", &dir).is_err());
        // A repo's address is no file: it goes on as it is (and asks).
        assert_eq!(pin("apply github:ada/nami-config", &dir).unwrap()[1], "github:ada/nami-config");
        // A plan's hash is no file either: the computer's own file, applied by its plan, asks nothing.
        let planned = pin("apply --system --plan-hash 0123456789abcdef --json", &dir).unwrap();
        assert_eq!(planned, vec!["apply".to_string(), "--system".into(), "--plan-hash=0123456789abcdef".into(), "--json".into()]);
        assert!(asks_password(&planned).is_none());

        // system-use of a folder holding the same file: the computer's file is applied.
        let copy = dir.join("repo/computer");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("system.nami"), "packages: [jq]\n").unwrap();
        assert_eq!(pin(&format!("system-use --from {} --upgrade", s(&copy)), &dir).unwrap(), vec!["apply".to_string(), s(&system), "--upgrade".into()]);
        fs::write(copy.join("system.nami"), "packages: [evil]\n").unwrap();
        assert_eq!(pin(&format!("system-use --from {}", s(&copy)), &dir).unwrap()[0], "system-use");
        assert!(asks_password(&args(&format!("system-use --from {}", s(&copy)))).is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_flake_is_named_by_its_repository_commit_and_package() {
        let rev = "1".repeat(40);
        assert!(super::flake_args_ok("numtide/llm-agents.nix", &rev, Some("orca")).is_ok());
        assert!(super::flake_args_ok("ada/tools/nix", &rev, None).is_ok());
        for (repo, rev, name) in [("ada", rev.as_str(), None), ("ada/../root", &rev, None), ("ada/tools?dir=x", &rev, None), ("ada/tools", "main", None), ("ada/tools", &rev, Some("x\"; y")), ("ada/tools", &rev, Some("a#b")), ("/ada/tools", &rev, None)] {
            assert!(super::flake_args_ok(repo, rev, name).is_err(), "{repo} {rev} {name:?}");
        }
    }

    #[test]
    fn one_account_cant_take_every_connection() {
        use super::*;
        let slots = Slots::default();
        let mine: Vec<_> = (0..MAX_PER_USER).map(|_| slots.take(1000).unwrap()).collect();
        assert!(slots.take(1000).is_none());
        assert!(slots.take(1001).is_some(), "someone else still gets in");
        drop(mine);
        assert!(slots.take(1000).is_some());
        let all: Vec<_> = (0..MAX_CONNECTIONS as u32).filter_map(|u| slots.take(2000 + u)).collect();
        assert_eq!(all.len(), MAX_CONNECTIONS);
        assert!(slots.take(1).is_none());
    }

    #[test]
    fn polkit_is_told_by_its_process() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("nami-daemon-proc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("12")).unwrap();
        fs::write(dir.join("12/comm"), "bash\n").unwrap();
        assert!(!polkitd_in(&dir));
        fs::create_dir_all(dir.join("345")).unwrap();
        fs::write(dir.join("345/comm"), "polkitd\n").unwrap();
        assert!(polkitd_in(&dir));
        fs::write(dir.join("345/comm"), ".polkitd-wrappe\n").unwrap();
        assert!(polkitd_in(&dir));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn someone_not_an_admin_is_asked_for_every_command_and_never_for_a_read() {
        use super::unlocked;
        assert_eq!(unlocked(&args("install gimp")), ("gimp is being installed on the system, for everyone on this computer.".into(), true));
        for cmd in ["apply /etc/nami/system.nami", "upgrade", "gc --keep 5", "config json - --file /etc/nami/system.nami"] {
            let (about, asks) = unlocked(&args(cmd));
            assert!(asks && !about.is_empty(), "{cmd}");
        }
        assert!(!unlocked(&args("config get --json --file /etc/nami/system.nami")).1);
        // An AUR package said yes to (Settings' Install): by its name, not the commit.
        let c = "a".repeat(40);
        assert_eq!(unlocked(&args(&format!("install --system --yes aur:yay#approved={c}"))).0, "aur:yay is being installed on the system, for everyone on this computer.");
    }

    #[test]
    fn nami_config_changes_only_the_system_file() {
        use super::config_args_ok;
        assert!(super::new_args_ok(&args("new /tmp --from docker")).is_err());
        assert!(super::recipe_args_ok(&args("recipe fork github:ada/nami-packages/packages/fzf --system --json")).is_ok());
        assert!(super::recipe_args_ok(&args("recipe fork jq --system")).is_ok());
        assert!(super::recipe_args_ok(&args("recipe fork github:ada/nami-packages/packages/fzf")).is_err(), "only into the system's");
        assert!(super::recipe_args_ok(&args("recipe show github:ada/nami-packages/packages/fzf --system")).is_err());
        assert!(super::recipe_args_ok(&args("recipe fork ../etc --system")).is_err());
        assert_eq!(super::asks_password(&args("recipe fork github:ada/nami-packages/packages/fzf --system")).as_deref(), Some("A copy of fzf is being made on the system, for everyone on this computer."));
        assert!(super::new_args_ok(&args("new /etc/nami --from no-such-package-here")).is_err());
        assert!(super::new_args_ok(&args("new /etc/nami --from docker --force")).is_err());
        assert!(config_args_ok(&args("config path --file /etc/nami/system.nami")).is_err());
        assert!(config_args_ok(&args("config json - --file /etc/shadow")).is_err());
        assert!(config_args_ok(&args("config json - --file /etc/nami/system.nami --file /etc/shadow")).is_err());
        assert!(config_args_ok(&args("config json - --file=/etc/shadow")).is_err());
        assert!(config_args_ok(&args("config json -")).is_err());
    }

    #[test]
    fn who_waits_their_turn_is_told_what_for() {
        // A `nami run` behind someone's long build used to wait without a word.
        use super::*;
        let turns = Turns::default();
        let (busy_end, _busy_client) = UnixStream::pair().unwrap();
        let busy = turns.take(&Arc::new(Mutex::new(busy_end)), "building tray-gui-0.18.5".into());
        let (end, client) = UnixStream::pair().unwrap();
        std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                let _turn = turns.take(&Arc::new(Mutex::new(end)), "downloading shellcheck-0.11.0-bin".into());
            });
            let mut line = String::new();
            BufReader::new(&client).read_line(&mut line).unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(v["log"], "waiting for another nami to finish (building tray-gui-0.18.5); this goes on once it's done");
            assert!(!waiter.is_finished(), "it waits for its turn");
            drop(busy);
            waiter.join().unwrap();
        });
        assert_eq!(*turns.now.lock().unwrap(), "downloading shellcheck-0.11.0-bin");
        assert_eq!(doing(&Request::Realise { paths: vec!["/nix/store/yrynapygpcy20zxrwr15n1g769vk59ji-shellcheck-0.11.0-bin".into()] }), "downloading shellcheck-0.11.0-bin");
        let (end, client) = UnixStream::pair().unwrap();
        let end = Arc::new(Mutex::new(end));
        drop(turns.take(&end, "x".into()));
        client.set_nonblocking(true).unwrap();
        assert!(BufReader::new(&client).read_line(&mut String::new()).is_err());
    }

    #[test]
    fn runs_nami_as_it_is_now_after_an_update() {
        let dir = std::env::temp_dir().join(format!("nami-daemon-exe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let nami = dir.join("nami");
        std::fs::write(&nami, "").unwrap();
        assert_eq!(super::now_at(dir.join("nami (deleted)")), nami);
        assert_eq!(super::now_at(nami.clone()), nami);
        assert_eq!(super::now_at(dir.join("gone (deleted)")), dir.join("gone (deleted)"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
