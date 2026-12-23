//! Koji prints and reads floats with code of its own. Rust's is the judge.

mod koji;

use koji::{koji, scratch};

const PRINTS: &str = "
function main() {
  let seed: u64 = 88172645463325252
  for (const _ of 0..6000) {
    seed = seed ^ seed << 13
    seed = seed ^ seed >> 7
    seed = seed ^ seed << 17
    console.log(f64.fromBits(seed), f32.fromBits(u32.wrap(seed)))
  }
}
";

const READS: &str = "
import { readText } from 'std/fs'
function main() {
  const text = readText('LIST') ?? ''
  for (const line of text.lines()) {
    const a: f64 = line.parse() ?? -1
    const b: f32 = line.parse() ?? -1
    console.log(a.toBits(), b.toBits())
  }
}
";

fn seeds() -> impl Iterator<Item = u64> {
    let mut seed: u64 = 88172645463325252;
    std::iter::repeat_with(move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    })
}

fn digits(text: &str) -> usize {
    let digits: String =
        text.split('e').next().unwrap().chars().filter(char::is_ascii_digit).collect();
    digits.trim_matches('0').len()
}

fn run(name: &str, source: &str) -> String {
    let dir = scratch(name);
    let file = dir.join("floats.koji");
    std::fs::write(&file, source).unwrap();
    let run = koji(&["run", file.to_str().unwrap()]);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(run.ok, "{}", run.err);
    run.out
}

#[test]
fn a_float_prints_as_the_fewest_digits_that_read_back() {
    let out = run("prints", PRINTS);
    assert_eq!(out.lines().count(), 6000);
    for (line, seed) in out.lines().zip(seeds()) {
        let (a, b) = line.split_once(' ').unwrap();
        let (x, y) = (f64::from_bits(seed), f32::from_bits(seed as u32));
        if x.is_finite() {
            assert_eq!(a.parse::<f64>().unwrap().to_bits(), x.to_bits(), "{a} is not {x:e}");
            assert!(digits(a) <= digits(&format!("{x:e}")), "{a} is longer than {x:e}");
        }
        if y.is_finite() {
            assert_eq!(b.parse::<f32>().unwrap().to_bits(), y.to_bits(), "{b} is not {y:e}");
            assert!(digits(b) <= digits(&format!("{y:e}")), "{b} is longer than {y:e}");
        }
    }
}

#[test]
fn text_reads_as_the_nearest_float() {
    let mut list: Vec<String> = Vec::new();
    for seed in seeds().take(2000) {
        let x = f64::from_bits(seed);
        if x.is_finite() {
            list.push(format!("{x:e}"));
            list.push(format!("{x:.4e}"));
            // Right between two floats, and a hair above.
            let next = f64::from_bits(seed + 1);
            if x.abs() < 1e60 && x.abs() > 1e-20 && next.is_finite() {
                let between = format!("{x:.60}");
                list.push(between.clone());
                list.push(between + "1");
            }
        }
        let y = f32::from_bits(seed as u32);
        if y.is_finite() {
            list.push(format!(
                "{:.40e}",
                (f64::from(y) + f64::from(f32::from_bits(seed as u32 + 1))) / 2.0
            ));
        }
    }
    list.retain(|text| !text.contains("inf") && !text.contains("NaN"));
    for text in [
        "0",
        "-0",
        "1e400",
        "-1e400",
        "1e-400",
        "4.9e-324",
        "2.4703282292062327e-324",
        "1e23",
        "9007199254740993",
    ] {
        list.push(text.into());
    }
    let file = std::env::temp_dir().join(format!("koji-floats-{}", std::process::id()));
    std::fs::write(&file, list.join("\n")).unwrap();
    let out = run("reads", &READS.replace("LIST", file.to_str().unwrap()));
    std::fs::remove_file(file).unwrap();
    assert_eq!(out.lines().count(), list.len());
    for (line, text) in out.lines().zip(&list) {
        let want = format!(
            "{} {}",
            text.parse::<f64>().unwrap().to_bits(),
            text.parse::<f32>().unwrap().to_bits()
        );
        assert_eq!(line, want, "{text}");
    }
}
