//! From a file to a program: this crate as far as LLVM's text, then `clang`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::check::{self, Checked};
use crate::program::Program;
use crate::{llvm, own};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Program,
    Tests,
    /// `libname.a` and `name.h`, for C and whatever can call it.
    Library,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cpu {
    /// Any machine of this architecture.
    Any,
    /// This machine and those like it.
    Native,
    Named(String),
}

#[derive(Debug, Clone)]
pub struct Options {
    pub kind: Kind,
    /// Stop at the text for LLVM, to read.
    pub text: bool,
    pub cpu: Cpu,
    /// Finds memory mistakes while it runs, several times slower.
    pub sanitize: bool,
}

/// What was written, the thing itself first.
pub type Built = Vec<PathBuf>;

/// Looks for mistakes, those only a C caller would meet included.
pub fn check(file: &Path) -> Result<(), String> {
    checked(file, Kind::Tests)?;
    checked(file, Kind::Program).map(|_| ())
}

fn checked(file: &Path, kind: Kind) -> Result<(Program, Checked), String> {
    let program = Program::load(file, kind == Kind::Tests)?;
    let checked = check::check(&program, kind == Kind::Tests, kind == Kind::Library)
        .map_err(|diag| program.render(&diag))?;
    own::check(&program, &checked).map_err(|diag| program.render(&diag))?;
    Ok((program, checked))
}

pub fn build(file: &Path, out: &Path, options: &Options) -> Result<Built, String> {
    let (program, checked) = checked(file, options.kind)?;
    let shown = file.display();
    match options.kind {
        Kind::Program if checked.main.is_none() && !options.text => {
            return Err(format!("{shown} has no `main` to run: write `function main() {{`"));
        }
        Kind::Library if checked.exports.is_empty() => {
            return Err(format!(
                "{shown} has nothing for C to call: write `export` before a function"
            ));
        }
        _ => {}
    }
    let mut text =
        llvm::generate(&checked, program.modules.iter().map(|m| m.path.clone()).collect());
    if options.sanitize {
        // Only functions marked so are watched.
        text = text.replace(" nounwind {\n", " nounwind sanitize_address {\n");
    }
    if options.text {
        write(out, &text)?;
        return Ok(vec![out.into()]);
    }
    let scratch = Scratch::new()?;
    let source = scratch.0.join("program.ll");
    write(&source, &text)?;
    if options.kind != Kind::Library {
        clang(&source, out, options, &["-lm"])?;
        return Ok(vec![out.into()]);
    }
    let object = scratch.0.join("library.o");
    clang(&source, &object, options, &["-c", "-fPIC"])?;
    // `ar` adds to an archive that is already there.
    let _ = fs::remove_file(out);
    run(Command::new("ar").arg("rcs").arg(out).arg(&object))?;
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let header = out.with_file_name(file.with_extension("h").file_name().unwrap_or_default());
    write(&header, &llvm::header(&checked, &name))?;
    Ok(vec![out.into(), header])
}

fn clang(source: &Path, out: &Path, options: &Options, more: &[&str]) -> Result<(), String> {
    let mut clang = Command::new("clang");
    clang.args(["-O3", "-Wno-override-module", "-o"]).arg(out).arg(source).args(more);
    match &options.cpu {
        Cpu::Any => {}
        Cpu::Native => _ = clang.arg("-march=native"),
        Cpu::Named(name) => _ = clang.arg(format!("-march={name}")),
    }
    if options.sanitize {
        clang.arg("-fsanitize=address");
    }
    run(&mut clang)
}

fn run(command: &mut Command) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let done = command
        .output()
        .map_err(|e| format!("{name}: {e}. Koji needs clang to make machine code."))?;
    if done.status.success() {
        return Ok(());
    }
    let says = String::from_utf8_lossy(&done.stderr);
    Err(format!("{name} refused what Koji wrote, which is a mistake in Koji:\n{says}"))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A folder of its own, gone when this is.
pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Result<Scratch, String> {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let name = format!("koji-{}-{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Scratch(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
