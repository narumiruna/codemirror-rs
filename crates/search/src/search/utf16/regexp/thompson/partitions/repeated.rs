//! If every sibling is copied once and the first is copied twice, a
//! prefix of P units in a window of L requires its first capture to have
//! exactly L - 2P units. Scan the two fixed slices without enumerating
//! regular-expression paths. Decline ambiguous results and dense windows.
use std::sync::Arc;

use super::super::point_before;
use super::{
    Assertion, Atom, Expr, Program, RegExp, Target, UnitMatch, inside_pair, regular, syntax,
};

pub(super) struct Repeated {
    first: Program,
    order: Vec<(usize, bool)>,
    terminal: Vec<usize>,
    begin_lines: bool,
    end_lines: bool,
    local: bool,
}

fn collect(expr: &Expr, ids: &mut Vec<usize>) {
    match expr {
        Expr::Consume(i) => ids.push(*i),
        Expr::Sequence(parts) | Expr::Alternatives(parts) => {
            parts.iter().for_each(|e| collect(e, ids))
        }
        Expr::Capture(_, e) | Expr::Repeat { body: e, .. } => collect(e, ids),
        _ => {}
    }
}

fn whole(parts: Vec<Expr>) -> Expr {
    let mut seq = vec![Expr::Assert(Assertion::Begin { multiline: false })];
    seq.extend(parts);
    seq.push(Expr::Assert(Assertion::End { multiline: false }));
    Expr::Sequence(seq)
}

impl Repeated {
    pub(super) fn extract(
        expr: &mut Expr,
        atoms: &Arc<[Atom]>,
        groups: usize,
        folded: bool,
        remaining: &mut usize,
    ) -> Option<Self> {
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
        let (begin_lines, end_lines) = (*begin_lines, *end_lines);
        let n = middle.len() / 2;
        if n < 2 || middle.len() != 2 * n + 1 {
            return None;
        }
        let mut ids = Vec::new();
        let mut terminal = Vec::new();
        let mut local = true;
        for (i, e) in middle[..n].iter().enumerate() {
            let Expr::Capture(g, body) = e else {
                return None;
            };
            if !regular(body, false) || (i + 1 == n && body.nullable()) {
                return None;
            }
            ids.push(*g);
            terminal.clear();
            collect(body, &mut terminal);
            local &= terminal.iter().all(|&i| {
                [10, 13, 0x2028, 0x2029]
                    .into_iter()
                    .all(|p| !atoms[i].matches(p, p))
            });
        }
        terminal.sort_unstable();
        terminal.dedup();
        let mut seen = vec![0; n];
        let mut order = Vec::new();
        for r in &middle[n..] {
            let Expr::Reference(Target::Slots(slots), folded) = r else {
                return None;
            };
            let &[g] = slots.as_ref() else { return None };
            seen[ids.binary_search(&g).ok()?] += 1;
            order.push((g - 1, *folded));
        }
        if seen[0] != 2 || seen[1..].iter().any(|&s| s != 1) {
            return None;
        }
        let mut parts = std::mem::take(parts).into_iter().skip(1).take(n);
        let first = Program::branch(
            &whole(vec![parts.next()?]),
            atoms.clone(),
            groups,
            folded,
            vec![],
            *remaining,
        )?;
        *remaining -= first.code.len();
        *expr = whole(parts.collect());
        Some(Self {
            first,
            order,
            terminal,
            local,
            begin_lines,
            end_lines,
        })
    }

    fn line(&self, rest: &Program, line: &[u16], wide: bool) -> Option<Option<UnitMatch>> {
        let mut best = None;
        let mut candidates = 0;
        for p in line.len().div_ceil(3)..=line.len() / 2 {
            let d = line.len() - 2 * p;
            if inside_pair(line, p) || inside_pair(line, d) {
                continue;
            }
            let Some(cp) = point_before(line, p) else {
                continue;
            };
            let point = rest.point(cp);
            if !self
                .terminal
                .iter()
                .any(|&i| rest.atoms[i].matches(cp, point.folded))
            {
                continue;
            }
            // Keep verification linear even if a common delimiter appears
            // throughout a long subject. The general VM remains authoritative.
            candidates += 1;
            if candidates > 8 {
                return None;
            }
            let Some(mut a) = self.first.scan(&line[..d], 0, &[], &mut || {}) else {
                continue;
            };
            let Some(b) = rest.scan(&line[d..p], 0, &[], &mut || {}) else {
                continue;
            };
            for (dst, src) in a.captures.iter_mut().zip(b.captures) {
                if let Some(r) = src {
                    *dst = Some(r.start + d..r.end + d);
                }
            }
            let mut next = p;
            for &(i, folded) in &self.order {
                let range = a.captures[i].as_ref()?;
                let after = next + range.len();
                let (source, other) = (&line[range.clone()], &line[next..after]);
                if inside_pair(line, after)
                    || if folded {
                        !RegExp::folded_copy_eq(source, other, wide)
                    } else {
                        source != other
                    }
                {
                    // A lower-priority partition at this P may still match.
                    return None;
                }
                next = after;
            }
            debug_assert_eq!(next, line.len());
            a.range = 0..next;
            if best.replace(a).is_some() {
                return None;
            }
        }
        Some(best)
    }

    pub(super) fn find(
        &self,
        rest: &Program,
        input: &[u16],
        offset: usize,
        wide: bool,
    ) -> Option<Option<UnitMatch>> {
        let mut start = 0;
        for line in input.split(|&u| syntax::line_end(u.into())) {
            let end = start + line.len();
            if !self.local && line.len() != input.len() {
                return None;
            }
            if start >= offset
                && (start == 0 || self.begin_lines)
                && (end == input.len() || self.end_lines)
                && let Some(mut hit) = self.line(rest, line, wide)?
            {
                hit.range = start..end;
                for r in hit.captures.iter_mut().flatten() {
                    r.start += start;
                    r.end += start;
                }
                return Some(Some(hit));
            }
            start = end + 1;
        }
        Some(None)
    }
}
