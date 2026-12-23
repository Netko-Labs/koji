use std::path::PathBuf;
use std::process::Command;

pub struct Run {
    pub ok: bool,
    #[allow(dead_code)]
    pub out: String,
    pub err: String,
}

pub fn kome(args: &[&str]) -> Run {
    let done = Command::new(env!("CARGO_BIN_EXE_kome"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    Run {
        ok: done.status.success(),
        out: String::from_utf8_lossy(&done.stdout).into_owned(),
        err: String::from_utf8_lossy(&done.stderr).into_owned(),
    }
}

pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kome-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
