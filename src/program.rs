//! The files of a program: the one asked for, what it imports, and the part of
//! the standard library every file sees.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use crate::ast::Item;
use crate::diag::{Diag, Res, fail, fail_with};
use crate::jsx;
use crate::parser::parse;

/// Seen by every file without an import.
const PRELUDE: &[(&str, &str)] = &[
    ("std/show", include_str!("../std/show.koji")),
    ("std/number", include_str!("../std/number.koji")),
    ("std/float", include_str!("../std/float.koji")),
    ("std/parse", include_str!("../std/parse.koji")),
    ("std/text", include_str!("../std/text.koji")),
    ("std/array", include_str!("../std/array.koji")),
    ("std/map", include_str!("../std/map.koji")),
];

const IMPORTED: &[(&str, &str)] = &[
    ("std/big", include_str!("../std/big.koji")),
    ("std/fs", include_str!("../std/fs.koji")),
    ("std/env", include_str!("../std/env.koji")),
    ("std/json", include_str!("../std/json.koji")),
    ("std/process", include_str!("../std/process.koji")),
    ("std/time", include_str!("../std/time.koji")),
    ("std/ui", include_str!("../std/ui.koji")),
    ("std/tags", include_str!("../std/tags.koji")),
    ("std/window", include_str!("../std/window.koji")),
    ("std/applet", include_str!("../std/applet.koji")),
    ("std/bar", include_str!("../std/bar.koji")),
    ("std/hosts", include_str!("../std/hosts.koji")),
    ("std/order", include_str!("../std/order.koji")),
    ("std/patch", include_str!("../std/patch.koji")),
    ("std/event", include_str!("../std/event.koji")),
    ("std/fields", include_str!("../std/fields.koji")),
    ("std/kept", include_str!("../std/kept.koji")),
    ("std/wakes", include_str!("../std/wakes.koji")),
    ("std/lines", include_str!("../std/lines.koji")),
    ("std/test", include_str!("../std/test.koji")),
];

/// What runs the tests of a file, and always the last of `IMPORTED`.
pub const TESTS: &str = "std/test";

pub struct Module {
    pub path: String,
    /// Where it is, however an import spells it. None in the library.
    file: Option<PathBuf>,
    pub source: String,
    pub items: Vec<Item>,
    /// What a name means in this file: the key of an item, here or elsewhere.
    pub names: HashMap<String, String>,
    exports: HashMap<String, String>,
}

/// What a program has in it that is not Koji.
#[derive(Default)]
pub struct Foreign {
    /// C files, compiled along: `import './rim.c'`.
    pub files: Vec<PathBuf>,
    /// Libraries of the system's, by the names `pkg-config` has for them:
    /// `import 'pkg:vulkan'`.
    pub packages: Vec<String>,
}

pub struct Program {
    pub modules: Vec<Module>,
    /// The file asked for.
    pub main: usize,
    pub foreign: Foreign,
    prelude: HashMap<String, String>,
}

impl Program {
    pub fn load(path: &Path, tests: bool) -> Result<Program, String> {
        let mut program = Program {
            modules: Vec::new(),
            main: 0,
            foreign: Foreign::default(),
            prelude: HashMap::new(),
        };
        for (name, source) in PRELUDE {
            let at = program.add(name, source, None)?;
            program.prelude.extend(program.modules[at].exports.clone());
        }
        program.main = program.file(path)?;
        if tests && program.module(TESTS).is_none() {
            let (name, source) = IMPORTED[IMPORTED.len() - 1];
            program.add(name, source, None)?;
        }
        Ok(program)
    }

    pub fn lookup(&self, module: usize, name: &str) -> Option<&String> {
        self.modules[module].names.get(name).or_else(|| self.prelude.get(name))
    }

    /// Something of the standard library, whatever a file calls its own.
    pub fn std(&self, name: &str) -> &str {
        &self.prelude[name]
    }

    /// The module of an importable part of the library, if somebody imported it.
    pub fn module(&self, path: &str) -> Option<usize> {
        self.modules.iter().position(|m| m.path == path)
    }

    pub fn render(&self, diag: &Diag) -> String {
        let module = &self.modules[diag.module.unwrap_or(self.main)];
        diag.render(&module.path, &module.source)
    }

