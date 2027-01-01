//! A nami file's `~/` files, env, aliases and shell lines: your dotfiles and
//! program settings, as YAML.
//!
//! ```yaml
//! env: { EDITOR: nvim }
//! aliases: { ll: ls -la }
//! shell:                       # lines for interactive shells' startup
//!   zsh: |
//!     eval "$(starship init zsh)"
//! files:
//!   ~/.gitconfig:                   # nested YAML -> the file's own format
//!     user: { name: Ada, email: ada@example.org }
//!   ~/.vimrc: |                     # text -> the file, as is
//!     set number
//!   ~/.config/nvim: { source: ./files/nvim }   # a file or dir from your repo
//! ```
//!
//! A file's format follows its name (.json, .toml, .yaml, .ini/.conf/.cfg, gitconfig, .env).
//! The rendered files are one store path per generation and `~/<file>` links into the active
//! profile, so `nami undo` brings old configs back. A `source:` inside your home is linked
//! to directly, so edits are live. A file in the way is kept as `<file>.nami-backup`.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

use crate::store::{write_atomic, Store};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Home {
    /// Environment variables for shells and the graphical session; a value
    /// can be a secret (`!secret ...`).
    #[serde(default, deserialize_with = "crate::yaml_text::text_map")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    /// The person's macOS preferences, by domain and key: their file's `settings`, on a Mac
    /// (src/cmd/apply.rs mac_only).
    #[serde(skip)]
    pub defaults: crate::settings::Settings,
    /// `bash`/`zsh`/`fish` -> lines run at the end of that interactive shell's startup.
    #[serde(default)]
    pub shell: BTreeMap<String, String>,
    /// `zsh` or `fish`: the shell your terminals open. Interactive bash hands over to it
    /// (no root, no chsh); while it isn't installed, bash stays.
    #[serde(default, rename = "login-shell")]
    pub login_shell: Option<String>,
    /// Whether an installed program's settings file, once it writes one, moves into home/
    /// beside your nami file and is linked back (true unless said otherwise).
    #[serde(default, rename = "keep-settings")]
    pub keep_settings: Option<bool>,
    #[serde(default)]
    pub files: Mapping,
}

/// A file with a secret in it, kept sealed and written into ~ on activation, private.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretFile {
    pub rel: String,
    pub content: Value,
    pub mode: u32,
}

impl SecretFile {
    pub fn render(&self, keys: &crate::secrets::Keys) -> Result<Vec<u8>> {
        render_secret(&self.rel, &keys.reveal_value(&self.content)?)
    }
}

pub fn render_secret(rel: &str, content: &Value) -> Result<Vec<u8>> {
    Ok(match content {
        Value::String(s) => s.clone().into_bytes(),
        Value::Mapping(_) | Value::Sequence(_) => render(rel, content)?.into_bytes(),
        _ => bail!("expected text or settings"),
    })
}

pub fn secret_file(rel: &str, value: &Value) -> Result<SecretFile> {
    let mut content = value;
    let mut mode = 0o600;
    if let Value::Mapping(m) = value {
        if m.contains_key("content") && crate::etc::is_options(m) {
            crate::etc::check_options(value, true)?;
            content = &m["content"];
            mode = crate::etc::mode_of(m)?.unwrap_or(mode);
        }
        ensure!(!m.contains_key("source") && !m.contains_key("mutable"), "a file with a secret in it is written by nami each time (no source: or mutable:)");
    }
    fn stand_in(v: &Value) -> Value {
        match v {
            Value::String(s) if crate::secrets::marked(s).is_some() => Value::String("secret".into()),
            Value::Mapping(m) => Value::Mapping(m.iter().map(|(k, v)| (k.clone(), stand_in(v))).collect()),
            Value::Sequence(s) => Value::Sequence(s.iter().map(stand_in).collect()),
            other => other.clone(),
        }
    }
    render_secret(rel, &stand_in(content))?;
    Ok(SecretFile { rel: rel.to_string(), content: content.clone(), mode })
}

/// A generation's home: the store path with the rendered files, and the top-level entries
/// linked into ~.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HomeState {
    pub path: String,
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mutable: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modes: BTreeMap<String, u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_files: Vec<SecretFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_env: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: crate::settings::Settings,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub defaults: crate::settings::Settings,
}

/// Render `home` and add it to the store. Secrets are only checked here, never written.
pub fn build(store: &Store, home: &Home, base: &Path, settings: crate::settings::Settings) -> Result<HomeState> {
    for (domain, keys) in &home.defaults {
        for (key, value) in keys {
            crate::mac_defaults::check(domain, key, value)?;
        }
    }
    let dir = store.cache_dir().join(format!("home-build-{}", std::process::id()));
    if dir.exists() {
        crate::store::remove_tree(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    let result = (|| {
        let (mut files, mut mutable, mut secret_files, mut modes) = (Vec::new(), Vec::new(), Vec::new(), BTreeMap::new());
        let keys = crate::secrets::Keys::mine();
        let home_dir = crate::sys::home().unwrap_or_default();
        for (key, value) in &home.files {
            let rel = key.as_str().ok_or_else(|| anyhow!("`files`: each is a path, like ~/.config/app/settings.toml"))?;
            let rel = check_rel(rel)?;
            if crate::secrets::contains(value) {
                let sf = secret_file(&rel, value).with_context(|| format!("files: ~/{rel}"))?;
                // It must open here; it's opened again (in memory) on activation.
                sf.render(&keys).map_err(|e| anyhow!("files: ~/{rel}: can't open its secret: {e:#}; {}", crate::secrets::access_hint()))?;
                secret_files.push(sf);
                continue;
            }
            let dest = dir.join(&rel);
            fs::create_dir_all(dest.parent().unwrap())?;
            let (value, is_mutable, mode) = unwrap_options(value).with_context(|| format!("files: ~/{rel}"))?;
            if let (Some(mode), false) = (mode, is_mutable) {
                // A file with its own mode is written in place, like one with a secret.
                let content = match value {
                    Value::Mapping(m) if m.contains_key("source") => {
                        let src = m["source"].as_str().ok_or_else(|| anyhow!("files: ~/{rel}: `source` is a path"))?;
                        let text = fs::read_to_string(base.join(src)).map_err(|e| anyhow!("files: ~/{rel}: `mode` needs a text file in `source` ({src}: {e})"))?;
                        Value::String(text)
                    }
                    v => v.clone(),
                };
                render_secret(&rel, &content).with_context(|| format!("files: ~/{rel}"))?;
                secret_files.push(SecretFile { rel, content, mode });
                continue;
            }
            if let Some(mode) = mode.filter(|_| is_mutable) {
                modes.insert(rel.clone(), mode);
            }
            if let Some(src) = live_source(value, base, &home_dir).filter(|_| !is_mutable) {
                // A source in your home (a config repo's checkout) is linked, so edits are live.
                symlink(&src, &dest).with_context(|| format!("files: ~/{rel}"))?;
                files.push(rel);
                continue;
            }
            write_entry(&dest, &rel, value, base).with_context(|| format!("files: ~/{rel}"))?;
            if is_mutable {
                mutable.push(rel.clone());
            }
            files.push(rel);
        }
        for (rel, text) in env_files(home) {
            ensure!(!files.contains(&rel), "files: ~/{rel} clashes with what `environment`, `aliases` and `shell` generate");
            fs::create_dir_all(dir.join(&rel).parent().unwrap())?;
            fs::write(dir.join(&rel), text)?;
            files.push(rel);
        }
        let mut secret_env = Vec::new();
        for (k, v) in &home.env {
            if crate::secrets::marked(v).is_some() {
                env_secret(&keys, k, v)?;
                secret_env.push((k.clone(), v.clone()));
            }
        }
        files.sort();
        mutable.sort();
        let path = store.add_path(&dir, "home-files")?;
        Ok(HomeState { path, files, mutable, modes, secret_files, secret_env, settings, defaults: home.defaults.clone() })
    })();
    crate::store::remove_tree(&dir)?;
    result
}

pub fn check_rel(rel: &str) -> Result<String> {
    let p = Path::new(rel);
    ensure!(!rel.is_empty() && p.is_relative(), "files: ~/{rel}: must be a path relative to your home directory");
    for c in p.components() {
        ensure!(matches!(c, Component::Normal(_)), "files: ~/{rel}: no '..' or '.' allowed");
    }
    Ok(p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

/// A home file's options (see [`crate::etc::OPTIONS`]), only with `content:` or `source:`, so
/// a settings file may have a `mode:` key of its own.
pub fn unwrap_options(value: &Value) -> Result<(&Value, bool, Option<u32>)> {
    let Value::Mapping(m) = value else { return Ok((value, false, None)) };
    if !crate::etc::is_options(m) {
        return Ok((value, false, None));
    }
    crate::etc::check_options(value, true)?;
    let mutable = m.get("mutable").and_then(Value::as_bool).unwrap_or(false);
    let mode = crate::etc::mode_of(m)?;
    match m.get("content") {
        Some(c) => Ok((c, mutable, mode)),
        None => Ok((value, mutable, mode)),
    }
}

/// A `{ source: ./x }` in your home: its real path, to link to. One from elsewhere is copied.
fn live_source(value: &Value, base: &Path, home: &Path) -> Option<std::path::PathBuf> {
    let Value::Mapping(m) = value else { return None };
    let src = m.get("source")?.as_str().filter(|_| m.len() == 1)?;
    let real = fs::canonicalize(base.join(src)).ok()?;
    let home = fs::canonicalize(home).ok()?;
    (real.starts_with(&home) && !real.starts_with(home.join(".cache"))).then_some(real)
}

pub fn write_entry(dest: &Path, rel: &str, value: &Value, base: &Path) -> Result<()> {
    match value {
        Value::String(text) => Ok(fs::write(dest, text)?),
        Value::Mapping(m) if m.contains_key("source") && m.keys().all(|k| k.as_str().is_some_and(|k| crate::etc::OPTIONS.contains(&k))) => {
            let src = m["source"].as_str().ok_or_else(|| anyhow!("source must be a path"))?;
            let src = base.join(src);
            copy_tree(&src, dest).with_context(|| format!("copying {}", src.display()))
        }
        Value::Mapping(_) | Value::Sequence(_) => Ok(fs::write(dest, render(rel, value)?)?),
        Value::Tagged(t) => write_entry(dest, rel, &t.value, base),
        other => bail!("text, settings or `source`, not {}", crate::yaml_text::scalar_text(other).unwrap_or_else(|| "this".into())),
    }
}

/// Where `{program.<name>}` points: the profile's bin, in your home for a person's file, nami's
/// own for the computer's. Paths that stay the same from one change to the next.
pub fn program_dir(person: bool) -> String {
    if person {
        format!("{}/.local/state/nami/profile/bin", std::env::var("HOME").unwrap_or_default().trim_end_matches('/'))
    } else {
        format!("/{}/profiles/default/bin", crate::migrate::VAR)
    }
}

/// `{program.gopls}` in the text and settings of a loaded file's `files:`, as the program's
/// path in the profile ([`program_dir`]). Files from `source:` (and home/'s) are linked or
/// copied unchanged. `${program.x}` is a template's own, left alone.
pub fn program_paths(value: &mut Value, person: bool) {
    fn fill(v: &mut Value, dir: &str) {
        match v {
            Value::String(s) => {
                if let Some(new) = with_programs(s, dir) {
                    *s = new;
                }
            }
            Value::Mapping(m) => m.values_mut().for_each(|v| fill(v, dir)),
            Value::Sequence(l) => l.iter_mut().for_each(|v| fill(v, dir)),
            Value::Tagged(t) => fill(&mut t.value, dir),
            _ => {}
        }
    }
    let Some(files) = value.get_mut("files").and_then(Value::as_mapping_mut) else { return };
    let dir = program_dir(person);
    for v in files.values_mut() {
        if v.as_mapping().is_some_and(|m| m.contains_key("source") && crate::etc::is_options(m)) {
            continue;
        }
        fill(v, &dir);
    }
}

/// `text` with each `{program.<name>}` as `<dir>/<name>`; None when it has none.
pub fn with_programs(text: &str, dir: &str) -> Option<String> {
    const OPEN: &str = "{program.";
    if !text.contains(OPEN) {
        return None;
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        let after = &rest[at + OPEN.len()..];
        let name_len = after.find(|c: char| !(c.is_ascii_alphanumeric() || "._+-".contains(c))).unwrap_or(after.len());
        let name = &after[..name_len];
        let templated = rest[..at].ends_with('$');
        out += &rest[..at];
        if !templated && !name.is_empty() && !name.starts_with('.') && after[name_len..].starts_with('}') {
            out += &format!("{dir}/{name}");
            rest = &after[name_len + 1..];
        } else {
            out += OPEN;
            rest = after;
        }
    }
    out += rest;
    Some(out)
}

pub fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dest)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dest.join(e.file_name()))?;
        }
    } else if meta.file_type().is_symlink() {
        symlink(fs::read_link(src)?, dest)?;
    } else {
        fs::copy(src, dest)?;
    }
    Ok(())
}

