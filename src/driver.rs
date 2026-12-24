//! From a file to a program: this crate as far as LLVM's text, then `clang`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::check::{self, Checked};
use crate::llvm::Module;
use crate::program::{Foreign, Program};
use crate::{cpus, llvm, own};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Program,
    Tests,
    /// `libname.a` or `libname.so`, and `name.h`, for C and whatever can call it.
    Library,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cpu {
    /// Every machine of this architecture, each at its best.
    Auto,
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

/// Four times what LLVM lets a loop grow when it is split by a question whose
/// answer holds for all of it. Rows of pixels ask many.
const SPLITS: &str = "-unswitch-threshold=200";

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
    let mut module =
        llvm::generate(&checked, program.modules.iter().map(|m| m.path.clone()).collect());
    if options.sanitize {
        // Only functions marked so are watched.
        module.text = module.text.replace(" nounwind {\n", " nounwind sanitize_address {\n");
    }
    if options.text {
        write(out, &module.text)?;
        return Ok(vec![out.into()]);
    }
    let scratch = Scratch::new()?;
    let mut objects = objects(&module, &scratch.0, options)?;
    objects.extend(foreign(&program.foreign, &scratch.0, options)?);
    let shared = out.extension().is_some_and(|name| name == "so");
    if options.kind != Kind::Library || shared {
        let mut link = Command::new("clang");
        link.arg("-o").arg(out).args(&objects).arg("-lm");
        link.args(packages(&program.foreign, "--libs")?);
        if options.kind == Kind::Library {
            link.arg("-shared");
        }
        if options.sanitize {
            link.arg("-fsanitize=address");
        }
        run(&mut link)?;
    } else {
        // `ar` adds to an archive that is already there.
        let _ = fs::remove_file(out);
        run(Command::new("ar").arg("rcs").arg(out).args(&objects))?;
    }
    if options.kind != Kind::Library {
        return Ok(vec![out.into()]);
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let header = out.with_file_name(file.with_extension("h").file_name().unwrap_or_default());
    write(&header, &llvm::header(&checked, &name))?;
    Ok(vec![out.into(), header])
}

/// Machine code: once, or once for each kind of processor and the way to them.
fn objects(module: &Module, dir: &Path, options: &Options) -> Result<Vec<PathBuf>, String> {
    let any = |name: &str| Some(format!("-march={name}"));
    let parts = match &options.cpu {
        Cpu::Auto if cpus::here() && !options.sanitize => {
            let mut parts: Vec<_> = cpus::LEVELS
                .iter()
                .map(|(cpu, suffix)| (cpus::named(module, suffix), any(cpu)))
                .collect();
            parts.push((cpus::doors(module), None));
            parts
        }
        Cpu::Auto | Cpu::Any => vec![(module.text.clone(), None)],
        Cpu::Native => vec![(module.text.clone(), any("native"))],
        Cpu::Named(name) => vec![(module.text.clone(), any(name))],
    };
    std::thread::scope(|scope| {
        let started: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(at, (text, cpu))| {
                scope.spawn(move || {
                    let source = dir.join(format!("part{at}.ll"));
                    write(&source, text)?;
                    let object = source.with_extension("o");
                    let mut clang = Command::new("clang");
                    clang.args(["-O3", "-Wno-override-module", "-c", "-fPIC"]).args(cpu);
                    clang.args(["-mllvm", SPLITS]);
                    if options.sanitize {
                        clang.arg("-fsanitize=address");
                    }
                    run(clang.arg("-o").arg(&object).arg(&source)).map(|()| object)
                })
            })
            .collect();
        started.into_iter().map(|part| part.join().expect("no part panics")).collect()
    })
}

/// The C that goes along, one object a file.
fn foreign(c: &Foreign, dir: &Path, options: &Options) -> Result<Vec<PathBuf>, String> {
    if c.files.is_empty() {
        return Ok(Vec::new());
    }
    let flags = packages(c, "--cflags")?;
    std::thread::scope(|scope| {
        let started: Vec<_> = c
            .files
            .iter()
            .enumerate()
            .map(|(at, file)| {
                let flags = &flags;
                scope.spawn(move || {
                    let object = dir.join(format!("foreign{at}.o"));
                    let mut clang = Command::new("clang");
                    clang.args(["-O2", "-g0", "-fPIC", "-Wall", "-Wextra", "-c"]).args(flags);
                    if options.sanitize {
                        clang.arg("-fsanitize=address");
                    }
                    let done = clang.arg("-o").arg(&object).arg(file).output();
                    let done = done.map_err(|e| format!("clang: {e}"))?;
                    let says = String::from_utf8_lossy(&done.stderr);
                    if !says.is_empty() {
                        eprint!("{says}");
                    }
                    if !done.status.success() {
                        return Err(format!("{} does not compile", file.display()));
                    }
                    Ok(object)
                })
            })
            .collect();
        started.into_iter().map(|file| file.join().expect("no file panics")).collect()
    })
}

/// What `pkg-config` says it takes to use them.
fn packages(c: &Foreign, what: &str) -> Result<Vec<String>, String> {
    if c.packages.is_empty() {
        return Ok(Vec::new());
    }
    let done = Command::new("pkg-config")
        .arg(what)
        .args(&c.packages)
        .output()
        .map_err(|e| format!("pkg-config: {e}. It finds what `import 'pkg:…'` asks for."))?;
    if !done.status.success() {
        return Err(String::from_utf8_lossy(&done.stderr).trim().to_string());
    }
    let says = String::from_utf8_lossy(&done.stdout);
    Ok(says.split_whitespace().map(str::to_string).collect())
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
