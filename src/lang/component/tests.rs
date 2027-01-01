use super::*;

/// None: nami's public repo, which has no namiOS and so none of its examples.
fn examples(name: &str) -> Option<(String, std::path::PathBuf)> {
    let dir = std::path::Path::new(option_env!("NAMI_TREE").unwrap_or(env!("CARGO_MANIFEST_DIR"))).ancestors().find(|d| d.join("namios/examples/components").is_dir())?.join("namios/examples/components");
    let dir = Some(dir.join("packages").join(name).join("component")).filter(|d| d.is_dir()).unwrap_or(dir.join(name));
    Some((std::fs::read_to_string(dir.join("component.nami")).unwrap(), dir))
}

/// A component with these lines in `data`, and this view.
fn wrong_in(imports: &str, data: &str, view: &str) -> String {
    let src = format!("{imports}\ncomponent \"A\" {{\n\tplaces {{\n\t\tsettings\n\t}}\n\tdata {{\n{data}\n\t}}\n\tview {{\n{view}\n\t}}\n}}\n");
    match read(&src, &|_| None) {
        Ok(p) => format!("ok {:?}", Some(p.notes)),
        Err(all) => all.iter().map(|m| format!("{}: {} | {}\n", m.line, m.message, m.hint.clone().unwrap_or_default())).collect(),
    }
}

const LIST: &str = "from std import list\nfrom std import fetch\n";
const REPLY: &str = "reply fetch.json \"https://a.example.com/x\" list {\nline text\nat time\nlate time optional\n}\n";

#[test]
fn the_examples_are_read() {
    let Some((_, currency)) = examples("currency") else { return };
    let packages = currency.ancestors().nth(2).unwrap().to_path_buf();
    let mut names: Vec<String> = std::fs::read_dir(packages).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert!(names.len() >= 30, "{names:?}");
    names.extend(["departures", "dns", "weather"].map(String::from));
    for name in &names {
        let (text, dir) = examples(name).unwrap();
        let p = read(&text, &|at| std::fs::read_to_string(dir.join(at)).ok());
        assert!(p.as_ref().is_ok_and(|p| p.notes.is_empty()), "{name}: {p:#?}");
        // And by nami, which has no more than the file.
        assert!(super::super::from_str(&text).is_ok(), "{name}");
    }
}

#[test]
fn what_a_component_reaches_is_read_from_it() {
    if examples("weather").is_none() {
        return;
    }
    let read = |name: &str| {
        let (text, dir) = examples(name).unwrap();
        read(&text, &|at| std::fs::read_to_string(dir.join(at)).ok()).unwrap().program
    };
    assert_eq!(read("weather").hosts, ["geocoding.example.com", "api.example.com"]);
    let dns = read("dns");
    assert_eq!(dns.functions.keys().collect::<Vec<_>>(), ["networks.encrypt", "networks.use-server", "networks.wifi"]);
    assert_eq!(dns.functions["networks.wifi"].commands, ["nmcli"]);
    let said = wrong_in("from std import fetch", "host \"a.example.com\"\nx fetch.text \"https://{host}/x\"", "row \"X\" x");
    assert!(said.contains("the address doesn't say its host"), "{said}");
    let said = wrong_in("from std import fetch", "host \"b\"\nx fetch.text \"https://a.example.com{host}\"", "row \"X\" x");
    assert!(said.contains("the address doesn't say its host"), "{said}");
}

#[test]
fn lines_are_in_the_order_they_need() {
    let Some((text, _)) = examples("currency") else { return };
    let p = read(&text, &|_| None).unwrap();
    let names: Vec<&str> = p.program.data.iter().map(|l| l.name.as_str()).collect();
    let at = |n: &str| names.iter().position(|x| *x == n).unwrap();
    assert!(at("day") < at("found") && at("found") < at("rate") && at("rate") < at("exact") && at("exact") < at("total"));
    let said = wrong_in("from std import math", "a math.add b 1\nb math.add c 1\nc math.add a 1", "row \"A\" a");
    assert!(said.contains("7: these lines need each other: a needs b needs c needs a | One of them has to be a value in state."), "{said}");
}

#[test]
fn a_field_and_a_name_are_never_taken_for_each_other() {
    let ask = |data: &str| wrong_in(LIST, &format!("{REPLY}{data}"), "for r in sorted {\nrow r.line r.at\n}");
    assert!(ask("sorted list.sort reply at").starts_with("ok"));
    // Both a field and a line in data: said, not guessed.
    let said = ask("at 5\nsorted list.sort reply at");
    assert!(said.contains("list.sort: at is a field of the items of reply and also a name here | Give the line at in data another name. Here the field is meant."), "{said}");
    // Only a line in data.
    let said = ask("by \"at\"\nsorted list.sort reply by");
    assert!(said.contains("list.sort takes the name of a field there, and by is text in data"), "{said}");
    // Neither.
    let said = ask("sorted list.sort reply when");
    assert!(said.contains("the items of reply have no when | They have: line, at, late."), "{said}");
    // Where a value goes, a field's name isn't one.
    let said = ask("sorted list.where reply line at");
    assert!(said.contains("there's no at here"), "{said}");
}

#[test]
fn durations_are_written_as_in_every_file() {
    let every = |v: &str| read(&format!("component \"A\" {{\n\tplaces {{\n\t\tsettings\n\t}}\n\tevery {v}\n\tview {{\n\t\ttext \"a\"\n\t}}\n}}\n"), &|_| None).map(|p| p.program.every).map_err(|m| m[0].message.clone());
    assert_eq!((every("\"60s\""), every("\"5m\""), every("\"1h\""), every("60")), (Ok(60), Ok(300), Ok(3600), Ok(60)));
    assert!(every("\"5min\"").unwrap_err().contains("the unit is s, m, h, d or w"));
    assert!(every("\"5s\"").unwrap_err().contains("30s at least"));
    let after = |v: &str| wrong_in("from std import time", &format!("x time.after {v}"), "row \"X\" x");
    assert!(after("\"25m\"").starts_with("ok"));
    assert!(after("25").contains("takes a duration there, and 25 is a number"));
    assert!(after("\"25\"").contains("isn't a duration (like 300s, 5m"));
}

#[test]
fn what_likely_goes_wrong_is_said_with_what_to_write() {
    let all = "from std import {\nmath\nlogic\ntime\n}";
    let said = |data: &str, view: &str| wrong_in(all, data, view);
    for (data, view, says) in [
        ("a 1\nb a + 1", "row \"B\" b", "The language has no operators: they're functions, as math.add a b"),
        ("a 1\nb math.round math.add a 1 2", "row \"B\" b", "math.add is given to another function | One function to a line"),
        ("a 1\nb math.add a", "row \"B\" b", "math.add takes 2, and here it's given 1"),
        ("a 1\nb math.plus a 1", "row \"B\" b", "there's no math.plus. math has: math.add,"),
        ("place Aarhus", "row \"B\" place", "there's no Aarhus here | A name is a line in state or data, or a for's. Text goes in quotes: \"Aarhus\"."),
        ("total 1", "row \"B\" totl", "there's no totl here | Is it total?"),
        ("a \"x\"\nb math.add a 1", "row \"B\" b", "a is text"),
        ("a 1", "if a > 1 {\nrow \"B\" a\n}", "if takes one name: if a > 1 isn't one"),
        ("a 1", "if a {\nrow \"B\" a\n} else {\nrow \"C\" a\n}", "else goes on a line of its own"),
        ("a 1\nb math.add a 1", "slider \"B\" b", "it needs change { ... }"),
        ("a 1\nb math.add a 1", "button \"B\" {\nclick {\nset b 2\n}\n}", "b is computed, so it can't be set"),
        ("a 1", "row \"B\" a {\ncolor \"red\"\n}", "row has no color. namiOS draws every element itself"),
        ("a 1", "text_field \"B\" a", "Is it text-field?"),
        ("a 1\na 2", "row \"B\" a", "a is there twice"),
        ("a list.count b", "row \"B\" a", "list isn't imported | At the top of the file: from std import list"),
        ("a 1", "row \"{a + 1}\"", "a text takes a name in { }"),
    ] {
        let got = said(data, view);
        assert!(got.contains(says), "{data} / {view}\n{got}\nnot {says}");
    }
    // One mistake doesn't bring others with it: the imports not used, and the one.
    let got = said("a 1\nb a + 1\nc math.add b 1\nd logic.equal c 2\ne time.now", "row \"B\" c\nrow \"E\" e\nif d {\nrow \"D\" d\n}");
    assert_eq!(got.lines().count(), 1, "{got}");
}

