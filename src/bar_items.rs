//! What's in the bar, and where: `namios { bar { left [ ] center [ ] right [ ] } }`. A name is one
//! of namiOS's items or a component's folder. A side that's in the file has what it lists; one that
//! isn't has namiOS's own. Read by the desktop, written by Settings, checked by `nami check`.
// Each program uses a part.
#![allow(dead_code)]

pub const SIDES: [&str; 3] = ["left", "center", "right"];

/// namiOS's items by side, in their order, and what Settings calls them. The microphone, camera,
/// recording and screen sharing in use aren't among them: nothing takes those out of the bar.
pub const ITEMS: [&[(&str, &str)]; 3] = [
    &[("menu", "namiOS menu"), ("workspaces", "Workspaces"), ("app", "App menu")],
    &[("clock", "Clock")],
    &[
        ("tray", "App icons"),
        (COMPONENTS, "Components"),
        ("clipboard", "Clipboard"),
        ("processor", "Processor"),
        ("memory", "Memory"),
        ("focus", "Do Not Disturb"),
        ("update", "Update"),
        ("notifications", "Notifications"),
        ("battery", "Battery"),
        ("layout", "Keyboard layout"),
        ("network", "Network"),
        ("sound", "Sound"),
        ("controls", "Control Center"),
    ],
];

/// The components that no side names.
pub const COMPONENTS: &str = "components";

/// Those with a switch, for a side without a list.
pub const SWITCHES: [&str; 3] = ["clipboard", "processor", "memory"];

pub fn is_item(name: &str) -> bool {
    ITEMS.iter().any(|side| side.iter().any(|(n, _)| *n == name))
}

pub fn title(name: &str) -> Option<&'static str> {
    ITEMS.iter().flat_map(|side| side.iter()).find(|(n, _)| *n == name).map(|(_, t)| *t)
}

/// The three sides, from their lists; `on` says which of the switched ones are shown without one.
/// A name on two sides is on the first; namiOS's own order leaves out what another side lists.
pub fn sides(lists: [Option<Vec<String>>; 3], on: impl Fn(&str) -> bool) -> [Vec<String>; 3] {
    let mut seen: Vec<String> = lists.iter().flatten().flatten().filter(|n| *n != "clock").cloned().collect();
    // The clock is where the island is: in the middle, or nowhere.
    seen.push("clock".into());
    let mut listed: Vec<String> = Vec::new();
    let mut i = 0;
    lists.map(|list| {
        let side = i;
        i += 1;
        match list {
            Some(list) if side == 1 && list.iter().any(|n| n == "clock") => vec!["clock".into()],
            Some(list) => list.into_iter().filter(|n| n != "clock" && !listed.contains(n) && { listed.push(n.clone()); true }).collect(),
            None => ITEMS[side].iter().map(|(n, _)| n.to_string()).filter(|n| (side == 1 || !seen.contains(n)) && (!SWITCHES.contains(&n.as_str()) || on(n))).collect(),
        }
    })
}

/// The sides with an item put on another, in front of one of its items or last; `to` none: nowhere.
pub fn placed(sides: &[Vec<String>; 3], name: &str, to: Option<usize>, before: Option<&str>) -> [Vec<String>; 3] {
    if before == Some(name) {
        return sides.clone();
    }
    let mut sides = sides.clone();
    sides.iter_mut().for_each(|s| s.retain(|n| n != name));
    // The clock is alone in the middle, and only there.
    let to = if name == "clock" { to.map(|_| 1) } else { to.filter(|t| *t != 1).or(to.map(|_| 2)) };
    if let Some(side) = to {
        if name == "clock" {
            sides[1].clear();
        }
        let at = before.and_then(|b| sides[side].iter().position(|n| n == b)).unwrap_or(sides[side].len());
        sides[side].insert(at, name.to_string());
    }
    sides
}

