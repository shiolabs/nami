//! `nami state`: the computer as nami knows it, in one document. Both setups, the system's
//! and yours, each with its file, the change in use and who made it, its packages with their
//! sources, its services as they run now and the files it wrote; then what's installed from
//! outside nami (crate::outside). What `nami status`, `list` and `history` each say a part
//! of, joined so an agent asks once.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{json, Value};

use crate::cmd::files::{personal_config, system_config};
use crate::index::Index;
use crate::profile::{self, Profiles};
use crate::store::Store;
use crate::{outside, query, tell};

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// One setup: None when nothing was ever applied for it and it has no file.
fn setup(store: &Store, p: &Profiles, index: Option<&Index>, default_file: PathBuf) -> Result<Option<Value>> {
    let current = p.current()?;
    let file = p.managed_config().ok().flatten().or_else(|| Some(default_file).filter(|f| f.exists()));
    if current.is_none() && file.is_none() {
        return Ok(None);
    }
    // The file as it is now against the one the change in use was made from.
    let pending = match (&file, current.as_ref().and_then(|m| m.config.as_ref())) {
        (Some(f), Some(snap)) => std::fs::read_to_string(f).ok().as_deref() != Some(snap.text.as_str()),
        (Some(_), None) => true,
        _ => false,
    };
    let packages: Vec<Value> = query::list(index, p)?
        .into_iter()
        .map(|i| json!({ "entry": i.attr, "version": i.version, "source": i.source.clone().unwrap_or_else(|| crate::plan::source_of(&i.attr)) }))
        .collect();
    let files: Vec<Value> = if p.is_system() {
        crate::etc::status(store.root(), &store.var_dir()).into_iter().map(|(path, changed)| json!({ "path": path, "changed": changed })).collect()
    } else {
        current.as_ref().and_then(|m| m.home.as_ref()).map(|h| h.files.iter().map(|f| json!({ "path": format!("~/{f}") })).collect()).unwrap_or_default()
    };
    Ok(Some(json!({
        "file": file,
        "pending": pending,
        "change": current.as_ref().map(|m| m.generation),
        "made": current.as_ref().map(|m| m.created),
        "by": current.as_ref().and_then(|m| m.by.clone()),
        "packages": packages,
        "services": crate::cmd::apply::services_status(p)?,
        "files": files,
    })))
}

/// Every entry a nami file lists or a change installed, for either setup.
pub fn listed(store: &Store) -> Vec<String> {
    let mut out = Vec::new();
    let personal = if profile::is_root() { None } else { Profiles::personal(store).ok() };
    for p in [Some(Profiles::system(store)), personal].into_iter().flatten() {
        out.extend(p.current_packages().unwrap_or_default().into_iter().map(|e| e.attr));
    }
    for f in [system_config(), personal_config()] {
        if let Ok(c) = crate::config::load_quietly(&f) {
            out.extend(c.packages);
        }
    }
    out
}

/// What's installed from outside nami and in no nami file.
pub fn outside(store: &Store, index: Option<&Index>) -> Vec<outside::Outside> {
    let root = store.root();
    let dpkg = root.join("var/lib/dpkg/status");
    // apt's are matched against the catalog: only where there's an apt, and a catalog.
    let apt = match index.filter(|_| !crate::index::MAC && dpkg.is_file()) {
        Some(i) => {
            let stamp = outside::stamp(&[dpkg, root.join("var/lib/apt/extended_states"), crate::layout::catalog(&store.var_dir()).join("index.json")]);
            let kept = crate::new::cache_home().map(|c| c.join("nami/outside-apt.json"));
            outside::apt_kept(kept.as_deref(), &stamp, || outside::apt(root, &crate::import::moving::Apps::new(Some(i))))
        }
        None => Vec::new(),
    };
    outside::find(root, &home(), apt, &listed(store))
}

fn os_name(root: &Path) -> String {
    if crate::index::MAC {
        return "macOS".into();
    }
    std::fs::read_to_string(root.join("etc/os-release")).ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))).unwrap_or_else(|| "Linux".into())
}

pub fn gather(store: &Store) -> Result<Value> {
    let index = Index::load(store).ok();
    let system = Profiles::system(store);
    let user = if profile::is_root() { None } else { Profiles::personal(store).ok() };
    Ok(json!({
        "nami": env!("CARGO_PKG_VERSION"),
        "os": { "name": os_name(store.root()), "system": crate::index::SYSTEM, "nami_os": crate::nami_os::here() },
        "system": setup(store, &system, index.as_ref(), system_config())?,
        "user": match &user {
            Some(p) => setup(store, p, index.as_ref(), personal_config())?.map(|mut v| {
                v["name"] = json!(std::env::var("USER").unwrap_or_default());
                v
            }),
            None => None,
        },
        "outside": outside(store, index.as_ref()),
    }))
}

