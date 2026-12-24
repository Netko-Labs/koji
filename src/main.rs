use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use koji::{Cpu, Kind, Options};

const USAGE: &str = "usage: koji run   FILE.koji   compile and run it
       koji test  FILE.koji   run its tests
       koji check FILE.koji   look for mistakes only
       koji build FILE.koji   write a program next to it

to build:
       -o OUT                 write it there
       --lib                  a library and a header, for C: static, or shared if OUT
                              ends in `.so`
       --cpu NAME             for one kind of processor, or `native` for this one;
                              without it, for all, and the best is picked as it runs
       --emit llvm            what goes to LLVM, to read

to run, test and build:
       --sanitize             find memory mistakes while it runs";

struct Args {
    file: PathBuf,
    out: Option<PathBuf>,
    options: Options,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((what, rest)) => parse(rest).and_then(|args| command(what, &args)),
        None => Err(USAGE.into()),
    };
    result.unwrap_or_else(|message| {
        eprintln!("{message}");
        ExitCode::FAILURE
    })
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut file = None;
    let mut out = None;
    let mut options = Options { kind: Kind::Program, text: false, cpu: Cpu::Auto, sanitize: false };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut next = |what: &str| args.next().ok_or_else(|| format!("{arg} needs {what}"));
        match arg.as_str() {
            "-o" => out = Some(PathBuf::from(next("a path")?)),
            "--lib" => options.kind = Kind::Library,
            "--sanitize" => options.sanitize = true,
            "--cpu" => {
                let name = next("a processor's name")?;
                options.cpu = match name.as_str() {
                    "auto" => Cpu::Auto,
                    "native" => Cpu::Native,
                    name => Cpu::Named(name.into()),
                };
            }
            "--emit" if next("`llvm`")? == "llvm" => options.text = true,
            arg if arg.starts_with('-') || file.is_some() => {
                return Err(format!("what is `{arg}`?\n\n{USAGE}"));
            }
            arg => file = Some(PathBuf::from(arg)),
        }
    }
    let file = file.ok_or(USAGE)?;
    Ok(Args { file, out, options })
}

fn command(what: &str, args: &Args) -> Result<ExitCode, String> {
    match what {
        "check" => koji::check(&args.file).map(|()| ExitCode::SUCCESS),
        "run" => run(args, Kind::Program),
        "test" => run(args, Kind::Tests),
        "build" => {
            let out = args.out.clone().unwrap_or_else(|| beside(&args.file, &args.options));
            for path in koji::build(&args.file, &out, &args.options)? {
                println!("{}", path.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(USAGE.into()),
    }
}

fn beside(file: &Path, options: &Options) -> PathBuf {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    match options.kind {
        _ if options.text => file.with_extension("ll"),
        Kind::Library => file.with_file_name(format!("lib{name}.a")),
        _ => file.with_extension(""),
    }
}

/// For this machine alone, so with all that it can do.
fn run(args: &Args, kind: Kind) -> Result<ExitCode, String> {
    let options = Options { kind, cpu: Cpu::Native, ..args.options.clone() };
    let program = std::env::temp_dir().join(format!("koji-run-{}", std::process::id()));
    koji::build(&args.file, &program, &options)?;
    let status = Command::new(&program).status();
    let _ = std::fs::remove_file(&program);
    let status = status.map_err(|e| format!("{}: {e}", program.display()))?;
    Ok(ExitCode::from(u8::try_from(status.code().unwrap_or(134)).unwrap_or(1)))
}
