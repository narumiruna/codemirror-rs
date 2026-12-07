//! Ordered replay after bounded VM exhaustion.

use std::{collections::HashSet, sync::Arc};

use super::{
    Assertion, Atom, Code, Context, MAX_INSTRUCTIONS, Mode, Op, Pc, Point, Slots, UnitMatch, syntax,
};
use crate::utf16::RegExpError;

// Charge each visit for a state and all its capture slots, even if the memo
// key is smaller. This bounds pending branches and memo tables. Comparing a
// copy also costs one cell per unit. Assertions and candidate starts share
// one budget. Assertion call depth is bounded by the parser's depth guard.
const MAX_CELLS: usize = 1 << 18;

// In a forward sequence, adjacent mandatory sibling captures form one span.
// If direct references read them consecutively, in the same order and case
// mode, all internal boundaries are irrelevant to that comparison. Keep the
// original Save instructions: the first successful path still owns the output.
// Neither optional captures nor references with alternative named slots qualify.
// This pass sees only the parser's bounded sequence, not the subject.
pub(super) fn joined_suffix(parts: &[syntax::Expr]) -> Option<(usize, (usize, usize), bool)> {
    use syntax::{Expr, Target};
    fn reference(expr: &Expr) -> Option<(usize, bool)> {
        let Expr::Reference(Target::Slots(groups), folded) = expr else {
            return None;
        };
        let &[g] = groups.as_ref() else { return None };
        Some((g, *folded))
    }
    let (last, folded) = reference(parts.last()?)?;
    let end = parts
        .iter()
        .rposition(|e| matches!(e, Expr::Capture(g, _) if *g == last))?;
    let mut first = last;
    let mut count = 0;
    for (capture, copy) in parts[..=end]
        .iter()
        .rev()
        .zip(parts[end + 1..].iter().rev())
    {
        let Expr::Capture(g, _) = capture else { break };
        if reference(copy) != Some((*g, folded)) {
            break;
        }
        first = *g;
        count += 1;
    }
    (count > 1).then_some((count, (2 * first, 2 * last + 1), folded))
}

struct Body {
    code: Vec<Op>,
    entry: Pc,
    behind: bool,
}

impl Body {
    fn compile(expr: &syntax::Expr, behind: bool, remaining: &mut usize) -> Option<Self> {
        let mut code = Code::new(*remaining, behind)?;
        let entry = code.lower(expr, 0)?;
        *remaining -= code.ops.len();
        Some(Self {
            code: code.ops,
            entry,
            behind,
        })
    }
}

pub(in crate::search) struct CopyProgram {
    main: Body,
    looks: Vec<(bool, Body)>,
    atoms: Arc<[Atom]>,
    partitions: Option<super::Partitions>,
    fold_slots: Vec<usize>,
    joined_fold: bool,
    slots: usize,
    read_slots: Vec<usize>,
}

impl CopyProgram {
    pub(in crate::search) fn compile(raw: &[u16], ignore_case: bool) -> Option<Self> {
        let parsed = syntax::parse(raw, ignore_case, Mode::Copies)?;
        let mut remaining = MAX_INSTRUCTIONS;
        let mut looks = Vec::new();
        let no_looks = parsed.looks.is_empty();
        for look in parsed.looks {
            looks.push((
                look.positive,
                Body::compile(&look.body, look.behind, &mut remaining)?,
            ));
        }
        let main = Body::compile(&parsed.body, false, &mut remaining)?;
        let mut read_slots = Vec::new();
        let mut fold_slots = Vec::new();
        for body in std::iter::once(&main).chain(looks.iter().map(|(_, b)| b)) {
            for op in &body.code {
                if let Op::Copy {
                    spans,
                    folded_members,
                    ..
                } = op
                {
                    fold_slots.extend(folded_members.iter().flat_map(|&s| [s, s + 1]));
                    read_slots.extend(spans.iter().flat_map(|&(a, b)| [a, b]));
                }
            }
        }
        fold_slots.sort_unstable();
        fold_slots.dedup();
        read_slots.sort_unstable();
        read_slots.dedup();
        let joined_fold = !fold_slots.is_empty();
        fold_slots.retain(|s| read_slots.binary_search(s).is_err());
        if read_slots.is_empty() {
            return None;
        }
        let atoms: Arc<[Atom]> = parsed.atoms.into();
        let partitions = no_looks
            .then(|| {
                super::Partitions::compile(
                    parsed.body,
                    atoms.clone(),
                    parsed.groups,
                    parsed.uses_fold,
                )
            })
            .flatten();
        Some(Self {
            main,
            looks,
            atoms,
            fold_slots,
            joined_fold,
            partitions,
            slots: 2 * parsed.groups,
            read_slots,
        })
    }

