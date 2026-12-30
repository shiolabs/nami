//! Someone's YAML files, brought into nami's own language ([`crate::lang`]): theirs, and each one
//! those list by a path here. All of them or none: every file is converted before any is written,
//! and the whole setup is read again after and has to be the same as before.
//!
//! `nami migrate` does it when asked. (nami doing it itself, before a command that changes something,
//! is off until YAML goes: [`YAML_GOES`].) The YAML is kept beside it as `<name>.old`, except where
//! git has it already: there the change is its person's to commit.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_yaml::Value;

use crate::machine::Git;
use crate::migrate;

/// A file to bring: where it is really, as a link says it, and what it'll say.
struct One {
    /// As listed: a link stays a link.
    listed: PathBuf,
    real: PathBuf,
    was: String,
    new: String,
}

/// A file that's written, for putting back.
struct Done {
    real: PathBuf,
    to: PathBuf,
    was: String,
    kept: Option<PathBuf>,
    /// Links that were moved with it: where one was, what it said, and where it is now.
    links: Vec<(PathBuf, PathBuf, PathBuf)>,
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Its name in the language: user.nami for user.nami.yaml.
fn new_name(p: &Path) -> PathBuf {
    p.with_file_name(crate::oldnames::current(&name_of(p)))
}

/// Whether YAML files are on their way out: brought into the language as they're next changed, and a
/// note on each until then. Not yet: they go on as they are, and nothing's said. (NAMI_MIGRATE=1
/// for a run where they are, as the tests'.)
const YAML_GOES: bool = false;

pub fn yaml_goes() -> bool {
    YAML_GOES || std::env::var_os("NAMI_MIGRATE").is_some()
}

/// Before a command that changes something: the person's own files, or, as root, the computer's.
/// Whatever stops it, the files stay as they were, nami reads them as before, and it says why.
pub fn automatically(root: &Path) {
    if !yaml_goes() || std::env::var_os("NAMI_NO_MIGRATE").is_some() {
        return;
    }
    crate::oldnames::quietly(|| bring_own(root));
}

fn bring_own(root: &Path) {
    let starts = own_files(root);
    if !starts.iter().any(|f| std::fs::read_to_string(f).is_ok_and(|t| !t.trim().is_empty() && !crate::lang::is(&t))) {
        return;
    }
    match bring(&starts, root) {
        Ok(said) if said.is_empty() => {}
        Ok(said) => {
            eprintln!("Your nami files are in nami's own language now:");
            for l in said {
                eprintln!("  {l}");
            }
        }
        Err(e) => eprintln!("note: your nami files stay as they are, in YAML: {e:#}"),
    }
}

/// The files that are this person's: root's are the computer's and its people's.
fn own_files(root: &Path) -> Vec<PathBuf> {
    let files: Vec<PathBuf> = if crate::profile::is_root() {
        let system = crate::config::system_file_in(root);
        let dir = system.parent().unwrap_or(root).to_path_buf();
        let people = crate::config::people(&dir).into_iter().map(|p| crate::config::person_file(&dir, &p));
        std::iter::once(system.clone()).chain(people).chain([crate::oldnames::find_in(&dir, crate::agents::FILE)]).collect()
    } else {
        let user = crate::config::user_file();
        let rules = user.parent().map(|d| crate::oldnames::find_in(d, crate::agents::FILE));
        std::iter::once(user).chain(rules).collect()
    };
    files.into_iter().filter(|f| f.is_file()).collect()
}

/// The whole setup a file says, with what it lists read in, to compare. None when it can't be
/// read as it is: then each file's own check is what there is.
fn whole(file: &Path) -> Option<String> {
    let stem = crate::oldnames::strip_extension(&name_of(file))?.to_string();
    if !matches!(stem.as_str(), "user" | "system" | "computer") {
        return None;
    }
    let file = crate::oldnames::find(file);
    let text = std::fs::read_to_string(&file).ok()?;
    let real = std::fs::canonicalize(&file).ok()?;
    let value: Value = crate::config::merged(&text, &crate::oldnames::current(&name_of(&file)), real.parent()?).ok()?;
    // (Only how a file and a catalog's package are written differs.)
    Some(serde_json::to_string(&value).ok()?.replace(".nami.yaml", ".nami").replace("\"nixpkgs:", "\""))
}

/// `starts` and what they list, each in the language. What was done, a line each.
pub fn bring(starts: &[PathBuf], root: &Path) -> Result<Vec<String>> {
    // One nami at a time: a second one finds it done.
    let lock = starts.first().and_then(|f| f.canonicalize().ok()).and_then(|f| std::fs::File::open(f.parent()?).ok());
    if let Some(l) = &lock {
        let _ = l.lock();
    }
    let mut all = Vec::new();
    for (listed, real) in migrate::listed(starts) {
        // (nami's own packages, as it wrote them: it brings them itself, with its next ones.)
        if crate::oldnames::not_theirs(&real) || crate::new::is_as_nami_wrote(&real) {
            continue;
        }
        let was = std::fs::read_to_string(&real).with_context(|| format!("reading {}", real.display()))?;
        if name_of(&real).contains(".flat.") {
            continue;
        }
        let new = if crate::lang::is(&was) { was.clone() } else { crate::convert::text_of(&real, &was).with_context(|| real.display().to_string())? };
        // A package that's a desktop, from before one was four roles.
        let new = match name_of(&real).starts_with("package.").then(|| crate::lang::desktop_roles(&new)).transpose().map_err(|e| anyhow::anyhow!("{}: {e}", real.display()))?.flatten() {
            Some(roles) => roles,
            None => new,
        };
        if new == was && real == new_name(&real) {
            continue;
        }
        all.push(One { listed, real, was, new });
    }
    if all.is_empty() {
        return Ok(Vec::new());
    }
    let before: Vec<Option<String>> = starts.iter().map(|s| whole(s)).collect();
    write_all(&all, root, || {
        for (s, was) in starts.iter().zip(&before) {
            if was.is_some() && whole(&new_name(s)) != *was {
                bail!("{} would mean something else", s.display());
            }
        }
        Ok(())
    })
}

/// Files in the language, each as listed and as it really is, with its new text: all or none, the
/// one before kept as [`bring`] keeps it.
pub fn rewrite(files: Vec<(PathBuf, PathBuf, String)>, root: &Path) -> Result<()> {
    let all = files.into_iter().map(|(listed, real, new)| Ok(One { was: std::fs::read_to_string(&real)?, listed, real, new })).collect::<Result<Vec<_>>>()?;
    write_all(&all, root, || Ok(())).map(drop)
}

fn write_all(all: &[One], root: &Path, check: impl FnOnce() -> Result<()>) -> Result<Vec<String>> {
    let mut git: Option<Option<Git>> = None;
    let mut done = Vec::new();
    let mut said = Vec::new();
    let result = (|| -> Result<()> {
        for one in all {
            said.push(write(one, &mut git, root, &mut done).with_context(|| one.real.display().to_string())?);
        }
        check()
    })();
    if let Err(e) = result {
        for d in done.iter().rev() {
            if let Err(e) = put_back(d, &mut git, root) {
                eprintln!("warning: putting {} back: {e:#}{}", d.real.display(), d.kept.as_ref().map(|k| format!(" (it's kept as {})", k.display())).unwrap_or_default());
            }
        }
        return Err(e);
    }
    Ok(said)
}

fn write(one: &One, git: &mut Option<Option<Git>>, root: &Path, done: &mut Vec<Done>) -> Result<String> {
    let to = new_name(&one.real);
    let perms = std::fs::metadata(&one.real)?.permissions();
    // Another file has the name: one nami didn't use, as it uses the first.
    if to != one.real && there(&to) {
        if to.symlink_metadata()?.is_symlink() && to.canonicalize().ok().as_ref() == Some(&one.real) {
            std::fs::remove_file(&to)?;
        } else {
            let aside = free(&to);
            crate::oldnames::move_once(&to, &aside)?;
        }
    }
    let kept = if migrate::git_has(&one.real, git, root) { None } else { Some(free(&one.real)) };
    let mut d = Done { real: one.real.clone(), to: to.clone(), was: one.was.clone(), kept: None, links: Vec::new() };
    if let Some(k) = &kept {
        std::fs::copy(&one.real, k)?;
        same_owner(&one.real, k);
        d.kept = Some(k.clone());
    }
    let mut how = String::new();
    if to != one.real {
        how = migrate::move_file(&one.real, &to, git, root)?;
        migrate::relink_siblings(&one.real, &to);
    }
    done.push(d);
    let part = to.with_file_name(format!(".{}.nami-part", name_of(&to)));
    std::fs::write(&part, &one.new)?;
    std::fs::set_permissions(&part, perms)?;
    same_owner(&to, &part);
    std::fs::rename(&part, &to)?;
    // The link it's reached by, by its new name, to the new one.
    if one.listed.symlink_metadata().is_ok_and(|m| m.is_symlink()) && to != one.real {
        let target = std::fs::read_link(&one.listed)?;
        let at = new_name(&one.listed);
        if !there(&at) || at == one.listed {
            migrate::link(&target.with_file_name(name_of(&to)), &at)?;
            if at != one.listed {
                std::fs::remove_file(&one.listed)?;
            }
            done.last_mut().unwrap().links.push((one.listed.clone(), target, at));
        }
    }
    let kept = kept.map(|k| format!(" (the {} is kept as {})", if crate::lang::is(&one.was) { "one before" } else { "YAML" }, name_of(&k))).unwrap_or(how);
    Ok(format!("{}{kept}", to.display()))
}

fn put_back(d: &Done, git: &mut Option<Option<Git>>, root: &Path) -> Result<()> {
    for (was, target, now) in &d.links {
        let _ = std::fs::remove_file(now);
        migrate::link(target, was)?;
    }
    std::fs::write(&d.to, &d.was)?;
    if d.to != d.real {
        migrate::move_file(&d.to, &d.real, git, root)?;
        migrate::relink_siblings(&d.to, &d.real);
    }
    if let Some(k) = &d.kept {
        std::fs::remove_file(k)?;
    }
    Ok(())
}

/// `<name>.old`, or `<name>.old.2` when that's taken: never over anything.
fn free(p: &Path) -> PathBuf {
    let n = name_of(p);
    (1..).map(|i| p.with_file_name(if i == 1 { format!("{n}.old") } else { format!("{n}.old.{i}") })).find(|p| !there(p)).unwrap()
}

fn same_owner(from: &Path, to: &Path) {
    use std::os::unix::fs::MetadataExt;
    if let Ok(m) = std::fs::metadata(from) {
        let _ = std::os::unix::fs::lchown(to, Some(m.uid()), Some(m.gid()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-bring-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    fn files(d: &Path) -> Vec<String> {
        fn go(d: &Path, top: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.file_name() == ".git" {
                    continue;
                }
                if e.file_type().unwrap().is_dir() { go(&e.path(), top, out) } else { out.push(e.path().strip_prefix(top).unwrap().display().to_string()) }
            }
        }
        let mut out = Vec::new();
        go(d, d, &mut out);
        out.sort();
        out
    }

    /// The person's file and all it lists by a path, each in the language, the YAML beside it;
    /// what nobody lists, and a repo's elsewhere, are left alone.
    #[test]
    fn a_setup_and_what_it_lists() {
        let d = tmp("setup");
        std::fs::create_dir_all(d.join("packages/tool")).unwrap();
        std::fs::write(d.join("user.nami.yaml"), "# Mine.\npackages:\n  - ./work.nami.yaml   # for work\n  - ./packages/tool\n  - jq\nenv:\n  EDITOR: vim\n").unwrap();
        std::fs::write(d.join("work.nami.yaml"), "packages:\n  - ./more.nami\n  - ripgrep\n").unwrap();
        // One from before `.nami.yaml`: YAML, with the language's name already.
        std::fs::write(d.join("more.nami"), "packages:\n  - fd\n").unwrap();
        std::fs::write(d.join("packages/tool/package.nami.yaml"), "packages:\n  - hello\n").unwrap();
        std::fs::write(d.join("other.nami.yaml"), "packages:\n  - listed-by-nobody\n").unwrap();
        let start = [d.join("user.nami.yaml")];
        let before = whole(&start[0]).unwrap();
        let said = bring(&start, Path::new("/")).unwrap();
        assert_eq!(said.len(), 4, "{said:?}");
        assert_eq!(files(&d), ["more.nami", "more.nami.old", "other.nami.yaml", "packages/tool/package.nami", "packages/tool/package.nami.yaml.old", "user.nami", "user.nami.yaml.old", "work.nami", "work.nami.yaml.old"]);
        let user = read(&d.join("user.nami"));
        assert!(user.starts_with("// Mine.\n") && user.contains("// for work") && user.contains("from nixpkgs import jq") && !user.contains(".yaml"), "{user}");
        assert!(crate::lang::is(&read(&d.join("more.nami"))));
        assert_eq!(whole(&d.join("user.nami")).unwrap(), before);
        assert!(bring(&[d.join("user.nami")], Path::new("/")).unwrap().is_empty(), "done: nothing more");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A desktop's package from before it was four roles, in the language or in YAML.
    #[test]
    fn a_desktop_of_before_has_its_roles() {
        let d = tmp("roles");
        std::fs::create_dir_all(d.join("packages/a")).unwrap();
        std::fs::create_dir_all(d.join("packages/b")).unwrap();
        let (a, b) = (d.join("packages/a/package.nami"), d.join("packages/b/package.nami.yaml"));
        std::fs::write(&a, "from nixpkgs import sway\n\n// Mine.\npackage a {\n\tprovides desktop {\n\t\tsession sway\n\t\tlock-command \"swaylock -f\"\n\t}\n\tpackages {\n\t\tsway  // the compositor\n\t}\n}\n").unwrap();
        std::fs::write(&b, "provides:\n  desktop:\n    session: river\n    lock-command: waylock\npackages:\n  - river\n").unwrap();
        assert_eq!(bring(&[a.clone(), b], Path::new("/")).unwrap().len(), 2);
        assert_eq!(read(&a), "from nixpkgs import sway\n\n// Mine.\npackage a {\n\tprovides {\n\t\tdesktop\n\t\tcompositor {\n\t\t\tsession \"sway\"\n\t\t}\n\t\tlock-screen {\n\t\t\tcommand \"swaylock -f\"\n\t\t}\n\t}\n\tpackages {\n\t\tsway  // the compositor\n\t}\n}\n");
        let b = read(&d.join("packages/b/package.nami"));
        assert!(b.contains("compositor {") && b.contains("lock-screen {") && !b.contains("lock-command"), "{b}");
        assert!(bring(std::slice::from_ref(&a), Path::new("/")).unwrap().is_empty(), "done: nothing more");
        // From the computer's file that picks it.
        std::fs::write(&a, "from nixpkgs import sway\n\npackage a {\n\tprovides desktop {\n\t\tsession sway\n\t\tlock-command swaylock\n\t}\n\tpackages {\n\t\tsway\n\t}\n}\n").unwrap();
        std::fs::write(d.join("system.nami"), "from ./packages import a\n\nsystem pc {\n\tdesktop a\n}\n").unwrap();
        let said = bring(&[d.join("system.nami")], Path::new("/")).unwrap();
        assert!(said.len() == 1 && said[0].contains("the one before is kept as") && read(&a).contains("compositor {"), "{said:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// One that can't be read: nothing is touched, whichever file it is.
    #[test]
    fn all_or_nothing() {
        let d = tmp("nothing");
        std::fs::write(d.join("user.nami.yaml"), "packages:\n  - ./broken.nami.yaml\n  - jq\n").unwrap();
        std::fs::write(d.join("broken.nami.yaml"), "packages: [jq\n").unwrap();
        let was = (files(&d), read(&d.join("user.nami.yaml")));
        let e = format!("{:#}", bring(&[d.join("user.nami.yaml")], Path::new("/")).unwrap_err());
        assert!(e.contains("broken.nami.yaml"), "{e}");
        assert_eq!((files(&d), read(&d.join("user.nami.yaml"))), was);
        // Written, then put back.
        let one = |n: &str| One { listed: d.join(n), real: d.join(n), was: read(&d.join(n)), new: "user a {\n}\n".into() };
        let (mut git, mut done) = (None, Vec::new());
        write(&one("user.nami.yaml"), &mut git, Path::new("/"), &mut done).unwrap();
        assert!(d.join("user.nami").is_file() && !d.join("user.nami.yaml").exists());
        put_back(&done[0], &mut git, Path::new("/")).unwrap();
        assert_eq!((files(&d), read(&d.join("user.nami.yaml"))), was);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An old user.nami in YAML beside the user.nami.yaml that's used: that one is brought, and
    /// the old one is set aside, never used and never lost.
    #[test]
    fn a_forgotten_one_is_set_aside() {
        let d = tmp("forgotten");
        std::fs::write(d.join("user.nami"), "packages:\n  - forgotten\n").unwrap();
        std::fs::write(d.join("user.nami.yaml"), "packages:\n  - jq\n").unwrap();
        assert_eq!(crate::oldnames::find_in(&d, "user.nami"), d.join("user.nami.yaml"));
        bring(&[d.join("user.nami.yaml")], Path::new("/")).unwrap();
        assert!(read(&d.join("user.nami")).contains("jq"));
        assert_eq!(read(&d.join("user.nami.old")), "packages:\n  - forgotten\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// In a repo: `git mv`, nothing committed, no copy of what git has; a change that isn't
    /// committed is kept. The link to it has the new name.
    #[test]
    fn a_dotfiles_repo() {
        let d = tmp("git");
        let git = |args: &[&str]| {
            let o = std::process::Command::new("git").arg("-C").arg(d.join("dots")).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).into_owned()
        };
        std::fs::create_dir_all(d.join("dots/shared")).unwrap();
        std::fs::create_dir_all(d.join("config")).unwrap();
        git(&["init", "-q"]);
        std::fs::write(d.join("dots/user.nami.yaml"), "packages:\n  - ./shared/me.nami.yaml\n").unwrap();
        std::fs::write(d.join("dots/shared/me.nami.yaml"), "packages:\n  - jq\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "files"]);
        std::fs::write(d.join("dots/shared/me.nami.yaml"), "packages:\n  - jq\n  - fd\n").unwrap();
        std::os::unix::fs::symlink("../dots/user.nami.yaml", d.join("config/user.nami.yaml")).unwrap();
        let said = bring(&[d.join("config/user.nami.yaml")], Path::new("/")).unwrap().join("\n");
        assert!(said.contains("commit it in"), "{said}");
        assert_eq!(files(&d), ["config/user.nami", "dots/shared/me.nami", "dots/shared/me.nami.yaml.old", "dots/user.nami"]);
        assert_eq!(std::fs::read_link(d.join("config/user.nami")).unwrap(), Path::new("../dots/user.nami"));
        assert_eq!(git(&["log", "--oneline"]).lines().count(), 1, "the commit is theirs");
        assert!(git(&["status", "--porcelain"]).contains("user.nami.yaml -> user.nami"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
