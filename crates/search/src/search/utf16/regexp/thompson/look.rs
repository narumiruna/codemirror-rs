//! Anchored lookaround results for one cursor window. Evaluate continuations
//! before their predecessors. A consuming edge reads the adjacent point's row;
//! all other edges read this row. Thus a failed unbounded assertion is not
//! restarted at each candidate. Nested assertions read already finished tables.

use std::{ops::Range, sync::Arc};

use super::{Assertion, Code, Context, Op, Pc, Program, point_at, point_before, syntax::Look};

// A suffix can set a capture, clear it, or leave it alone. In this reverse
// evaluation a later write wins, including a clear on entry to a repetition.
const UNWRITTEN: usize = usize::MAX;
const CLEARED: usize = usize::MAX - 1;
pub(super) fn position(value: usize) -> Option<usize> {
    (value < CLEARED).then_some(value)
}

type ResultSlots = Option<Arc<[usize]>>;

enum Entries {
    Test(Vec<bool>),
    Captures(Vec<ResultSlots>),
}

pub(super) struct Table {
    pub(super) slots: Range<usize>,
    entries: Entries,
}

impl Table {
    pub(super) fn at(&self, pos: usize) -> Option<&[usize]> {
        match &self.entries {
            Entries::Test(bits) => bits[pos].then_some(&[]),
            Entries::Captures(rows) => rows[pos].as_deref(),
        }
    }
}

#[derive(Default)]
pub(in crate::search) struct Window(Option<Vec<Table>>);

impl Window {
    pub(super) fn tables(&mut self, program: &Program, input: &[u16]) -> &[Table] {
        self.0
            .get_or_insert_with(|| program.look_tables(input, false, &mut || {}))
    }
}

pub(super) struct LookProgram {
    code: Vec<Op>,
    order: Vec<Pc>,
    entry: Pc,
    behind: bool,
    positive: bool,
    slots: Range<usize>,
}

impl LookProgram {
    pub(super) fn compile(look: Look, limit: usize) -> Option<Self> {
        let mut code = Code::new(limit, look.behind)?;
        let entry = code.lower(&look.body, 0)?;
        let order = evaluation_order(&code.ops);
        Some(Self {
            code: code.ops,
            order,
            entry,
            behind: look.behind,
            positive: look.positive,
            slots: look.slots,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.code.len()
    }

    fn evaluate(
        &self,
        program: &Program,
        input: &[u16],
        interior: bool,
        nested: &[Table],
        visit: &mut impl FnMut(),
    ) -> Table {
        let save = self.positive && !self.slots.is_empty();
        let empty: Arc<[usize]> = vec![UNWRITTEN; if save { self.slots.len() } else { 0 }].into();
        let mut entries = if save {
            Entries::Captures(vec![None; input.len() + 1])
        } else {
            Entries::Test(vec![false; input.len() + 1])
        };
        let mut row = vec![None; self.len()];
        let mut adjacent: Vec<ResultSlots> = row.clone();
        let mut pos = if self.behind { 0 } else { input.len() };
        loop {
            let prev = point_before(input, pos).map(|p| program.point(p));
            let next = point_at(input, pos).map(|p| program.point(p));
            let ctx = if interior {
                Context::Interior
            } else {
                Context::At { pos, prev, next }
            };
            let operand = if self.behind { prev } else { next };
            for &pc in &self.order {
                visit();
                row[pc] = match &self.code[pc] {
                    Op::Accept => Some(empty.clone()),
                    Op::Copy { .. } => unreachable!("no capture copies inside lookaround"),
                    Op::Reject => None,
                    Op::Consume(atom, dest) => operand
                        .filter(|p| program.atoms[*atom].matches(p.raw, p.folded))
                        .and_then(|_| adjacent[*dest].clone()),
                    Op::Split(a, b) => row[*a].as_ref().or(row[*b].as_ref()).cloned(),
                    Op::Assert(Assertion::Look(id), dest) => {
                        nested[*id].at(pos).and_then(|values| {
                            let mut result = row[*dest].clone()?;
                            if save && !values.is_empty() {
                                let start = nested[*id].slots.start - self.slots.start;
                                for (i, &value) in values.iter().enumerate() {
                                    set_if_unwritten(&mut result, start + i, value.min(CLEARED));
                                }
                            }
                            Some(result)
                        })
                    }
                    Op::Assert(assertion, dest) => {
                        ctx.allows(*assertion).then(|| row[*dest].clone()).flatten()
                    }
                    Op::Save(slot, dest) => row[*dest].clone().map(|mut result| {
                        if save {
                            set_if_unwritten(&mut result, slot - self.slots.start, pos);
                        }
                        result
                    }),
                    Op::Clear(slots, dest) => row[*dest].clone().map(|mut result| {
                        if save {
                            for slot in slots.clone() {
                                set_if_unwritten(&mut result, slot - self.slots.start, CLEARED);
                            }
                        }
                        result
                    }),
                };
            }
            match &mut entries {
                Entries::Captures(rows) => rows[pos] = row[self.entry].clone(),
                Entries::Test(bits) => bits[pos] = self.positive == row[self.entry].is_some(),
            }
            std::mem::swap(&mut row, &mut adjacent);
            let step = if self.behind { next } else { prev };
            let Some(step) = step else { break };
            let width = 1 + usize::from(step.raw > 0xffff);
            pos = if self.behind {
                pos + width
            } else {
                pos - width
            };
        }
        Table {
            slots: self.slots.clone(),
            entries,
        }
    }
}

fn set_if_unwritten(result: &mut Arc<[usize]>, slot: usize, value: usize) {
    if result[slot] == UNWRITTEN {
        Arc::make_mut(result)[slot] = value;
    }
}

impl Program {
    pub(super) fn look_tables(
        &self,
        input: &[u16],
        interior: bool,
        visit: &mut impl FnMut(),
    ) -> Vec<Table> {
        let mut tables = Vec::with_capacity(self.looks.len());
        for look in &self.looks {
            tables.push(look.evaluate(self, input, interior, &tables, visit));
        }
        tables
    }
}

// Optional iterations already require progress, so the epsilon graph is a DAG.
// Include all PCs: a consuming continuation is another root in the same row.
fn evaluation_order(code: &[Op]) -> Vec<Pc> {
    let mut seen = vec![false; code.len()];
    let mut order = Vec::new();
    let mut stack = Vec::new();
    for pc in 0..code.len() {
        stack.push((pc, false));
        while let Some((pc, done)) = stack.pop() {
            if done {
                order.push(pc);
                continue;
            }
            if std::mem::replace(&mut seen[pc], true) {
                continue;
            }
            stack.push((pc, true));
            match code[pc] {
                Op::Assert(_, dest) | Op::Save(_, dest) | Op::Clear(_, dest) => {
                    stack.push((dest, false))
                }
                Op::Split(a, b) => stack.extend([(b, false), (a, false)]),
                Op::Copy { .. } => unreachable!("no capture copies inside lookaround"),
                Op::Consume(..) | Op::Accept | Op::Reject => {}
            }
        }
    }
    order
}