#[test]
fn a_tile_of_control_center() {
    let ask = |places: &str, rest: &str| match read(&format!("component \"A\" {{\n\tplaces {{\n{places}\n\t}}\n\tdata {{\n\t\ta 1\n\t\ton true\n\t}}\n{rest}\n}}\n"), &|_| None) {
        Ok(p) => format!("ok {} {} {}", p.program.tile_size, p.program.tile.len(), p.program.view.len()),
        Err(all) => all.iter().map(|m| format!("{}: {} | {}\n", m.line, m.message, m.hint.clone().unwrap_or_default())).collect(),
    };
    let tile = "control-center-tile";
    assert_eq!(ask(tile, "control-center-tile {\nswitch \"On\" on\n}"), "ok small 1 0");
    assert_eq!(ask(tile, "control-center-tile {\nicon \"sun\"\nswitch \"On\" on\n}"), "ok small 1 0");
    // A slider can be there, as a tile isn't moved by dragging it; a view is what a press opens.
    assert_eq!(ask(tile, "control-center-tile {\nsize medium\nslider \"A\" a\n}\nview {\nrow \"A\" a\n}"), "ok medium 1 1");
    for (places, rest, says) in [
        (tile, "", "places has control-center-tile, so the component needs a control-center-tile block"),
        ("settings", "view {\nrow \"A\" a\n}\ncontrol-center-tile {\nrow \"A\" a\n}", "there's a control-center-tile block, but places has no control-center-tile"),
        (tile, "control-center-tile {\nsize big\nrow \"A\" a\n}", "10: size is small, medium or large | size small"),
        (tile, "control-center-tile {\ntext-field \"A\" a\n}", "10: a tile can't have a text-field: it takes the keyboard"),
        (tile, "control-center-tile {\nicon\nrow \"A\" a\n}", "icon is one icon's name"),
        (tile, "control-center-tile 5", "control-center-tile is a block: control-center-tile { ... }"),
    ] {
        let got = ask(places, rest);
        assert!(got.contains(says), "{places} / {rest}\n{got}\nnot {says}");
    }
}

#[test]
fn a_widget_and_what_it_cant_have() {
    let ask = |places: &str, rest: &str| match read(&format!("component \"A\" {{\n\tplaces {{\n{places}\n\t}}\n\tdata {{\n\t\ta 1\n\t\ton true\n\t}}\n{rest}\n}}\n"), &|_| None) {
        Ok(p) => format!("ok {} {}", p.program.size, p.program.widget.len()),
        Err(all) => all.iter().map(|m| format!("{}: {} | {}\n", m.line, m.message, m.hint.clone().unwrap_or_default())).collect(),
    };
    assert_eq!(ask("widget", "widget {\ntext \"{a}\"\n}"), "ok medium 1");
    assert_eq!(ask("widget", "widget {\nsize small\ntext \"{a}\"\nswitch \"On\" on\nbutton \"More\" {\nclick {\nset a 2\n}\n}\nif on {\nrow \"A\" a\n}\n}"), "ok small 4");
    assert_eq!(ask("bar\nwidget\nsettings", "bar {\ntext \"{a}\"\n}\nview {\nrow \"A\" a\n}\nwidget {\nsize large\nrow \"A\" a\n}"), "ok large 1");
    for (places, rest, says) in [
        ("widget", "", "1: places has widget, so the component needs a widget block"),
        ("settings", "view {\nrow \"A\" a\n}\nwidget {\nrow \"A\" a\n}", "there's a widget block, but places has no widget"),
        ("settings", "", "view is missing"),
        ("widget", "view {\nrow \"A\" a\n}\nwidget {\nrow \"A\" a\n}", "places has none of bar, control-center, control-center-tile and settings"),
        ("widget", "widget {\nsize big\nrow \"A\" a\n}", "10: size is small, medium or large"),
        ("widget", "widget {\nsize small\nsize small\nrow \"A\" a\n}", "11: size is given twice"),
        ("widget", "widget {\ntext-field \"A\" a\n}", "10: a widget can't have a text-field: it takes the keyboard"),
        ("widget", "widget {\nif on {\nslider \"A\" a\n}\n}", "11: a widget can't have a slider: dragging moves the widget"),
        ("widget", "widget {\nsection \"S\" {\nchoice \"A\" a {\noptions {\nx\n}\n}\n}\n}", "11: a widget can't have a choice: its options need a pop-up"),
        ("control-center", "every \"30s\"", "view is missing"),
        ("widget", "widget 5", "widget is a block: widget { ... }"),
        ("desk", "view {\nrow \"A\" a\n}", "places has no desk. It has one or more of: bar, control-center, control-center-tile, dock, island, launcher, screen, widget, settings"),
    ] {
        let got = ask(places, rest);
        assert!(got.contains(says), "{rest}\n{got}\nnot {says}");
    }
    // One with a command is as before.
}

#[test]
fn a_program_is_only_in_a_component() {
    for text in ["user {\n\tif a {\n\t\tb c\n\t}\n}\n", "system laptop {\n\tdata {\n\t\ta 1\n\t}\n}\n", "package a {\n\tfor x {\n\t\ta 1\n\t}\n}\n"] {
        let text = text.replace("user {", "user ada {");
        assert!(super::super::from_str(&text).unwrap_err().hint.is_some_and(|h| h.contains("Only a component has data, view, if, else and for")), "{text}");
    }
    let m = super::super::from_str("from std import math\nuser ada {\n\tpackages {\n\t\tmath\n\t}\n}\n").unwrap_err();
    assert_eq!(m.message, "std is for a component that says what it shows");
}

#[test]
fn a_packages_functions() {
    let ask = |says: &str| functions(&format!("package a {{\n\tfunctions {{\n\t\tx {{\n{says}\n\t\t}}\n\t}}\n}}\n"), "./a").map_err(|m| m.message);
    let f = &ask("run [ \"./log\" \"add\" ]\ntakes {\nb text\na number\n}\nreturns list {\nid text\nn number optional\n}").unwrap()["x"];
    assert_eq!((f.run.len(), f.takes[0].0.as_str(), f.takes[1].0.as_str()), (2, "b", "a"));
    assert!(ask("run \"nmcli\"").unwrap_err().contains("isn't in the package's folder"));
    assert!(ask("run \"./../../x\"").unwrap_err().contains("isn't in the package's folder"));
    assert!(ask("run \"./x\"\naccess {\nnetwork {\na.example.com\n}\n}").unwrap_err().contains("can't reach the network"));
    assert!(ask("run \"./x\"\naccess {\nfiles {\nb\n}\n}").unwrap_err().contains("doesn't take as text"));
}

#[test]
fn what_is_shared_goes_into_a_line() {
    let with = |share: &str, places: &str, data: &str| {
        let src = format!("component \"A\" {{\n\tplaces {{\n\t\t{places}\n\t}}\n\tshare {{\n{share}\n\t}}\n\tdata {{\n{data}\n\t}}\n\tview {{\n\t\ttext word\n\t}}\n}}\n");
        read(&src, &|_| None).map(|p| p.program.share).map_err(|all| all.iter().map(|m| format!("{}: {}", m.line, m.message)).collect::<Vec<_>>().join("\n"))
    };
    let both = with("text word\nlink word", "settings", "word \"\"").unwrap();
    assert_eq!(both.into_iter().collect::<Vec<_>>(), [("link".to_string(), "word".to_string()), ("text".into(), "word".into())]);
    for (share, data, says) in [
        ("film word", "word \"\"", "6: share has no film. It has one or more of: text, link, image, one to a line."),
        ("text", "word \"\"", "6: text takes the name of a line in state"),
        ("text word", "word 5", "6: text word: word has to be plain text in state, as what's shared is put there"),
        ("text word\ntext word", "word \"\"", "7: text is given twice"),
        ("text wrod", "word \"\"", "wrod"),
    ] {
        let said = with(share, "settings", data).unwrap_err();
        assert!(said.contains(says), "{share}: {said}");
    }
}