    pub(in crate::search) fn find_with_width(
        &self,
        input: &[u16],
        offset: usize,
        wide: bool,
        interior: Option<&[bool]>,
    ) -> Result<Option<UnitMatch>, RegExpError> {
        if let Some(hit) = self
            .partitions
            .as_ref()
            .and_then(|p| p.find(input, offset, wide))
        {
            return Ok(hit);
        }
        self.run(input, offset, MAX_CELLS, wide, interior)
    }

    #[cfg(test)]
    fn find(&self, input: &[u16], offset: usize) -> Result<Option<UnitMatch>, RegExpError> {
        self.find_with_width(input, offset, false, None)
    }

    fn run(
        &self,
        input: &[u16],
        offset: usize,
        cells: usize,
        wide: bool,
        interior: Option<&[bool]>,
    ) -> Result<Option<UnitMatch>, RegExpError> {
        let mut replay = Replay {
            program: self,
            input,
            cells,
            wide,
            pieces: self.joined_fold && input.iter().any(|&u| u >= 128),
        };
        let mut seen = Seen::new();
        for start in offset..=input.len() {
            if super::inside_pair(input, start) {
                if let Some(groups) = interior {
                    replay.charge(1 + self.slots)?;
                    return Ok(Some(UnitMatch {
                        range: start..start,
                        captures: groups.iter().map(|g| g.then_some(start..start)).collect(),
                    }));
                }
                continue;
            }
            if let Some((end, slots)) =
                replay.anchored(&self.main, start, vec![None; self.slots], &mut seen)?
            {
                return Ok(Some(UnitMatch {
                    range: start..end,
                    captures: slots[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&[a, b]| Some(a?..b?))
                        .collect(),
                }));
            }
        }
        Ok(None)
    }
}

type Seen = HashSet<(Pc, usize, Box<[Option<usize>]>)>;

struct Replay<'a> {
    program: &'a CopyProgram,
    input: &'a [u16],
    cells: usize,
    wide: bool,
    pieces: bool,
}