fn card(title: &str, s: &Value, now: u64, out: &mut Vec<String>) {
    let count = |key: &str| s[key].as_array().map_or(0, Vec::len);
    let mut head = vec![title.to_string()];
    if let Some(f) = s["file"].as_str() {
        head.push(f.to_string());
    }
    match (s["change"].as_u64(), s["made"].as_u64()) {
        (Some(g), Some(made)) => head.push(format!("change {g}, {}", tell::ago(made, now))),
        _ => head.push("nothing applied yet".into()),
    }
    if let Some(agent) = s["by"]["agent"].as_str() {
        head.push(format!("by {agent}"));
    }
    out.push(head.join(" · "));
    let services = s["services"].as_array().cloned().unwrap_or_default();
    let failed = services.iter().filter(|u| u["state"] == "failed").count();
    let changed = s["files"].as_array().into_iter().flatten().filter(|f| f["changed"] == true).count();
    let mut line = vec![tell::count(count("packages"), "package", "packages")];
    if !services.is_empty() {
        line.push(format!("{}{}", tell::count(services.len(), "service", "services"), if failed > 0 { format!(" ({failed} failed)") } else { String::new() }));
    }
    if count("files") > 0 {
        line.push(format!("{}{}", tell::count(count("files"), "file", "files"), if changed > 0 { format!(" ({changed} changed by hand)") } else { String::new() }));
    }
    out.push(format!("  {}", line.join(" · ")));
    if s["pending"] == true {
        out.push("  ⚠ The file has changes not applied yet".into());
    }
}

/// The document in a few lines, for a person; `--json` is the document.
pub fn in_words(v: &Value, now: u64) -> String {
    let mut out = Vec::new();
    for (title, key) in [("System", "system"), ("Yours", "user")] {
        if !v[key].is_null() {
            card(title, &v[key], now, &mut out);
        }
    }
    if out.is_empty() {
        out.push("Nothing set up with nami yet · nami install <app>".into());
    }
    if let Some(found) = v["outside"].as_array().filter(|f| !f.is_empty()) {
        out.push(format!("From outside nami · {}", tell::count(found.len(), "program", "programs")));
        for o in found {
            let entries: Vec<&str> = o["entries"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let to = if entries.is_empty() { "not in nami's sources".to_string() } else { format!("nami has it: {}", entries.join(" ")) };
            out.push(format!("  {} · {} · {to}", o["name"].as_str().unwrap_or_default(), o["by"].as_str().unwrap_or_default()));
        }
        if found.iter().any(|o| o["entries"].as_array().is_some_and(|e| !e.is_empty())) {
            out.push("  nami adopt installs them with nami and lists them in your file".into());
        }
    }
    out.push("All of it as data: nami state --json".into());
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_in_words() {
        let v = json!({
            "system": { "file": "/etc/nami/system.nami.yaml", "pending": false, "change": 14, "made": 1000, "packages": [{}, {}],
                        "services": [{ "unit": "a.service", "state": "active" }, { "unit": "b.service", "state": "failed" }],
                        "files": [{ "path": "/etc/hosts", "changed": true }, { "path": "/etc/motd", "changed": false }] },
            "user": { "file": "/home/ada/.config/nami/user.nami.yaml", "pending": true, "change": 3, "made": 1000 + 86400 * 2, "by": { "agent": "claude-code" },
                      "packages": [{}], "services": [], "files": [] },
            "outside": [{ "name": "htop", "by": "apt", "entries": ["htop"] }, { "name": "thing", "by": "apt", "entries": [] }],
        });
        let said = in_words(&v, 1000 + 86400 * 3);
        assert_eq!(
            said,
            "System · /etc/nami/system.nami.yaml · change 14, 3 days ago\n  2 packages · 2 services (1 failed) · 2 files (1 changed by hand)\n\
             Yours · /home/ada/.config/nami/user.nami.yaml · change 3, yesterday · by claude-code\n  1 package\n  ⚠ The file has changes not applied yet\n\
             From outside nami · 2 programs\n  htop · apt · nami has it: htop\n  thing · apt · not in nami's sources\n  nami adopt installs them with nami and lists them in your file\n\
             All of it as data: nami state --json\n"
        );
        assert_eq!(in_words(&json!({ "system": null, "user": null, "outside": [] }), 0), "Nothing set up with nami yet · nami install <app>\nAll of it as data: nami state --json\n");
        // Nothing nami could install: no word of nami adopt.
        let none = in_words(&json!({ "outside": [{ "name": "thing", "by": "apt", "entries": [] }] }), 0);
        assert!(none.contains("thing · apt · not in nami's sources") && !none.contains("nami adopt"), "{none}");
    }
}
