//! Styles and themes for namiOS's desktop: which a folder has, and those in packages. A package's
//! `files` puts its style in ~/.local/share/nami/styles/<name>.nami (designs/ until 0.56), and the colors that go with
//! it in ~/.local/share/nami/themes/<name>.nami. They're values and nothing else: no program is run.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use crate::config::Severity;

const FOLDERS: [(&str, &str); 3] = [("style", "~/.local/share/nami/styles/"), ("style", "~/.local/share/nami/designs/"), ("theme", "~/.local/share/nami/themes/")];
/// The key of a style among a package's effects, and its group in the list.
pub const KEY: &str = "design";
/// The most one can be.
const FILE: u64 = 64 * 1024;

/// What a package's style or theme is, or why its file isn't one.
pub struct Look {
    pub kind: &'static str,
    /// Its file's name where it's installed, without .nami.
    pub id: String,
    /// Its file in the package.
    pub file: String,
    pub read: Result<Value, String>,
}

/// "style" (`design` until 0.56) or "theme", from a file's first word that isn't a comment.
pub fn kind_of(text: &str) -> Option<&'static str> {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("//"))?.split_whitespace().next()?;
    match first {
        "style" | "design" => Some("style"),
        "theme" => Some("theme"),
        _ => None,
    }
}

/// Its values, or its first mistake.
pub fn read(file: &Path, kind: &str) -> Result<Value, String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let m = std::fs::symlink_metadata(file).map_err(|_| format!("there's no {name}"))?;
    if !m.is_file() || m.len() > FILE {
        return Err(format!("{name} isn't a file of at most {} KB", FILE / 1024));
    }
    let text = std::fs::read_to_string(file).map_err(|e| format!("{name}: {e}"))?;
    if kind_of(&text) != Some(kind) {
        return Err(format!("{name} isn't a {kind}: it starts with {kind} \"Name\" {{"));
    }
    if let Some(d) = crate::look_files::problems(kind, &text).into_iter().find(|d| d.severity == Severity::Error) {
        return Err(format!("{name}, line {}: {}", d.line, d.message));
    }
    crate::yaml_text::from_str(&text).map_err(|m| format!("{name}, line {}: {}", m.line, m.message))
}

/// The kind and the name of what a path in `files` is, if it's a style's or a theme's.
pub fn placed(path: &str) -> Option<(&'static str, &str)> {
    let (kind, rest) = FOLDERS.iter().find_map(|(k, f)| Some((*k, path.strip_prefix(f)?)))?;
    let id = rest.strip_suffix(".nami")?;
    (!id.is_empty() && !id.starts_with('.') && !id.contains('/')).then_some((kind, id))
}

/// Those the package file `text`, in `dir`, installs.
pub fn of(dir: &Path, text: &str) -> Vec<Look> {
    let Ok(v): Result<Value, _> = crate::yaml_text::from_str(text) else { return Vec::new() };
    let mut out = Vec::new();
    for (path, file) in v.get("files").and_then(Value::as_mapping).into_iter().flatten() {
        let Some((kind, id)) = path.as_str().and_then(placed) else { continue };
        let source = file.get("source").and_then(Value::as_str).map(|s| s.trim_start_matches("./")).filter(|s| crate::components::inside(s));
        let read = match source {
            Some(s) => read(&dir.join(s), kind),
            None => Err(format!("{id}.nami isn't one of the package's files: {{ source ./{kind}.nami }}")),
        };
        out.push(Look { kind, id: id.to_string(), file: source.unwrap_or_default().to_string(), read });
    }
    out
}

/// What the list has of a package's design: its values, which it's drawn from.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub surface: String,
    pub line: String,
    pub shadow: String,
    pub corners: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub font: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub headings: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub switches: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sliders: String,
    /// The colors that come with it, by name; empty: it's drawn in those the person has.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub light: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dark: BTreeMap<String, String>,
}

