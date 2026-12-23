//! Who owns what. A function becomes a graph of what it does to the places it
//! knows, and along every way through it: nothing is used after it was moved,
//! and nothing changes or ends while somebody still looks at it.

mod build;
mod closures;
mod flow;
mod judge;
mod places;
mod stmts;
mod words;

use crate::check::Checked;
use crate::diag::Diag;
use crate::program::Program;
use crate::types::Ty;

/// A local of the function, or after those a value that has no name.
type Var = usize;
type LoanId = usize;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Field(usize),
    Payload(usize, usize),
    /// Any element: which one is not known here.
    Index,
    Deref,
}

/// Something inside something: `this`, looked through, its `levels`, one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Path {
    root: Var,
    steps: Vec<Step>,
}

/// A look at a place, from when it is taken for as long as somebody has it.
#[derive(Debug, Clone)]
struct Loan {
    path: Path,
    mutable: bool,
    line: u32,
    /// Taken by a caller of this function, who answers for it.
    param: Option<Var>,
}

#[derive(Debug, Clone, PartialEq)]
enum How {
    Look,
    Change,
    /// Lent to be changed. A loan taken early for this very purpose does not
    /// stand in its way.
    Lend(Option<LoanId>),
    Move,
    /// Its scope is over.
    End,
}

#[derive(Debug, Clone)]
enum Event {
    Use {
        path: Path,
        how: How,
        line: u32,
    },
    /// `var` now has what the others had, and this loan.
    Hold {
        var: Var,
        from: Vec<Var>,
        loan: Option<LoanId>,
        line: u32,
    },
    Touch {
        vars: Vec<Var>,
        line: u32,
    },
    /// Given back to the caller.
    Give {
        vars: Vec<Var>,
        line: u32,
    },
    /// A local starts over, as it does in each round of a loop.
    New(Var),
}

#[derive(Debug, Default)]
struct Block {
    events: Vec<Event>,
    next: Vec<usize>,
}

struct Known {
    name: String,
    ty: Ty,
}

#[derive(Default)]
struct Graph {
    blocks: Vec<Block>,
    loans: Vec<Loan>,
    vars: Vec<Known>,
    /// The one parameter that views given back may look into, if just one.
    this: Option<Var>,
    /// Those of the function around it, when this is one inside another.
    captured: Vec<Var>,
}

pub fn check(program: &Program, checked: &Checked) -> Result<(), Diag> {
    for fun in checked.funs.iter().filter(|fun| !fun.is_extern) {
        // The library moves elements about and leaves holes that it fills.
        let trusted = program.modules[fun.module].path.starts_with("std/");
        let result = words::no_kept_views(checked, fun)
            .and_then(|()| build::function(checked, fun, trusted));
        result.map_err(|diag| diag.within(fun.module))?;
    }
    Ok(())
}
