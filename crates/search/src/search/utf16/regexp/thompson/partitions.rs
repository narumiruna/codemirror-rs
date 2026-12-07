//! An anchored sequence that captures a whole prefix and copies each sibling
//! once must split the window exactly in half (in UTF-16 units, even with i).
//! Find the highest-priority partition of that prefix with the ordered NFA.
//! It needs no backtracking stack or table of partitions.

use std::sync::Arc;

use codemirror_stream_parser::utf16::RegExp;

use super::{
    Assertion, Atom, Expr, MAX_INSTRUCTIONS, Program, Target, UnitMatch, inside_pair, syntax,
};

mod repeated;
use repeated::Repeated;

pub(super) struct Partitions(Vec<(Program, Shape)>);

enum Shape {
    Regular,
    Once(Copies),
    Repeated(Box<Repeated>),
}

struct Copies {
    // Each entry is an index into the original numbered captures.
    order: Vec<(usize, bool)>,
    // Source-adjacent captures read consecutively in one case mode.
    runs: Vec<std::ops::Range<usize>>,
    invariant: bool,
    local: bool,
    begin_lines: bool,
    end_lines: bool,
}

fn regular(expr: &Expr, assertions: bool) -> bool {
    match expr {
        Expr::Consume(_) => true,
        Expr::Assert(a) => assertions && !matches!(a, Assertion::Look(_)),
        Expr::Capture(_, e) | Expr::Repeat { body: e, .. } => regular(e, assertions),
        Expr::Sequence(es) | Expr::Alternatives(es) => es.iter().all(|e| regular(e, assertions)),
        _ => false,
    }
}

impl Copies {
    fn extract(expr: &mut Expr, atoms: &[Atom]) -> Option<Self> {
        let Expr::Sequence(parts) = expr else {
            return None;
        };
        let [
            Expr::Assert(Assertion::Begin {
                multiline: begin_lines,
            }),
            middle @ ..,
            Expr::Assert(Assertion::End {
                multiline: end_lines,
            }),
        ] = parts.as_slice()
        else {
            return None;
        };
        let n = middle.len() / 2;
        if n == 0 || middle.len() != 2 * n {
            return None;
        }
        let (begin_lines, end_lines) = (*begin_lines, *end_lines);
        let mut local = true;
        let mut groups = Vec::new();
        for capture in &middle[..n] {
            let Expr::Capture(g, e) = capture else {
                return None;
            };
            if !regular(e, false) {
                return None;
            }
            fn line_local(expr: &Expr, atoms: &[Atom]) -> bool {
                match expr {
                    Expr::Consume(i) => [10, 13, 0x2028, 0x2029]
                        .iter()
                        .all(|&p| !atoms[*i].matches(p, p)),
                    Expr::Capture(_, e) | Expr::Repeat { body: e, .. } => line_local(e, atoms),
                    Expr::Sequence(es) | Expr::Alternatives(es) => {
                        es.iter().all(|e| line_local(e, atoms))
                    }
                    _ => false,
                }
            }
            local &= line_local(e, atoms);
            groups.push((*g, syntax::point_count(e).is_some()));
        }
        let mut order = Vec::new();
        let mut used = vec![false; n];
        let mut runs = Vec::new();
        let mut prev = None;
        for (i, reference) in middle[n..].iter().enumerate() {
            let Expr::Reference(Target::Slots(slots), folded) = reference else {
                return None;
            };
            let &[g] = slots.as_ref() else { return None };
            let slot = groups.binary_search_by_key(&g, |&(group, _)| group).ok()?;
            if std::mem::replace(&mut used[slot], true) {
                return None;
            }
            if prev != Some((slot, *folded)) {
                runs.push(i..i)
            }
            runs.last_mut()?.end = i + 1;
            prev = Some((slot + 1, *folded));
            order.push((g - 1, *folded));
        }
        // The half-window fixes the total point count. If at most one run
        // varies in length, every run boundary in the original half is fixed.
        let variable = runs
            .iter()
            .filter(|r| {
                order[(*r).clone()].iter().any(|&(i, _)| {
                    !groups[groups.binary_search_by_key(&(i + 1), |&(g, _)| g).unwrap()].1
                })
            })
            .count();
        parts.truncate(1 + n);
        parts.push(Expr::Assert(Assertion::End { multiline: false }));
        Some(Self {
            order,
            runs,
            invariant: variable <= 1,
            local,
            begin_lines,
            end_lines,
        })
    }