/// Whether a file must be written as settings, never as text: formats nami reads and writes
/// itself (JSON, TOML, YAML, INI, gitconfig). `.conf`, `.cfg` and `.env` are many formats
/// under one name, so they may be either.
pub fn settings_only(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    name == ".gitconfig" || name == "gitconfig" || rel.ends_with("git/config") || matches!(ext.as_str(), "json" | "toml" | "yaml" | "yml" | "ini" | "nami")
}

pub fn as_settings_hint(rel: &str) -> String {
    format!("{rel} is a format nami writes itself: give its settings in `{{ }}`, or keep the file in your repo and point at it with `source ./...`")
}

pub const OLD_COMPONENT: &str = "a component's bar and widget can't run a command, so namiOS doesn't show it";
pub const OLD_COMPONENT_HINT: &str = "Write it with data and functions (nami component new makes one), or take it out.";

/// Whether it's a component whose bar or widget runs a command, as they did before 0.52. namiOS lists
/// it as one that can't run; a setup that has it still applies.
pub fn old_component(rel: &str, value: &Value) -> bool {
    ["/component.nami", "/plugin.nami"].iter().any(|f| rel.ends_with(f)) && ["bar", "widget"].iter().any(|k| value.get(k).and_then(|b| b.get("run")).is_some_and(Value::is_string))
}

pub fn render(rel: &str, value: &Value) -> Result<String> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let git = name == ".gitconfig" || name == "gitconfig" || rel.ends_with("git/config");
    match ext.as_str() {
        _ if git => ini(value, true),
        "json" => Ok(serde_json::to_string_pretty(value)? + "\n"),
        "toml" => Ok(toml::to_string_pretty(value).map_err(|e| anyhow!("can't write as TOML: {e}"))?),
        "yaml" | "yml" => Ok(serde_yaml::to_string(value)?),
        "ini" | "conf" | "cfg" | "nmconnection" => ini(value, false),
        "env" => env_file(value),
        // One of nami's own (a component's component.nami, a theme), in its language.
        "nami" => {
            if old_component(rel, value) {
                return Ok(serde_yaml::to_string(value)?);
            }
            let stem = name.trim_end_matches(".nami");
            let folder = rel.rsplit('/').nth(1).unwrap_or(stem);
            let (kind, title) = match stem {
                "component" | "plugin" => ("component", folder),
                "package" | "project" => (stem, folder),
                "system" | "user" => (stem, ""),
                _ if folder == "themes" => ("theme", stem),
                _ if ["styles", "designs"].contains(&folder) => ("style", stem),
                _ => ("setup", stem),
            };
            crate::convert::convert_in(&serde_yaml::to_string(value)?, kind, title, None)
        }
        _ => bail!("can't tell which format {rel} uses from its name; give its contents as text in backticks instead"),
    }
}

fn scalar(v: &Value) -> Result<String> {
    Ok(match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Null => String::new(),
        Value::Tagged(t) => scalar(&t.value)?,
        other => bail!("a plain value (text, a number or true/false), not {}", if other.is_mapping() { "a map" } else if other.is_sequence() { "a list" } else { "this" }),
    })
}

/// INI. Maps of maps become git-style subsections (`[remote "origin"]`); lists repeat the key.
fn ini(value: &Value, git: bool) -> Result<String> {
    let map = value.as_mapping().ok_or_else(|| anyhow!("INI settings must be a map of sections"))?;
    let mut out = String::new();
    let indent = if git { "\t" } else { "" };
    let quote = |s: String| -> String {
        if git && (s.starts_with(' ') || s.ends_with(' ') || s.contains(['#', ';', '"', '\\'])) {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        } else {
            s
        }
    };
    let emit = |out: &mut String, header: String, body: &Mapping| -> Result<Vec<(String, Mapping)>> {
        let mut subs = Vec::new();
        let mut lines = String::new();
        for (k, v) in body {
            let k = scalar(k)?;
            match v {
                Value::Mapping(m) => subs.push((k, m.clone())),
                Value::Sequence(items) => {
                    for i in items {
                        lines += &format!("{indent}{k} = {}\n", quote(scalar(i)?));
                    }
                }
                v => lines += &format!("{indent}{k} = {}\n", quote(scalar(v)?)),
            }
        }
        if !lines.is_empty() || subs.is_empty() {
            out.push_str(&header);
            out.push_str(&lines);
        }
        Ok(subs)
    };
    for (k, v) in map {
        match v {
            Value::Mapping(_) => {}
            Value::Sequence(items) => {
                for i in items {
                    out += &format!("{} = {}\n", scalar(k)?, quote(scalar(i)?));
                }
            }
            v => out += &format!("{} = {}\n", scalar(k)?, quote(scalar(v)?)),
        }
    }
    for (section, v) in map {
        let Value::Mapping(body) = v else { continue };
        let section = scalar(section)?;
        let subs = emit(&mut out, format!("[{section}]\n"), body)?;
        for (sub, body) in subs {
            let header = if git { format!("[{section} \"{sub}\"]\n") } else { format!("[{section}.{sub}]\n") };
            let deeper = emit(&mut out, header, &body)?;
            ensure!(deeper.is_empty(), "[{section}] {sub}: INI can't nest that deep");
        }
    }
    Ok(out)
}

fn env_file(value: &Value) -> Result<String> {
    let map = value.as_mapping().ok_or_else(|| anyhow!(".env settings must be a map"))?;
    let mut out = String::new();
    for (k, v) in map {
        let v = scalar(v)?;
        let v = if v.contains(|c: char| c.is_whitespace() || "\"'$#".contains(c)) { format!("\"{}\"", v.replace('"', "\\\"")) } else { v };
        out += &format!("{}={v}\n", scalar(k)?);
    }
    Ok(out)
}

pub const SHELLS: &[&str] = &["bash", "zsh", "fish"];

/// `nami_share <path>...`: the first existing `share/<path>` of an installed package (your
/// apps first, then the computer's), so `home.shell` can source a component without a store path.
fn nami_share_sh() -> String {
    format!(
        r#"nami_share() {{
  for __nami_p in "$@"; do
    for __nami_d in "$HOME/.local/state/nami/profile/share" {}/profiles/default/share /run/current-system/sw/share; do
      if [ -e "$__nami_d/$__nami_p" ]; then printf '%s\n' "$__nami_d/$__nami_p"; unset __nami_d __nami_p; return 0; fi
    done
  done
  unset __nami_d __nami_p; echo "nami_share: no share/$1 in your apps (is its package in your nami file?)" >&2; return 1
}}
"#,
        crate::migrate::here().display()
    )
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn shell_files(home: &Home) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for (sh, text) in &home.shell {
        let mut text = if text.ends_with('\n') || text.is_empty() { text.clone() } else { format!("{text}\n") };
        // Aliases again after these lines: what they load (oh-my-zsh, a distro's bashrc)
        // defines its own `ll`, and yours should win.
        if !home.aliases.is_empty() {
            text += "# your aliases, over what the lines above defined\n";
            for (k, v) in &home.aliases {
                text += &if sh == "fish" { format!("alias {k} {}\n", sh_quote(v)) } else { format!("alias {k}={}\n", sh_quote(v)) };
            }
        }
        let head = "# generated by nami from your nami file (home.shell); interactive shells only\n";
        match sh.as_str() {
            "fish" => files.push((".config/fish/conf.d/nami-shell.fish".to_string(), format!("{head}{}if status is-interactive\n{text}end\n", if crate::index::MAC { crate::mac_shells::fallback_fish() } else { "" }))),
            _ => files.push((format!(".config/nami/shell.{sh}"), format!("{head}{}{}{text}", if crate::index::MAC { crate::mac_shells::fallback() } else { "" }, nami_share_sh()))),
        }
    }
    if let Some(sh) = home.login_shell.as_deref().filter(|s| LOGIN_SHELLS.contains(s)) {
        files.push((LOGIN_FILE.to_string(), login_script(sh)));
    }
    files
}

pub const LOGIN_SHELLS: &[&str] = &["zsh", "fish"];
const LOGIN_FILE: &str = ".config/nami/login.bash";

