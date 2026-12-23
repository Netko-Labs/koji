//! Programs in `cases/`, and what each is to do. A `// !` says what is wrong
//! with the line it is on.

mod koji;

use std::sync::atomic::{AtomicUsize, Ordering};

use koji::{Run, koji, scratch};

/// Runs `judge` on every program of a file, several at once.
fn each(name: &str, cases: &str, judge: impl Fn(&str, &str) -> Result<(), String> + Sync) {
    let dir = scratch(name);
    let cases: Vec<(&str, &str)> =
        cases.split("// === ").skip(1).map(|case| case.split_once('\n').unwrap()).collect();
    let next = AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some((title, source)) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let file = dir.join(format!("{}.koji", title.replace(' ', "-")));
                    std::fs::write(&file, source).unwrap();
                    if let Err(why) = judge(file.to_str().unwrap(), source) {
                        wrong.lock().unwrap().push(format!("--- {title}\n{why}"));
                    }
                }
            });
        }
    });
    std::fs::remove_dir_all(dir).unwrap();
    let wrong = wrong.into_inner().unwrap();
    assert!(!cases.is_empty());
    assert!(wrong.is_empty(), "{} of {}\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// The line with the mistake, and what is said of it.
fn mistake(source: &str) -> (usize, &str) {
    let lines = source.lines().enumerate();
    lines.filter_map(|(at, line)| Some((at + 1, line.split_once("// ! ")?.1))).next().unwrap()
}

fn all(run: &Run) -> String {
    format!("{}{}", run.out, run.err)
}

fn refused(file: &str, source: &str) -> Result<(), String> {
    let (line, says) = mistake(source);
    let run = koji(&["check", file]);
    let right = !run.ok && run.err.contains(&format!("{file}:{line}\n")) && run.err.contains(says);
    if right { Ok(()) } else { Err(all(&run)) }
}

/// Once as fast as it goes, and once watched for memory mistakes and leaks.
fn accepted(file: &str, _: &str) -> Result<(), String> {
    for args in [&["test", file][..], &["test", file, "--sanitize"]] {
        let run = koji(args);
        if !run.ok || !run.out.contains("0 failed") {
            return Err(format!("{args:?}\n{}", all(&run)));
        }
    }
    Ok(())
}

#[test]
fn mistakes_in_the_language_are_refused() {
    each("language", include_str!("cases/language-refused.koji"), refused);
}

#[test]
fn what_could_go_wrong_in_memory_is_refused() {
    each("refused", include_str!("cases/ownership-refused.koji"), refused);
}

#[test]
fn what_cannot_is_accepted_and_clean() {
    each("accepted", include_str!("cases/ownership-accepted.koji"), accepted);
}

#[test]
fn everything_made_is_given_back_once() {
    each("memory", include_str!("cases/memory-accepted.koji"), accepted);
}

#[test]
fn the_library_does_what_it_says() {
    each("library", include_str!("cases/library-accepted.koji"), accepted);
}

#[test]
fn a_program_stops_before_it_goes_wrong() {
    each("stops", include_str!("cases/traps-stop.koji"), |file, source| {
        let (line, says) = mistake(source);
        let run = koji(&["run", file]);
        let right = run.code == 101
            && run.err.contains(&format!("{file}:{line}: "))
            && run.err.contains(says);
        if right { Ok(()) } else { Err(all(&run)) }
    });
}

#[test]
fn mistakes_in_jsx_are_refused() {
    each("jsx-refused", include_str!("cases/jsx-refused.koji"), refused);
}

#[test]
fn jsx_shows_and_hears() {
    each("jsx-accepted", include_str!("cases/jsx-accepted.koji"), accepted);
}
