mod kome;

use kome::{kome, scratch};

/// Runs `source` and wants an error on `line` that has `says` in it.
fn refuses(name: &str, source: &str, line: u32, says: &str) {
    let dir = scratch(name);
    let file = dir.join("bad.kome");
    std::fs::write(&file, source).unwrap();
    let run = kome(&["run", file.to_str().unwrap()]);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(!run.ok, "{name} was accepted");
    assert!(run.err.contains(&format!("bad.kome:{line}\n")), "{name} is on another line\n{}", run.err);
    assert!(run.err.contains(says), "{name} says something else\n{}", run.err);
}

#[test]
fn a_call_says_what_it_gives_up() {
    let song = "type Song = { title: string }\nfunction keep(move song: Song): usize { return song.title.length }\n";
    refuses(
        "no-move",
        &format!("{song}function main() {{\n  const s: Song = {{ title: 'a' }}\n  keep(s)\n}}"),
        5,
        "write `move` before it",
    );
    refuses(
        "no-mut",
        "function bump(mut n: u32) { n += 1 }\nfunction main() {\n  let n: u32 = 1\n  bump(n)\n}",
        4,
        "write `mut` before it",
    );
}

#[test]
fn rusts_borrow_checker_talks_about_kome_lines() {
    refuses(
        "used-after-move",
        "function keep(move s: string): usize { return s.length }\nfunction main() {\n  const s = `a`\n  keep(move s)\n  console.log(s)\n}",
        5,
        "borrow of moved value: `s`",
    );
    refuses(
        "push-while-reading",
        "function main() {\n  let xs: u32[] = [1, 2]\n  for (const x of xs) xs.push(x)\n}",
        3,
        "cannot borrow `xs` as mutable",
    );
    refuses(
        "missing-arm",
        "type Kind = 'quad' | 'path'\nfunction f(k: Kind): u32 {\n  return match (k) { 'quad' => 1 }\n}\nfunction main() { console.log(f('quad')) }",
        3,
        "`Kind::Path` not covered",
    );
}

#[test]
fn js_habits_that_hide_bugs_are_refused() {
    refuses("truthy", "function main() {\n  const n = 3\n  if (n) console.log(n)\n}", 3, "a condition is a bool");
    refuses("const", "function main() {\n  const n = 1\n  n += 1\n}", 3, "declare it with `let`");
    refuses(
        "typo",
        "type Kind = 'quad' | 'path'\nfunction main() {\n  const k: Kind = 'quda'\n}",
        3,
        "it is one of 'quad', 'path'",
    );
    refuses(
        "wrong-type",
        "function f(a: u32): u32 { return a }\nfunction main() { console.log(f('x')) }",
        2,
        "this is string, and it goes where u32 is",
    );
    refuses(
        "wrong-name",
        "function f(a: u32, times: u32 = 1): u32 { return a * times }\nfunction main() { console.log(f(1, tiems: 2)) }",
        2,
        "no parameter `tiems`",
    );
}

#[test]
fn a_mask_is_not_a_condition() {
    refuses(
        "mask",
        "function f(xs: f32[8]): bool {\n  if (xs > 1) return true\n  return false\n}\nfunction main() { console.log(f([1, 2, 3, 4, 5, 6, 7, 8])) }",
        2,
        "write `any(...)` or `all(...)`",
    );
}