/// Sourced at the end of ~/.bashrc: an interactive bash becomes `sh`. A bash started from it
/// stays bash (NAMI_LOGIN_SHELL is set), and without `sh` installed nothing happens, so you
/// can always get in.
fn login_script(sh: &str) -> String {
    format!("# generated by nami from your nami file (home.login-shell): terminals open {sh}\n{}", login_switch(sh))
}

/// Turns an interactive bash into `sh`, unless it was started from it.
pub fn login_switch(sh: &str) -> String {
    format!(
        r#"case $- in
  *i*)
    if [ -z "${{NAMI_LOGIN_SHELL:-}}" ] && __nami_sh=$(command -v {sh}); then
      export NAMI_LOGIN_SHELL={sh}
      if shopt -q login_shell; then exec "$__nami_sh" -l; else exec "$__nami_sh"; fi
    fi
    unset __nami_sh
    ;;
esac
"#
    )
}

/// A home.env value for sh: as written, except that `$VAR` / `${VAR}` in it
/// are other variables (`$HOME/bin`), as in NixOS and home-manager.
pub fn env_sh(v: &str) -> String {
    if v.contains('$') {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`"))
    } else {
        format!("'{}'", v.replace('\'', "'\\''"))
    }
}

fn env_fish(v: &str) -> String {
    if v.contains('$') {
        let mut out = String::new();
        let mut rest = v;
        while let Some(i) = rest.find("${") {
            out += &rest[..i];
            match rest[i + 2..].find('}') {
                Some(j) => {
                    out += &format!("{{${}}}", &rest[i + 2..i + 2 + j]);
                    rest = &rest[i + 3 + j..];
                }
                None => {
                    out += &rest[i..];
                    rest = "";
                }
            }
        }
        out += rest;
        format!("\"{}\"", out.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        format!("'{}'", v.replace('\'', "'\\''"))
    }
}

fn env_files(home: &Home) -> Vec<(String, String)> {
    let shell = shell_files(home);
    if home.env.is_empty() && home.aliases.is_empty() {
        return shell;
    }
    let mut sh = String::from("# generated by nami from your nami file (env, aliases)\n");
    let mut fish = sh.clone();
    if crate::index::MAC {
        sh += crate::mac_shells::fallback();
        fish += crate::mac_shells::fallback_fish();
    }
    for (k, v) in &home.env {
        if crate::secrets::marked(v).is_none() {
            sh += &format!("export {k}={}\n", env_sh(v));
            fish += &format!("set -gx {k} {}\n", env_fish(v));
        }
    }
    if home.env.values().any(|v| crate::secrets::marked(v).is_some()) {
        sh += "[ -r \"$HOME/.config/nami/secrets.env\" ] && . \"$HOME/.config/nami/secrets.env\"\n";
        fish += "test -r \"$HOME/.config/nami/secrets.fish\"; and source \"$HOME/.config/nami/secrets.fish\"\n";
    }
    for (k, v) in &home.aliases {
        sh += &format!("alias {k}={}\n", sh_quote(v));
        fish += &format!("alias {k} {}\n", sh_quote(v));
    }
    let mut files = vec![
        (".config/nami/env.sh".to_string(), sh),
        (".config/fish/conf.d/nami-home.fish".to_string(), fish),
    ];
    if !home.env.is_empty() {
        let mut d = String::from("# generated by nami from your nami file (env)\n");
        for (k, v) in &home.env {
            if crate::secrets::marked(v).is_none() {
                d += &format!("{k}={v}\n");
            }
        }
        files.push((".config/environment.d/60-nami-home.conf".to_string(), d));
    }
    files.extend(shell);
    files
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Managed {
    #[serde(default)]
    mutable: bool,
    /// Mutable files: the hash of what nami last wrote, to tell whether it changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    written: Option<String>,
    /// Mutable files: the spec they were written from, to merge a later spec change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spec: Option<String>,
    #[serde(default)]
    secret: bool,
    /// A file linked from your repo (`source:`): the repo's file, with its text then in
    /// `spec`, so what an app saves over the link can go back into it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    linked: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Drift {
    pub file: String,
    pub changes: Vec<crate::drift::Change>,
    pub whole: bool,
    /// A file linked from your repo that an app saved as a file of its own: the repo's file
    /// its changes go into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
}

pub fn drift(home_dir: &Path, link_base: &Path) -> Result<Vec<Drift>> {
    let state_file = home_dir.join(".local/state/nami/home-files.json");
    let managed: BTreeMap<String, Managed> = fs::read(&state_file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let mut out = Vec::new();
    for (rel, m) in &managed {
        let Some(repo) = m.linked.as_deref().map(Path::new) else { continue };
        let dest = home_dir.join(rel);
        if check_rel(rel).is_err() || linked_source(&link_base.join(rel), home_dir).as_deref() != Some(repo) || !dest.symlink_metadata().is_ok_and(|x| x.is_file()) {
            continue;
        }
        let (Ok(mine), Ok(now)) = (fs::read_to_string(repo), fs::read_to_string(&dest)) else { continue };
        let into = Some(shown(home_dir, repo));
        match (crate::drift::parse(rel, &mine), crate::drift::parse(rel, &now)) {
            (Ok(Some(a)), Ok(Some(b))) => out.push(Drift { file: rel.clone(), changes: crate::drift::diff(&a, &b), whole: false, into }),
            _ => out.push(Drift { file: rel.clone(), changes: Vec::new(), whole: mine != now, into }),
        }
    }
    for (rel, _) in managed.iter().filter(|(_, m)| m.mutable) {
        let (Ok(spec), Ok(now)) = (fs::read_to_string(link_base.join(rel)), fs::read_to_string(home_dir.join(rel))) else { continue };
        if spec == now {
            continue;
        }
        let parsed = (crate::drift::parse(rel, &spec), crate::drift::parse(rel, &now));
        match parsed {
            (Ok(Some(a)), Ok(Some(b))) => {
                let changes = crate::drift::diff(&a, &b);
                if !changes.is_empty() {
                    out.push(Drift { file: rel.clone(), changes, whole: false, into: None });
                }
            }
            _ => out.push(Drift { file: rel.clone(), changes: Vec::new(), whole: true, into: None }),
        }
    }
    Ok(out)
}

pub fn undo(home_dir: &Path, link_base: &Path, rel: &str) -> Result<()> {
    let state_file = home_dir.join(".local/state/nami/home-files.json");
    let mut managed: BTreeMap<String, Managed> = fs::read(&state_file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    // Linked from your repo, saved over by an app: the app's file is kept aside, the link comes back.
    if let Some(repo) = managed.get(rel).and_then(|m| m.linked.as_deref())
        && linked_source(&link_base.join(rel), home_dir).as_deref() == Some(Path::new(repo))
        && home_dir.join(rel).symlink_metadata().is_ok_and(|x| x.is_file())
    {
        let dest = home_dir.join(rel);
        let backup = free_backup(&dest);
        fs::rename(&dest, &backup)?;
        symlink(link_base.join(rel), &dest)?;
        crate::say!("~/{rel} is linked to {} again; what the app saved is in {}", shown(home_dir, Path::new(repo)), shown(home_dir, &backup));
        return Ok(());
    }
    let m = managed.get_mut(rel).filter(|m| m.mutable).ok_or_else(|| anyhow!("~/{rel} isn't an editable settings file from your spec"))?;
    let target = link_base.join(rel);
    let dest = home_dir.join(rel);
    if dest.symlink_metadata().is_ok() {
        remove(&dest)?;
    }
    copy_writable(&target, &dest)?;
    m.written = hash(&dest);
    write_atomic(&state_file, &serde_json::to_vec_pretty(&managed)?)
}

/// Whether ~/`rel` is there and not nami's: a package's file in its place moves it aside.
pub fn is_own(home_dir: &Path, rel: &str) -> bool {
    let managed: BTreeMap<String, Managed> = fs::read(home_dir.join(".local/state/nami/home-files.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    home_dir.join(rel).symlink_metadata().is_ok() && !managed.keys().any(|k| place(home_dir, k) == place(home_dir, rel))
}

/// Make ~ match `files`. Most are links into the active profile, so switching generations
/// updates them all at once; `mutable` ones are editable copies. What the previous activation
/// managed and this one doesn't is removed.
pub fn activate(home_dir: &Path, link_base: &Path, state: Option<&HomeState>) -> Result<()> {
    activate_with(home_dir, link_base, state, &crate::secrets::Keys::mine())
}

fn activate_with(home_dir: &Path, link_base: &Path, state: Option<&HomeState>, keys: &crate::secrets::Keys) -> Result<()> {
    let empty = Vec::new();
    let files = state.map(|h| &h.files).unwrap_or(&empty);
    let mutable = state.map(|h| &h.mutable).unwrap_or(&empty);
    let no_modes = BTreeMap::new();
    let modes = state.map(|h| &h.modes).unwrap_or(&no_modes);
    let secret_files: Vec<&SecretFile> = state.map(|h| h.secret_files.iter().collect()).unwrap_or_default();
    // Each a place in your home: a recorded path that climbs out of it is refused.
    for rel in files.iter().chain(mutable).chain(modes.keys()).chain(secret_files.iter().map(|s| &s.rel)) {
        check_rel(rel)?;
    }
    let state_file = home_dir.join(".local/state/nami/home-files.json");
    // (tray's list, in a home nami hasn't moved yet.)
    let read = fs::read(&state_file).or_else(|_| fs::read(home_dir.join(".local/state/tray/home-files.json")));
    let previous: BTreeMap<String, Managed> = match read {
        Ok(d) => serde_json::from_slice(&d)
            .or_else(|_| serde_json::from_slice::<Vec<String>>(&d).map(|v| v.into_iter().map(|f| (f, Managed { mutable: false, written: None, spec: None, secret: false, linked: None })).collect()))
            .unwrap_or_default(),
        Err(_) => BTreeMap::new(),
    };
    // Keyed by place in ~: tray's ~/.config/tray/... is ~/.config/nami/... now through a link,
    // and one file under two names must never be removed as "the old one".
    let previous: BTreeMap<String, (String, Managed)> = previous.into_iter().filter(|(rel, _)| check_rel(rel).is_ok()).map(|(rel, m)| (place(home_dir, &rel), (rel, m))).collect();
    let managed: std::collections::BTreeSet<String> = files.iter().chain(secret_files.iter().map(|s| &s.rel)).map(|r| place(home_dir, r)).collect();
    let was_at = |rel: &str| previous.get(&place(home_dir, rel)).map(|(_, m)| m);
    let mut now: BTreeMap<String, Managed> = BTreeMap::new();

    for (rel, (named, was)) in &previous {
        if managed.contains(rel) {
            continue;
        }
        let dest = home_dir.join(rel);
        if was.secret {
            if dest.symlink_metadata().is_ok() {
                remove(&dest)?;
            }
            restore_backup(&dest, rel)?;
        } else if was.mutable {
            if hash(&dest).is_some() && hash(&dest) == was.written {
                remove(&dest)?;
                restore_backup(&dest, rel)?;
            } else if dest.symlink_metadata().is_ok() {
                crate::say!("kept ~/{rel}: you changed it, so it's yours now (no longer managed)");
            }
        } else if fs::read_link(&dest).ok().is_some_and(|l| crate::oldnames::same_place(&l, &link_base.join(rel)) || crate::oldnames::same_place(&l, &link_base.join(named))) {
            fs::remove_file(&dest)?;
            restore_backup(&dest, rel)?;
        }
    }

    for rel in files {
        let dest = home_dir.join(rel);
        let target = link_base.join(rel);
        let was = was_at(rel);
        let link = fs::read_link(&dest).ok();
        let ours_link = link.as_ref().is_some_and(|l| crate::oldnames::same_place(l, &target));
        let current = if ours_link { None } else { hash(&dest) };
        let untouched = was.is_some_and(|w| w.mutable && current.is_some() && current == w.written);

        if mutable.contains(rel) {
            let wanted = hash(&target).ok_or_else(|| anyhow!("{} is missing", target.display()))?;
            let edited = was.is_some_and(|w| w.mutable) && !untouched && current.is_some();
            let yaml_changed = was.and_then(|w| w.written.as_ref()) != Some(&wanted);
            let same_settings = || -> bool {
                let parse = |p: &Path| fs::read_to_string(p).ok().and_then(|t| crate::drift::parse(rel, &t).ok().flatten());
                matches!((parse(&dest), parse(&target)), (Some(a), Some(b)) if crate::drift::same(&a, &b))
            };
            if current.as_ref() == Some(&wanted) {
            } else if !ours_link && current.is_some() && was.is_none() && same_settings() {
                now.insert(rel.clone(), Managed { mutable: true, written: current.clone(), spec: fs::read_to_string(&target).ok(), secret: false, linked: None });
                continue;
            } else if edited && !yaml_changed {
                now.insert(rel.clone(), was.unwrap().clone());
                continue;
            } else if let Some(merged) = edited.then(|| merge_edits(rel, &dest, &target, was.and_then(|w| w.spec.as_deref()))).flatten() {
                let (text, conflicts) = merged;
                if !conflicts.is_empty() {
                    let backup = free_backup(&dest);
                    fs::copy(&dest, &backup)?;
                    for c in &conflicts {
                        crate::say!("~/{rel}: {} changed in both the app and your spec; your spec wins (the app's version is in ~/{})", c.join("."), backup.strip_prefix(home_dir).unwrap_or(&backup).display());
                    }
                }
                write_writable(&dest, &text)?;
                if let Some(mode) = modes.get(rel) {
                    fs::set_permissions(&dest, fs::Permissions::from_mode(*mode))?;
                }
                crate::say!("merged ~/{rel}: your spec's changes, and the app's");
                now.insert(rel.clone(), Managed { mutable: true, written: hash(&dest), spec: fs::read_to_string(&target).ok(), secret: false, linked: None });
                continue;
            } else {
                if ours_link || untouched {
                    remove(&dest)?;
                } else if dest.symlink_metadata().is_ok() {
                    let backup = free_backup(&dest);
                    fs::rename(&dest, &backup)?;
                    crate::say!("moved your ~/{rel} to ~/{}", backup.strip_prefix(home_dir).unwrap_or(&backup).display());
                }
                fs::create_dir_all(dest.parent().unwrap())?;
                copy_writable(&target, &dest)?;
            }
            if let Some(mode) = modes.get(rel) {
                fs::set_permissions(&dest, fs::Permissions::from_mode(*mode))?;
            }
            now.insert(rel.clone(), Managed { mutable: true, written: Some(wanted), spec: fs::read_to_string(&target).ok(), secret: false, linked: None });
            continue;
        }

        let repo = linked_source(&target, home_dir);
        let record = |repo: &Option<PathBuf>| Managed { mutable: false, written: None, spec: repo.as_deref().and_then(small_text), secret: false, linked: repo.as_ref().map(|r| r.display().to_string()) };
        // An app saved over the link to your repo's file: what it saved goes into that file.
        if let (Some(repo), Some(w)) = (&repo, was)
            && !ours_link
            && w.linked.as_deref() == Some(&*repo.to_string_lossy())
            && dest.symlink_metadata().is_ok_and(|m| m.is_file())
        {
            take_back(home_dir, rel, &dest, &target, repo, w.spec.as_deref())?;
            now.insert(rel.clone(), record(&Some(repo.clone())));
            continue;
        }
        now.insert(rel.clone(), record(&repo));
        if ours_link {
            if link.as_deref() == Some(target.as_path()) {
                continue;
            }
            // tray's link (/nix/var/tray/.../.config/tray/env.sh): ours, but
            // to where the file was; in this generation it's by nami's name.
            fs::remove_file(&dest)?;
        }
        if untouched {
            remove(&dest)?;
        } else if dest.symlink_metadata().is_ok() {
            let backup = free_backup(&dest);
            fs::rename(&dest, &backup)?;
            crate::say!("moved your ~/{rel} to ~/{}", backup.strip_prefix(home_dir).unwrap_or(&backup).display());
        }
        fs::create_dir_all(dest.parent().unwrap())?;
        symlink(&target, &dest)?;
    }
    for sf in &secret_files {
        let dest = home_dir.join(&sf.rel);
        let ours = was_at(&sf.rel).is_some_and(|w| w.secret);
        if !ours && dest.symlink_metadata().is_ok() {
            let backup = free_backup(&dest);
            fs::rename(&dest, &backup)?;
            crate::say!("moved your ~/{} to ~/{}", sf.rel, backup.strip_prefix(home_dir).unwrap_or(&backup).display());
        }
        let data = sf.render(keys).map_err(|e| anyhow!("~/{}: can't open its secret: {e:#}; {}", sf.rel, crate::secrets::access_hint()))?;
        crate::secrets::install_file(&dest, &data, sf.mode)?;
        now.insert(sf.rel.clone(), Managed { mutable: false, written: None, spec: None, secret: true, linked: None });
    }
    write_secret_env(home_dir, keys, state.map(|h| h.secret_env.as_slice()).unwrap_or(&[]))?;

    fs::create_dir_all(state_file.parent().unwrap())?;
    crate::store::write_atomic(&state_file, &serde_json::to_vec_pretty(&now)?)?;
    hook_shell_rcs_in(home_dir, Some(link_base), now.contains_key(".config/nami/env.sh"), now.contains_key(LOGIN_FILE), |sh| now.contains_key(&format!(".config/nami/shell.{sh}")))?;
    let none = crate::settings::Settings::new();
    crate::settings::activate(home_dir, state.map(|h| &h.settings).unwrap_or(&none))
}

/// Where `rel` is in `home_dir`, through any folder link within ~ (`~/.config/tray -> nami`);
/// tray's `.config/tray/...` as nami's when that folder isn't there.
fn place(home_dir: &Path, rel: &str) -> String {
    let real = |rel: &str| -> Option<String> {
        let p = Path::new(rel);
        let dir = home_dir.join(p.parent()?).canonicalize().ok()?;
        let at = dir.strip_prefix(home_dir.canonicalize().ok()?).ok()?.join(p.file_name()?);
        Some(at.to_string_lossy().into_owned())
    };
    let nami = crate::oldnames::nami_place(rel);
    real(rel).or_else(|| real(&nami)).unwrap_or(nami)
}

fn env_secret(keys: &crate::secrets::Keys, var: &str, sealed: &str) -> Result<String> {
    let value = keys.reveal(sealed).map_err(|e| anyhow!("env.{var}: can't open its secret: {e:#}; {}", crate::secrets::access_hint()))?;
    let value = value.strip_suffix('\n').unwrap_or(&value).to_string();
    ensure!(!value.contains('\n'), "env.{var}: its secret has several lines; an environment variable is one");
    Ok(value)
}

fn write_secret_env(home_dir: &Path, keys: &crate::secrets::Keys, vars: &[(String, String)]) -> Result<()> {
    let files = [
        home_dir.join(".config/nami/secrets.env"),
        home_dir.join(".config/nami/secrets.fish"),
        home_dir.join(".config/environment.d/61-nami-secrets.conf"),
    ];
    if vars.is_empty() {
        for f in &files {
            let _ = fs::remove_file(f);
        }
        return Ok(());
    }
    let q =|s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let (mut sh, mut fish, mut envd) = (String::from("# written by nami from encrypted secrets; private\n"), String::new(), String::new());
    fish.push_str(&sh);
    envd.push_str(&sh);
    for (var, sealed) in vars {
        let value = env_secret(keys, var, sealed)?;
        let value = value.as_str();
        sh += &format!("export {var}={}\n", q(value));
        fish += &format!("set -gx {var} {}\n", q(value));
        envd += &format!("{var}={value}\n");
    }
    for (f, text) in files.iter().zip([sh, fish, envd]) {
        crate::secrets::install_file(f, text.as_bytes(), 0o600)?;
    }
    Ok(())
}

/// The file in your home a generation's entry links to (a `source:` from your repo): None for
/// one nami wrote.
fn linked_source(target: &Path, home_dir: &Path) -> Option<PathBuf> {
    let to = fs::read_link(target).ok().filter(|t| t.is_absolute())?;
    let home = home_dir.canonicalize().ok()?;
    (to.starts_with(&home) && fs::metadata(&to).is_ok_and(|m| m.is_file())).then_some(to)
}

/// A file's text, to merge with later: up to a megabyte of it.
fn small_text(path: &Path) -> Option<String> {
    fs::metadata(path).ok().filter(|m| m.len() <= 1 << 20)?;
    fs::read_to_string(path).ok()
}

/// `p` as said to you: `~/...` in your home.
pub fn shown(home_dir: &Path, p: &Path) -> String {
    let rel = p.strip_prefix(home_dir).ok().map(Path::to_path_buf).or_else(|| p.strip_prefix(home_dir.canonicalize().ok()?).ok().map(Path::to_path_buf));
    match rel {
        Some(r) if r.as_os_str().is_empty() => "~".into(),
        Some(r) => format!("~/{}", r.display()),
        None => p.display().to_string(),
    }
}

/// An app that saves by writing a new file and renaming it over the old one leaves a file of
/// its own where the link to your repo's file was. What it saved goes into the repo's file,
/// merged setting by setting with what changed there since `base` (the repo's file wins where
/// both changed one), and the link is put back. Nothing is lost: what can't be merged stays
/// next to it as `<file>.nami-backup`.
fn take_back(home_dir: &Path, rel: &str, dest: &Path, target: &Path, repo: &Path, base: Option<&str>) -> Result<()> {
    let app = fs::read(dest)?;
    let mine = fs::read(repo)?;
    let into = shown(home_dir, repo);
    let base = base.map(str::as_bytes);
    let at = |b: &Path| shown(home_dir, b);
    if app == mine || base == Some(&app[..]) {
        // Nothing of the app's own: the repo's file is as new, or newer.
    } else if base == Some(&mine[..]) {
        fs::write(repo, &app)?;
        crate::say!("took what an app saved in ~/{rel} into {into}");
    } else if let Some((text, conflicts)) = base.and_then(|b| merge_texts(rel, b, &mine, &app)) {
        if !conflicts.is_empty() {
            let backup = free_backup(dest);
            fs::copy(dest, &backup)?;
            for c in &conflicts {
                crate::say!("~/{rel}: {} changed in both the app and {into}; the repo's file wins (the app's version is in {})", c.join("."), at(&backup));
            }
        }
        fs::write(repo, text)?;
        crate::say!("merged what an app saved in ~/{rel} into {into}");
    } else {
        let backup = free_backup(dest);
        fs::rename(dest, &backup)?;
        crate::say!("~/{rel}: an app saved it as a file of its own, and {into} changed too: the repo's file stays, the app's is in {}", at(&backup));
    }
    if dest.symlink_metadata().is_ok() {
        fs::remove_file(dest)?;
    }
    symlink(target, dest)?;
    Ok(())
}

/// A settings file's two versions merged setting by setting from what they last agreed on:
/// `mine` wins a setting both changed (returned as a conflict, its path). KDL keeps mine's
/// text, with app's changes edited in (kdl_merge.rs); the other formats are written again.
/// None when nami can't read it as settings.
pub fn merge_texts(rel: &str, base: &[u8], mine: &[u8], app: &[u8]) -> Option<(String, Vec<Vec<String>>)> {
    if crate::kdl_merge::is_kdl(rel) {
        let text = |b: &[u8]| std::str::from_utf8(b).ok().map(str::to_string);
        return crate::kdl_merge::merge(&text(base)?, &text(mine)?, &text(app)?);
    }
    let parse = |b: &[u8]| crate::drift::parse(rel, std::str::from_utf8(b).ok()?).ok().flatten();
    let (merged, conflicts) = crate::drift::merge(&parse(base)?, &parse(mine)?, &parse(app)?);
    Some((render(rel, &merged).ok()?, conflicts))
}

/// Files linked from your repo that an app saved over (see [`take_back`]): their changes
/// go into the repo's files and the links come back. All of them, or the ones in `only`.
/// `nami status` and `nami home keep` do it; applying does it too.
pub fn relink(home_dir: &Path, link_base: &Path, only: Option<&[String]>) -> Result<()> {
    let state_file = home_dir.join(".local/state/nami/home-files.json");
    let Ok(data) = fs::read(&state_file) else { return Ok(()) };
    let mut managed: BTreeMap<String, Managed> = serde_json::from_slice(&data).unwrap_or_default();
    let mut changed = false;
    for (rel, m) in managed.iter_mut() {
        let Some(linked) = m.linked.clone() else { continue };
        if only.is_some_and(|o| !o.contains(rel)) || check_rel(rel).is_err() {
            continue;
        }
        let (dest, target, repo) = (home_dir.join(rel), link_base.join(rel), PathBuf::from(&linked));
        // Only while the generation in use links it there.
        if linked_source(&target, home_dir).as_deref() != Some(repo.as_path()) || !dest.symlink_metadata().is_ok_and(|x| x.is_file()) {
            continue;
        }
        take_back(home_dir, rel, &dest, &target, &repo, m.spec.as_deref())?;
        m.spec = small_text(&repo);
        changed = true;
    }
    if changed {
        write_atomic(&state_file, &serde_json::to_vec_pretty(&managed)?)?;
    }
    Ok(())
}

/// Three-way merge of an edited settings file with a changed spec: None when nami can't read
/// it as settings, and the spec replaces it.
fn merge_edits(rel: &str, dest: &Path, target: &Path, old_spec: Option<&str>) -> Option<(String, Vec<Vec<String>>)> {
    let parse = |t: &str| crate::drift::parse(rel, t).ok().flatten();
    let base = parse(old_spec?)?;
    let ours = parse(&fs::read_to_string(target).ok()?)?;
    let theirs = parse(&fs::read_to_string(dest).ok()?)?;
    let (merged, conflicts) = crate::drift::merge(&base, &ours, &theirs);
    Some((render(rel, &merged).ok()?, conflicts))
}

fn write_writable(dest: &Path, text: &str) -> Result<()> {
    if dest.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        fs::remove_file(dest)?;
    }
    fs::write(dest, text)?;
    fs::set_permissions(dest, fs::Permissions::from_mode(0o644))?;
    Ok(())
}

fn hash(path: &Path) -> Option<String> {
    path.symlink_metadata().ok()?;
    crate::nar::hash_path(path).ok().map(|(h, _)| h)
}

fn remove(path: &Path) -> Result<()> {
    if path.symlink_metadata()?.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn restore_backup(dest: &Path, rel: &str) -> Result<()> {
    let mut backup = backup_of(dest);
    // (One tray kept: `<file>.tray-backup`.)
    if backup.symlink_metadata().is_err() {
        let mut s = dest.as_os_str().to_owned();
        s.push(".tray-backup");
        backup = PathBuf::from(s);
    }
    if backup.symlink_metadata().is_ok() && dest.symlink_metadata().is_err() {
        fs::rename(&backup, dest)?;
        crate::say!("restored ~/{rel} from its backup");
    }
    Ok(())
}

fn free_backup(dest: &Path) -> PathBuf {
    let first = backup_of(dest);
    if first.symlink_metadata().is_err() {
        return first;
    }
    (1..).map(|n| PathBuf::from(format!("{}-{n}", first.display()))).find(|p| p.symlink_metadata().is_err()).unwrap()
}

fn copy_writable(src: &Path, dest: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    copy_tree(src, dest)?;
    fn fix(p: &Path) -> Result<()> {
        let m = p.symlink_metadata()?;
        if m.file_type().is_symlink() {
            return Ok(());
        }
        let exec = m.is_dir() || m.permissions().mode() & 0o111 != 0;
        fs::set_permissions(p, fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }))?;
        if m.is_dir() {
            for e in fs::read_dir(p)? {
                fix(&e?.path())?;
            }
        }
        Ok(())
    }
    fix(dest)
}

const LOGIN_LINE: &str = "[ -r \"$HOME/.config/nami/login.bash\" ] && . \"$HOME/.config/nami/login.bash\"  # added by nami (home.login-shell)";
const RC_LINE: &str = "[ -r \"$HOME/.config/nami/env.sh\" ] && . \"$HOME/.config/nami/env.sh\"  # added by nami (env, aliases)";

fn tray_line(nami: &str) -> String {
    nami.replace("/.config/nami/", "/.config/tray/").replace("# added by nami", "# added by tray")
}

fn shell_line(sh: &str) -> String {
    format!("[ -r \"$HOME/.config/nami/shell.{sh}\" ] && . \"$HOME/.config/nami/shell.{sh}\"  # added by nami (home.shell)")
}

/// nami's lines at the end of ~/.bashrc and ~/.zshrc, so its settings win over the system's
/// and distros' defaults (aliases like `ll`); removed again when unused. env.sh's line goes in
/// an rc that exists, and in a new ~/.bashrc if there's none: terminals start bash without a
/// login, so the profile never sources it there. home.shell's line creates its rc if needed.
/// An rc that's a link belongs to someone else (home.files, a dotfiles manager) and is left
/// alone; one left with only our lines is removed.
#[cfg(test)]
fn hook_shell_rcs(home_dir: &Path, env: bool, login: bool, shell: impl Fn(&str) -> bool) -> Result<()> {
    hook_shell_rcs_in(home_dir, None, env, login, shell)
}

/// [`hook_shell_rcs`]: an rc nami links from your repo (`source:`) gets the lines in the
/// repo's file.
fn hook_shell_rcs_in(home_dir: &Path, link_base: Option<&Path>, env: bool, login: bool, shell: impl Fn(&str) -> bool) -> Result<()> {
    for (rc, sh) in [(".bashrc", "bash"), (".zshrc", "zsh")] {
        let repo = link_base.and_then(|b| fs::read_link(home_dir.join(rc)).ok().filter(|l| crate::oldnames::same_place(l, &b.join(rc))).and(linked_source(&b.join(rc), home_dir)));
        let path = repo.clone().unwrap_or_else(|| home_dir.join(rc));
        let login = login && sh == "bash";
        let want_shell = shell(sh) || login;
        let meta = fs::symlink_metadata(&path);
        if meta.as_ref().is_ok_and(|m| !m.is_file()) {
            if want_shell {
                let hm = fs::read_link(&path).is_ok_and(|t| t.to_string_lossy().contains("home-manager"));
                if hm {
                    crate::say!("~/{rc} is still home-manager's, so home.shell.{sh} isn't hooked into it: remove home-manager (and switch), then `nami apply` again");
                } else {
                    let what = if login { format!("home.login-shell ({LOGIN_LINE})") } else { format!("home.shell.{sh}") };
                    crate::say!("~/{rc} isn't a plain file, so {what} isn't hooked into it; add this line at its end:\n  {}", if login { LOGIN_LINE.to_string() } else { shell_line(sh) });
                }
            }
            continue;
        }
        if meta.is_err() && !want_shell && !(env && sh == "bash") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        let line = shell_line(sh);
        let has_shell = shell(sh);
        let want = |l: &str| (l == RC_LINE && env) || (l == line && has_shell) || (l == LOGIN_LINE && login);
        let ours = |l: &str| l == RC_LINE || l == line || l == LOGIN_LINE;
        // tray's lines (`~/.config/tray/env.sh ... # added by tray`) become nami's, in their place.
        let trays = [RC_LINE, line.as_str(), LOGIN_LINE].map(|n| (tray_line(n), n));
        let now = |l: &'_ str| -> String { trays.iter().find(|(t, _)| t == l).map_or_else(|| l.to_string(), |(_, n)| n.to_string()) };
        let renamed: Vec<String> = text.lines().map(now).collect();
        let mut lines: Vec<&str> = renamed.iter().map(String::as_str).filter(|l| !ours(l) || want(l)).collect();
        if env && !lines.contains(&RC_LINE) {
            lines.push(RC_LINE);
        }
        if has_shell && !lines.contains(&line.as_str()) {
            lines.push(&line);
        }
        if login && !lines.contains(&LOGIN_LINE) {
            lines.push(LOGIN_LINE);
        }
        if lines.iter().copied().eq(text.lines()) && meta.is_ok() {
            continue;
        }
        if lines.is_empty() {
            if meta.is_ok() && repo.is_none() {
                fs::remove_file(&path)?;
            }
            continue;
        }
        fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>())?;
    }
    Ok(())
}

