//! The names and sizes of `namios { controls { wifi / sound medium } }`, for `nami check`. The
//! desktop has a table of its own; a test there keeps the two the same.

/// namiOS's tiles, and whether each has half the width or all of it.
pub const TILES: &[(&str, &[&str])] = {
    const BOTH: &[&str] = &["small", "medium"];
    const WIDE: &[&str] = &["medium"];
    &[
        ("wifi", BOTH), ("bluetooth", BOTH), ("receiving", BOTH), ("focus", BOTH), ("microphone", BOTH), ("brightness", WIDE), ("sound", WIDE),
        ("airpods", WIDE), ("media", WIDE), ("dark", BOTH), ("night-light", BOTH), ("windows", BOTH), ("keep-awake", BOTH), ("power", BOTH),
        ("capture", BOTH), ("screens", BOTH), ("rotation", BOTH), ("keyboard", BOTH), ("vpn", BOTH), ("timer", BOTH), ("accessibility", BOTH),
        ("components", &["small"]),
    ]
};

pub const SIZES: [&str; 3] = ["small", "medium", "large"];

/// What's wrong in a list of tiles, each with the tile's name, and what to write instead.
#[allow(dead_code)]
pub fn problems(tiles: &[(String, Option<String>)], is_component: impl Fn(&str) -> bool, closest: impl Fn(&str) -> Option<String>) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (i, (name, size)) in tiles.iter().enumerate() {
        let mut add = |said: String, hint: String| out.push((name.clone(), said, hint));
        if tiles[..i].iter().any(|(n, _)| n == name) {
            add(format!("{name} is listed twice"), "keep one".into());
            continue;
        }
        let ours = TILES.iter().find(|(n, _)| n == name);
        if let Some(size) = size {
            if !SIZES.contains(&size.as_str()) {
                add(format!("{name}: {size} is not a size"), "small, medium or large".into());
            } else if let Some((_, sizes)) = ours.filter(|(_, s)| !s.contains(&size.as_str())) {
                add(format!("{name} has no {size} size"), sizes.join(" or "));
            }
        }
        // (A package can bring a component, so a name that's like none of ours is left alone.)
        if ours.is_none() && !is_component(name) && let Some(c) = closest(name) {
            add(format!("{name} is not a tile of Control Center"), format!("did you mean `{c}`?"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_wrong_in_control_center() {
        let say = |tiles: &[(&str, Option<&str>)]| {
            let tiles: Vec<_> = tiles.iter().map(|(n, s)| (n.to_string(), s.map(String::from))).collect();
            problems(&tiles, |n| n == "sund", |n| n.starts_with('s').then(|| "sound".into())).into_iter().map(|p| format!("{} ({})", p.1, p.2)).collect::<Vec<_>>().join("; ")
        };
        assert_eq!(say(&[("wifi", None), ("sound", Some("medium")), ("desk-lamp", Some("large")), ("components", None)]), "");
        assert_eq!(say(&[("wifi", Some("huge"))]), "wifi: huge is not a size (small, medium or large)");
        assert_eq!(say(&[("sound", Some("small")), ("dark", Some("large"))]), "sound has no small size (medium); dark has no large size (small or medium)");
        assert_eq!(say(&[("sond", None), ("sund", None), ("lamp", None)]), "sond is not a tile of Control Center (did you mean `sound`?)");
        assert_eq!(say(&[("dark", None), ("dark", Some("medium"))]), "dark is listed twice (keep one)");
    }
}
