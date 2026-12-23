//! JSX, as far as a pipe to mirin's host: what it is sent, not what it draws.

mod host;
mod koji;

use host::{Node, read};
use koji::koji;

fn drawn(node: &Node) -> String {
    let mut out = String::new();
    node.shown(0, &mut out);
    out
}

/// An app that changes at random, told in changes to one host and whole to
/// another. Both have to end up with the same, every time.
#[test]
fn changes_add_up_to_the_whole() {
    for args in
        [&["run", "tests/ui/shuffle.koji"][..], &["run", "tests/ui/shuffle.koji", "--sanitize"]]
    {
        let run = koji(args);
        assert!(run.ok, "{}", run.err);
        let lines: Vec<&str> = run.out.lines().collect();
        let mut kept: Option<Node> = None;
        let (mut quiet, mut ops, mut whole) = (0, 0, 0);
        for (round, pair) in lines.chunks(2).enumerate() {
            let wanted = drawn(&Node::read(&read(pair[1])));
            if pair[0].is_empty() {
                quiet += 1;
            } else {
                let line = read(pair[0]);
                match &mut kept {
                    Some(tree) if line.get("patch").is_some() => ops += tree.patch(&line),
                    kept => {
                        whole += 1;
                        *kept = Some(Node::read(&line));
                    }
                }
            }
            let got = drawn(kept.as_ref().unwrap());
            assert!(got == wanted, "round {round}: {}\n{got}\nis not\n{wanted}", pair[0]);
        }
        assert_eq!((lines.len(), whole), (6000, 1));
        println!("{quiet} rounds changed nothing, the others took {ops} changes");
        assert!(quiet > 100 && ops > 5000);
    }
}

#[test]
fn an_app_outlives_its_host() {
    let run = koji(&["run", "tests/ui/gone.koji"]);
    assert!(run.ok, "{}", run.err);
    assert_eq!(run.out, "ended\n");
}

/// Its host says nothing at all for a while, and it goes on without.
#[test]
fn timers_and_files_wake_an_app() {
    let run = koji(&["run", "tests/ui/wakes.koji"]);
    assert!(run.ok, "{}", run.err);
    assert_eq!(run.out, "read: from tick 3\nit ticked until the end\n");
}
