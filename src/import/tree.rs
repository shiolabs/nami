//! Reads all a configuration sets, a level at a time: what one question can't answer is asked again
//! in parts, so one setting that doesn't evaluate costs only itself.

use serde_json::Value as J;

/// How deep a part that fails is taken apart (`programs.git.settings.user`).
const DEPTH: usize = 4;
/// An error said this often is the configuration's, not a part's: no more is taken apart for it.
const SAME: usize = 6;

/// `path` as a Nix list.
pub fn list(path: &[String]) -> String {
    format!("[ {} ]", path.iter().map(|p| super::evaluated::nix_string(p)).collect::<Vec<_>>().join(" "))
}

/// Puts `v` in `tree` at `path`.
fn put(tree: &mut serde_json::Map<String, J>, path: &[String], v: J) {
    let Some((first, rest)) = path.split_first() else { return };
    if rest.is_empty() {
        tree.insert(first.clone(), v);
        return;
    }
    let e = tree.entry(first.clone()).or_insert_with(|| J::Object(Default::default()));
    if let J::Object(m) = e {
        put(m, rest, v);
    }
}

/// All that `which` ("config", "home") sets (in `some` of its roots), each part that doesn't evaluate taken apart until only
/// what's wrong is left out: that, and why, goes in `failed`. Asked through `ask`, a level at a time.
#[allow(clippy::type_complexity)]
pub fn tree(which: &str, some: Option<&[&str]>, ask: &mut dyn FnMut(&[String]) -> Vec<Result<J, String>>, failed: &mut Vec<(String, String)>) -> Result<J, String> {
    let roots = ask(&[format!("s.hasRoots \"{which}\"")]).remove(0)?;
    let mut out = serde_json::Map::new();
    let mut often = std::collections::HashMap::<String, usize>::new();
    let mut todo: Vec<Vec<String>> = names(&roots).into_iter().filter(|r| some.is_none_or(|s| s.contains(&r.as_str()))).map(|r| vec![r]).collect();
    while !todo.is_empty() {
        let got = ask(&todo.iter().map(|p| format!("s.get \"{which}\" {}", list(p))).collect::<Vec<_>>());
        let mut apart = Vec::new();
        for (path, got) in std::mem::take(&mut todo).into_iter().zip(got) {
            match got {
                Ok(J::Null) => {}
                Ok(v) => put(&mut out, &path, v),
                Err(why) => {
                    let n = often.entry(why.clone()).or_default();
                    *n += 1;
                    if path.len() < DEPTH && *n <= SAME && why != super::evaluated::NO_TIME { apart.push((path, why)) } else { failed.push((path.join("."), why)) }
                }
            }
        }
        if apart.is_empty() {
            break;
        }
        let under = ask(&apart.iter().map(|(p, _)| format!("s.under \"{which}\" {}", list(p))).collect::<Vec<_>>());
        for ((path, why), below) in apart.into_iter().zip(under) {
            let below = below.map(|n| names(&n)).unwrap_or_default();
            if below.is_empty() {
                failed.push((path.join("."), why));
            }
            todo.extend(below.into_iter().map(|k| path.iter().cloned().chain([k]).collect()));
        }
    }
    Ok(J::Object(out))
}

fn names(v: &J) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(J::as_str).map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_that_fails_costs_only_itself() {
        // programs.git.signing doesn't evaluate; programs.fish does.
        let mut ask = |q: &str| -> Result<J, String> {
            Ok(match q {
                "s.hasRoots \"config\"" => serde_json::json!(["time", "programs"]),
                "s.get \"config\" [ \"time\" ]" => serde_json::json!({ "timeZone": "UTC" }),
                "s.get \"config\" [ \"programs\" ]" | "s.get \"config\" [ \"programs\" \"git\" ]" | "s.get \"config\" [ \"programs\" \"git\" \"signing\" ]" => return Err("no key".into()),
                "s.under \"config\" [ \"programs\" ]" => serde_json::json!(["fish", "git"]),
                "s.under \"config\" [ \"programs\" \"git\" ]" => serde_json::json!(["enable", "signing"]),
                "s.under \"config\" [ \"programs\" \"git\" \"signing\" ]" => serde_json::json!([]),
                "s.get \"config\" [ \"programs\" \"fish\" ]" => serde_json::json!({ "enable": true }),
                "s.get \"config\" [ \"programs\" \"git\" \"enable\" ]" => J::Bool(true),
                q => panic!("{q}"),
            })
        };
        let mut failed = Vec::new();
        let t = tree("config", None, &mut |qs| qs.iter().map(|q| ask(q)).collect(), &mut failed).unwrap();
        assert_eq!(t, serde_json::json!({ "time": { "timeZone": "UTC" }, "programs": { "fish": { "enable": true }, "git": { "enable": true } } }));
        assert_eq!(failed, [("programs.git.signing".to_string(), "no key".to_string())]);
    }

    #[test]
    fn one_error_everywhere_is_not_taken_apart_for_ever() {
        let mut asked = 0;
        let mut ask = |q: &str| -> Result<J, String> {
            asked += 1;
            if q.starts_with("s.hasRoots") || q.starts_with("s.under") { Ok(serde_json::json!((0..50).map(|i| format!("k{i}")).collect::<Vec<_>>())) } else { Err("no network".into()) }
        };
        let mut failed = Vec::new();
        tree("home", None, &mut |qs| qs.iter().map(|q| ask(q)).collect(), &mut failed).unwrap();
        assert!(asked < 400, "{asked}");
    }
}
