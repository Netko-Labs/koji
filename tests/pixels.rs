//! The loops in `bench/pixels` against the Rust that ships, byte by byte.

mod koji;

use std::process::Command;

use koji::{koji, scratch};

#[test]
fn pixels_come_out_as_they_do_from_rust() {
    let dir = scratch("pixels");
    for cpu in ["auto", "x86-64"] {
        let (library, race) = (dir.join(format!("lib{cpu}.a")), dir.join(cpu));
        let library = library.to_str().unwrap();
        let built =
            koji(&["build", "bench/pixels/pixels.koji", "--lib", "--cpu", cpu, "-o", library]);
        assert!(built.ok, "{}", built.err);
        let rustc = Command::new("rustc")
            .args(["--edition=2024", "-Copt-level=1", "-Clink-arg=-lm", "-o"])
            .arg(&race)
            .arg(format!("-Clink-arg={library}"))
            .arg("bench/pixels/main.rs")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(rustc.status.success(), "{}", String::from_utf8_lossy(&rustc.stderr));
        let done = Command::new(&race).arg("check").output().unwrap();
        assert!(done.status.success(), "{cpu}: {}", String::from_utf8_lossy(&done.stdout));
    }
    std::fs::remove_dir_all(dir).unwrap();
}