/// A component with this in its island.
fn island(block: &str) -> String {
    let src = format!("component \"A\" {{\n\tplaces {{\n\t\tisland\n\t}}\n\tdata {{\n\t\tends none\n\t\ton true\n\t}}\n\tisland {{\n{block}\n\t}}\n\tat ends {{\n\t\tset on false\n\t}}\n}}\n");
    match read(&src, &|_| None) {
        Ok(p) => format!("{:?}", p.program.island),
        Err(all) => all.iter().map(|m| format!("{} | {}\n", m.message, m.hint.clone().unwrap_or_default())).collect(),
    }
}

#[test]
fn an_island_has_a_time_a_press_and_two_buttons() {
    let button = |t: &str| format!("button \"{t}\" {{\nicon \"stop\"\nclick {{\nset on false\n}}\n}}\n");
    let said = island(&format!("if on {{\nicon \"mic\"\ntext \"Listening\"\nelapsed ends\nclick {{\nset on false\n}}\n{}}}", button("Cancel")));
    for has in ["Icon(\"mic\")", "Elapsed([\"ends\"])", "Click([Set(\"on\"", "Button { title: Text([Text(\"Cancel\")]), icon: \"stop\""] {
        assert!(said.contains(has), "{has}: {said}");
    }
    assert!(island(&format!("text \"A\"\n{}{}{}", button("A"), button("B"), button("C"))).contains("room for 2 buttons"));
    // An if and its else aren't shown together.
    let two = island(&format!("text \"A\"\nif on {{\n{}{}}}\nelse {{\n{}{}}}", button("A"), button("B"), button("C"), button("D")));
    assert!(two.starts_with('['), "{two}");
    assert!(island("button \"A\"").contains("button takes a title and what it does"));
    assert!(island("button \"A\" {\nicon \"stop\"\n}").contains("button needs click"));
    assert!(island("colour \"red\"").contains("island has no colour. It has: icon, text, countdown, elapsed, click, button, if and else."));
    assert!(island("").contains("needs an island block") || island("").contains("island"));
}

#[test]
fn only_the_island_has_elapsed_and_buttons() {
    let bar = "component \"A\" {\n\tplaces {\n\t\tbar\n\t}\n\tview {\n\t\ttext \"A\"\n\t}\n\tbar {\n\t\ttext \"A\"\n\t\telapsed x\n\t}\n}\n";
    assert!(read(bar, &|_| None).unwrap_err()[0].message.contains("bar has no elapsed. It has: icon, text, countdown, click, if and else."));
}

/// namiOS's dictation says in the island that the microphone is on.
#[test]
fn dictations_component_is_read() {
    let Some(dir) = std::path::Path::new(option_env!("NAMI_TREE").unwrap_or(env!("CARGO_MANIFEST_DIR"))).ancestors().map(|d| d.join("namios/dictation/component")).find(|d| d.is_dir()) else { return };
    let p = read(&std::fs::read_to_string(dir.join("component.nami")).unwrap(), &|at| std::fs::read_to_string(dir.join(at)).ok()).unwrap();
    assert_eq!((p.places, p.notes), (vec!["island".to_string(), "settings".to_string()], Vec::new()));
    assert_eq!(p.program.functions["dictation.stop"].commands, ["dictate", "flock", "timeout"]);
}

/// A component with this in its launcher block, and this as its first line in data.
fn launcher(first: &str, block: &str, more: &str) -> String {
    let used: String = ["clipboard", "link"].iter().filter(|m| format!("{first}\n{block}\n{more}").contains(&format!("{m}."))).map(|m| format!("from desktop import {m}\n")).collect();
    let src = format!("{used}component \"A\" {{\n\tplaces {{\n\t\tlauncher\n\t}}\n\tdata {{\n\t\t{first}\n\t\tends none\n\t\ton true\n\t}}\n\tlauncher {{\n{block}\n\t}}\n{more}}}\n");
    match read(&src, &|_| None) {
        Ok(p) => {
            let p = p.program;
            format!("query={} {:?}", p.query, p.launcher)
        }
        Err(all) => all.iter().map(|m| format!("{} | {}\n", m.message, m.hint.clone().unwrap_or_default())).collect(),
    }
}

#[test]
fn the_launcher_has_rows_for_what_is_typed() {
    let ok = launcher("phrase \"\"", "query phrase\nif on {\nrow phrase {\nicon \"smile\"\ndetail \"Copy\"\nclick {\nclipboard.copy phrase\nlink.open \"https://example.com/{phrase}\"\n}\n}\n}", "");
    assert!(ok.starts_with("query=phrase [If"), "{ok}");
    for (first, block, says) in [
        ("phrase \"\"", "row \"A\"", "the launcher block needs query"),
        ("phrase 5", "query phrase\nrow \"A\"", "phrase has to be plain text in state"),
        ("phrase \"\"", "query phrase\nbutton \"A\" {\nclick {\nset on false\n}\n}", "the launcher can't have a button: its results are rows"),
        ("phrase \"\"", "query phrase", "needs a launcher block"),
    ] {
        let got = launcher(first, block, "");
        assert!(got.contains(says), "{block}\n{got}\nnot {says}");
    }
}

#[test]
fn only_a_press_copies_or_opens_a_page() {
    for does in ["clipboard.copy phrase", "link.open \"https://example.com\"", "if on {\nclipboard.copy phrase\n}"] {
        let got = launcher("phrase \"\"", "query phrase\nrow phrase", &format!("\tat ends {{\n{does}\n\t}}\n"));
        assert!(got.contains("needs a press"), "{does}: {got}");
    }
    let got = launcher("phrase \"\"", "query phrase\nrow phrase", "");
    assert!(!got.contains('|'), "{got}");
    // Nor a line in data, which is computed without one.
    let got = launcher("phrase clipboard.copy \"A\"", "query phrase\nrow \"A\"", "");
    assert!(got.contains('|'), "{got}");
}

#[test]
fn a_function_runs_or_watches() {
    let read = |says: &str| super::functions(&format!("package a {{\n\tfunctions {{\n\t\tnow {{\n{says}\n\t\t}}\n\t}}\n}}\n"), "./a").map(|f| (f["now"].watch, f["now"].run.join(" "))).map_err(|m| m.message);
    assert_eq!(read("run \"./now\"\nreturns number"), Ok((false, "./now".into())));
    assert_eq!(read("watch \"./now\"\nreturns number"), Ok((true, "./now".into())));
    assert_eq!(read("watch [ \"./now\" \"all\" ]\nreturns {\npercent number\n}"), Ok((true, "./now all".into())));
    assert_eq!(read("watch \"./now\"\nrun \"./b\"\nreturns number"), Err("now has two programs".into()));
    assert_eq!(read("watch \"./now\""), Err("now watches, and returns nothing".into()));
    assert_eq!(read("watch \"./now\"\ntakes {\nid text\n}\nreturns number"), Err("now watches, and takes values".into()));
    assert_eq!(read("watch \"now\"\nreturns number"), Err("now runs now, which isn't in the package's folder".into()));
}

#[test]
fn a_press_on_the_bar_needs_an_item_that_keeps_running() {
    let read = |how: &str, view: &str| {
        let src = format!("from ./functions import a\ncomponent \"A\" {{\n\tplaces {{\n\t\tbar\n\t}}\n\tdata {{\n\t\tn a.now\n\t}}\n\tbar {{\n\t\ttext n\n\t\tclick {{\n\t\t\ta.next\n\t\t}}\n\t}}\n{view}}}\n");
        let package = format!("package a {{\n\tfunctions {{\n\t\tnow {{\n\t\t\t{how} \"./now\"\n\t\t\treturns number\n\t\t}}\n\t\tnext {{\n\t\t\trun \"./next\"\n\t\t}}\n\t}}\n}}\n");
        super::read(&src, &|_| Some(package.clone())).map(|p| p.program.watches()).map_err(|m| m[0].message.clone())
    };
    assert_eq!(read("watch", ""), Ok(true));
    assert_eq!(read("run", ""), Err("the bar has a click, and nothing in data watches".into()));
    assert_eq!(read("watch", "\tview {\n\t\ttext n\n\t}\n"), Err("there's a view, and the bar's click is in place of the panel that shows it".into()));
}

