//! The app's command lines checked against nami's own, as nami's test keeps it
//! (src/cli.golden.json, from nami's clap definition): each command and flag there, a value
//! where one is wanted, and never an empty path (clap refuses one: "a value is required").

use serde_json::Value;

const GOLDEN: &str = include_str!("../../src/cli.golden.json");

struct Arg {
    long: Option<String>,
    positional: bool,
    takes_value: bool,
    path: bool,
}

fn field<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let i = s.find(&format!("{name}: Some("))? + name.len() + ": Some(".len();
    let rest = &s[i..];
    Some(&rest[..rest.find(')')?])
}

fn args_of(cmd: &Value) -> Vec<Arg> {
    cmd["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| Arg {
        long: field(s, "long").map(|l| l.trim_matches('"').to_string()),
        positional: field(s, "index").is_some(),
        takes_value: field(s, "num_vals").is_some_and(|n| n != "0"),
        path: field(s, "value_parser").is_some_and(|p| p.contains("path_buf")),
    }).collect()
}

/// Whether nami's command line takes `argv` (without `nami`), or what's wrong with it.
pub fn accepts(argv: &[String]) -> Result<(), String> {
    let golden: Value = serde_json::from_str(GOLDEN).map_err(|e| e.to_string())?;
    let mut args = args_of(&golden[""]);
    let mut cmd = &golden;
    let mut i = 0;
    // The commands, then their subcommands, by name.
    while let Some(name) = argv.get(i) {
        let next = if i == 0 { cmd.get(name.as_str()) } else { cmd["subcommands"].get(name.as_str()) };
        let Some(next) = next.filter(|n| n.is_object()) else { break };
        // A global flag (`--file` on config) holds for what's under it.
        args.retain(|a| a.long.is_some());
        args.extend(args_of(next));
        cmd = next;
        i += 1;
    }
    if i == 0 {
        return Err(format!("nami has no command {:?}", argv.first()));
    }
    let mut positionals = args.iter().filter(|a| a.positional).collect::<Vec<_>>().into_iter();
    while let Some(word) = argv.get(i) {
        if let Some(long) = word.strip_prefix("--") {
            let (long, inline) = long.split_once('=').map_or((long, None), |(l, v)| (l, Some(v)));
            let a = args.iter().find(|a| a.long.as_deref() == Some(long)).ok_or(format!("nami has no --{long} here"))?;
            if a.takes_value && inline.is_none() {
                i += 1;
                let v = argv.get(i).ok_or(format!("--{long} needs a value"))?;
                if a.path && v.is_empty() {
                    return Err(format!("--{long} is empty"));
                }
            }
        } else {
            let a = positionals.next().ok_or(format!("nami takes no more arguments here: {word:?}"))?;
            if a.path && word.is_empty() {
                return Err("a value is required for a folder or file, and it's empty".into());
            }
        }
        i += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::accepts;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_checker_knows_nami_s_command_line() {
        assert!(accepts(&v(&["new", "/home/ada/Projects/shop", "--from", "node"])).is_ok());
        // What New Project ran with no folder typed: refused, as nami refuses it.
        assert!(accepts(&v(&["new", "", "--from", "node"])).is_err());
        assert!(accepts(&v(&["new", "/x", "--form", "node"])).is_err());
        assert!(accepts(&v(&["config", "json", "{}", "--file", "/x/project.nami.yaml"])).is_ok());
        assert!(accepts(&v(&["home", "list", "--json"])).is_ok());
        assert!(accepts(&v(&["nope"])).is_err());
    }
}
