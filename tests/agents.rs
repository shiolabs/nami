//! nami as an agent uses it, following nami's skill (`nami skill`): the real program, in a
//! scratch computer (NAMI_ROOT, HOME and XDG_STATE_HOME in a temp folder), never this one.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const COMPUTER: &str = "# Ada's laptop\npackages:\n  - firefox\n";

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("nami-skill-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root/etc/nami")).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::write(dir.join("root/etc/nami/system.nami"), COMPUTER).unwrap();
        std::fs::write(dir.join("home/user.nami"), "packages:\n  - ripgrep\n").unwrap();
        Scratch(dir)
    }

    fn computer(&self) -> PathBuf {
        self.0.join("root/etc/nami/system.nami")
    }

    fn spool(&self) -> PathBuf {
        self.0.join("state/nami/proposals")
    }

    fn nami(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_nami"));
        c.env("NAMI_ROOT", self.0.join("root"))
            .env("HOME", self.0.join("home"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env("NO_COLOR", "1")
            .env("NAMI_NONINTERACTIVE", "1")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CLAUDECODE")
            // (Whoever runs the tests, a person's commands are a person's.)
            .env_remove("NAMI_AGENT")
            .env_remove("CLAUDE_CODE_CHILD_SESSION")
            .env_remove("GEMINI_CLI")
            // (No desktop to tell: no notification from the tests.)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("XDG_RUNTIME_DIR")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.nami().args(args).output().unwrap()
    }

    /// Requests turned on, as the person does (they're off at first).
    fn asking(self) -> Scratch {
        let out = self.run(&["agents", "requests", "on"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        self
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {} / {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn proposals_in(spool: &Path) -> Vec<Value> {
    std::fs::read_dir(spool).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".json")).map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).unwrap()).unwrap()).collect()
}

#[test]
fn the_skill_goes_where_claude_code_reads_it_once_and_nami_mcp_points_to_it() {
    let s = Scratch::new("skill");
    let shown = s.run(&["skill", "show"]);
    assert!(shown.status.success());
    let skill = String::from_utf8(shown.stdout).unwrap();
    assert!(skill.starts_with("---\nname: nami\ndescription: "), "{skill}");
    assert!(skill.contains(&format!("nami-version: \"{}\"", env!("CARGO_PKG_VERSION"))));

    let file = s.0.join("home/.claude/skills/nami/SKILL.md");
    let out = s.run(&["skill", "install"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains(&format!("installed: {}", file.display())));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), skill);
    let again = s.run(&["skill", "install"]);
    assert!(String::from_utf8_lossy(&again.stdout).contains("up to date"), "{}", String::from_utf8_lossy(&again.stdout));
    // CLAUDE_CONFIG_DIR, and any agent's skills folder.
    let out = s.nami().args(["skill", "install"]).env("CLAUDE_CONFIG_DIR", s.0.join("claude")).output().unwrap();
    assert!(out.status.success());
    assert!(s.0.join("claude/skills/nami/SKILL.md").exists());
    assert!(s.run(&["skill", "install", "--dir", &s.0.join("agents").display().to_string()]).status.success());
    assert_eq!(std::fs::read_to_string(s.0.join("agents/nami/SKILL.md")).unwrap(), skill);
    // Out again, and kept out.
    assert!(s.run(&["skill", "remove"]).status.success());
    assert!(!file.exists() && s.0.join("state/nami/skill-removed").exists());

    // The MCP server is gone, said plainly, with what to do instead.
    let out = s.run(&["mcp"]);
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("nami mcp is gone") && said.contains("nami skill install"), "{said}");
    let help = String::from_utf8(s.run(&["help", "--all"]).stdout).unwrap();
    assert!(help.contains("  skill  ") && !help.contains("  mcp  "), "{help}");
}