#[test]
fn a_desktop_can_be_made_of_what_it_has() {
    let of = |data: &str, view: &str| {
        let src = format!("from desktop import {{\n\tbattery\n\tdock\n\tsound\n}}\ncomponent \"A\" {{\n\tplaces {{\n\t\tbar\n\t}}\n\tdata {{\n\t\t{data}\n\t}}\n\tbar {{\n\t\ticon \"grid\"\n\t}}\n\tview {{\n{view}\t}}\n}}\n");
        super::read(&src, &|_| None).map(|p| p.program).map_err(|m| m.iter().map(|m| m.message.clone()).collect::<Vec<_>>().join("\n"))
    };
    let view = |value: &str| format!("\t\tslider \"Volume\" 40 {{\n\t\t\tmax 100\n\t\t\tchange {{\n\t\t\t\tsound.set {value}\n\t\t\t}}\n\t\t}}\n\t\trow \"Charge\" battery-now\n\t\tfor app in apps {{\n\t\t\tbutton app.name {{\n\t\t\t\tclick {{\n\t\t\t\t\tdock.open app.id\n\t\t\t\t}}\n\t\t\t}}\n\t\t}}\n");
    let p = of("battery-now battery.level\n\t\tapps dock.apps", &view("value")).unwrap();
    assert_eq!(p.functions["sound.set"].takes, [("percent".to_string(), Shape::Number)]);
    let wrong = of("battery-now battery.level\n\t\tapps dock.apps", &view("\"loud\"")).unwrap_err();
    assert!(wrong.contains("sound.set: percent is a number"), "{wrong}");
    // Each has an example of its own shape, and an action says what it changes.
    for d in super::program::DESKTOP {
        // (Nothing is typed in an example.)
        assert!(d.gives.is_none() == d.example.is_empty() || d.name.ends_with(".typed"), "{}", d.name);
        assert!(d.says.starts_with(d.name) && (d.does.is_empty() || d.does.ends_with('.')), "{}", d.name);
    }
    let names: Vec<&str> = super::program::DESKTOP.iter().map(|d| d.name.split('.').next().unwrap()).collect();
    assert!(names.is_sorted(), "a module's are beside each other");
}

#[test]
fn what_the_desktop_has_is_imported() {
    let read = |import: &str, place: &str, data: &str, more: &str| {
        let src = format!("{import}component \"A\" {{\n\tplaces {{\n\t\t{place}\n\t}}\n\tdata {{\n\t\t{data}\n\t\tends none\n\t}}\n\tbar {{\n\t\ttext now\n\t\tclick {{\n\t\t\tset ends none\n\t\t\tkeyboard.next-layout\n\t\t}}\n\t}}\n{more}}}\n");
        super::read(&src, &|_| None).map(|p| p.program).map_err(|m| format!("{} | {}", m[0].message, m[0].hint.clone().unwrap_or_default()))
    };
    let from = "from desktop import keyboard\n";
    let p = read(from, "bar", "now keyboard.layout", "").unwrap();
    assert!(p.watches() && p.functions["keyboard.layout"].desktop == "keyboard.layout" && p.functions["keyboard.next-layout"].returns.is_none());
    // By another name here, it's still the desktop's.
    let p = read("from desktop import keyboard as keys\nfrom desktop import keyboard\n", "bar", "now keys.layout", "").unwrap();
    assert_eq!((p.functions["keys.layout"].desktop.as_str(), p.functions.len()), ("keyboard.layout", 2));
    for (import, place, data, more, says) in [
        ("from desktop import weather\n", "bar", "now 1", "", "desktop has no weather. It has: answer, appearance, apps, battery, bluetooth, brightness, calendar, clipboard, dock, emoji, island, keyboard, level, link, media, memory, network, notifications, processor, search, session, settings, shortcuts, sound, switcher, timer, wifi, windows, workspaces."),
        ("", "bar", "now keyboard.layout", "", "from desktop import keyboard"),
        (from, "bar", "now keyboard.then", "", "keyboard has no function then. It has: layout, next-layout."),
        (from, "bar", "now keyboard.layout \"a\"", "", "keyboard.layout takes nothing, and here it's given 1"),
        (from, "bar", "now keyboard.layout", "\tat ends {\n\t\tkeyboard.next-layout\n\t}\n", "at ends: keyboard.next-layout needs a press"),
        (from, "bar\n\t\tsettings", "now keyboard.layout", "\tview {\n\t\ttext now\n\t}\n", "Settings doesn't have what desktop has"),
    ] {
        let got = read(import, place, data, more).unwrap_err();
        assert!(got.contains(says), "{got}\nnot {says}");
    }
}

#[test]
fn a_command_outside_the_sandbox_isnt_a_component() {
    for block in ["bar", "widget"] {
        let src = format!("component \"Free space\" {{\n\tabout \"A\"\n\t{block} {{\n\t\tevery 60\n\t\trun \"df -h\"\n\t}}\n}}\n");
        let wrong = read(&src, &|_| None).unwrap_err();
        assert_eq!((wrong.len(), wrong[0].line, wrong[0].message.as_str()), (1, 5, "a component's bar and widget can't run a command"));
        assert_eq!(from_before(&src).as_deref(), Some("Free space"));
    }
    assert_eq!(from_before("component \"A\" {\n\tplaces {\n\t\tbar\n\t}\n}\n"), None);
}

#[test]
fn a_view_shown_once_has_no_access_and_answers() {
    let src = |import: &str, places: &str, does: &str| format!("{import}component \"Book a Table\" {{\n{places}\tdata {{\n\t\tname \"Ada\"\n\t}}\n\tview {{\n\t\ttext-field \"Name\" name\n\t\tbutton \"Book\" {{\n\t\t\tclick {{\n\t\t\t\t{does}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n");
    let first = |r: Result<Component, Vec<Mistake>>| r.map(|_| ()).map_err(|m| m[0].message.clone());
    // It sends one, and reads none.
    let reads = "from desktop import notifications\ncomponent \"A\" {\n\tdata {\n\t\tall notifications.all\n\t}\n\tview {\n\t\tfor n in all {\n\t\t\trow n.title\n\t\t}\n\t}\n}\n";
    assert_eq!(read_shown(reads).unwrap_err()[0].message, "a view that's shown can't use notifications.all");
    let sends = "from desktop import notifications\ncomponent \"A\" {\n\tview {\n\t\tbutton \"A\" {\n\t\t\tclick {\n\t\t\t\tnotifications.send \"A\" \"B\"\n\t\t\t}\n\t\t}\n\t}\n}\n";
    read_shown(sends).unwrap();
    let answers = src("from desktop import answer\n", "", "answer.send name");
    assert_eq!(first(read_shown(&answers)), Ok(()));
    // The guide's (namiOS's part of it, which nami's own repo doesn't have).
    let guide = include_str!("../../../docs/guide/scripts-and-agents.md");
    if let Some(form) = guide.split("file=\"form.nami\"\n").nth(1) {
        assert_eq!(first(read_shown(form.split("```").next().unwrap())), Ok(()));
    }
    // One that stays has nobody to answer.
    let stays = src("from desktop import answer\n", "\tplaces {\n\t\tsettings\n\t}\n", "answer.send name");
    assert_eq!(first(read(&stays, &|_| None)), Err("answer.send is for a view shown with nami desktop show".into()));
    // One that could stay can be shown too.
    let both = src("", "\tplaces {\n\t\tsettings\n\t}\n", "set name \"Bob\"");
    assert!(read(&both, &|_| None).is_ok() && read_shown(&both).is_ok());
    for (import, does, says) in [
        ("from ./functions import a\n", "a.now", "a view that's shown can't import a"),
        ("from desktop import keyboard\n", "keyboard.next-layout", "a view that's shown can't import keyboard"),
        ("from nixpkgs import jq\n", "set name \"\"", "a view that's shown can't import jq"),
    ] {
        assert_eq!(first(read_shown(&src(import, "", does))), Err(says.into()));
    }
    let asks = "from std import fetch\ncomponent \"A\" {\n\tdata {\n\t\ta fetch.text \"https://example.com/a\"\n\t}\n\tview {\n\t\ttext \"{a}\"\n\t}\n}\n";
    assert_eq!(first(read_shown(asks)), Err("a view that's shown can't ask example.com".into()));
}

