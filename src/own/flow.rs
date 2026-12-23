//! What is so at each point, whichever way it was reached: who has which
//! loans, what was moved, and who will be asked again.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{Event, Graph, How, LoanId, Path, Step, Var};

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct State {
    pub held: HashMap<Var, BTreeSet<LoanId>>,
    /// What was moved, and on which line.
    pub moved: BTreeMap<Path, u32>,
}

pub(super) struct Flow {
    /// None where nothing gets to.
    pub before: Vec<Option<State>>,
    /// Who is still asked after each block.
    pub after: Vec<HashSet<Var>>,
}

impl State {
    pub fn apply(&mut self, event: &Event) {
        match event {
            Event::Hold { var, from, loan, .. } => {
                let mut all: BTreeSet<LoanId> = loan.iter().copied().collect();
                for from in from {
                    all.extend(self.held.get(from).into_iter().flatten());
                }
                if all.is_empty() {
                    self.held.remove(var);
                } else {
                    self.held.insert(*var, all);
                }
            }
            Event::New(var) => self.moved.retain(|path, _| path.root != *var),
            Event::Use { path, how: How::Move, line } => {
                self.moved.insert(path.clone(), *line);
            }
            // Whole again.
            Event::Use { path, how: How::Change, .. } => {
                self.moved.retain(|gone, _| !path.is_around(gone));
            }
            _ => {}
        }
    }

    fn join(&mut self, other: &State) -> bool {
        let before = self.clone();
        for (var, loans) in &other.held {
            self.held.entry(*var).or_default().extend(loans);
        }
        for (path, line) in &other.moved {
            self.moved.entry(path.clone()).or_insert(*line);
        }
        *self != before
    }
}

impl Path {
    /// Whether `other` is this or a part of it.
    pub fn is_around(&self, other: &Path) -> bool {
        self.root == other.root && other.steps.starts_with(&self.steps)
    }

    pub fn meets(&self, other: &Path) -> bool {
        self.is_around(other) || other.is_around(self)
    }

    pub fn is_through(&self) -> bool {
        self.steps.contains(&Step::Deref)
    }
}

impl Event {
    /// Whom it asks for what they have.
    pub fn asks(&self) -> Vec<Var> {
        match self {
            Event::Use { path, how, .. } if path.is_through() && *how != How::End => {
                vec![path.root]
            }
            Event::Use { path, how: How::Look | How::Move | How::Lend(_), .. } => vec![path.root],
            Event::Hold { from, .. } => from.clone(),
            Event::Touch { vars, .. } | Event::Give { vars, .. } => vars.clone(),
            Event::Use { .. } | Event::New(_) => Vec::new(),
        }
    }

    /// Going back over it: who is asked before, given who is after.
    pub fn undo(&self, live: &mut HashSet<Var>) {
        if let Event::Hold { var, .. } = self {
            live.remove(var);
        }
        live.extend(self.asks());
    }

    pub fn line(&self) -> u32 {
        match self {
            Event::Use { line, .. } | Event::Hold { line, .. } => *line,
            Event::Touch { line, .. } | Event::Give { line, .. } => *line,
            Event::New(_) => 0,
        }
    }
}

impl Flow {
    pub fn of(graph: &Graph) -> Flow {
        let mut before: Vec<Option<State>> = vec![None; graph.blocks.len()];
        before[0] = Some(State::default());
        let mut waiting = vec![0];
        while let Some(at) = waiting.pop() {
            let mut state = before[at].clone().unwrap_or_default();
            graph.blocks[at].events.iter().for_each(|event| state.apply(event));
            for next in &graph.blocks[at].next {
                let again = match &mut before[*next] {
                    Some(known) => known.join(&state),
                    unknown => {
                        *unknown = Some(state.clone());
                        true
                    }
                };
                if again {
                    waiting.push(*next);
                }
            }
        }

        let mut came: Vec<Vec<usize>> = vec![Vec::new(); graph.blocks.len()];
        for (at, block) in graph.blocks.iter().enumerate() {
            block.next.iter().for_each(|next| came[*next].push(at));
        }
        let mut after: Vec<HashSet<Var>> = vec![HashSet::new(); graph.blocks.len()];
        let mut waiting: Vec<usize> = (0..graph.blocks.len()).collect();
        while let Some(at) = waiting.pop() {
            let mut live = after[at].clone();
            graph.blocks[at].events.iter().rev().for_each(|event| event.undo(&mut live));
            for from in &came[at] {
                let size = after[*from].len();
                after[*from].extend(&live);
                if after[*from].len() > size {
                    waiting.push(*from);
                }
            }
        }
        Flow { before, after }
    }
}
