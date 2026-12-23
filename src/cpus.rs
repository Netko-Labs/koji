//! One library or program for every x86-64 there is: each way in is compiled
//! for two kinds of processor, and the first call sees which this one is.
//! AVX-512 is not a third: its compares end in registers slow to read from,
//! and searching boxes took 16% longer with it.

use std::fmt::Write;

use crate::llvm::{Exported, Module};

/// What is compiled, the most able first.
pub const LEVELS: [(&str, &str); 2] = [("x86-64-v3", ".v3"), ("x86-64", ".v1")];

pub fn here() -> bool {
    std::env::consts::ARCH == "x86_64"
}

/// The module with its ways in named for one level, and seen by the others.
pub fn named(module: &Module, suffix: &str) -> String {
    let mut text = module.text.clone();
    for way in &module.exported {
        let Exported { ret, name, params } = way;
        let new = format!("define hidden {ret} @\"{name}{suffix}\"({params})");
        text = text.replacen(&way.head(), &new, 1);
    }
    text
}

/// The ways in themselves. Each goes through a pointer, which starts at the
/// function that sets it.
pub fn doors(module: &Module) -> String {
    let mut text = CPU.to_string();
    for way in &module.exported {
        let Exported { ret, name, params } = way;
        let kind = ret.rsplit(' ').next().unwrap_or("void");
        let give = |call: String| match kind {
            "void" => format!("  tail call void {call}\n  ret void\n"),
            _ => format!("  %r = tail call {ret} {call}\n  ret {kind} %r\n"),
        };
        let [best, any] = LEVELS.map(|(_, suffix)| format!("@\"{name}{suffix}\""));
        for level in [&best, &any] {
            let _ = writeln!(text, "declare hidden {ret} {level}({params})");
        }
        let _ = write!(
            text,
            "@\"to.{name}\" = internal global ptr @\"first.{name}\"

define {ret} @\"{name}\"({params}) nounwind {{
  %to = load atomic ptr, ptr @\"to.{name}\" monotonic, align 8
{}}}

define internal {ret} @\"first.{name}\"({params}) nounwind noinline cold {{
  %able = call i1 @koji.able()
  %to = select i1 %able, ptr {best}, ptr {any}
  store atomic ptr %to, ptr @\"to.{name}\" monotonic, align 8
{}}}

",
            give(format!("%to({params})")),
            give(format!("%to({params})")),
        );
    }
    text
}

/// Whether all that x86-64-v3 is defined by is there, and the system saves the
/// registers it uses.
const CPU: &str = r#"
define internal { i32, i32, i32, i32 } @koji.cpuid(i32 %leaf) nounwind {
  %r = call { i32, i32, i32, i32 } asm sideeffect "cpuid", "={ax},={bx},={cx},={dx},{ax},{cx},~{dirflag},~{fpsr},~{flags}"(i32 %leaf, i32 0)
  ret { i32, i32, i32, i32 } %r
}

define internal i1 @koji.able() nounwind {
start:
  %zero = call { i32, i32, i32, i32 } @koji.cpuid(i32 0)
  %leaves = extractvalue { i32, i32, i32, i32 } %zero, 0
  %has7 = icmp uge i32 %leaves, 7
  br i1 %has7, label %one, label %plain
one:
  ; sse3 ssse3 fma cx16 sse4.1 sse4.2 movbe popcnt osxsave avx f16c
  %l1 = call { i32, i32, i32, i32 } @koji.cpuid(i32 1)
  %c1 = extractvalue { i32, i32, i32, i32 } %l1, 2
  %m1 = and i32 %c1, 953692673
  %ok1 = icmp eq i32 %m1, 953692673
  br i1 %ok1, label %more, label %plain
more:
  ; lahf lzcnt
  %l8 = call { i32, i32, i32, i32 } @koji.cpuid(i32 -2147483647)
  %c8 = extractvalue { i32, i32, i32, i32 } %l8, 2
  %m8 = and i32 %c8, 33
  %ok8 = icmp eq i32 %m8, 33
  ; bmi1 avx2 bmi2
  %l7 = call { i32, i32, i32, i32 } @koji.cpuid(i32 7)
  %b7 = extractvalue { i32, i32, i32, i32 } %l7, 1
  %m7 = and i32 %b7, 296
  %ok7 = icmp eq i32 %m7, 296
  %saved = call { i32, i32 } asm sideeffect "xgetbv", "={ax},={dx},{cx},~{dirflag},~{fpsr},~{flags}"(i32 0)
  %x = extractvalue { i32, i32 } %saved, 0
  %ymm = and i32 %x, 6
  %oky = icmp eq i32 %ymm, 6
  %a = and i1 %ok8, %ok7
  %able = and i1 %a, %oky
  ret i1 %able
plain:
  ret i1 false
}

"#;