#[test]
fn layouts_are_imported_from_ui() {
    let src = |import: &str, view: &str| format!("{import}component \"A\" {{\n\tplaces {{\n\t\tsettings\n\t}}\n\tview {{\n{view}\n\t}}\n}}\n");
    let first = |import: &str, view: &str| read(&src(import, view), &|_| None).map_err(|m| format!("{} | {}", m[0].message, m[0].hint.clone().unwrap_or_default()));
    let std = "from ui import layout\n";
    let p = first(std, "\t\tlayout.columns {\n\t\t\ttext \"a\"\n\t\t\tlayout.grid 3 {\n\t\t\t\ttext \"b\"\n\t\t\t}\n\t\t}").unwrap();
    let Item::Is(columns) = &p.program.view[0] else { panic!() };
    let Item::Is(grid) = &columns.items[1] else { panic!() };
    assert_eq!((columns.kind.as_str(), grid.kind.as_str(), grid.items.len()), ("layout.columns", "layout.grid", 1));
    for (import, view, says) in [
        ("", "\t\tlayout.stack {\n\t\t\ttext \"a\"\n\t\t}", "from ui import layout"),
        ("", "\t\tcolumns {\n\t\t\ttext \"a\"\n\t\t}", "there's no element columns"),
        (std, "\t\ttext \"a\"", "layout is imported and never used"),
        (std, "\t\tlayout.rows {\n\t\t\ttext \"a\"\n\t\t}", "there's no layout.rows. layout has: circle, columns, grid, layers, stack."),
        (std, "\t\tlayout.grid {\n\t\t\ttext \"a\"\n\t\t}", "layout.grid is a number from 2 to 6 and a block"),
        (std, "\t\tlayout.grid 9 {\n\t\t\ttext \"a\"\n\t\t}", "layout.grid is a number from 2 to 6 and a block"),
        (std, "\t\tlayout.stack {\n\t\t\tsection {\n\t\t\t\ttext \"a\"\n\t\t\t}\n\t\t}", "a section can't be in a layout.stack"),
    ] {
        let got = first(import, view).map(|_| ()).unwrap_err();
        assert!(got.contains(says), "{got}\nnot {says}");
    }
}

#[test]
fn pictures_are_imported_from_ui() {
    let src = |view: &str| format!("from ui import image\ncomponent \"A\" {{\n\tplaces {{\n\t\tsettings\n\t}}\n\tstate {{\n\t\tkind \"a\"\n\t}}\n\tview {{\n\t\t{view}\n\t}}\n}}\n");
    let first = |view: &str| read(&src(view), &|_| None).map_err(|m| format!("{} | {}", m[0].message, m[0].hint.clone().unwrap_or_default()));
    let p = first("image.show \"images/{kind}.png\" {\n\t\t\tabout \"A cover\"\n\t\t\tsize small\n\t\t}").unwrap();
    assert!(p.notes.is_empty() && p.program.hosts.is_empty(), "{:?}", p.notes);
    // One at an address is asked for in data; the view has its name.
    let with = |data: &str, view: &str| read(&src(view).replacen("from ui", "from std import fetch\nfrom ui", 1).replace("kind \"a\"\n\t}", &format!("kind \"a\"\n\t\tids [\n\t\t\t\"x\"\n\t\t]\n\t}}\n\tdata {{\n\t\t{data}\n\t}}")), &|_| None).map_err(|m| m.iter().map(|m| m.message.clone()).collect::<Vec<_>>().join("\n"));
    let p = with("cover fetch.image \"https://covers.example.com/{kind}.jpg\"", "image.show cover").unwrap();
    assert!(p.program.hosts == ["covers.example.com"] && p.notes[0].contains("screen reader"), "{:?}", p.notes);
    for (view, says) in [
        ("image.show \"/etc/a.png\"", "the file is in the component's folder"),
        ("image.show \"../a.png\"", "the file is in the component's folder"),
        ("image.show \"{kind}\"", "the file is in the component's folder"),
        ("image.show \"https://example.com/a.png\"", "a view only shows data | A line in data: cover fetch.image"),
        ("image.show kind", "takes a picture, and kind is text"),
        ("image.show \"a.png\" {\n\t\t\tsize large\n\t\t}", "size is small or medium"),
        ("image.show \"a.png\" {\n\t\t\twidth 40\n\t\t}", "image.show has no width. It has: about, size."),
    ] {
        let got = first(view).map(|_| ()).unwrap_err();
        assert!(got.contains(says), "{got}\nnot {says}");
    }
    let shown = |view: &str| read_shown(&src(view)).map(|_| ()).map_err(|m| m[0].message.clone());
    assert_eq!(shown("image.show \"cover.png\""), Ok(()));
    assert_eq!(shown("image.show \"https://example.com/a.png\""), Err("image.show asks for nothing: a view only shows data".into()));
    assert!(shown("image.show \"{kind}.png\"").is_err() || shown("image.show \"a-{kind}.png\"").unwrap_err().contains("can't have { }"));
    let each = "for id in ids {\n\t\t\tdata {\n\t\t\t\tcover fetch.image \"https://covers.example.com/{id}.jpg\"\n\t\t\t}\n\t\t\timage.show cover\n\t\t}";
    assert_eq!(with("n 1", each).unwrap().program.hosts, ["covers.example.com"]);
    let cover = "cover fetch.image \"https://covers.example.com/a.jpg\"";
    let said = with(cover, "text cover").unwrap_err();
    assert!(said.contains("text: its title is a picture, which isn't one value"), "{said}");
    assert!(with(cover, "text \"{cover}\"").unwrap_err().contains("{cover} is a picture, which can't be in a text"));
    assert!(with("cover fetch.image \"https://{kind}/a.jpg\"", "image.show cover").unwrap_err().contains("doesn't say its host"));
}

/// Its word until 0.52.
#[test]
fn a_file_from_before_is_read_the_same() {
    let now = "component \"A\" {\n\tplaces {\n\t\tsettings\n\t}\n\tview {\n\t\ttext \"Hello\"\n\t}\n}\n";
    let before = now.replace("component ", "plugin ");
    let of = |t: &str| read(t, &|_| None).map(|p| (p.name, p.places, p.program)).unwrap();
    assert_eq!(of(now), of(&before));
    assert_eq!((crate::lang::kind(now), crate::lang::kind(&before)), (Some("component"), Some("component")));
    assert_eq!(crate::lang::from_str(now).unwrap(), crate::lang::from_str(&before).unwrap());
}

#[test]
fn what_can_change_is_state() {
    let of = |blocks: &str| read(&format!("from std import math\ncomponent \"A\" {{\n\tplaces {{\n\t\tsettings\n\t}}\n{blocks}\tview {{\n\t\trow \"B\" b\n\t}}\n}}\n"), &|_| None).map_err(|m| format!("{} | {}", m[0].message, m[0].hint.clone().unwrap_or_default()));
    let now = of("\tstate {\n\t\ta 1\n\t}\n\tdata {\n\t\tb math.add a 1\n\t}\n").unwrap();
    // Before 0.52 it was all in data, which is read the same.
    let before = of("\tdata {\n\t\ta 1\n\t\tb math.add a 1\n\t}\n").unwrap();
    assert_eq!(now.program, before.program);
    assert!(now.notes.is_empty() && before.notes[0].contains("a is a plain value, which goes in state"), "{:?}", before.notes);
    assert!(of("\tstate {\n\t\ta 1\n\t\tb math.add a 1\n\t}\n").unwrap_err().starts_with("b is worked out, so it's a line in data"));
    let twice = of("\tstate {\n\t\tb 1\n\t}\n\tdata {\n\t\tb math.add 1 1\n\t}\n").unwrap_err();
    assert!(twice.contains("b is there twice, in state or data"), "{twice}");
}