/// What's wrong with the lists: the name it's about, and what to say.
pub fn problems(lists: &[Option<Vec<String>>; 3], switched: &[&str]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for (side, list) in lists.iter().enumerate() {
        for name in list.iter().flatten() {
            match seen.iter().find(|(n, _)| n == name) {
                Some((_, first)) if *first == side => out.push((name.clone(), format!("{name} is twice in {}", SIDES[side]))),
                Some((_, first)) => out.push((name.clone(), format!("{name} is in {} and in {}", SIDES[*first], SIDES[side]))),
                None => seen.push((name, side)),
            }
            if name == "clock" && side != 1 {
                out.push((name.clone(), format!("the clock can only be in center, not in {}", SIDES[side])));
            }
        }
    }
    if let Some(list) = lists[1].as_ref().filter(|l| l.len() > 1 && l.iter().any(|n| n == "clock")) {
        let other = list.iter().find(|n| *n != "clock").cloned().unwrap_or_default();
        out.push((other.clone(), format!("the clock is alone in center: {other} goes in left or right")));
    }
    if lists[2].is_some() {
        for name in switched {
            out.push((name.to_string(), format!("{name} does nothing here: the right list says what's shown")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &str) -> Option<Vec<String>> {
        Some(names.split_whitespace().map(String::from).collect())
    }

    #[test]
    fn without_lists_namioss_own() {
        let [left, center, right] = sides([None, None, None], |n| n == "clipboard");
        assert_eq!(left, ["menu", "workspaces", "app"]);
        assert_eq!(center, ["clock"]);
        assert_eq!(right.join(" "), "tray components clipboard focus update notifications battery layout network sound controls");
        assert!(sides([None, None, None], |_| true)[2].contains(&"memory".to_string()));
    }

    #[test]
    fn a_list_is_what_is_shown() {
        let [left, center, right] = sides([None, list(""), list("sound departures memory")], |_| false);
        assert_eq!(left, ["menu", "workspaces", "app"]);
        assert!(center.is_empty());
        assert_eq!(right, ["sound", "departures", "memory"]);
    }

    #[test]
    fn a_name_is_in_one_place() {
        // Moved to the left: no longer in namiOS's own right.
        let [left, _, right] = sides([list("menu battery app"), None, None], |_| true);
        assert_eq!(left, ["menu", "battery", "app"]);
        assert!(!right.contains(&"battery".to_string()) && right.contains(&"sound".to_string()));
        let [left, _, right] = sides([list("sound sound"), None, list("sound network")], |_| true);
        assert_eq!((left, right), (vec!["sound".to_string()], vec!["network".to_string()]));
    }

    #[test]
    fn the_clock_is_alone_in_the_middle() {
        let [left, center, right] = sides([list("clock menu"), list("clock sound"), list("clock")], |_| true);
        assert_eq!((left.join(" "), center.join(" "), right.join(" ")), ("menu".into(), "clock".into(), "".into()));
        assert_eq!(sides([None, list("sound network"), None], |_| true)[1], ["sound", "network"]);
    }

    #[test]
    fn dragged_to_another_place() {
        let now = [vec!["menu", "app"], vec!["clock"], vec!["tray", "sound", "controls"]].map(|s| s.into_iter().map(String::from).collect::<Vec<_>>());
        let said = |s: [Vec<String>; 3]| s.map(|s| s.join(" ")).join(" | ");
        assert_eq!(said(placed(&now, "controls", Some(2), Some("sound"))), "menu app | clock | tray controls sound");
        assert_eq!(said(placed(&now, "tray", Some(2), None)), "menu app | clock | sound controls tray");
        assert_eq!(said(placed(&now, "sound", Some(0), Some("app"))), "menu sound app | clock | tray controls");
        assert_eq!(said(placed(&now, "sound", None, None)), "menu app | clock | tray controls");
        assert_eq!(said(placed(&now, "sound", Some(2), Some("sound"))), said(now.clone()));
        assert_eq!(said(placed(&now, "clock", Some(0), Some("menu"))), said(now.clone()));
        assert_eq!(said(placed(&now, "clock", None, None)), "menu app |  | tray sound controls");
        assert_eq!(said(placed(&now, "sound", Some(1), Some("clock"))), "menu app | clock | tray controls sound");
        for (to, before) in [(None, None), (Some(0), Some("app")), (Some(2), None)] {
            assert!(problems(&placed(&now, "sound", to, before).map(Some), &[]).is_empty());
        }
    }

    #[test]
    fn what_check_says() {
        let said = |l, c, r, on: &[&str]| problems(&[l, c, r], on).into_iter().map(|(_, s)| s).collect::<Vec<_>>();
        assert!(said(None, None, None, &["memory"]).is_empty());
        assert!(said(list("menu app"), list("clock"), list("departures sound"), &[]).is_empty());
        assert_eq!(said(list("menu menu"), None, None, &[]), ["menu is twice in left"]);
        assert_eq!(said(list("sound"), None, list("sound"), &[]), ["sound is in left and in right"]);
        assert_eq!(said(list("clock"), None, None, &[]), ["the clock can only be in center, not in left"]);
        assert_eq!(said(None, list("clock sound"), None, &[]), ["the clock is alone in center: sound goes in left or right"]);
        assert_eq!(said(None, None, list("sound"), &["memory"]), ["memory does nothing here: the right list says what's shown"]);
    }
}
