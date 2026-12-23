//! A Koji library as C sees it.

mod koji;

use std::process::Command;

use koji::{koji, scratch};

const USES_A_CLASS: &str = r#"
#include "paint-order.h"
#include <stdio.h>

int main(void) {
  PaintOrder *order = PaintOrder_new();
  Rect a = {0, 0, 10, 10}, b = {5, 5, 15, 15}, q = {6, 6, 7, 7}, far = {90, 90, 91, 91};
  PaintOrder_insert(order, &a, 5);
  PaintOrder_insert(order, &b, 9);
  printf("%u %u\n", PaintOrder_highestUnder(order, &q), PaintOrder_highestUnder(order, &far));
  PaintOrder_clear(order);
  printf("%u\n", PaintOrder_highestUnder(order, &q));
  PaintOrder_free(order);
}
"#;

const LIBRARY: &str = "
export type Kind = 'low' | 'high'
export type Range = { least: f32, most: f32, kind: Kind }

export function range(xs: f32[]): Range {
  const [least, most] = [min(xs) ?? 0, max(xs) ?? 0]
  return { least, most, kind: most > 10 ? 'high' : 'low' }
}

export function double(mut xs: i16[]) {
  for (mut x of xs) x *= 2
}

export function vowels(text: string): usize {
  return count(c in 'aeiou' for c of text)
}

export function isWide(range: Range, by: f64): bool {
  return f64(range.most - range.least) > by
}

export function grow(mut xs: i16[]) {
  xs.push(1)
}
";

const USES_FUNCTIONS: &str = r#"
#include "library.h"
#include <stdio.h>
#include <string.h>

int main(int count, char **args) {
  float xs[] = {3, -1, 12};
  Range r;
  range(&r, xs, 3);
  int16_t ys[] = {1, -2, 300};
  double_(ys, 3);
  const char *text = "umeshu and mirin";
  printf("%g %g %d\n", r.least, r.most, r.kind == Kind_high);
  printf("%d %d %d\n", ys[0], ys[1], ys[2]);
  printf("%zu %d %d\n", vowels(text, strlen(text)), isWide(&r, 12.5), isWide(&r, 13));
  fflush(stdout);
  if (count > 1) grow(ys, 3);
}
"#;

#[test]
fn a_c_program_uses_a_koji_class() {
    let dir = scratch("class");
    let archive = dir.join("libpaint.a");
    let built =
        koji(&["build", "examples/paint-order.koji", "--lib", "-o", archive.to_str().unwrap()]);
    assert!(built.ok, "{}", built.err);
    let program = dir.join("uses");
    compile("clang", &dir, USES_A_CLASS, "uses.c", &program, &archive);
    let ran = Command::new(&program).output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "9 0\n0\n");
}

#[test]
fn numbers_text_arrays_and_structs_cross_over() {
    let dir = scratch("functions");
    let (source, archive) = (dir.join("library.koji"), dir.join("library.a"));
    // `double` is a word of C's: the names are the caller's to pick.
    std::fs::write(&source, LIBRARY.replace("function double(", "function double_(")).unwrap();
    let args = ["build", source.to_str().unwrap(), "--lib", "-o", archive.to_str().unwrap()];
    let built = koji(&args);
    assert!(built.ok, "{}", built.err);
    for (compiler, name) in [("clang", "uses.c"), ("clang++", "uses.cpp")] {
        let program = dir.join("uses");
        compile(compiler, &dir, USES_FUNCTIONS, name, &program, &archive);
        let ran = Command::new(&program).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "-1 12 1\n2 -4 600\n6 1 0\n");
        // The memory is C's, and nobody but C can make more of it.
        let ran = Command::new(&program).arg("grow").output().unwrap();
        assert_eq!(ran.status.code(), Some(101));
        assert!(String::from_utf8_lossy(&ran.stderr).contains("`grow` changed the length"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_c_cannot_say_is_refused() {
    let dir = scratch("refused");
    let file = dir.join("names.koji");
    std::fs::write(&file, "export function names(): string[] { return [] }").unwrap();
    let built = koji(&["build", file.to_str().unwrap(), "--lib"]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!built.ok);
    assert!(
        built.err.contains("`names` gives back string[], which C cannot take"),
        "{}",
        built.err
    );
}

fn compile(
    compiler: &str,
    dir: &std::path::Path,
    source: &str,
    name: &str,
    program: &std::path::Path,
    archive: &std::path::Path,
) {
    let file = dir.join(name);
    std::fs::write(&file, source).unwrap();
    let done = Command::new(compiler)
        .args(["-Wall", "-Werror", "-fsanitize=address", "-I"])
        .arg(dir)
        .arg("-o")
        .arg(program)
        .arg(&file)
        .arg(archive)
        .arg("-lm")
        .output()
        .unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}