#[test]
fn a_component_draws_itself_with_ui() {
    let of = |view: &str| read(&format!("from ui import shape\nfrom desktop import dock\ncomponent \"Dock\" {{\n\tplaces {{\n\t\tbar\n\t}}\n\tdata {{\n\t\tapps dock.apps\n\t}}\n\tbar {{\n\t\ticon \"home\"\n\t}}\n\tview {{\n\t\tfor app in apps {{\n\t\t\t{view}\n\t\t}}\n\t}}\n}}\n"), &|_| None).map(|p| p.program).map_err(|m| m.iter().map(|m| format!("{} | {}", m.message, m.hint.clone().unwrap_or_default())).collect::<Vec<_>>().join("\n"));
    let p = of("shape.box {\ndirection column\nalign center\ngap 4\nfill \"#3d9270\"\nabout app.name\nshape.image app.icon {\nsize 48\nradius 12\n}\nif app.focused {\nshape.box {\nwidth 4\nheight 4\nfill accent\n}\n}\nshape.ring app.windows {\nmax 5\n}\nclick {\ndock.open app.id\n}\n}").unwrap();
    let Item::For { items, .. } = &p.view[0] else { panic!("{:?}", p.view) };
    let Item::Is(b) = &items[0] else { panic!("{items:?}") };
    assert_eq!((b.kind.as_str(), b.items.len(), b.fields.len()), ("shape.box", 3, 5));
    assert!(b.steps.is_some());
    for (view, says) in [
        ("shape.box {\nfill pretty\n}", "fill is a color in quotes"),
        ("shape.box {\ngrow 1.2\n}", "grow needs width, height and click"),
        ("shape.box {\nfill \"#ffffff1\"\n}", "fill is a color in quotes"),
        ("shape.box {\ndirection up\n}", "direction is one of: row, column"),
        ("shape.box {\npadding 900\n}", "padding is a number from 0 to 200"),
        ("shape.box {\nwidth app.name\n}", "app.name is text"),
        ("shape.text app.name {\nradius 4\n}", "shape.text has no radius. It has: size, max-width, weight, color, font, opacity, x, y, align."),
        ("shape.image app.name", "shape.image takes a picture, and app.name is text"),
        ("shape.circle 4", "there's no shape.circle. shape has: box, icon, image, line, path, ring, text."),
        ("shape.text", "shape.text takes one value"),
        ("layout.stack {\ntext \"a\"\n}", "from ui import layout"),
    ] {
        let said = of(view).unwrap_err();
        assert!(said.contains(says), "{said}\nnot {says}");
    }
    let said = |from: &str, module: &str| format!("{:?}", read(&format!("from {from} import {module}\ncomponent \"A\" {{\n}}\n"), &|_| None).unwrap_err());
    assert!(said("std", "shape").contains("shape is in ui, not in std") && said("ui", "math").contains("math is in std, not in ui"));
}

#[test]
fn a_component_can_stand_in_the_docks_place() {
    let of = |places: &str, dock: &str| read(&format!("from desktop import dock\ncomponent \"D\" {{\n\tplaces {{\n\t\t{places}\n\t}}\n\tdata {{\n\t\tapps dock.apps\n\t}}\n{dock}}}\n"), &|_| None).map_err(|m| m.iter().map(|m| format!("{} | {}", m.message, m.hint.clone().unwrap_or_default())).collect::<Vec<_>>().join("\n"));
    let block = |what: &str| format!("\tdock {{\n\t\tfor a in apps {{\n\t\t\t{what}\n\t\t}}\n\t}}\n");
    let p = of("dock", &block("text a.name")).unwrap();
    assert!(p.program.dock.len() == 1 && p.program.view.is_empty() && p.places == ["dock"]);
    for (places, dock, says) in [
        ("dock", String::new(), "places has dock, so the component needs a dock block"),
        ("bar", block("text a.name"), "there's a dock block, but places has no dock"),
        ("dock", block("text-field \"Name\" a.name"), "dock can't have a text-field: it takes the keyboard"),
    ] {
        let said = of(places, &dock).unwrap_err();
        assert!(said.contains(says), "{said}");
    }
}

#[test]
fn a_block_stands_where_it_says() {
    let of = |place: &str, block: &str| read(&format!("from ui import {{\n\tlayout\n\tshape\n}}\ncomponent \"D\" {{\n\tplaces {{\n\t\t{place}\n\t}}\n\t{place} {{\n{block}\nlayout.circle 90 {{\nfrom 180\nto 270\nlayout.layers {{\nshape.icon \"moon\" {{\nturn 20\nx -4\n}}\n}}\n}}\n\t}}\n}}\n"), &|_| None).map_err(|m| m[0].message.clone());
    let p = of("screen", "at bottom-right\nx -20\ny -30\nlayer top").unwrap().program;
    assert_eq!((p.screen_at.at.as_str(), p.screen_at.x, p.screen_at.y, p.screen_at.over, p.screen.len()), ("bottom-right", -20., -30., true, 1));
    let p = of("screen", "at top\nreserve true\nstretch true\nreplaces bar").unwrap().program;
    assert!(p.screen_at.reserve && p.screen_at.stretch && p.screen_at.bar);
    let p = of("dock", "").unwrap().program;
    assert!(p.dock_at.at.is_empty() && p.dock_at.over);
    assert!(!of("screen", "").unwrap().program.screen_at.over);
    for (line, says) in [("at middle", "at is one of: top-left"), ("x far", "x is a number of pixels"), ("layer front", "layer is desktop"), ("at top\nat left", "at is given twice"), ("at top-left\nreserve true", "reserve and stretch are for what is at an edge"), ("replaces dock", "replaces is one of: all-apps, bar, battery, calendar, clipboard, do-not-disturb, emoji, island, level, lock-screen, network, notifications, power, search, shortcuts, sound, switcher"), ("password top", "password is for a component that replaces"), ("replaces lock-screen\npassword middle", "password is where the lock screen's"), ("replaces notifications", "it replaces notifications, and has no notifications.new"), ("replaces search", "it replaces search, and has no search.results"), ("replaces switcher", "it replaces switcher, and has no switcher.apps")] {
        assert!(of("screen", line).unwrap_err().contains(says), "{line}");
    }
}

#[test]
fn each_module_is_where_it_belongs() {
    let of = |imports: &str, data: &str, does: &str| {
        let text = format!("{imports}\ncomponent \"W\" {{\n\tplaces {{\n\t\tbar\n\t}}\n\tdata {{\n\t\t{data}\n\t}}\n\tbar {{\n\t\ttext \"{{x}}\"\n\t}}\n\tview {{\n\t\tbutton \"A\" {{\n\t\t\tclick {{\n\t\t\t\t{does}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n");
        read(&text, &|_| None).map(|c| serde_json::to_string(&c.program).unwrap()).map_err(|all| all.iter().map(|m| format!("{} | {}", m.message, m.hint.clone().unwrap_or_default())).collect::<Vec<_>>().join("\n"))
    };
    let (get, send) = ("x fetch.text \"https://a.example.com/\"", "notifications.send \"A\" \"B\"");
    let now = of("from net import fetch\nfrom desktop import notifications", get, send).unwrap();
    // As 0.51 had them.
    assert_eq!(now, of("from std import {\n\tfetch\n\tnotify\n}", get, "notify.send \"A\" \"B\"").unwrap());
    // One module with what the desktop tells and what std does.
    of("from desktop import notifications", "all notifications.silent\nx \"a\"", send).unwrap();
    for (imports, data, does, says) in [
        ("from std import clipboard", "x \"a\"", "clipboard.copy x", "clipboard is in desktop, not in std | from desktop import clipboard"),
        ("from desktop import fetch", get, send, "fetch is in net, not in desktop"),
        ("from net import list", "x \"a\"", send, "list is in std, not in net"),
        ("", get, send, "fetch isn't imported | At the top of the file: from net import fetch"),
        ("", "x \"a\"", send, "notifications isn't imported | At the top of the file: from desktop import notifications"),
    ] {
        let said = of(imports, data, does).unwrap_err();
        assert!(said.contains(says), "{said}");
    }
    let all: Vec<&str> = FROM.into_iter().flat_map(modules).collect();
    assert_eq!(all.len(), all.iter().collect::<HashSet<_>>().len(), "a module is in one place");
    assert_eq!(modules("std"), ["list", "logic", "map", "math", "text", "time"]);
    assert_eq!(modules("net"), ["fetch"]);
}

