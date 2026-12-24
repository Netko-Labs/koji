//! The engine's own tests, each with what finds memory mistakes.

mod koji;

use std::path::Path;
use std::process::Command;

use koji::koji;

/// What `engine/rim.koji` stands on. Elsewhere there is no engine to test.
const LIBRARIES: [&str; 6] =
    ["wayland-client", "xkbcommon", "vulkan", "freetype2", "harfbuzz", "fontconfig"];

fn can_build() -> bool {
    let there = Command::new("pkg-config").arg("--exists").args(LIBRARIES).status();
    let there = there.is_ok_and(|status| status.success());
    if !there {
        println!("not tested: the engine needs {}", LIBRARIES.join(", "));
    }
    there
}

fn files(folder: &Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, out);
        } else if path.extension().is_some_and(|end| end == "koji") {
            let tests = std::fs::read_to_string(&path).unwrap().contains("\ntest '");
            if tests {
                out.push(path.to_str().unwrap().to_string());
            }
        }
    }
}

#[test]
fn every_part_does_what_it_says() {
    if !can_build() {
        return;
    }
    let mut all = Vec::new();
    files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("engine"), &mut all);
    all.sort();
    assert!(all.len() > 8, "{all:?}");
    for file in all {
        let run = koji(&["test", &file, "--sanitize"]);
        assert!(run.ok, "{file}\n{}{}", run.out, run.err);
    }
}

#[test]
fn the_host_is_a_program() {
    if !can_build() {
        return;
    }
    let run = koji(&["check", "engine/host.koji"]);
    assert!(run.ok, "{}", run.err);
}