    fn file(&mut self, path: &Path) -> Result<usize, String> {
        let shown = path.display().to_string();
        let file = path.canonicalize().map_err(|e| format!("{shown}: {e}"))?;
        if let Some(at) = self.modules.iter().position(|m| m.file.as_ref() == Some(&file)) {
            return Ok(at);
        }
        let source = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))?;
        self.add(&shown, &source, Some(file))
    }

    /// Its imports are loaded after it is in the list, so two files may import
    /// each other.
    fn add(&mut self, path: &str, source: &str, file: Option<PathBuf>) -> Result<usize, String> {
        let at = self.modules.len();
        let mut items = parse(source).map_err(|d| d.render(path, source))?;
        jsx::lower(&mut items, at).map_err(|d| d.render(path, source))?;
        let mut names = HashMap::new();
        let mut exports = HashMap::new();
        for item in &items {
            if let Some((name, export)) = named(item) {
                let key = format!("{name}@{at}");
                if export {
                    exports.insert(name.to_string(), key.clone());
                }
                names.insert(name.to_string(), key);
            }
        }
        let (path, source) = (path.to_string(), source.to_string());
        self.modules.push(Module { path, file, source, items, names, exports });
        for item in self.modules[at].items.clone() {
            if let Item::Import { names, from, line } = item {
                if names.is_empty() {
                    self.along(at, &from, line).map_err(|d| self.render(&d.within(at)))?;
                    continue;
                }
                let from = self.import(at, &from, line)?;
                for (name, local) in names {
                    let found = self.modules[from].exports.get(&name).cloned();
                    let key =
                        found.ok_or_else(|| self.render(&self.missing(at, from, &name, line)))?;
                    self.modules[at].names.insert(local, key);
                }
            }
        }
        Ok(at)
    }

    fn along(&mut self, at: usize, from: &str, line: u32) -> Res<()> {
        if let Some(package) = from.strip_prefix("pkg:") {
            if !self.foreign.packages.iter().any(|known| known == package) {
                self.foreign.packages.push(package.into());
            }
            return Ok(());
        }
        if !from.ends_with(".c") {
            return fail_with(
                line,
                format!("nothing is taken from '{from}'"),
                format!(
                    "write `import {{ name }} from '{from}'`, or import a `.c` file or a `pkg:`"
                ),
            );
        }
        let file = Path::new(&self.modules[at].path).with_file_name("").join(from);
        let Ok(file) = file.canonicalize() else {
            return fail(line, format!("there is no file {}", plain(&file).display()));
        };
        if !self.foreign.files.contains(&file) {
            self.foreign.files.push(file);
        }
        Ok(())
    }

    fn import(&mut self, at: usize, from: &str, line: u32) -> Result<usize, String> {
        if let Some((name, source)) = IMPORTED.iter().find(|(name, _)| *name == from) {
            let known = self.modules.iter().position(|m| m.path == *name);
            return known.map_or_else(|| self.add(name, source, None), Ok);
        }
        let asked: Res<PathBuf> = if from.starts_with('.') {
            let file = Path::new(&self.modules[at].path).with_file_name("").join(from);
            Ok(if from.ends_with(".koji") { file } else { file.with_added_extension("koji") })
        } else {
            let std = IMPORTED.iter().map(|(name, _)| *name).collect::<Vec<_>>().join("', '");
            fail_with(
                line,
                format!("there is no '{from}'"),
                format!("import a file as './{from}', or one of '{std}'"),
            )
        };
        let file = asked.map_err(|d| self.render(&d.within(at)))?;
        self.file(&plain(&file))
    }

    fn missing(&self, at: usize, from: usize, name: &str, line: u32) -> Diag {
        let module = &self.modules[from];
        let message = format!("{} has no `{name}` to import", module.path);
        let diag = match module.names.contains_key(name) {
            true => fail_with::<()>(line, message, format!("write `export` before `{name}` there")),
            false => fail(line, message),
        };
        diag.unwrap_err().within(at)
    }
}

/// `a/b/../c` as `a/c`, unless a link makes that another place.
fn plain(path: &Path) -> PathBuf {
    let mut short = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(short.components().next_back(), Some(Component::Normal(_))) =>
            {
                short.pop();
            }
            part => short.push(part),
        }
    }
    let same = matches!((short.canonicalize(), path.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if same { short } else { path.into() }
}

fn named(item: &Item) -> Option<(&str, bool)> {
    match item {
        Item::Const { name, export, .. }
        | Item::Union { name, export, .. }
        | Item::Alias { name, export, .. } => Some((name, *export)),
        Item::Function(f) | Item::Extern(f) => Some((&f.name, f.export)),
        Item::Struct(s) => Some((&s.name, s.export)),
        Item::Import { .. } | Item::Test { .. } | Item::Extend { .. } => None,
    }
}
