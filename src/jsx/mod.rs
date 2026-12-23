//! JSX, written out before anything is checked. A function that gives an
//! `Element` becomes one that tells a `Ui` (`std/ui.koji`) what it shows, in
//! order, and gives nothing: no element is ever made. `docs/jsx.md` has an
//! example of what comes out.

mod build;
mod components;
mod events;
mod show;
mod tags;
mod views;

pub use build::{INPUTS, UI};

use std::collections::{HashMap, HashSet};

use crate::ast::{Expr, ExprKind, Function, Item, Mode, Param, Stmt, StmtKind};
use crate::diag::{Res, fail_with};
use crate::types::Ty;
use build::At;

const LIBRARY: &str = "std/ui";
const VOCABULARY: &str = "std/tags";

/// What a `return` does where it is written.
#[derive(Clone, Copy, PartialEq)]
enum Leaves {
    /// It shows a value and leaves the function.
    View,
    /// Inside `xs.map(x => { ... })` it goes on to the next one,
    Each,
    /// unless a loop in there would take it for its own.
    LoopInEach,
    /// In a handler it is an ordinary one.
    Handler,
}

struct Lower {
    /// The number of the next tag in the source. Two tags never share one, in
    /// any file, so the same number again is the same tag shown again.
    site: u64,
    /// The next name that no program can have written.
    fresh: usize,
    /// Parameters like `onPick: (id: u32) => void`, and how many they take.
    callbacks: HashMap<String, usize>,
    /// Parameters that are themselves an `Element`.
    slots: HashSet<String>,
    leaves: Leaves,
    /// The number of what the function shows, when that is one tag.
    root: Option<u64>,
}

pub fn lower(items: &mut Vec<Item>, module: usize) -> Res<()> {
    let element = items.iter().find_map(|item| match item {
        Item::Import { names, from, line } if from == LIBRARY => {
            let (_, local) = names.iter().find(|(name, _)| name == "Element")?;
            Some((Ty::Named(local.clone(), Vec::new()), *line))
        }
        _ => None,
    });
    let Some((element, line)) = element else { return Ok(()) };
    let mut lower = Lower {
        site: (module as u64) << 32 | 1,
        fresh: 0,
        callbacks: HashMap::new(),
        slots: HashSet::new(),
        leaves: Leaves::View,
        root: None,
    };
    for item in items.iter_mut() {
        let functions = match item {
            Item::Function(f) => (std::slice::from_mut(f), false),
            Item::Struct(s) => (s.methods.as_mut_slice(), true),
            Item::Extend { methods, .. } => (methods.as_mut_slice(), true),
            _ => continue,
        };
        let (functions, methods) = functions;
        for f in functions.iter_mut().filter(|f| f.ret == element) {
            lower.function(f, methods && !f.is_static, &element)?;
        }
    }
    let hidden = |name: &str| (name.to_string(), format!("__{name}"));
    let names = vec![hidden("Ui"), hidden("mixed")];
    items.push(Item::Import { names, from: LIBRARY.into(), line });
    let names = tags::kinds().map(hidden).collect();
    items.push(Item::Import { names, from: VOCABULARY.into(), line });
    Ok(())
}

impl Lower {
    fn function(&mut self, f: &mut Function, has_this: bool, element: &Ty) -> Res<()> {
        self.callbacks.clear();
        self.slots.clear();
        let ui = Ty::Named("__Ui".into(), Vec::new());
        for param in &mut f.params {
            if param.ty == *element {
                self.slots.insert(param.name.clone());
                param.ty = Ty::Fn(vec![Ty::MutRef(ui.clone().boxed())], Ty::Unit.boxed());
            } else if let Ty::Fn(takes, gives) = &param.ty {
                if !events::is_handler(&param.name) || **gives != Ty::Unit {
                    return fail_with(
                        f.line,
                        format!(
                            "`{}` is a function, and `{}` gives an Element",
                            param.name, f.name
                        ),
                        "it can take ones that say something happened: `onPick: (id: u32) => void`",
                    );
                }
                self.callbacks.insert(param.name.clone(), takes.len());
                param.ty = Ty::Option(Ty::Tuple(takes.clone()).boxed());
                param.mode = Mode::Mut;
            }
        }
        let same = (self.slots.is_empty() && shows_one_tag(&f.body))
            .then(|| self.same(&f.params, has_this, At(f.line)));
        f.params.push(Param { name: UI.into(), ty: ui, mode: Mode::Mut, default: None });
        f.ret = Ty::Unit;
        self.leaves = Leaves::View;
        let body = self.stmts(std::mem::take(&mut f.body))?;
        f.body = same.into_iter().flatten().chain(body).collect();
        Ok(())
    }

    /// `if (__ui.same(…)) return`: what goes in is what went in before.
    fn same(&mut self, params: &[Param], has_this: bool, at: At) -> Vec<Stmt> {
        let site = self.site();
        self.root = Some(site);
        let this = has_this.then(|| at.expr(ExprKind::This));
        let given = params.iter().filter(|p| !self.callbacks.contains_key(&p.name));
        let inputs = this.into_iter().chain(given.map(|p| at.name(&p.name))).collect();
        let inputs = at.call(at.name(INPUTS), inputs);
        vec![at.when(at.ui("same", vec![at.int(site), inputs]), vec![at.leave()])]
    }

    fn fresh(&mut self, what: &str) -> String {
        self.fresh += 1;
        format!("__{what}{}", self.fresh)
    }

    fn site(&mut self) -> u64 {
        self.site += 1;
        self.site - 1
    }
}

/// `const`s, then one tag of the host's, whose place says where this is.
fn shows_one_tag(body: &[Stmt]) -> bool {
    let Some((last, first)) = body.split_last() else { return false };
    let StmtKind::Return(Some(Expr { kind: ExprKind::Element(element), .. })) = &last.kind else {
        return false;
    };
    element.name.starts_with(|c: char| c.is_ascii_lowercase())
        && element.props.iter().all(|(name, _)| name != "key")
        && first.iter().all(|stmt| matches!(stmt.kind, StmtKind::Let { .. }))
}