pub fn listed(dir: &Path, text: &str) -> Option<Listed> {
    let all = of(dir, text);
    let design = all.iter().find(|l| l.kind == "style")?;
    let v = design.read.as_ref().ok()?;
    // (`none` reads as null, which isn't the same as nothing said.)
    let word = |key: &str, or: &str| match v.get(key) {
        Some(Value::Null) => "none".to_string(),
        w => w.and_then(Value::as_str).unwrap_or(or).to_string(),
    };
    let theme = all.iter().find(|l| l.kind == "theme").and_then(|l| l.read.as_ref().ok());
    let colors = |look: &str| -> BTreeMap<String, String> {
        theme.and_then(|t| t.get(look)).or_else(|| v.get("colors")?.get(look)).and_then(|c| c.as_mapping().cloned()).into_iter().flatten().filter_map(|(k, v)| Some((k.as_str()?.to_string(), v.as_str()?.to_string()))).collect()
    };
    Some(Listed {
        id: design.id.clone(),
        name: word("name", &design.id),
        surface: word("surface", "glass"),
        line: word("line", "fine"),
        shadow: word("shadow", "soft"),
        corners: v.get("corners").and_then(Value::as_f64).unwrap_or(1.),
        font: word("font", ""),
        headings: word("headings", ""),
        switches: word("switches", ""),
        sliders: word("sliders", ""),
        light: colors("light"),
        dark: colors("dark"),
    })
}

/// What it does, for the question before an install.
pub fn effect(dir: &Path, text: &str) -> Option<crate::effects::Effect> {
    let said = match listed(dir, text) {
        Some(d) => format!("style for namiOS's desktop: {}{}", d.name, if d.light.is_empty() { "" } else { ", with its colors" }),
        None if of(dir, text).is_empty() => return None,
        None => "colors for namiOS's desktop".into(),
    };
    let mut e = crate::effects::Effect::Setting { key: KEY.into(), text: said };
    crate::effects::as_written(&mut e);
    Some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: &str = "package night {\n\tfiles {\n\t\t~/.local/share/nami/styles/night.nami {\n\t\t\tsource ./style.nami\n\t\t}\n\t}\n}\n";

    fn folder(name: &str, design: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("nami-looks-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("style.nami"), design).unwrap();
        dir
    }

    #[test]
    fn a_packages_design_is_listed_with_its_values() {
        let dir = folder("listed", "style \"Night\" {\n\tsurface solid\n\tline none\n\tcorners 0.5\n\tsliders bar\n}\n");
        let l = listed(&dir, PACKAGE).unwrap();
        assert_eq!((l.id.as_str(), l.name.as_str(), l.surface.as_str(), l.line.as_str(), l.shadow.as_str(), l.corners), ("night", "Night", "solid", "none", "soft", 0.5));
        assert_eq!((l.switches.as_str(), l.sliders.as_str()), ("", "bar"));
        assert!(crate::components::alone(PACKAGE));
        assert_eq!(crate::components::problem(&dir, PACKAGE), None);
        assert_eq!(crate::components::effects(&dir, PACKAGE).len(), 1);
        assert_eq!(crate::components::files(&dir, PACKAGE)[0].0, "style.nami");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_that_isnt_a_design_isnt_listed() {
        let dir = folder("wrong", "style \"Night\" {\n\tsurface wood\n}\n");
        assert!(listed(&dir, PACKAGE).is_none());
        assert!(crate::components::problem(&dir, PACKAGE).unwrap().contains("line 2: surface is one of"));
        // Outside the package, or a link, isn't read.
        assert!(crate::components::problem(&dir, &PACKAGE.replace("./style.nami", "../style.nami")).is_some());
        std::os::unix::fs::symlink("/etc/passwd", dir.join("link.nami")).unwrap();
        assert!(crate::components::problem(&dir, &PACKAGE.replace("./style.nami", "./link.nami")).is_some());
        assert_eq!(placed("~/.local/share/nami/designs/a/b.nami"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