#[test]
fn the_lock_screen_opens_nothing() {
    let of = |import: &str, data: &str, does: &str| {
        let std = if does.starts_with("link") { "from desktop import link\n" } else if does.starts_with("clipboard") { "from desktop import clipboard\n" } else { "" };
        let text = format!("{std}from desktop import {import}\nfrom ui import shape\ncomponent \"L\" {{\n\tplaces {{\n\t\tscreen\n\t}}\n\tdata {{\n\t\t{data}\n\t}}\n\tscreen {{\n\t\tat left\n\t\treplaces lock-screen\n\t\tpassword right\n\t\tshape.box {{\n\t\t\tabout \"A\"\n\t\t\ttext \"{{x}}\"\n\t\t\tclick {{\n\t\t\t\t{does}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n");
        read(&text, &|_| None).map_err(|all| all.iter().map(|m| m.message.clone()).collect::<Vec<_>>().join("\n"))
    };
    let at = of("sound", "x sound.level", "sound.mute true").unwrap().program.screen_at;
    assert!(at.lock && at.called() && at.password == "right");
    for (import, data, does, says) in [
        ("windows", "x windows.all", "windows.focus \"1\"", "the lock screen has no windows.focus"),
        ("apps", "x \"a\"", "apps.open \"a\"", "the lock screen has no apps.open"),
        ("notifications", "x notifications.all", "notifications.open \"1\"", "the lock screen has no notifications.open"),
        ("sound", "x sound.level", "link.open \"https://example.com\"", "link.open"),
        ("sound", "x sound.level", "clipboard.copy \"a\"", "clipboard.copy"),
    ] {
        let said = of(import, data, does).unwrap_err();
        assert!(said.contains(says), "{said}");
    }
}

#[test]
fn a_panel_of_namioss_is_drawn_by_a_component() {
    use super::program::{PANELS, replaceable};
    let of = |panel: &str, imports: &str, data: &str, more: &str| {
        let text = format!("{imports}\nfrom ui import shape\ncomponent \"P\" {{\n\tplaces {{\n\t\tscreen\n\t}}\n\tdata {{\n\t\tx {data}\n\t}}\n\tscreen {{\n\t\tat top-right\n\t\t{panel}\n\t\tif x {{\n\t\t\tshape.box {{\n\t\t\t\tabout \"A\"\n\t\t\t\t{more}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n");
        read(&text, &|_| None).map_err(|all| all.iter().map(|m| format!("{} | {}", m.message, m.hint.clone().unwrap_or_default())).collect::<Vec<_>>().join("\n"))
    };
    for (panel, needs, _) in PANELS {
        let import = format!("from desktop import {}", needs.split('.').next().unwrap());
        let at = of(&format!("replaces {panel}"), &import, needs, "").unwrap_or_else(|e| panic!("{panel}: {e}")).program.screen_at;
        assert!(at.panel == panel && at.called() && at.over && !at.arrives(), "{panel}");
        let without = of(&format!("replaces {panel}"), "from desktop import appearance", "appearance.dark", "").unwrap_err();
        assert!(without.contains(&format!("it replaces {panel}, and has no {needs}")), "{without}");
        assert!(replaceable().contains(&panel));
    }
}

#[test]
fn the_clipboard_history_stays_in_the_component() {
    let of = |replaces: &str, more_imports: &str, data: &str, does: &str| {
        let text = format!("from desktop import clipboard\n{more_imports}from ui import shape\ncomponent \"C\" {{\n\tplaces {{\n\t\tscreen\n\t}}\n\tdata {{\n\t\titems clipboard.history\n{data}\t}}\n\tscreen {{\n\t\tat top-right\n{replaces}\t\tfor i in items {{\n\t\t\tshape.box {{\n\t\t\t\tabout i.text\n\t\t\t\tclick {{\n\t\t\t\t\t{does}\n\t\t\t\t}}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n");
        read(&text, &|_| None).map_err(|all| all.iter().map(|m| m.message.clone()).collect::<Vec<_>>().join("\n"))
    };
    let replaces = "\t\treplaces clipboard\n";
    assert!(of(replaces, "", "", "clipboard.pick i.id").is_ok());
    for (replaces, imports, data, does, says) in [
        ("", "", "", "clipboard.pick i.id", "clipboard.history is only for a component that replaces clipboard"),
        (replaces, "from net import fetch\n", "\t\tx fetch.text \"https://a.example.com/\"\n\t\ty x\n", "clipboard.pick i.id", "it reads the clipboard history, and asks a.example.com"),
        (replaces, "from desktop import link\n", "", "link.open \"https://a.example.com/{i.text}\"", "it reads the clipboard history, and opens links"),
    ] {
        let said = of(replaces, imports, data, does).unwrap_err();
        assert!(said.contains(says), "{said}");
    }
}

const PARTS: &str = "from ui import shape\nfrom desktop import sound\n";

/// One in the screen place, with `parts` above it.
fn with_parts(parts: &str, state: &str, screen: &str, files: &[(&str, &str)]) -> Result<Component, String> {
    let src = format!("{parts}\ncomponent \"A\" {{\n\tplaces {{\n\t\tscreen\n\t}}\n\tstate {{\n{state}\n\t}}\n\tdata {{\n\t\tvolume sound.level\n\t}}\n\tscreen {{\n{screen}\n\t}}\n}}\n");
    read(&src, &|at| files.iter().find(|f| f.0 == at).map(|f| f.1.to_string())).map_err(|all| all.iter().map(|m| format!("{}: {} | {}\n", m.line, m.message, m.hint.clone().unwrap_or_default())).collect())
}

#[test]
fn a_part_is_its_lines_with_what_it_is_given() {
    let bar = "part level amount label {\n\tshape.box {\n\t\twidth amount\n\t\tfill accent\n\t\tshape.text \"{label}: {amount} %\"\n\t}\n}\n";
    let by_part = with_parts(&format!("{PARTS}{bar}"), "", "level volume \"Sound\"\nlevel 40 \"Half\"", &[]).unwrap();
    let by_hand = with_parts(PARTS, "", "shape.box {\nwidth volume\nfill accent\nshape.text \"Sound: {volume} %\"\n}\nshape.box {\nwidth 40\nfill accent\nshape.text \"Half: 40 %\"\n}", &[]).unwrap();
    assert_eq!(by_part.program, by_hand.program);
}

#[test]
fn a_part_takes_a_block_and_changes_what_it_is_given() {
    let key = "part key label press {\n\tshape.box {\n\t\tabout label\n\t\tclick {\n\t\t\tpress\n\t\t}\n\t}\n}\npart card inside {\n\tshape.box {\n\t\tinside\n\t}\n}\npart light on {\n\tswitch \"Light\" on\n}\n";
    let p = with_parts(&format!("{PARTS}{key}"), "open false\nlit true\nall [\"a\"]", "card {\nkey \"Open\" {\nset open true\n}\nlight lit\n}\nfor d in all {\nkey d {\nset open false\n}\n}\ncard", &[]).unwrap();
    let said = format!("{:?}", p.program.screen);
    assert!(said.contains("Set(\"open\"") && said.contains("sets: Some(\"lit\")"), "{said}");
}