#[test]
fn an_agent_reads_changes_its_own_file_and_proposes_the_computers() {
    let s = Scratch::new("agent").asking();
    // Reading the person's own file, and the computer's.
    let got = s.run(&["config", "--user", "get", "packages", "--json"]);
    assert_eq!(json_of(&got), json!(["ripgrep"]));
    let got = s.run(&["config", "get", "packages", "--json", "--file", &s.computer().display().to_string()]);
    assert_eq!(json_of(&got), json!(["firefox"]));

    // Their own file, changed with no one asked.
    let out = s.run(&["config", "--user", "set", "env.EDITOR", "hx"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(std::fs::read_to_string(s.0.join("home/user.nami")).unwrap().contains("EDITOR: hx"));

    // What sets up the computer isn't theirs to install: refused before anything runs, with the proposal.
    let out = s.run(&["install", "--user", "--json", "docker"]);
    assert_eq!(out.status.code(), Some(77));
    let e = json_of(&out);
    assert_eq!(e["error"]["code"], "needs_admin");
    assert!(e["error"]["hint"].as_str().unwrap().contains(r#"nami propose '{"add":{"path":["packages"],"value":"docker"}}'"#), "{e}");
    // The same written with its source: `nixpkgs:docker` is docker.
    let out = s.run(&["install", "--user", "--json", "nixpkgs:docker"]);
    assert_eq!(out.status.code(), Some(77));
    assert_eq!(json_of(&out)["error"]["code"], "needs_admin");

    // The computer's: proposed, kept, and the file untouched. Claude Code says who's asking.
    let out = s.nami().args(["propose", r#"{"add": {"path": ["packages"], "value": "vlc"}}"#, "--reason", "Ada asked for a video player.", "--json", "--quiet"]).env("CLAUDECODE", "1").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let proposed = json_of(&out);
    let id = proposed["id"].as_str().unwrap().to_string();
    assert_eq!(proposed["status"], "pending");
    assert!(proposed["diff"]["raw"].as_str().unwrap().contains("+  - vlc"), "{proposed}");
    assert_eq!(std::fs::read_to_string(s.computer()).unwrap(), COMPUTER);
    let kept = proposals_in(&s.spool());
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["by"], "Claude");
    assert_eq!(kept[0]["reason"], "Ada asked for a video player.");

    // A secret can't go in one.
    let out = s.run(&["propose", r#"{"set": {"path": ["env", "TOKEN"], "value": {"!secret": "abc"}}}"#, "--reason", "A token.", "--by", "Claude", "--quiet"]);
    assert!(!out.status.success());

    // Its status, until someone decides.
    let shown = s.run(&["proposals", "show", &id, "--json"]);
    assert_eq!(json_of(&shown)["status"], "pending");
    let out = s.run(&["proposals", "reject", &id]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let shown = s.run(&["proposals", "show", &id, "--json"]);
    assert_eq!(json_of(&shown)["status"], "rejected");
    assert_eq!(std::fs::read_to_string(s.computer()).unwrap(), COMPUTER);
}

#[test]
fn propose_waits_for_the_decision() {
    let s = Scratch::new("wait").asking();
    let mut waiting = s.nami().args(["propose", r#"{"add": {"path": ["packages"], "value": "vlc"}}"#, "--reason", "A video player.", "--by", "Claude", "--wait", "--timeout", "60"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    // Its proposal, once it's there (on a busy computer that takes a while: as long as it waits
    // itself); then Don't Allow.
    let mut id = None;
    for _ in 0..600 {
        if let Some(p) = proposals_in(&s.spool()).first() {
            id = p["id"].as_str().map(String::from);
            break;
        }
        assert!(waiting.try_wait().unwrap().is_none(), "it ended without a proposal");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let id = id.expect("a proposal");
    let listed = s.nami().args(["proposals", "list", "--json"]).output().unwrap();
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed[0]["id"], id.as_str());
    assert_eq!(listed[0]["summary"], "Apps: + vlc");
    assert!(s.nami().args(["proposals", "reject", &id]).status().unwrap().success());
    let out = waiting.wait_with_output().unwrap();
    assert!(out.status.success());
    let said: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["id"], id.as_str());
    assert_eq!(said["status"], "rejected");
}

#[test]
fn a_stale_proposal_is_refused_with_a_clear_message() {
    let s = Scratch::new("stale").asking();
    let out = s.nami().args(["propose", r#"{"add": {"path": ["packages"], "value": "vlc"}}"#, "--reason", "A video player.", "--by", "Claude", "--json", "--quiet"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    let (id, fingerprint) = (r["id"].as_str().unwrap().to_string(), r["fingerprint"].as_str().unwrap().to_string());
    // Shown as one thing, changed since: refused.
    let out = s.nami().args(["proposals", "apply", &id, "--expect", "0123"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("changed since it was shown"));
    // The computer's file changed underneath: refused, said plainly, and marked stale.
    std::fs::write(s.computer(), format!("{COMPUTER}  - gimp\n")).unwrap();
    let out = s.nami().args(["proposals", "apply", &id, "--expect", &fingerprint]).output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("system.nami changed since Claude asked: nothing was changed. Ask for the change again."), "{said}");
    assert_eq!(std::fs::read_to_string(s.computer()).unwrap(), format!("{COMPUTER}  - gimp\n"));
    let shown = s.nami().args(["proposals", "show", &id, "--json"]).output().unwrap();
    let shown: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(shown["status"], "stale");
    // Nothing that changes nothing, nor without a reason.
    let out = s.nami().args(["propose", r#"{"add": {"path": ["packages"], "value": "firefox"}}"#, "--reason", "Again.", "--quiet"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already"));
}

#[test]
fn requests_are_off_until_the_person_turns_them_on() {
    let s = Scratch::new("requests-off");
    let ask = ["propose", r#"{"add": {"path": ["packages"], "value": "vlc"}}"#, "--reason", "A video player.", "--by", "Claude", "--json", "--quiet"];
    let refused = |out: Output| {
        assert_eq!(out.status.code(), Some(77), "{}", String::from_utf8_lossy(&out.stderr));
        let e = json_of(&out);
        assert_eq!(e["error"]["code"], "needs_person", "{e}");
        assert!(e["error"]["hint"].as_str().unwrap().contains("nami agents requests on"), "{e}");
    };
    refused(s.run(&ask));
    assert!(proposals_in(&s.spool()).is_empty());
    // An error doesn't send an agent to a request that would be refused.
    let out = s.run(&["install", "--user", "--json", "docker"]);
    assert_eq!(out.status.code(), Some(77));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("nami propose"), "{}", String::from_utf8_lossy(&out.stdout));
    // An agent can't turn on either.
    for what in ["requests", "dangerously-skip-permissions"] {
        let out = s.nami().args(["agents", what, "on"]).env("NAMI_AGENT", "test").output().unwrap();
        assert_eq!(out.status.code(), Some(77), "{what}");
    }
    let rules = s.0.join("home/.config/nami/agents.nami");
    assert!(!rules.exists());

    // On: asked for, and listed. The other defaults stay.
    let s = s.asking();
    let now = json_of(&s.run(&["agents", "show", "--json"]));
    assert_eq!((&now["requests"], &now["dangerously-skip-permissions"]), (&json!(true), &json!(false)));
    assert_eq!(now["allow"], json!(["install", "remove", "settings", "files", "propose"]));
    assert!(s.run(&ask).status.success());
    assert_eq!(json_of(&s.run(&["proposals", "list", "--json"])).as_array().unwrap().len(), 1);

    // Off again: refused, and what was asked isn't shown as waiting.
    assert!(s.run(&["agents", "requests", "off"]).status.success());
    refused(s.run(&ask));
    assert_eq!(json_of(&s.run(&["proposals", "list", "--json"])), json!([]));
}
