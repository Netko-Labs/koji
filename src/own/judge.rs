//! The rules, asked at every point that something gets to.

use std::collections::HashSet;

use super::flow::{Flow, State};
use super::words::Words;
use super::{Event, Graph, How, Loan, Path, Var};
use crate::check::Checked;
use crate::diag::{Diag, Res, fail_with};

pub(super) fn judge(checked: &Checked, graph: &Graph, flow: &Flow) -> Res<()> {
    let mut wrong: Vec<Diag> = Vec::new();
    let judge = Judge { graph, flow, words: Words { checked, graph } };
    for (at, before) in flow.before.iter().enumerate() {
        let Some(before) = before else { continue };
        let events = &graph.blocks[at].events;
        let mut live = flow.after[at].clone();
        let mut after = vec![HashSet::new(); events.len()];
        for (i, event) in events.iter().enumerate().rev() {
            after[i] = live.clone();
            event.undo(&mut live);
        }
        let mut state = before.clone();
        for (i, event) in events.iter().enumerate() {
            if let Err(diag) = judge.event(event, &state, &after[i], (at, i)) {
                wrong.push(diag);
                break;
            }
            state.apply(event);
        }
    }
    // The first one in the file: the others often follow from it.
    wrong.into_iter().min_by_key(|diag| diag.line).map_or(Ok(()), Err)
}

struct Judge<'a> {
    graph: &'a Graph,
    flow: &'a Flow,
    words: Words<'a>,
}

impl Judge<'_> {
    fn event(
        &self,
        event: &Event,
        state: &State,
        live: &HashSet<Var>,
        at: (usize, usize),
    ) -> Res<()> {
        match event {
            Event::Use { path, how, line } => {
                self.is_there(path, how, state, *line)?;
                self.is_free(path, how, state, live, *line, at)
            }
            Event::Give { vars, line } => self.may_give(vars, state, *line),
            _ => Ok(()),
        }
    }

    fn is_there(&self, path: &Path, how: &How, state: &State, line: u32) -> Res<()> {
        if *how == How::End {
            return Ok(());
        }
        let gone = state.moved.iter().find(|(gone, _)| match how {
            // Putting a new one there is how it comes back.
            How::Change => gone.is_around(path) && *gone != path,
            _ => gone.meets(path),
        });
        let Some((gone, when)) = gone else { return Ok(()) };
        let shown = self.words.path(gone);
        let help = "`.clone()` it where it is moved, or use it before";
        if *when == line {
            return fail_with(
                line,
                format!("{shown} is moved here in every round, and there is only one"),
                help,
            );
        }
        fail_with(line, format!("{shown} is not here any more: it was moved on line {when}"), help)
    }

    fn is_free(
        &self,
        path: &Path,
        how: &How,
        state: &State,
        live: &HashSet<Var>,
        line: u32,
        at: (usize, usize),
    ) -> Res<()> {
        for var in live {
            for id in state.held.get(var).into_iter().flatten() {
                let loan = &self.graph.loans[*id];
                if loan.param.is_some() || !stands_in_the_way(path, how, loan, *id) {
                    continue;
                }
                let later = self.asked_again(*id, state, at);
                return Err(self.words.conflict(path, how, loan, line, later));
            }
        }
        Ok(())
    }

    /// The line that still needs a loan, if a person wrote it.
    fn asked_again(&self, loan: usize, state: &State, from: (usize, usize)) -> Option<u32> {
        let mut seen = HashSet::new();
        let mut waiting = vec![(from.0, from.1 + 1, state.clone())];
        while let Some((at, first, mut state)) = waiting.pop() {
            for event in &self.graph.blocks[at].events[first..] {
                let has =
                    |var: &Var| state.held.get(var).is_some_and(|loans| loans.contains(&loan));
                if !matches!(event, Event::Hold { .. })
                    && event.line() > 0
                    && event.asks().iter().any(has)
                {
                    return Some(event.line());
                }
                state.apply(event);
            }
            for next in &self.graph.blocks[at].next {
                if seen.insert(*next) && self.flow.before[*next].is_some() {
                    waiting.insert(0, (*next, 0, state.clone()));
                }
            }
        }
        None
    }

    fn may_give(&self, vars: &[Var], state: &State, line: u32) -> Res<()> {
        let Some(this) = self.graph.this else { return Ok(()) };
        let mut held = vars.iter().filter_map(|var| state.held.get(var)).flatten();
        let other = held.find_map(|id| self.graph.loans[*id].param.filter(|param| *param != this));
        let Some(other) = other else { return Ok(()) };
        let shown = self.words.path(&Path { root: other, steps: Vec::new() });
        fail_with(
            line,
            format!(
                "this gives back a view of {shown}, and a method gives back views of `this` alone"
            ),
            "give back a copy, `.clone()`",
        )
    }
}

fn stands_in_the_way(path: &Path, how: &How, loan: &Loan, id: usize) -> bool {
    match how {
        How::Look => loan.mutable && loan.path.meets(path),
        How::Lend(own) => *own != Some(id) && loan.path.meets(path),
        How::Move => loan.path.meets(path),
        // What was seen through it is elsewhere, and stays.
        How::Change | How::End => {
            loan.path.is_around(path)
                || path.is_around(&loan.path)
                    && !loan.path.steps[path.steps.len()..].contains(&super::Step::Deref)
        }
    }
}
