//! nami's programs in a Mac's shells: install-mac.sh has /etc/zshrc and /etc/bashrc read
//! /nix/var/nami/nami.sh, which puts them on PATH, in a block between `# >>> nami` and
//! `# <<< nami`. A macOS update can put back its own /etc/zshrc, without the block. The daemon,
//! which starts with the Mac, adds it again ([`mend`]), as the daily update does; `nami doctor`
//! says when it's missing; and a person's own files in ~/.config/nami read nami.sh themselves
//! when their programs aren't on PATH ([`fallback`]).

use std::path::Path;

use anyhow::{Context, Result};

const SCRIPT: &str = "/nix/var/nami/nami.sh";
const FILES: [&str; 2] = ["/etc/zshrc", "/etc/bashrc"];
/// install-mac.sh's block, as it writes it.
const BLOCK: &str = "# >>> nami\nif [ -e /nix/var/nami/nami.sh ]; then . /nix/var/nami/nami.sh; fi\n# <<< nami\n";

fn at(root: &Path, path: &str) -> std::path::PathBuf {
    root.join(path.trim_start_matches('/'))
}

fn has_block(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim_end);
    lines.any(|l| l == "# >>> nami") && lines.any(|l| !l.starts_with('#') && l.contains(SCRIPT))
}

/// The shells' files that don't read nami's; none when nami's isn't there to read.
pub fn missing(root: &Path) -> Vec<&'static str> {
    if !at(root, SCRIPT).is_file() {
        return Vec::new();
    }
    FILES.into_iter().filter(|f| !std::fs::read_to_string(at(root, f)).is_ok_and(|t| has_block(&t))).collect()
}

/// The block back at the end of each file without it, the rest of the file as it is. Which had it
/// added. As root.
pub fn mend(root: &Path) -> Result<Vec<&'static str>> {
    use std::io::Write;
    let out = missing(root);
    for f in &out {
        std::fs::OpenOptions::new().create(true).append(true).open(at(root, f)).and_then(|mut o| o.write_all(format!("\n{BLOCK}").as_bytes())).with_context(|| format!("adding nami to {f}"))?;
    }
    Ok(out)
}

/// [`mend`] on this Mac, said; a failure is said too, and stops nothing.
pub fn mend_here(root: &Path) {
    if !crate::index::MAC || root != Path::new("/") || !crate::profile::is_root() {
        return;
    }
    match mend(root) {
        Ok(f) if f.is_empty() => {}
        Ok(f) => eprintln!("nami is in {} again (a macOS update puts back its own)", f.join(" and ")),
        Err(e) => eprintln!("{e:#}"),
    }
}

/// `nami doctor`'s line.
pub fn doctor_line(root: &Path) -> String {
    let m = missing(root);
    if m.is_empty() {
        return "✓ Shells · zsh and bash find nami's programs".into();
    }
    format!("⚠ Shells · {} lost nami's lines, so new terminals may not find its programs (a macOS update does that) · sudo nami os-update --set-up", m.join(" and "))
}

/// The start of a person's own shell files (~/.config/nami/env.sh, shell.zsh) on a Mac: nami.sh
/// read here when /etc's file didn't. (nami.sh reads env.sh in turn, with PATH set by then.)
pub fn fallback() -> &'static str {
    "case \":$PATH:\" in *\":$HOME/.local/state/nami/profile/bin:\"*) ;; *) [ -r /nix/var/nami/nami.sh ] && . /nix/var/nami/nami.sh ;; esac\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_macos_updates_zshrc_gets_nami_back() {
        let d = std::env::temp_dir().join(format!("nami-mac-shells-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("etc")).unwrap();
        std::fs::create_dir_all(d.join("nix/var/nami")).unwrap();
        let bashrc = format!("PS1='\\h '\n\n{BLOCK}");
        std::fs::write(d.join("etc/zshrc"), "# Apple's\nsetopt BEEP\n").unwrap();
        std::fs::write(d.join("etc/bashrc"), &bashrc).unwrap();
        assert!(missing(&d).is_empty(), "no nami.sh: nothing to read");
        std::fs::write(d.join("nix/var/nami/nami.sh"), "").unwrap();
        assert_eq!(missing(&d), ["/etc/zshrc"]);
        assert!(doctor_line(&d).starts_with("⚠"));
        assert_eq!(mend(&d).unwrap(), ["/etc/zshrc"]);
        assert_eq!(std::fs::read_to_string(d.join("etc/zshrc")).unwrap(), format!("# Apple's\nsetopt BEEP\n\n{BLOCK}"));
        assert_eq!(std::fs::read_to_string(d.join("etc/bashrc")).unwrap(), bashrc);
        assert!(mend(&d).unwrap().is_empty());
        assert!(doctor_line(&d).starts_with("✓"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The block is install-mac.sh's, and uninstall-mac.sh takes it out by its first and last line.
    #[test]
    fn the_block_is_the_installers() {
        assert!(include_str!("../install-mac.sh").contains(BLOCK.trim_end()));
        assert!(include_str!("../uninstall-mac.sh").contains("/^# >>> nami$/,/^# <<< nami$/d"));
    }

    /// With PATH lost the file reads nami.sh, once; with it there, not at all.
    #[test]
    fn the_fallback_reads_nami_sh_when_path_is_lost() {
        let d = std::env::temp_dir().join(format!("nami-mac-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let script = d.join("nami.sh");
        std::fs::write(&script, format!("echo read; PATH=\"$HOME/.local/state/nami/profile/bin:$PATH\"; . {}\n", d.join("env.sh").display())).unwrap();
        std::fs::write(d.join("env.sh"), format!("{}echo env\n", fallback().replace(SCRIPT, &script.display().to_string()))).unwrap();
        let run = |path: &str| {
            let o = std::process::Command::new("/bin/sh").arg("-c").arg(format!("PATH={path}; . {}", d.join("env.sh").display())).env("HOME", "/home/ada").output().unwrap();
            String::from_utf8(o.stdout).unwrap()
        };
        assert_eq!(run("/usr/bin"), "read\nenv\nenv\n");
        assert_eq!(run("/home/ada/.local/state/nami/profile/bin:/usr/bin"), "env\n");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
