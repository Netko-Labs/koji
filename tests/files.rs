//! Programs of more than one file, and what comes out of the command line.

mod kome;

use kome::{Run, kome, scratch};

const TOUR: &str = "examples/tour.kome";

/// Writes `files` and runs the first.
fn run(name: &str, what: &str, files: &[(&str, &str)]) -> Run {
    let dir = scratch(name);
    for (file, source) in files {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), source).unwrap();
    }
    let run = kome(&[what, dir.join(files[0].0).to_str().unwrap()]);
    std::fs::remove_dir_all(dir).unwrap();
    run
}

#[test]
fn the_tour_prints_what_it_says() {
    let run = kome(&["run", TOUR]);
    assert!(run.ok, "{}", run.err);
    assert_eq!(run.out, include_str!("tour.txt"));
}

#[test]
fn tests_inside_the_examples_pass() {
    for file in [TOUR, "examples/paint-order.kome"] {
        let run = kome(&["test", file, "--sanitize"]);
        assert!(run.ok, "{file}\n{}{}", run.out, run.err);
        assert!(run.out.contains("2 passed; 0 failed"), "{file}\n{}", run.out);
    }
}

#[test]
fn files_use_each_other() {
    let main = "import { Song, play as start } from './music/songs'
function main() {
  const song = Song({ title: 'Umeshu' })
  console.log(start(song), twice(2))
}
export function twice(n: u32): u32 { return n * 2 }";
    let songs = "import { twice } from '../main.kome'
const LOUD: u32 = 4
export type Song = { title: string, volume: u32 = LOUD }
export function play(song: Song): string { return `${song.title} at ${twice(song.volume)}` }";
    let run = run("both", "run", &[("main.kome", main), ("music/songs.kome", songs)]);
    assert!(run.ok, "{}", run.err);
    assert_eq!(run.out, "Umeshu at 8 4\n");
}

#[test]
fn a_mistake_says_which_file_it_is_in() {
    let main = "import { f } from './other'\nfunction main() { f() }";
    let other = "export function f() {\n  const n: u32 = 'a'\n}\nfunction hidden() {}";
    let wrong = run("where", "run", &[("main.kome", main), ("other.kome", other)]);
    assert!(wrong.err.contains("other.kome:2\n"), "{}", wrong.err);
    let main = "import { hidden } from './other'\nfunction main() { hidden() }";
    let wrong = run("hidden", "run", &[("main.kome", main), ("other.kome", other)]);
    assert!(wrong.err.contains("write `export` before `hidden` there"), "{}", wrong.err);
}

#[test]
fn a_failure_of_main_is_printed_and_told() {
    let main = "function main() throws string {\n  throw 'no rice'\n}";
    let run = run("throws", "run", &[("main.kome", main)]);
    assert_eq!((run.code, run.err.as_str()), (1, "error: no rice\n"));
}

#[test]
fn a_test_that_stops_fails_alone() {
    let tests = "test 'bad' {\n  const n = 1\n  assert n == 2\n}\ntest 'good' {\n  assert true\n}";
    let run = run("alone", "test", &[("tests.kome", tests)]);
    assert!(!run.ok);
    assert!(
        run.out.contains("test bad ... FAILED") && run.out.contains("test good ... ok"),
        "{}",
        run.out
    );
    assert!(run.err.contains("tests.kome:3: assertion failed"), "{}", run.err);
}

#[test]
fn a_built_program_stands_alone() {
    let dir = scratch("built");
    let program = dir.join("tour");
    let built = kome(&["build", TOUR, "-o", program.to_str().unwrap()]);
    assert!(built.ok, "{}", built.err);
    let ran = std::process::Command::new(&program).output().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(String::from_utf8_lossy(&ran.stdout), include_str!("tour.txt"));
}
