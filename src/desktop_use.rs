//! `nami desktop use`: a component, a design or a theme from the folder it's written in, on the
//! desktop. It's a link in the folder the desktop reads, so what's saved is what's shown.

use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use crate::errors::{Code, coded, coded_hint};

#[derive(Debug, PartialEq)]
pub struct Thing {
    /// component, design or theme
    pub kind: &'static str,
    pub id: String,
    pub at: PathBuf,
}

fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// What's at a path: a component's folder or its package's, or a folder or file of a look.
pub fn things(at: &Path) -> Result<Vec<Thing>> {
    let real = at.canonicalize().map_err(|_| coded(Code::NotFound, format!("There's nothing at {}.", at.display())))?;
    let folder = if real.is_dir() { real.clone() } else { real.parent().unwrap_or(Path::new("/")).to_path_buf() };
    // (`component` in a package goes by the package's name.)
    let named = |dir: &Path| if name_of(dir) == "component" { name_of(dir.parent().unwrap_or(dir)) } else { name_of(dir) };
    let look = |file: PathBuf| -> Option<Thing> {
        let kind = crate::looks::kind_of(&std::fs::read_to_string(&file).ok()?)?;
        let stem = file.file_stem()?.to_string_lossy().into_owned();
        let id = if ["style", "design", "theme"].contains(&stem.as_str()) { name_of(&folder) } else { stem };
        Some(Thing { kind, id, at: file })
    };
    let found: Vec<Thing> = if real.is_file() && name_of(&real) != "component.nami" {
        look(real.clone()).into_iter().collect()
    } else {
        match [folder.clone(), folder.join("component")].into_iter().find(|d| d.join("component.nami").is_file()) {
            Some(dir) => vec![Thing { kind: "component", id: named(&dir), at: dir }],
            None => ["style.nami", "design.nami", "theme.nami"].into_iter().filter_map(|f| look(folder.join(f))).collect(),
        }
    };
    ensure!(!found.is_empty(), coded_hint(Code::NotFound, format!("There's no component, style or theme at {}.", at.display()), "It takes a folder with component.nami, style.nami or theme.nami, or a style's or theme's file."));
    for t in &found {
        ensure!(!t.id.is_empty() && !t.id.starts_with('.') && t.id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)), coded_hint(Code::InvalidArgs, format!("\"{}\" can't be a {}'s name.", t.id, t.kind), "Name the folder or the file with letters, digits and dashes."));
        let wrong = match t.kind {
            "component" => crate::components::read(&t.at).err(),
            kind => crate::looks::read(&t.at, kind).err(),
        };
        if let Some(w) = wrong {
            return Err(coded(Code::InvalidFile, w));
        }
    }
    Ok(found)
}

fn link_of(t: &Thing, home: &Path) -> PathBuf {
    let own = home.join(".local/share/nami");
    match t.kind {
        "component" => own.join("components").join(&t.id),
        kind => own.join(format!("{kind}s")).join(format!("{}.nami", t.id)),
    }
}

/// Makes the link. False: it's there already, or the thing itself is.
fn link(t: &Thing, home: &Path) -> Result<bool> {
    let to = link_of(t, home);
    if to.symlink_metadata().is_ok() {
        ensure!(to.canonicalize().is_ok_and(|r| r == t.at), coded_hint(Code::Conflict, format!("There's another {} called {} in {}.", t.kind, t.id, to.parent().unwrap_or(&to).display()), "Rename this one's folder or file, or remove the other first."));
        return Ok(false);
    }
    std::fs::create_dir_all(to.parent().unwrap_or(home))?;
    std::os::unix::fs::symlink(&t.at, &to)?;
    Ok(true)
}

pub fn run(what: &Path, off: bool, wait: std::time::Duration) -> Result<Value> {
    turn(&things(what)?, off, wait)
}

/// Links them and turns them on, or off again.
pub fn turn(things: &[Thing], off: bool, wait: std::time::Duration) -> Result<Value> {
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| coded(Code::Failed, "HOME isn't set."))?;
    let mut request = json!({ "do": "use", "off": off });
    things.iter().for_each(|t| request[t.kind] = json!(t.id));
    let mut made = Vec::new();
    let unlink = |links: &[PathBuf]| links.iter().for_each(|l| drop(std::fs::remove_file(l)));
    if !off {
        for t in things {
            match link(t, &home) {
                Ok(true) => made.push(link_of(t, &home)),
                Ok(false) => {}
                Err(e) => {
                    unlink(&made);
                    return Err(e);
                }
            }
        }
    }
    let answer = crate::desktop_ctl::ask(request, wait).inspect_err(|_| unlink(&made))?;
    if off {
        // Only a link to this one: a folder of the person's stays.
        let links: Vec<PathBuf> = things.iter().filter(|t| link_of(t, &home).read_link().is_ok_and(|r| r == t.at)).map(|t| link_of(t, &home)).collect();
        unlink(&links);
    }
    Ok(answer)
}

pub fn words(a: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let off = a["off"] == true;
    for kind in ["component", "style", "theme"] {
        let Some(id) = a[kind].as_str() else { continue };
        out.push(if off { format!("✓ The {kind} {id} is off") } else { format!("✓ Using the {kind} {id} · follows its file") });
    }
    if let Some(asks) = a["ask"].as_array().filter(|l| !l.is_empty()) {
        out.push(format!("It asks for access first: Settings › Desktop, or nami desktop allow {}", a["component"].as_str().unwrap_or_default()));
        out.extend(asks.iter().filter_map(Value::as_str).map(|l| format!("  {l}")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("nami-use-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_or_a_file_is_what_it_holds() {
        let top = folder("things");
        let package = top.join("next-trains");
        std::fs::create_dir_all(package.join("component")).unwrap();
        std::fs::write(package.join("component/component.nami"), "component \"A\" {\n\tplaces {\n\t\tcontrol-center\n\t}\n\tview {\n\t\ttext \"Hi\"\n\t}\n}\n").unwrap();
        for at in ["", "component", "component/component.nami"] {
            let t = things(&package.join(at)).unwrap();
            assert_eq!((t.len(), t[0].kind, t[0].id.as_str(), &t[0].at), (1, "component", "next-trains", &package.join("component")), "{at}");
        }
        let night = top.join("night");
        std::fs::create_dir_all(&night).unwrap();
        std::fs::write(night.join("style.nami"), "// Dark.\nstyle \"Night\" {\n\tsurface solid\n}\n").unwrap();
        assert_eq!(things(&night).unwrap(), [Thing { kind: "style", id: "night".into(), at: night.join("style.nami") }]);
        std::fs::write(night.join("paper.nami"), "style \"Paper\" {\n\tsurface wood\n}\n").unwrap();
        assert!(things(&night.join("paper.nami")).unwrap_err().to_string().contains("surface is one of"));
        assert!(things(&top).is_err());
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_link_never_replaces_another() {
        let home = folder("home");
        let file = home.join("night.nami");
        std::fs::write(&file, "style \"Night\" {\n\tsurface solid\n}\n").unwrap();
        let t = things(&file).unwrap().remove(0);
        assert!(link(&t, &home).unwrap());
        assert!(!link(&t, &home).unwrap());
        std::fs::remove_file(link_of(&t, &home)).unwrap();
        std::fs::write(link_of(&t, &home), "style \"Mine\" {\n}\n").unwrap();
        assert!(link(&t, &home).is_err());
        assert!(std::fs::read_to_string(link_of(&t, &home)).unwrap().contains("Mine"));
        std::fs::remove_dir_all(home).unwrap();
    }
}
