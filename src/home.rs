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
    /// `bash`/`zsh`/`fish` -> lines run at the end of that interactive shell's startup.
    #[serde(default)]
    pub shell: BTreeMap<String, String>,
    /// `zsh` or `fish`: the shell your terminals open. Interactive bash hands over to it
    /// (no root, no chsh); while it isn't installed, bash stays.
    #[serde(default, rename = "login-shell")]
    pub login_shell: Option<String>,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
}

/// Render `home` and add it to the store. Secrets are only checked here, never written.
pub fn build(store: &Store, home: &Home, base: &Path, settings: crate::settings::Settings) -> Result<HomeState> {
    let dir = store.cache_dir().join(format!("home-build-{}", std::process::id()));
    if dir.exists() {
        crate::store::remove_tree(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    let result = (|| {
        let (mut files, mut mutable, mut secret_files, mut modes) = (Vec::new(), Vec::new(), Vec::new(), BTreeMap::new());
        let keys = crate::secrets::Keys::mine();
        let home_dir = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        for (key, value) in &home.files {
            let rel = key.as_str().ok_or_else(|| anyhow!("files: each is a path, like ~/.config/app/settings.toml"))?;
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
                        let src = m["source"].as_str().ok_or_else(|| anyhow!("files: ~/{rel}: source: a path"))?;
                        let text = fs::read_to_string(base.join(src)).map_err(|e| anyhow!("files: ~/{rel}: mode: needs a text file from source: ({src}: {e})"))?;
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
            ensure!(!files.contains(&rel), "files: ~/{rel} clashes with what `env:`/`aliases:`/`shell:` generate");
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
        Ok(HomeState { path, files, mutable, modes, secret_files, secret_env, settings })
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
        other => bail!("text, settings or source:, not {}", crate::yaml_text::scalar_text(other).unwrap_or_else(|| "this".into())),
    }
}

fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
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
    name == ".gitconfig" || name == "gitconfig" || rel.ends_with("git/config") || matches!(ext.as_str(), "json" | "toml" | "yaml" | "yml" | "ini")
}

pub fn as_settings_hint(rel: &str) -> String {
    format!("{rel} is a format nami writes itself: give its settings as YAML (nested keys), or keep the file in your repo and point at it with {{ source: ./... }}")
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
        _ => bail!("can't tell which format {rel} uses from its name; write its contents as text (`|`) instead"),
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
/// apps first, then the computer's), so `home.shell` can source a plugin without a store path.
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
            "fish" => files.push((".config/fish/conf.d/nami-shell.fish".to_string(), format!("{head}if status is-interactive\n{text}end\n"))),
            _ => files.push((format!(".config/nami/shell.{sh}"), format!("{head}{}{text}", nami_share_sh()))),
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
    format!(
        r#"# generated by nami from your nami file (home.login-shell): terminals open {sh}
case $- in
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
}

#[derive(Debug, Serialize)]
pub struct Drift {
    pub file: String,
    pub changes: Vec<crate::drift::Change>,
    pub whole: bool,
}

pub fn drift(home_dir: &Path, link_base: &Path) -> Result<Vec<Drift>> {
    let state_file = home_dir.join(".local/state/nami/home-files.json");
    let managed: BTreeMap<String, Managed> = fs::read(&state_file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let mut out = Vec::new();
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
                    out.push(Drift { file: rel.clone(), changes, whole: false });
                }
            }
            _ => out.push(Drift { file: rel.clone(), changes: Vec::new(), whole: true }),
        }
    }
    Ok(out)
}

pub fn undo(home_dir: &Path, link_base: &Path, rel: &str) -> Result<()> {
    let state_file = home_dir.join(".local/state/nami/home-files.json");
    let mut managed: BTreeMap<String, Managed> = fs::read(&state_file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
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
            .or_else(|_| serde_json::from_slice::<Vec<String>>(&d).map(|v| v.into_iter().map(|f| (f, Managed { mutable: false, written: None, spec: None, secret: false })).collect()))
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
                now.insert(rel.clone(), Managed { mutable: true, written: current.clone(), spec: fs::read_to_string(&target).ok(), secret: false });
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
                now.insert(rel.clone(), Managed { mutable: true, written: hash(&dest), spec: fs::read_to_string(&target).ok(), secret: false });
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
            now.insert(rel.clone(), Managed { mutable: true, written: Some(wanted), spec: fs::read_to_string(&target).ok(), secret: false });
            continue;
        }

        now.insert(rel.clone(), Managed { mutable: false, written: None, spec: None, secret: false });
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
        now.insert(sf.rel.clone(), Managed { mutable: false, written: None, spec: None, secret: true });
    }
    write_secret_env(home_dir, keys, state.map(|h| h.secret_env.as_slice()).unwrap_or(&[]))?;

    fs::create_dir_all(state_file.parent().unwrap())?;
    crate::store::write_atomic(&state_file, &serde_json::to_vec_pretty(&now)?)?;
    hook_shell_rcs(home_dir, now.contains_key(".config/nami/env.sh"), now.contains_key(LOGIN_FILE), |sh| now.contains_key(&format!(".config/nami/shell.{sh}")))?;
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
fn hook_shell_rcs(home_dir: &Path, env: bool, login: bool, shell: impl Fn(&str) -> bool) -> Result<()> {
    for (rc, sh) in [(".bashrc", "bash"), (".zshrc", "zsh")] {
        let path = home_dir.join(rc);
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
            if meta.is_ok() {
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
        assert_eq!(files[".config/fish/conf.d/nami-shell.fish"].lines().skip(1).collect::<Vec<_>>(), ["if status is-interactive", "starship init fish | source", "end"]);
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
            let mut state = HomeState { path: tmp.display().to_string(), files: Vec::new(), mutable: Vec::new(), modes: Default::default(), secret_files: Vec::new(), secret_env: Vec::new(), settings: Default::default() };
            state.files.push(bad.into());
            assert!(activate_with(&home, &tmp, Some(&state), &keys).is_err(), "{bad}");
            state.files.clear();
            state.modes.insert(bad.into(), 0o600);
            assert!(activate_with(&home, &tmp, Some(&state), &keys).is_err(), "{bad}");
        }
        assert!(!tmp.join("outside").exists());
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
        let state = HomeState { path: tmp.display().to_string(), files: Vec::new(), mutable: Vec::new(), modes: Default::default(), secret_files, secret_env: vec![("GITHUB_TOKEN".into(), token)], settings: Default::default() };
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
        let listed: BTreeMap<&str, Managed> = [(".config/app/conf", Managed { mutable: false, written: None, spec: None, secret: false })].into_iter().collect();
        fs::write(home.join(".local/state/nami/home-files.json"), serde_json::to_vec(&listed).unwrap()).unwrap();
        let state = HomeState { path: String::new(), files: vec![".config/app/conf".into()], mutable: Vec::new(), modes: Default::default(), secret_files: Vec::new(), secret_env: Vec::new(), settings: Default::default() };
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
        let state = HomeState { path: String::new(), files: files.clone(), mutable: Vec::new(), modes: Default::default(), secret_files: Vec::new(), secret_env: Vec::new(), settings: Default::default() };
        let keys = crate::secrets::Keys::of(age::x25519::Identity::generate());
        let old_base = t.join("nix/var/tray/profiles/per-user/ada/default/.home");
        let plain = || Managed { mutable: false, written: None, spec: None, secret: false };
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
