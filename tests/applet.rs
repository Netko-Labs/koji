//! Applets for Dashi's menu bar, from the shell's side and the host's.

#[allow(dead_code)]
mod host;
mod koji;

mod dashi;

use std::collections::BTreeMap;

use dashi::Applet;
use host::{Json, Node, read};
use koji::koji;

const POWER: &str = r#"{"type":"power","choice":"balanced","available":["low-power","balanced"],"mode":"balanced"}"#;
const PLACE: &str = r#"{"type":"popover","id":"counter","x":900,"y":32,"width":200,"height":80,"output":"eDP-1","namespace":"dashi-popover"}"#;

/// Of all that takes a press, the one at `at`.
fn press(tree: &Node, at: usize) -> String {
    fn pressed<'a>(node: &'a Node, all: &mut Vec<&'a str>) {
        if node.props.get("onPress").is_some() {
            all.push(&node.id);
        }
        node.children.iter().for_each(|child| pressed(child, all));
    }
    let mut all = Vec::new();
    pressed(tree, &mut all);
    format!(r#"{{"type":"press","nodeId":"{}"}}"#, all[at])
}

fn label(line: &Json) -> &str {
    line.get("applet").unwrap().at("label")
}

#[test]
fn an_applet_talks_to_the_shell_and_the_host() {
    std::thread::scope(|scope| {
        for (name, sanitize) in [("applet", false), ("applet-sane", true)] {
            scope.spawn(move || converse(name, sanitize));
        }
    });
}

fn converse(name: &str, sanitize: bool) {
    let mut applet = Applet::start("tests/ui/applet.koji", name, sanitize);
    let mut shell = applet.shell();
    let hello = shell.next("hello");
    assert_eq!(hello.get("manifest").unwrap().at("id"), "dev.example.counter");

    let item = shell.next("applet");
    assert_eq!(label(&item), "0");
    let Some(Json::List(rows)) = item.get("applet").unwrap().get("menu") else { panic!() };
    assert_eq!((rows[0].at("label"), rows[1].at("type")), (r#"One "more""#, "separator"));
    shell.say(POWER);
    assert_eq!(shell.next("applet").get("applet").unwrap().at("tooltip"), "balanced");

    shell.say(r#"{"type":"select","id":"counter","item":"more"}"#);
    assert_eq!(label(&shell.next("applet")), "1");
    shell.say(r#"{"type":"select","id":"counter","item":"quiet"}"#);
    assert_eq!(shell.next("power").at("choice"), "low-power");

    // A click, a press inside, and Escape.
    shell.say(r#"{"type":"activate","id":"counter"}"#);
    assert_eq!(shell.next("popover").get("width"), Some(&Json::Plain("200".into())));
    shell.say(PLACE);
    let mut host = applet.host();
    let opened = host.hear();
    let surface = opened.get("open").unwrap().get("surface").unwrap();
    assert_eq!((surface.at("output"), surface.at("namespace")), ("eDP-1", "dashi-popover"));
    let mut tree = Node::read(&host.hear());
    assert!(tree.props.get("fill").is_some());
    host.say(&press(&tree, 0));
    assert_eq!(tree.patch(&host.hear()), 1);
    assert_eq!(tree.children[0].children[0].words, [Json::Text("11".into())]);
    assert_eq!(label(&shell.next("applet")), "11");
    host.say(&format!(r#"{{"type":"windowkey","nodeId":"{}","key":"escape"}}"#, tree.id));
    shell.next("dismiss");
    host.ends();

    // The app closes it, and then the shell does.
    for by_shell in [false, true] {
        shell.say(r#"{"type":"activate","id":"counter"}"#);
        shell.next("popover");
        shell.say(PLACE);
        let mut host = applet.host();
        host.hear();
        let tree = Node::read(&host.hear());
        if by_shell {
            shell.say(r#"{"type":"dismiss","id":"counter"}"#);
        } else {
            host.say(&press(&tree, 1));
            shell.next("dismiss");
        }
        host.ends();
    }

    // No place for one: the next click asks again.
    for _ in 0..2 {
        shell.say(r#"{"type":"activate","id":"counter"}"#);
        shell.next("popover");
        shell.say(r#"{"type":"error","message":"no place"}"#);
        shell.next("dismiss");
    }

    // The shell starts anew, and finds it as it was.
    drop(shell);
    let mut shell = applet.shell();
    shell.next("hello");
    let item = shell.next("applet");
    assert_eq!(label(&item), "11");
    assert!(item.get("applet").unwrap().get("tooltip").is_none(), "a mode no shell told it");
}

/// Each prop as `where it is`, `name` and what it says.
fn told(node: &Node, at: &str, out: &mut BTreeMap<(String, String), String>) {
    let mut say = |name: &str, value: &Json| {
        out.insert((at.to_string(), name.to_string()), format!("{value:?}"));
    };
    let Json::Object(props) = &node.props else { panic!() };
    for (name, value) in props.iter().filter(|(name, _)| name != "id") {
        match value {
            Json::Object(inner) => inner.iter().for_each(|(name, value)| say(name, value)),
            _ => say(name, value),
        }
    }
    say("what", &Json::Text(format!("{} {:?}", node.kind, node.words)));
    for (i, child) in node.children.iter().enumerate() {
        told(child, &format!("{at}/{i}"), out);
    }
}

/// The popover of ASUS Control, as it is in React and as it is here. React's has
/// no `pressedBackground`, and listens to the pointer to paint that itself.
#[test]
fn the_port_shows_what_the_applet_in_react_shows() {
    let run = koji(&["run", "tests/ui/asus.koji", "--sanitize"]);
    assert!(run.ok, "{}", run.err);
    let lines: Vec<&str> = run.out.lines().collect();
    assert_eq!(lines.len(), 4);
    for (lines, theirs) in lines.chunks(2).zip(["light", "dark"]) {
        let (ours, step) = (lines[0], lines[1]);
        let file = format!("{}/tests/ui/asus/{theirs}.json", env!("CARGO_MANIFEST_DIR"));
        let theirs = std::fs::read_to_string(file).unwrap();
        let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
        told(&Node::read(&read(theirs.trim())), "", &mut a);
        told(&Node::read(&read(ours)), "", &mut b);
        let mut only: BTreeMap<&str, i32> = BTreeMap::new();
        for (place, value) in &a {
            match b.get(place) {
                None => *only.entry(&place.1).or_default() -= 1,
                Some(ours) => assert_eq!(value, ours, "{place:?}"),
            }
        }
        for place in b.keys().filter(|place| !a.contains_key(place)) {
            *only.entry(&place.1).or_default() += 1;
        }
        // The ground around it is what fills the window here.
        let known = [("fill", -1), ("onLayout", -1), ("onPointer", -6), ("pressedBackground", 6)];
        assert_eq!(only, BTreeMap::from(known));
        // With an element that is replaced, the focus would be gone.
        assert!(!step.contains("insert") && !step.contains("remove"), "{step}");
    }
}

#[test]
fn json_is_read_as_it_was_written() {
    let run = koji(&["test", "tests/ui/json.koji", "--sanitize"]);
    assert!(run.ok, "{}{}", run.out, run.err);
    assert!(run.out.contains("7 passed; 0 failed"), "{}", run.out);
}