#[test]
fn a_parts_own_names_are_its_own() {
    // Both go through a list as d.
    let rows = "part names of {\n\tfor d in of {\n\t\tshape.text d\n\t}\n}\n";
    let p = with_parts(&format!("{PARTS}{rows}"), "all [\"a\"]", "for d in all {\nshape.text d\nnames all\n}", &[]);
    assert!(p.is_ok(), "{p:?}");
    let wrong = with_parts(&format!("{PARTS}{rows}"), "one \"a\"", "names one", &[]).unwrap_err();
    assert!(wrong.contains("one is text") && !wrong.contains("--"), "{wrong}");
    let field = with_parts(&format!("{PARTS}part names of {{\n\tfor d in of {{\n\t\tshape.text d.name\n\t}}\n}}\n"), "all [\"a\"]", "names all", &[]).unwrap_err();
    assert!(field.contains("d is text, so it has no name"), "{field}");
}

#[test]
fn what_is_wrong_with_a_part_is_said() {
    let said = |parts: &str, screen: &str| with_parts(&format!("{PARTS}{parts}"), "mine 4", screen, &[]).unwrap_err();
    assert!(said("part a b {\nshape.text b\n}\n", "a").contains("a takes b, and here it has 0 values"));
    assert!(said("part a b {\nshape.text \"{mine}\"\n}\n", "a 4").contains("part a sees only what it's given, and mine is the component's"));
    assert!(said("part a {\na\n}\n", "a").contains("a part doesn't use itself"));
    assert!(said("part row b {\nshape.text b\n}\n", "row 4").contains("row can't be a name here"));
    assert!(said("part a b b {\nshape.text b\n}\n", "a 4 5").contains("takes b twice"));
    // Each a use of the next, twice over: it ends.
    let many: String = (0..8).map(|i| format!("part p{i} {{\n{}}}\n", format!("p{}\n", i + 1).repeat(20))).collect::<String>() + "part p8 {\nshape.text \"a\"\n}\n";
    assert!(said(&many, "p0").contains("more than 20000 lines"));
}

#[test]
fn a_file_of_parts_is_imported() {
    let kit = "from ui import shape\n\npart dot size {\n\tshape.box {\n\t\twidth size\n\t}\n}\n\npart pair {\n\tdot 4\n\tdot 5\n}\n";
    let files = [("./parts/kit/parts.nami", kit)];
    let p = with_parts("from ./parts import kit\nfrom desktop import sound\n", "", "kit.pair\nkit.dot volume", &files);
    assert_eq!(p.map(|p| p.program.screen.len()), Ok(3));
    // It has shape for itself.
    let lent = with_parts("from ./parts import kit\nfrom desktop import sound\n", "", "kit.pair\nshape.text \"a {volume}\"", &files).unwrap_err();
    assert!(lent.contains("shape isn't imported here"), "{lent}");
    let none = with_parts("from ./parts import kit\nfrom desktop import sound\n", "", "kit.round 4", &files).unwrap_err();
    assert!(none.contains("there's no part kit.round. kit has: dot, pair."), "{none}");
    let bad = with_parts("from ./parts import kit\nfrom desktop import sound\n", "", "kit.dot \"a\"", &files).unwrap_err();
    assert!(bad.starts_with("1: ./parts/kit/parts.nami:5: shape.box: width is a number"), "{bad}");
}

#[test]
fn a_shapes_fields_can_be_in_an_if() {
    let p = with_parts(PARTS, "on true", "shape.box {\nwidth 4\nif on {\nfill accent\nshape.text \"on {volume}\"\n}\nelse {\nfill line\n}\n}\nshape.text \"a\" {\nif on {\ncolor muted\n}\n}", &[]).unwrap();
    let Item::Is(b) = &p.program.screen[0] else { panic!() };
    assert_eq!((b.whens.len(), b.items.len(), b.whens[0].other.len()), (1, 1, 1));
    assert!(with_parts(PARTS, "on true", "shape.text \"{volume}\" {\nif on {\nshape.text \"b\"\n}\n}", &[]).unwrap_err().contains("shape.text has no shape.text"));
}

#[test]
fn a_box_can_be_dragged_scrolled_and_have_a_menu() {
    let input = "from ui import {\ninput\nshape\n}\nfrom desktop import sound\n";
    let p = with_parts(input, "order [\"a\" \"b\"]\nlit false\nat 0", "for d in order {\nshape.box {\nabout d\ninput.carry d\ninput.over {\nset order list.move order input.item d\n}\ninput.hover {\nset lit input.on\n}\ninput.drag {\nset at input.across\n}\ninput.key \"escape\" {\nset lit false\n}\ninput.menu {\ninput.choice \"First\" {\nset at 0\n}\ninput.line\nif lit {\ninput.choice \"Off {volume}\" {\nset lit false\n}\n}\n}\n}\n}", &[]);
    assert!(p.as_ref().is_err_and(|e| e.contains("list isn't imported")), "{p:?}");
    let std = format!("{input}from std import list\n");
    let said = |screen: &str| with_parts(&std, "order [\"a\" \"b\"]\nat 0\nlit false", screen, &[]).unwrap_err();
    let p = with_parts(&std, "order [\"a\" \"b\"]", "for d in order {\nshape.box {\ninput.carry d\ninput.over {\nset order list.move order input.item d\n}\ninput.key \"escape\" {\nset order [\"a\" \"b\"]\n}\ninput.menu {\ninput.choice \"First {volume}\" {\nset order list.move order d \"a\"\n}\ninput.line\n}\n}\n}", &[]);
    let p = p.unwrap().program;
    let Item::For { items, .. } = &p.screen[0] else { panic!() };
    let Item::Is(b) = &items[0] else { panic!() };
    assert_eq!((b.on.keys().map(String::as_str).collect::<Vec<_>>(), b.menu.len()), (vec!["key escape", "over"], 2));
    assert!(said("shape.box {\ninput.hover {\nset at input.dx\n}\n}").contains("input has no dx"));
    assert!(said("shape.box {\nclick {\nset at input.dx\n}\n}").contains("input.dx isn't there here | The steps of input.scroll, input.drag have it."));
    assert!(said("shape.box {\ninput.key \"meta\" {\nset at 1\n}\n}").contains("isn't a key it knows"));
    assert!(said("shape.box {\ninput.swipe {\nset at 1\n}\n}").contains("there's no input.swipe"));
}

#[test]
fn a_path_is_read_as_svg_writes_it() {
    use program::{Drawing::*, path_of};
    assert_eq!(path_of("M10,20 l5-5H0v1.5.5z").unwrap(), [Move([10., 20.]), Line([15., 15.]), Line([0., 15.]), Line([0., 16.5]), Line([0., 17.]), Close]);
    assert_eq!(path_of("M0 0 10 10 Q 1 2 3 4 T 7 8").unwrap(), [Move([0., 0.]), Line([10., 10.]), Quad([1., 2.], [3., 4.]), Quad([5., 6.], [7., 8.])]);
    assert_eq!(path_of("m1 1 c1 0 2 1 3 1 S 6 6 7 7 A 5 5 0 0 1 9 9").unwrap()[2..], [Cubic([5., 2.], [6., 6.], [7., 7.]), Arc { radii: [5., 5.], turned: 0., large: false, sweep: true, to: [9., 9.] }]);
    for (wrong, why) in [("", "nothing in it"), ("L 1 1", "where to start"), ("1 1", "begins with a letter"), ("M 1", "takes 2 numbers"), ("M 0 0 X", "isn't a step"), ("M 0 0; L", "isn't part of a path")] {
        assert!(path_of(wrong).unwrap_err().contains(why), "{wrong}: {:?}", path_of(wrong));
    }
}

#[test]
fn a_path_and_a_line_are_shapes() {
    let ok = with_parts(PARTS, "days [1 4 2]", "shape.path \"M 0 0 L {volume} 10\" {\nfill accent\nturn 40\n}\nshape.line days {\nwidth 80\n}\nshape.box {\nscroll down\nmax-height 200\nwrap true\nshadow soft\n}", &[]);
    assert!(ok.is_ok(), "{ok:?}");
    let said = |s: &str| with_parts(PARTS, "", &format!("{s}\nshape.text \"{{volume}}\""), &[]).unwrap_err();
    assert!(said("shape.path \"0 0\"").contains("shape.path: it begins with a letter"));
    assert!(said("shape.line volume").contains("volume is a number, and it has to be a list of numbers"));
    assert!(said("shape.box {\nwrap 4\n}").contains("wrap is true or false"));
}