    fn check(&self, input: &[u16], hit: &UnitMatch, wide: bool) -> Option<bool> {
        let mut verdict = Some(true);
        let mut dest = input.len() / 2;
        for run in &self.runs {
            let entries = &self.order[run.clone()];
            let mut matches = true;
            let start = dest;
            for &(i, folded) in entries {
                let source = &input[hit.captures[i].clone()?];
                let other = &input[dest..dest + source.len()];
                matches &= !inside_pair(input, dest + source.len());
                matches &= if folded {
                    RegExp::folded_copy_eq(source, other, wide)
                } else {
                    source == other
                };
                dest += source.len();
            }
            if !matches {
                // For exact copies, redistributing the same span cannot fix
                // an unequal unit. Fold expansions may cross a proposed slot
                // boundary. In a BMP run, a mismatch even under full (wide)
                // folding proves that no subdivision can satisfy every copy.
                let from = hit.captures[entries[0].0].as_ref()?.start;
                let a = &input[from..from + dest - start];
                let b = &input[start..dest];
                if self.invariant
                    && (entries.len() == 1
                        || !entries[0].1
                        || (a.iter().chain(b).all(|u| !(0xd800..=0xdfff).contains(u))
                            && !RegExp::folded_copy_eq(a, b, true)))
                {
                    return Some(false);
                }
                verdict = None;
            }
        }
        verdict
    }

    fn find(
        &self,
        program: &Program,
        input: &[u16],
        offset: usize,
        wide: bool,
    ) -> Option<Option<UnitMatch>> {
        // Only split at line ends when no original capture can consume one.
        // This proof applies to the exec window, not the editor's line index.
        let mut start = 0;
        for line in input.split(|&u| syntax::line_end(u.into())) {
            let end = start + line.len();
            if !self.local && line.len() != input.len() {
                return None;
            }
            if start >= offset
                && (start == 0 || self.begin_lines)
                && (end == input.len() || self.end_lines)
                && line.len().is_multiple_of(2)
            {
                let mid = line.len() / 2;
                if !inside_pair(line, mid)
                    && let Some(mut hit) = program.scan(&line[..mid], 0, &[], &mut || {})
                    && self.check(line, &hit, wide)?
                {
                    hit.range = start..end;
                    for r in hit.captures.iter_mut().flatten() {
                        r.start += start;
                        r.end += start;
                    }
                    return Some(Some(hit));
                }
            }
            start = end + 1;
        }
        Some(None)
    }
}

impl Partitions {
    pub(super) fn compile(
        body: Expr,
        atoms: Arc<[Atom]>,
        groups: usize,
        folded: bool,
    ) -> Option<Self> {
        let branches = match body {
            Expr::Alternatives(es) => es,
            e => vec![e],
        };
        let mut remaining = MAX_INSTRUCTIONS;
        let mut programs = Vec::new();
        for mut branch in branches {
            let shape = if regular(&branch, true) {
                Shape::Regular
            } else if let Some(copies) = Copies::extract(&mut branch, &atoms) {
                Shape::Once(copies)
            } else {
                let copies =
                    Repeated::extract(&mut branch, &atoms, groups, folded, &mut remaining)?;
                Shape::Repeated(Box::new(copies))
            };
            let program =
                Program::branch(&branch, atoms.clone(), groups, folded, vec![], remaining)?;
            remaining -= program.code.len();
            programs.push((program, shape));
        }
        programs
            .iter()
            .any(|(_, s)| !matches!(s, Shape::Regular))
            .then_some(Self(programs))
    }

    // None means that another partition or anchor may work. Use bounded
    // exact replay, never a speculative miss. Preserve sibling branch order.
    pub(super) fn find(
        &self,
        input: &[u16],
        offset: usize,
        wide: bool,
    ) -> Option<Option<UnitMatch>> {
        let mut best: Option<UnitMatch> = None;
        for (program, shape) in &self.0 {
            let Some(candidate) = (match shape {
                Shape::Once(copies) => copies.find(program, input, offset, wide)?,
                Shape::Repeated(copies) => copies.find(program, input, offset, wide)?,
                Shape::Regular => program.scan(input, offset, &[], &mut || {}),
            }) else {
                continue;
            };
            if candidate.range.start == offset {
                return Some(Some(candidate));
            }
            if best
                .as_ref()
                .is_none_or(|m| candidate.range.start < m.range.start)
            {
                best = Some(candidate);
            }
        }
        Some(best)
    }
}