impl Replay<'_> {
    fn charge(&mut self, cost: usize) -> Result<(), RegExpError> {
        self.cells = self
            .cells
            .checked_sub(cost)
            .ok_or(RegExpError::ResourceLimit)?;
        Ok(())
    }

    fn anchored(
        &mut self,
        body: &Body,
        start: usize,
        slots: Slots,
        seen: &mut Seen,
    ) -> Result<Option<(usize, Slots)>, RegExpError> {
        let input = self.input;
        let point = |raw| Point {
            raw,
            folded: codemirror_stream_parser::unicode_case_fold::fold(raw),
        };
        let mut pending = vec![(body.entry, start, slots)];
        while let Some((mut pc, mut pos, mut slots)) = pending.pop() {
            loop {
                self.charge(1 + slots.len())?;
                // At this PC and input position only the slots that a copy
                // can read affect the future. Keep the first path: DFS
                // visits split arms and candidate starts in match order.
                let extra = if self.pieces {
                    &self.program.fold_slots[..]
                } else {
                    &[]
                };
                let key = self
                    .program
                    .read_slots
                    .iter()
                    .chain(extra)
                    .map(|&s| slots[s])
                    .collect();
                if !seen.insert((pc, pos, key)) {
                    break;
                }
                pc = match &body.code[pc] {
                    Op::Accept => return Ok(Some((pos, slots))),
                    Op::Reject => break,
                    Op::Split(a, b) => {
                        pending.push((*b, pos, slots.clone()));
                        *a
                    }
                    Op::Save(s, next) => {
                        slots[*s] = Some(pos);
                        *next
                    }
                    Op::Clear(s, next) => {
                        slots[s.clone()].fill(None);
                        *next
                    }
                    Op::Assert(Assertion::Look(id), next) => {
                        // Assertions are atomic. Only a successful positive
                        // assertion publishes its first path's captures.
                        let (positive, inner) = &self.program.looks[*id];
                        let hit = self.anchored(inner, pos, slots.clone(), &mut Seen::new())?;
                        match (*positive, hit) {
                            (true, Some((_, values))) => slots = values,
                            (false, None) => (),
                            _ => break,
                        }
                        *next
                    }
                    Op::Assert(a, next) => {
                        let ctx = Context::At {
                            pos,
                            prev: super::point_before(input, pos).map(point),
                            next: super::point_at(input, pos).map(point),
                        };
                        if !ctx.allows(*a) {
                            break;
                        }
                        *next
                    }
                    Op::Consume(atom, next) => {
                        let cp = if body.behind {
                            super::point_before(input, pos)
                        } else {
                            super::point_at(input, pos)
                        };
                        let Some(p) = cp.map(point) else { break };
                        if !self.program.atoms[*atom].matches(p.raw, p.folded) {
                            break;
                        }
                        let width = 1 + usize::from(p.raw > 0xffff);
                        pos = if body.behind {
                            pos - width
                        } else {
                            pos + width
                        };
                        *next
                    }
                    Op::Copy {
                        spans,
                        folded_members,
                        folded,
                        consuming,
                        empty,
                    } => {
                        let span = spans
                            .iter()
                            .find_map(|&(a, b)| Some(&input[slots[a]?..slots[b]?]))
                            .unwrap_or_default();
                        if span.is_empty() {
                            *empty
                        } else {
                            let range = if body.behind {
                                let Some(from) = pos.checked_sub(span.len()) else {
                                    break;
                                };
                                from..pos
                            } else {
                                pos..pos + span.len()
                            };
                            let Some(other) = input.get(range.clone()) else {
                                break;
                            };
                            if super::inside_pair(
                                input,
                                if body.behind { range.start } else { range.end },
                            ) {
                                break;
                            }
                            self.charge(span.len())?;
                            let equal = if self.pieces && !folded_members.is_empty() {
                                // These are mandatory adjacent captures, in forward order.
                                // Full folding is not compositional across their boundaries.
                                let mut at = pos;
                                folded_members.iter().all(|&s| {
                                    let part = &input[slots[s].unwrap()..slots[s + 1].unwrap()];
                                    let start = at;
                                    at += part.len();
                                    !super::inside_pair(input, at)
                                        && codemirror_stream_parser::utf16::RegExp::folded_copy_eq(
                                            part,
                                            &input[start..at],
                                            self.wide,
                                        )
                                })
                            } else if *folded {
                                codemirror_stream_parser::utf16::RegExp::folded_copy_eq(
                                    span, other, self.wide,
                                )
                            } else {
                                span == other
                            };
                            if !equal {
                                break;
                            }
                            pos = if body.behind { range.start } else { range.end };
                            *consuming
                        }
                    }
                };
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codemirror_stream_parser::utf16::RegExp;

    #[test]
    fn compare_all_slots_with_the_exact_vm_on_short_inputs() {
        // Force this tier even where the VM does not exhaust. Compare offsets
        // and unset versus empty slots, not just acceptance of the subject.
        let mut inputs = vec![vec![]];
        for len in 0..4 {
            let next: Vec<_> = inputs
                .iter()
                .filter(|v| v.len() == len)
                .flat_map(|v| {
                    [97, 65, 98].map(|u| {
                        let mut w = v.clone();
                        w.push(u);
                        w
                    })
                })
                .collect();
            inputs.extend(next);
        }
        for pattern in [
            r"(a+?)(a*)\1",
            r"^(a|aa)+\1$",
            r"^(?:(a)|(b))+\1\2$",
            r"(\2(a))+\1",
            r"((?:\1|a)+)\1",
            r"(a?)(?:\1?)*b",
            r"(?<x>a*)(?i:\k<x>)+",
            r"(a|)(?:(b)?\1){1,3}?\2",
            r"(?i:([a-z]+?))(?-i:\1)|b",
            r"^(a*)(\1+)\2$",
            r"(?=(a|aa))\1b",
            r"^(?!((?:a|b)+)\1)(.)\2",
            r"(a*)(?=\1(b))\1\2",
            r"(?<=(a+))\1",
            r"(?<=\1(a+))b",
            r"(?:(?<x>a)|(?<x>b))+(?<=\k<x>)\k<x>",
            r"(?<!(a)\1)(b)\2",
            r"(?=(?<=a)(a))\1",
            r"(a?)(a?)\1\2",
            r"(?:(a?)(b?)\1\2)*",
            r"(a|)(a|)\1\2\1",
            r"(?i:(a?)(a?)\1\2)",
            r"(a?)(A?)(?i:\1)\2",
            r"(a?)(b?)\2\1",
            r"(a?)b(b?)\1\2",
            r"(a?)?(b?)\1\2",
            r"^((a)?)(a|b)\1\2\1$",
            r"^(a*)(a|b)\1\2\1$",
            r"^(a+?)(b|a)\2\1\1$",
            r"(?<=\1\2(a?)(b?))b",
        ] {
            let raw: Vec<_> = pattern.encode_utf16().collect();
            for folded in [false, true] {
                let exact = CopyProgram::compile(&raw, folded).expect(pattern);
                let mut vm = RegExp::new(pattern, if folded { "dgimu" } else { "dgmu" }).unwrap();
                for input in &inputs {
                    for at in 0..=input.len() {
                        vm.last_index = at as isize;
                        let expected = vm
                            .try_exec(input)
                            .unwrap()
                            .map(|m| m.indices().unwrap().collect::<Vec<_>>());
                        let actual = exact.find(input, at).unwrap().map(|m| {
                            std::iter::once(Some(m.range))
                                .chain(m.captures)
                                .collect::<Vec<_>>()
                        });
                        assert_eq!(actual, expected, "{pattern} i={folded} {input:?} at {at}");
                    }
                }
            }
        }
    }

    #[test]
    fn copy_of_adjacent_groups_does_not_enumerate_their_partitions() {
        let source = format!(r"OK|^{}(b|c)\9\1\2\3\4\5\6\7\8$", "(a+)".repeat(8));
        let exact =
            CopyProgram::compile(&source.encode_utf16().collect::<Vec<_>>(), false).unwrap();
        let good: Vec<_> = "aaaaaaaabbaaaaaaaa".encode_utf16().collect();
        let hit = exact.find(&good, 0).unwrap().unwrap();
        assert_eq!(hit.range, 0..18);
        assert_eq!(
            hit.captures,
            (0..9).map(|i| Some(i..i + 1)).collect::<Vec<_>>()
        );
        let bad: Vec<_> = format!("{}bc", "a".repeat(30)).encode_utf16().collect();
        assert!(exact.find(&bad, 0).unwrap().is_none());
        let long: Vec<_> = format!("{0}cc{0}", "a".repeat(30)).encode_utf16().collect();
        let hit = exact.find(&long, 0).unwrap().unwrap();
        assert_eq!(hit.range, 0..62);
        assert_eq!(hit.captures[0], Some(0..23));
        assert_eq!(
            hit.captures[1..],
            (23..31).map(|i| Some(i..i + 1)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_scoped_copy_uses_its_own_case_mode_not_the_capture_mode() {
        let source = format!(r"OK|^{}(b|c)\9(?i:\1\2\3\4\5\6\7\8)$", "(a+)".repeat(8));
        let exact =
            CopyProgram::compile(&source.encode_utf16().collect::<Vec<_>>(), false).unwrap();
        for (center, hit) in [("bc", false), ("cc", true)] {
            let line: Vec<_> = format!("{}{center}{}", "a".repeat(30), "A".repeat(30))
                .encode_utf16()
                .collect();
            assert_eq!(exact.find(&line, 0).unwrap().is_some(), hit);
        }
    }

    #[test]
    fn unicode_replay_agrees_with_vm_on_boundaries_folds_and_ambiguous_partitions() {
        // Force replay on short inputs, independently of VM exhaustion. Check
        // both representations even when the compared spans are all Latin-1.
        for (source, subjects) in [
            (r"^(a+)([ab]+)\2\1$", &["aaababaa", "aaababab"][..]),
            (r"^(ß)(s)(?i:\1\2)$", &["ßssß", "ßsßs"]),
            (
                r"^(😀+?)(a|β)\2\1\1$",
                &["😀ββ😀😀", "😀aβ😀😀", "😀😀aa😀😀😀😀"],
            ),
            (r"^(α*)(β+)(?i:\1\2\1)$", &["αβΑΒΑ", "βΒ", "αβΒΑΑ"]),
            (r"^((a)?)([ab])+\3\1\1$", &["aabaa", "aaabaaa"]),
            (r"^(ßs)(?i:\1)$", &["ßssß", "ßsßs"]),
            (r"^(😀+)(b|c)\2\1$|λ", &["😀😀bb😀😀", "😀b😀", "λ\n😀bb😀"]),
            (r"^(😀|😀😀)+(α|β)(?i:\2)$", &["😀😀αΑ", "😀βΑ"]),
            (r"(?<=\1(😀+))β", &["😀😀β", "a😀β"]),
            (r"(?<=(a+))\1|(?!(.))\B", &["😀😀", "😀a", "aa😀"]),
            (r"^(?:(a)|(😀))+\1\2$", &["a😀😀", "😀aa", "a😀a"]),
            (
                r"(?:^(a+)(?<end>b)\k<end>\1$)|\n",
                &["a\u{2028}abba", "a\naabbaaa", "abbA"],
            ),
        ] {
            let raw: Vec<_> = source.encode_utf16().collect();
            let replay = CopyProgram::compile(&raw, false).unwrap();
            let mut vm = RegExp::new(source, "dgmu").unwrap();
            let interior = vm.pair_interior_groups().map(Iterator::collect::<Vec<_>>);
            for text in subjects {
                let input: Vec<_> = text.encode_utf16().collect();
                for wide in [false, true] {
                    for start in
                        (0..=input.len()).filter(|&p| !super::super::inside_pair(&input, p))
                    {
                        vm.last_index = start as isize;
                        let expected = vm
                            .try_exec_with_width(&input, wide)
                            .unwrap()
                            .map(|m| m.indices().unwrap().collect::<Vec<_>>());
                        let actual = replay
                            .find_with_width(&input, start, wide, interior.as_deref())
                            .unwrap()
                            .map(|m| {
                                std::iter::once(Some(m.range))
                                    .chain(m.captures)
                                    .collect::<Vec<_>>()
                            });
                        assert_eq!(actual, expected, "{source} {text} {wide} {start}");
                    }
                }
            }
        }
    }

    #[test]
    fn exhausted_replay_is_not_a_miss() {
        let exact =
            CopyProgram::compile(&r"(a+)\1".encode_utf16().collect::<Vec<_>>(), false).unwrap();
        assert!(matches!(
            exact.run(&[97, 97], 0, 1, false, None),
            Err(RegExpError::ResourceLimit)
        ));
        assert_eq!(exact.find(&[97, 97], 0).unwrap().unwrap().range, 0..2);
    }
}