fn backup_of(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".nami-backup");
    PathBuf::from(s)
}

#[cfg(test)]
#[allow(deprecated)] // age's x25519 keys
mod tests {
    #[test]
    fn sources_in_your_home_are_live() {
        let d = std::env::temp_dir().join(format!("nami-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (home, other) = (d.join("home"), d.join("other"));
        for dir in [home.join(".config/nami/files/nvim"), home.join(".cache/nami/layers/x"), other.clone()] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let v = |s: &str| serde_yaml::from_str::<serde_yaml::Value>(s).unwrap();
        let repo = home.join(".config/nami");
        assert_eq!(super::live_source(&v("source: ./files/nvim"), &repo, &home), Some(repo.join("files/nvim").canonicalize().unwrap()));
        assert_eq!(super::live_source(&v("source: ./files/nvim"), &other, &home), None);
        assert_eq!(super::live_source(&v("source: ."), &home.join(".cache/nami/layers/x"), &home), None);
        assert_eq!(super::live_source(&v("{ source: ./files/nvim, mutable: true }"), &repo, &home), None);
        assert_eq!(super::live_source(&v("source: ./missing"), &repo, &home), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    use super::*;

    fn y(s: &str) -> Value {
        serde_yaml::from_str(s).unwrap()
    }

    /// niri's config.kdl, saved by an app while the repo's changed too: merged, the repo's
    /// winning the setting both changed, its comments kept.
    #[test]
    fn kdl_is_merged_setting_by_setting() {
        let base = "// mine\nlayout {\n    gaps 16\n}\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n}\n";
        let mine = "// mine\nlayout {\n    gaps 24\n}\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n}\n";
        let app = "layout {\n    gaps 8\n}\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n    Mod+Q { close-window; }\n}\n";
        let (text, conflicts) = merge_texts(".config/niri/config.kdl", base.as_bytes(), mine.as_bytes(), app.as_bytes()).unwrap();
        assert_eq!(text, "// mine\nlayout {\n    gaps 24\n}\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n    Mod+Q { close-window; }\n}\n");
        assert_eq!(conflicts, vec![vec!["layout".to_string(), "gaps".to_string()]]);
    }

    #[test]
    fn gitconfig_with_subsections() {
        let v = y("user: { name: Ada, email: j@example.org }\nremote:\n  origin: { url: 'git@x:y.git', fetch: ['+a', '+b'] }\ncore: { autocrlf: false }");
        assert_eq!(render(".gitconfig", &v).unwrap(), "[user]\n\tname = Ada\n\temail = j@example.org\n[remote \"origin\"]\n\turl = git@x:y.git\n\tfetch = +a\n\tfetch = +b\n[core]\n\tautocrlf = false\n");
    }

    #[test]
    fn toml_json_yaml_keep_order() {
        let v = y("zeta: 1\nalpha: { size: 12 }");
        assert_eq!(render("a.toml", &v).unwrap(), "zeta = 1\n\n[alpha]\nsize = 12\n");
        assert_eq!(render("a.json", &v).unwrap(), "{\n  \"zeta\": 1,\n  \"alpha\": {\n    \"size\": 12\n  }\n}\n");
        assert_eq!(render("a.yml", &v).unwrap(), "zeta: 1\nalpha:\n  size: 12\n");
    }

    // A TOML file must come out byte for byte the same whichever toml crate writes it: an
    // app's settings file changing by itself shows in `nami diff` and makes a backup.
    #[test]
    fn toml_is_written_the_same() {
        let v = y(r#"
title: "Ada's \"setup\""
path: 'C:\tools'
lines: "one\ntwo\n"
count: 3
ratio: 0.5
big: 1.0e10
on: true
empty: ""
"dotted.key": x
"with space": y
list: [1, 2, 3]
words: [a, "b c", "d\"e"]
long: [aaaaaaaaaaaaaaaaaaaa, bbbbbbbbbbbbbbbbbbbb, cccccccccccccccccccc, dddddddddddddddddddd]
mixed: [1, a]
nested_lists: [[1, 2], [a]]
inline: [{ name: a, size: 1 }, { name: b }]
editor:
  font: { family: Mono, size: 12 }
  tabs: 4
  keys: []
  "x.y": { z: 1 }
servers:
  - { name: one, port: 80 }
  - { name: two, tags: [a, b] }
"#);
        assert_eq!(render("a.toml", &v).unwrap(), "title = \"\"\"Ada's \"setup\"\"\"\"\npath = 'C:\\tools'\nlines = \"\"\"\none\ntwo\n\"\"\"\ncount = 3\nratio = 0.5\nbig = 10000000000.0\non = true\nempty = \"\"\n\"dotted.key\" = \"x\"\n\"with space\" = \"y\"\nlist = [\n    1,\n    2,\n    3,\n]\nwords = [\n    \"a\",\n    \"b c\",\n    'd\"e',\n]\nlong = [\n    \"aaaaaaaaaaaaaaaaaaaa\",\n    \"bbbbbbbbbbbbbbbbbbbb\",\n    \"cccccccccccccccccccc\",\n    \"dddddddddddddddddddd\",\n]\nmixed = [\n    1,\n    \"a\",\n]\nnested_lists = [\n    [\n    1,\n    2,\n],\n    [\"a\"],\n]\n\n[[inline]]\nname = \"a\"\nsize = 1\n\n[[inline]]\nname = \"b\"\n\n[editor]\ntabs = 4\nkeys = []\n\n[editor.font]\nfamily = \"Mono\"\nsize = 12\n\n[editor.\"x.y\"]\nz = 1\n\n[[servers]]\nname = \"one\"\nport = 80\n\n[[servers]]\nname = \"two\"\ntags = [\n    \"a\",\n    \"b\",\n]\n");
    }

    #[test]
    fn mutable_wrapper() {
        let wrapped = y("mutable: true\ncontent: { a: 1 }");
        let (v, m, _) = unwrap_options(&wrapped).unwrap();
        assert!(m);
        assert_eq!(v, &y("a: 1"));
        let s = y("content: x\nother: 2");
        assert_eq!(unwrap_options(&s).unwrap(), (&s, false, None));
        assert!(unwrap_options(&y("mutable: yes-please\ncontent: x")).is_err());
        // `mutable:` alone is a setting: options are only with content: or source:.
        let alone = y("mutable: true\ntheme: dark");
        assert_eq!(unwrap_options(&alone).unwrap(), (&alone, false, None));
    }

    #[test]
    fn a_home_file_takes_the_same_options() {
        let v = y("content: x\nmode: \"0400\"");
        assert_eq!(unwrap_options(&v).unwrap(), (&Value::from("x"), false, Some(0o400)));
        let v = y("content: x\nmode: \"0600\"\nmutable: true");
        assert_eq!(unwrap_options(&v).unwrap(), (&Value::from("x"), true, Some(0o600)));
        let e = unwrap_options(&y("content: x\nowner: ada")).unwrap_err().to_string();
        assert!(e.contains("owner: is for the computer's files in /etc"), "{e}");
        let sf = secret_file(".netrc", &y("content: 'machine x password y'\nmode: \"0400\"")).unwrap();
        assert_eq!(sf.mode, 0o400);
    }

    #[test]
    fn unknown_format_is_an_error() {
        assert!(render(".bashrc", &y("a: 1")).is_err());
    }

    #[test]
    fn paths_stay_in_home() {
        assert!(check_rel("../etc/passwd").is_err());
        assert!(check_rel("/etc/passwd").is_err());
        assert_eq!(check_rel(".config//foo/bar.toml").unwrap(), ".config/foo/bar.toml");
    }

    #[test]
    fn env_values_may_use_other_variables() {
        assert_eq!(env_sh("nvim"), "'nvim'");
        assert_eq!(env_sh("$HOME/bin:${XDG_DATA_HOME}/x \"q\""), "\"$HOME/bin:${XDG_DATA_HOME}/x \\\"q\\\"\"");
        assert_eq!(env_fish("${XDG_CONFIG_HOME}/aspell.conf"), "\"{$XDG_CONFIG_HOME}/aspell.conf\"");
        assert_eq!(env_fish("it's"), "'it'\\''s'");
    }

    #[test]
    fn shell_lines_per_shell() {
        let home: Home = serde_yaml::from_str("shell:\n  zsh: eval \"$(starship init zsh)\"\n  fish: |\n    starship init fish | source\n").unwrap();
        let files: BTreeMap<_, _> = env_files(&home).into_iter().collect();
        let zsh = &files[".config/nami/shell.zsh"];
        assert!(zsh.contains("nami_share() {"));
        assert!(zsh.ends_with("eval \"$(starship init zsh)\"\n"));
        let fish = files[".config/fish/conf.d/nami-shell.fish"].split_once('\n').unwrap().1;
        let before = if crate::index::MAC { crate::mac_shells::fallback_fish() } else { "" };
        assert_eq!(fish, format!("{before}if status is-interactive\nstarship init fish | source\nend\n"));
        assert!(!files.contains_key(".config/nami/env.sh"), "no env or aliases: no env.sh");
    }

    #[test]
    fn aliases_win_over_what_shell_lines_load() {
        let home: Home = serde_yaml::from_str("aliases: { ll: eza -l }\nshell:\n  zsh: source \"$ZSH/oh-my-zsh.sh\"\n  fish: set -g x 1\n").unwrap();
        let files: BTreeMap<_, _> = env_files(&home).into_iter().collect();
        assert!(files[".config/nami/env.sh"].contains("alias ll='eza -l'\n"));
        assert!(files[".config/nami/shell.zsh"].ends_with("source \"$ZSH/oh-my-zsh.sh\"\n# your aliases, over what the lines above defined\nalias ll='eza -l'\n"));
        assert!(files[".config/fish/conf.d/nami-shell.fish"].ends_with("set -g x 1\n# your aliases, over what the lines above defined\nalias ll 'eza -l'\nend\n"));
    }

    #[test]
    fn nami_share_finds_a_package_file() {
        let dir = std::env::temp_dir().join(format!("nami-share-test-{}", std::process::id()));
        let share = dir.join(".local/state/nami/profile/share/zsh-x");
        fs::create_dir_all(&share).unwrap();
        fs::write(share.join("x.zsh"), "").unwrap();
        for sh in ["sh", "bash", "zsh"] {
            if std::process::Command::new(sh).arg("-c").arg("true").output().is_err() {
                continue;
            }
            let out = std::process::Command::new(sh)
                .arg("-c")
                .arg(format!("{}nami_share zsh/new/x.zsh zsh-x/x.zsh; nami_share nope 2>/dev/null || echo missing", nami_share_sh()))
                .env("HOME", &dir)
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{}\nmissing\n", share.join("x.zsh").display()), "{sh}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recorded_files_stay_in_your_home() {
        let tmp = std::env::temp_dir().join(format!("nami-home-climb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let home = tmp.join("home");
        fs::create_dir_all(&home).unwrap();
        let keys = crate::secrets::Keys::of(age::x25519::Identity::generate());
        for bad in ["../outside", ".config/../../outside", "/etc/x"] {
            let mut state = HomeState { path: tmp.display().to_string(), ..Default::default() };
            state.files.push(bad.into());
            assert!(activate_with(&home, &tmp, Some(&state), &keys).is_err(), "{bad}");
            state.files.clear();
            state.modes.insert(bad.into(), 0o600);
            assert!(activate_with(&home, &tmp, Some(&state), &keys).is_err(), "{bad}");
        }
        assert!(!tmp.join("outside").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    /// Zed, Claude Code and many editors save by writing a new file and renaming it over the
    /// old one, which leaves a file of their own where the link to your repo's file was.
    #[test]
    fn what_an_app_saves_over_a_link_goes_into_the_repo() {
        let tmp = std::env::temp_dir().join(format!("nami-home-relink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let home = tmp.join("home");
        let (generation, repo_dir) = (tmp.join("gen"), home.join(".config/nami/files"));
        for d in [generation.join(".config/zed"), repo_dir.join("zed"), home.join(".config/zed")] {
            fs::create_dir_all(d).unwrap();
        }
        let home = home.canonicalize().unwrap();
        let repo = home.join(".config/nami/files/zed/settings.json");
        let notes = home.join(".config/nami/files/notes.txt");
        fs::write(&repo, "{\n  \"a\": 1\n}\n").unwrap();
        fs::write(&notes, "one\n").unwrap();
        // The generation links each to the repo's file, as a `source:` in your home makes it.
        symlink(&repo, generation.join(".config/zed/settings.json")).unwrap();
        symlink(&notes, generation.join("notes.txt")).unwrap();
        let keys = crate::secrets::Keys::of(age::x25519::Identity::generate());
        let state = HomeState { files: vec![".config/zed/settings.json".into(), "notes.txt".into()], ..Default::default() };
        let dest = home.join(".config/zed/settings.json");
        let apply = || activate_with(&home, &generation, Some(&state), &keys).unwrap();
        // The app saves over the link: a file of its own, as a rename leaves it.
        let save = |path: &Path, text: &str| {
            fs::remove_file(path).unwrap();
            fs::write(path, text).unwrap();
        };
        let linked = |p: &Path, to: &Path| fs::read_link(p).ok().as_deref() == Some(to);
        apply();
        assert!(linked(&dest, &generation.join(".config/zed/settings.json")));

        // Only the app changed it: its file is the repo's now, and the link is back.
        save(&dest, "{\n  \"a\": 2\n}\n");
        let d = drift(&home, &generation).unwrap();
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].into.as_deref(), Some("~/.config/nami/files/zed/settings.json"));
        assert_eq!(crate::drift::describe(&d[0].changes[0]), "a: 1 -> 2");
        apply();
        assert_eq!(fs::read_to_string(&repo).unwrap(), "{\n  \"a\": 2\n}\n");
        assert!(linked(&dest, &generation.join(".config/zed/settings.json")));
        assert!(drift(&home, &generation).unwrap().is_empty());

        // Both changed, different settings: merged into the repo's file (as `nami status` does it).
        fs::write(&repo, "{\n  \"a\": 2,\n  \"b\": 1\n}\n").unwrap();
        save(&dest, "{\n  \"a\": 3\n}\n");
        relink(&home, &generation, None).unwrap();
        assert_eq!(fs::read_to_string(&repo).unwrap(), "{\n  \"a\": 3,\n  \"b\": 1\n}\n");
        assert!(linked(&dest, &generation.join(".config/zed/settings.json")));

        // Both changed the same setting: the repo's file wins, the app's is kept aside.
        fs::write(&repo, "{\n  \"a\": 4,\n  \"b\": 1\n}\n").unwrap();
        save(&dest, "{\n  \"a\": 5,\n  \"b\": 1\n}\n");
        relink(&home, &generation, None).unwrap();
        assert_eq!(fs::read_to_string(&repo).unwrap(), "{\n  \"a\": 4,\n  \"b\": 1\n}\n");
        assert_eq!(fs::read_to_string(home.join(".config/zed/settings.json.nami-backup")).unwrap(), "{\n  \"a\": 5,\n  \"b\": 1\n}\n");
        assert!(linked(&dest, &generation.join(".config/zed/settings.json")));

        // Text nami can't merge, changed on both sides: the repo's stays, the app's is kept aside.
        fs::write(&notes, "two\n").unwrap();
        save(&home.join("notes.txt"), "three\n");
        apply();
        assert_eq!(fs::read_to_string(&notes).unwrap(), "two\n");
        assert_eq!(fs::read_to_string(home.join("notes.txt.nami-backup")).unwrap(), "three\n");
        assert!(linked(&home.join("notes.txt"), &generation.join("notes.txt")));

        // nami home undo: the link back, the app's file kept aside.
        save(&dest, "{}\n");
        undo(&home, &generation, ".config/zed/settings.json").unwrap();
        assert!(linked(&dest, &generation.join(".config/zed/settings.json")));
        assert_eq!(fs::read_to_string(home.join(".config/zed/settings.json.nami-backup-1")).unwrap(), "{}\n");
        assert_eq!(fs::read_to_string(&repo).unwrap(), "{\n  \"a\": 4,\n  \"b\": 1\n}\n");
        let _ = fs::remove_dir_all(&tmp);
    }

    /// An rc linked from your repo gets nami's lines in the repo's file.
    #[test]
    fn a_linked_rc_gets_the_lines_in_the_repo() {
        let tmp = std::env::temp_dir().join(format!("nami-home-rc-repo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let (home, generation) = (tmp.join("home"), tmp.join("gen"));
        fs::create_dir_all(home.join("repo")).unwrap();
        fs::create_dir_all(&generation).unwrap();
        let home = home.canonicalize().unwrap();
        fs::write(home.join("repo/bashrc"), "set -o vi\n").unwrap();
        symlink(home.join("repo/bashrc"), generation.join(".bashrc")).unwrap();
        symlink(generation.join(".bashrc"), home.join(".bashrc")).unwrap();
        hook_shell_rcs_in(&home, Some(&generation), true, false, |_| false).unwrap();
        assert_eq!(fs::read_to_string(home.join("repo/bashrc")).unwrap(), format!("set -o vi\n{RC_LINE}\n"));
        assert!(fs::read_link(home.join(".bashrc")).is_ok());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn secrets_open_into_private_files() {
        let tmp = std::env::temp_dir().join(format!("nami-home-secrets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let id = age::x25519::Identity::generate();
        let public = id.to_public().to_string();
        let keys = crate::secrets::Keys::of(id);
        let token = crate::secrets::marked_for("ghp_123", &public);
        let files: Mapping = serde_yaml::from_str(&format!(".config/rclone/rclone.conf:\n  s3: {{ type: s3, secret_access_key: '{}' }}\n.netrc: {{ content: '{}', mode: '0400' }}\n", crate::secrets::marked_for("AKIA", &public), crate::secrets::marked_for("machine x password y\n", &public))).unwrap();
        let secret_files: Vec<SecretFile> = files.iter().map(|(k, v)| secret_file(k.as_str().unwrap(), v).unwrap()).collect();
        let state = HomeState { path: tmp.display().to_string(), secret_files, secret_env: vec![("GITHUB_TOKEN".into(), token)], ..Default::default() };
        let home = tmp.join("home");
        fs::create_dir_all(&home).unwrap();
        activate_with(&home, &tmp, Some(&state), &keys).unwrap();
        let rclone = home.join(".config/rclone/rclone.conf");
        assert_eq!(fs::read_to_string(&rclone).unwrap(), "[s3]\ntype = s3\nsecret_access_key = AKIA\n");
        assert_eq!(fs::metadata(&rclone).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(home.join(".netrc")).unwrap().permissions().mode() & 0o777, 0o400);
        let env = home.join(".config/nami/secrets.env");
        assert!(fs::read_to_string(&env).unwrap().contains("export GITHUB_TOKEN='ghp_123'\n"));
        assert_eq!(fs::metadata(&env).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!serde_json::to_string(&state).unwrap().contains("ghp_123"));
        let other = crate::secrets::Keys::of(age::x25519::Identity::generate());
        let e = activate_with(&home, &tmp, Some(&state), &other).unwrap_err().to_string();
        assert!(e.contains("can't open its secret") && e.contains("nami secret allow"), "{e}");
        activate_with(&home, &tmp, None, &keys).unwrap();
        assert!(!rclone.exists() && !env.exists());
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn rc_lines_added_kept_and_removed() {
        let dir = std::env::temp_dir().join(format!("nami-rc-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".bashrc"), "alias ll='ls -l'\n").unwrap();
        let rc = |f: &str| fs::read_to_string(dir.join(f)).unwrap_or_default();
        hook_shell_rcs(&dir, true, false, |sh| sh == "zsh").unwrap();
        assert_eq!(rc(".bashrc"), format!("alias ll='ls -l'\n{RC_LINE}\n"));
        assert_eq!(rc(".zshrc"), format!("{RC_LINE}\n{}\n", shell_line("zsh")));
        fs::write(dir.join(".zshrc"), rc(".zshrc") + "export X=1\n").unwrap();
        hook_shell_rcs(&dir, true, false, |sh| sh == "zsh").unwrap();
        assert!(rc(".zshrc").ends_with("export X=1\n"));
        hook_shell_rcs(&dir, false, false, |_| false).unwrap();
        assert_eq!(rc(".bashrc"), "alias ll='ls -l'\n");
        assert_eq!(rc(".zshrc"), "export X=1\n");
        hook_shell_rcs(&dir, true, true, |_| false).unwrap();
        assert_eq!(rc(".bashrc"), format!("alias ll='ls -l'\n{RC_LINE}\n{LOGIN_LINE}\n"));
        assert!(!rc(".zshrc").contains("login"));
        hook_shell_rcs(&dir, true, false, |_| false).unwrap();
        assert_eq!(rc(".bashrc"), format!("alias ll='ls -l'\n{RC_LINE}\n"));
        // No ~/.bashrc (a fresh account): made for env.sh, as terminals' bash reads only it;
        // gone again with it. ~/.zshrc isn't made for env.sh alone.
        fs::remove_file(dir.join(".bashrc")).unwrap();
        fs::remove_file(dir.join(".zshrc")).unwrap();
        hook_shell_rcs(&dir, true, false, |_| false).unwrap();
        assert_eq!(rc(".bashrc"), format!("{RC_LINE}\n"));
        fs::write(dir.join(".bashrc"), format!("a\n{}\nb\n", tray_line(RC_LINE))).unwrap();
        hook_shell_rcs(&dir, true, false, |_| false).unwrap();
        assert_eq!(rc(".bashrc"), format!("a\n{RC_LINE}\nb\n"));
        fs::write(dir.join(".bashrc"), format!("{RC_LINE}\n")).unwrap();
        assert!(!dir.join(".zshrc").exists());
        hook_shell_rcs(&dir, false, false, |_| false).unwrap();
        assert!(!dir.join(".bashrc").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Links an older nami made name nami's folder by its old place, /nix/var/nami: moved to
    /// /nami since, they're nami's still, made links to /nami's, nothing kept as someone's.
    #[test]
    fn links_by_the_folders_old_place_are_namis() {
        let t = std::env::temp_dir().join(format!("nami-home-top-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let profile = t.join("nami/profiles/per-user/ada");
        let at = profile.join("default-2/.home/.config/app/conf");
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, "x = 1\n").unwrap();
        symlink("default-2", profile.join("default")).unwrap();
        fs::create_dir_all(t.join("nix/var")).unwrap();
        symlink("../../nami", t.join("nix/var/nami")).unwrap();
        let link_base = profile.join("default/.home");
        let old_base = t.join("nix/var/nami/profiles/per-user/ada/default/.home");
        let home = t.join("home");
        for d in [".config/app", ".local/state/nami"] {
            fs::create_dir_all(home.join(d)).unwrap();
        }
        symlink(old_base.join(".config/app/conf"), home.join(".config/app/conf")).unwrap();
        let listed: BTreeMap<&str, Managed> = [(".config/app/conf", Managed { mutable: false, written: None, spec: None, secret: false, linked: None })].into_iter().collect();
        fs::write(home.join(".local/state/nami/home-files.json"), serde_json::to_vec(&listed).unwrap()).unwrap();
        let state = HomeState { files: vec![".config/app/conf".into()], ..Default::default() };
        let keys = crate::secrets::Keys::of(age::x25519::Identity::generate());
        activate_with(&home, &link_base, Some(&state), &keys).unwrap();
        assert_eq!(fs::read_link(home.join(".config/app/conf")).ok(), Some(link_base.join(".config/app/conf")));
        let names: Vec<_> = fs::read_dir(home.join(".config/app")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, ["conf"], "no backup: it was nami's");
        let _ = fs::remove_dir_all(&t);
    }

    /// A home tray set up, moved by the rename, its last list naming tray's places, nami's, or
    /// both: an apply ends with every link at this generation's file and none of tray's left.
    #[test]
    fn trays_links_and_list_become_namis() {
        let t = std::env::temp_dir().join(format!("nami-home-renamed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let profile = t.join("nix/var/nami/profiles/per-user/ada");
        let link_base = profile.join("default/.home");
        let spec: Home = serde_yaml::from_str("env: { EDITOR: nvim }\naliases: { ll: ls -l }\nshell: { bash: 'set -o vi', zsh: 'bindkey -v', fish: 'fish_vi_key_bindings' }\n").unwrap();
        let mut files: Vec<String> = Vec::new();
        for (rel, text) in env_files(&spec) {
            let at = profile.join("default-2/.home").join(&rel);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
            files.push(rel);
        }
        files.sort();
        symlink("default-2", profile.join("default")).unwrap();
        symlink("nami", t.join("nix/var/tray")).unwrap();
        let state = HomeState { files: files.clone(), ..Default::default() };
        let keys = crate::secrets::Keys::of(age::x25519::Identity::generate());
        let old_base = t.join("nix/var/tray/profiles/per-user/ada/default/.home");
        let plain = || Managed { mutable: false, written: None, spec: None, secret: false, linked: None };
        let trays = [
            (".config/nami/env.sh", ".config/tray/env.sh"),
            (".config/nami/shell.bash", ".config/tray/shell.bash"),
            (".config/nami/shell.zsh", ".config/tray/shell.zsh"),
            (".config/fish/conf.d/tray-home.fish", ".config/fish/conf.d/tray-home.fish"),
            (".config/fish/conf.d/tray-shell.fish", ".config/fish/conf.d/tray-shell.fish"),
            (".config/environment.d/60-tray-home.conf", ".config/environment.d/60-tray-home.conf"),
        ];
        let tray_list: Vec<&str> = trays.iter().map(|(_, old)| *old).collect();
        let nami_list: Vec<&str> = trays.iter().map(|(at, _)| *at).collect();
        let both: Vec<&str> = tray_list.iter().chain(nami_list.iter()).copied().collect();
        let home = t.join("home");
        for list in [tray_list, nami_list, both] {
            let _ = fs::remove_dir_all(&home);
            for d in [".config/nami", ".config/fish/conf.d", ".config/environment.d", ".local/state/nami"] {
                fs::create_dir_all(home.join(d)).unwrap();
            }
            symlink("nami", home.join(".config/tray")).unwrap();
            symlink("nami", home.join(".local/state/tray")).unwrap();
            for (at, old) in trays {
                symlink(old_base.join(old), home.join(at)).unwrap();
            }
            fs::write(home.join(".bashrc"), format!("alias x=y\n{}\n{}\n", tray_line(RC_LINE), tray_line(&shell_line("bash")))).unwrap();
            fs::write(home.join(".zshrc"), format!("{}\n{}\n", tray_line(RC_LINE), tray_line(&shell_line("zsh")))).unwrap();
            let listed: BTreeMap<&str, Managed> = list.iter().map(|f| (*f, plain())).collect();
            fs::write(home.join(".local/state/tray/home-files.json"), serde_json::to_vec(&listed).unwrap()).unwrap();
            for round in 0..2 {
                activate_with(&home, &link_base, Some(&state), &keys).unwrap();
                for rel in &files {
                    let dest = home.join(rel);
                    assert_eq!(fs::read_link(&dest).ok(), Some(link_base.join(rel)), "~/{rel} (list {list:?}, round {round})");
                    assert!(dest.is_file(), "~/{rel} leads to a file");
                }
                for gone in [".config/fish/conf.d/tray-home.fish", ".config/fish/conf.d/tray-shell.fish", ".config/environment.d/60-tray-home.conf"] {
                    assert!(home.join(gone).symlink_metadata().is_err(), "~/{gone} is gone (list {list:?})");
                }
                assert!(files.iter().any(|f| f == ".config/fish/conf.d/nami-home.fish") && home.join(".config/fish/conf.d/nami-home.fish").is_file());
                assert!(fs::read_to_string(home.join(".config/tray/env.sh")).unwrap().contains("alias ll='ls -l'"), "and by tray's name for the folder");
                for (rc, sh) in [(".bashrc", "bash"), (".zshrc", "zsh")] {
                    let text = fs::read_to_string(home.join(rc)).unwrap();
                    assert!(!text.contains("tray") && text.contains(RC_LINE) && text.contains(&shell_line(sh)), "{rc}: {text}");
                    for f in ["env.sh".to_string(), format!("shell.{sh}")] {
                        assert!(home.join(".config/nami").join(f).is_file());
                    }
                }
                let now: BTreeMap<String, Managed> = serde_json::from_slice(&fs::read(home.join(".local/state/nami/home-files.json")).unwrap()).unwrap();
                assert_eq!(now.keys().cloned().collect::<Vec<_>>(), files);
            }
        }
        // A file named through tray's folder (`~/.config/tray/x`), last listed
        // by nami's: one file, kept, not removed as the "old" one.
        let at = profile.join("default-2/.home/.config/tray/x");
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, "x\n").unwrap();
        let mut with_x = state.clone();
        with_x.files.push(".config/tray/x".into());
        fs::write(home.join(".local/state/nami/home-files.json"), serde_json::to_vec(&BTreeMap::from([(".config/nami/x", plain())])).unwrap()).unwrap();
        symlink(link_base.join(".config/tray/x"), home.join(".config/nami/x")).unwrap();
        activate_with(&home, &link_base, Some(&with_x), &keys).unwrap();
        assert_eq!(fs::read_link(home.join(".config/nami/x")).ok(), Some(link_base.join(".config/tray/x")));
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "Linux terminals' login shell")]
    fn terminals_switch_to_the_login_shell() {
        let dir = std::env::temp_dir().join(format!("nami-login-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("bin")).unwrap();
        let rc = dir.join("rc");
        fs::write(&rc, login_script("zsh")).unwrap();
        let fake = dir.join("bin/zsh");
        fs::write(&fake, "#!/bin/sh\necho \"zsh $*\"\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        // (Found here: the PATHs below may not have it. namiOS has no /usr/bin.)
        let bash_bin = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|d| d.join("bash")).find(|p| p.exists()).unwrap();
        let bash = |path: &str, env: &[(&str, &str)], args: &[&str]| {
            let mut c = std::process::Command::new(&bash_bin);
            c.env_clear().env("PATH", path).env("HOME", &dir).envs(env.iter().copied()).arg("--rcfile").arg(&rc).args(args);
            String::from_utf8(c.output().unwrap().stdout).unwrap().trim().to_string()
        };
        let with = format!("{}:/usr/bin:/bin", dir.join("bin").display());
        assert_eq!(bash(&with, &[], &["-i", "-c", "echo bash"]), "zsh");
        assert_eq!(bash(&with, &[("NAMI_LOGIN_SHELL", "zsh")], &["-i", "-c", "echo bash"]), "bash");
        assert_eq!(bash(&with, &[], &["-c", "echo bash"]), "bash");
        assert_eq!(bash("/usr/bin:/bin", &[], &["-i", "-c", "echo bash"]), "bash");
        fs::remove_dir_all(&dir).unwrap();
    }
}
