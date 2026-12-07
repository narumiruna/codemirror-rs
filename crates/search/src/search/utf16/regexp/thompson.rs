//! Ordered Thompson search over code points read directly from UTF-16 units.

use std::{ops::Range, rc::Rc};

use super::UnitMatch;
use crate::search::regexp::MAX_PATTERN_BYTES;

mod copies;
pub(super) use copies::CopyProgram;
mod look;
mod partitions;
use partitions::Partitions;
mod property_tables;
pub(in crate::search) use look::Window;
use look::{LookProgram, Table};
mod syntax;

use syntax::{Assertion, Atom, Expr, Mode, Target};

const MAX_SOURCE_UNITS: usize = MAX_PATTERN_BYTES;
const MAX_INSTRUCTIONS: usize = 768;

type Pc = usize;
type Slots = Vec<Option<usize>>;

#[derive(Clone, PartialEq)]
enum Op {
    Accept,
    Reject,
    Consume(usize, Pc),
    // Only the copy replay runs this instruction. An empty copy follows
    // the epsilon edge so optional iterations still have to make progress.
    Copy {
        spans: Box<[(usize, usize)]>,
        // Non-ASCII folded copies must respect each original boundary.
        folded_members: Box<[usize]>,
        folded: bool,
        consuming: Pc,
        empty: Pc,
    },
    Assert(Assertion, Pc),
    Split(Pc, Pc),
    Save(usize, Pc),
    Clear(Range<usize>, Pc),
}

pub(in crate::search) struct Program {
    pub(super) names: std::collections::HashMap<String, Vec<usize>>,
    code: Vec<Op>,
    atoms: std::sync::Arc<[Atom]>,
    entry: Pc,
    slots: usize,
    uses_fold: bool,
    interior: Option<Slots>,
    looks: Vec<LookProgram>,
}

impl Program {
    pub(super) fn compile(source: &[u16], ignore_case: bool) -> Option<Self> {
        Self::from_pattern(syntax::parse(source, ignore_case, Mode::Regular)?)
    }

    pub(super) fn ascii_rejection(source: &[u16], ignore_case: bool) -> Option<Self> {
        Self::from_pattern(syntax::parse(source, ignore_case, Mode::AsciiSuperset)?)
    }

    fn from_pattern(parsed: syntax::Pattern) -> Option<Self> {
        let mut remaining = MAX_INSTRUCTIONS;
        let mut looks = Vec::new();
        for look in parsed.looks {
            let program = LookProgram::compile(look, remaining)?;
            remaining -= program.len();
            looks.push(program);
        }
        let mut program = Self::branch(
            &parsed.body,
            parsed.atoms.into(),
            parsed.groups,
            parsed.uses_fold,
            looks,
            remaining,
        )?;
        program.names = parsed.names;
        Some(program)
    }

    fn branch(
        body: &Expr,
        atoms: std::sync::Arc<[Atom]>,
        groups: usize,
        uses_fold: bool,
        looks: Vec<LookProgram>,
        remaining: usize,
    ) -> Option<Self> {
        let mut code = Code::new(remaining, false)?;
        let end = code.emit(Op::Save(1, 0))?;
        let body = code.lower(body, end)?;
        let entry = code.emit(Op::Save(0, body))?;
        let mut program = Self {
            names: Default::default(),
            code: code.ops,
            atoms,
            entry,
            slots: 2 * groups,
            uses_fold,
            interior: None,
            looks,
        };
        // No atom can consume at a pair interior. Neither surrogate half is
        // a word character, even with folding. Probe only the epsilon paths:
        // anchors and \b fail, and \B succeeds. Every set slot is empty.
        let mut closure = Closure::new(program.code.len());
        closure.add(
            &program.code,
            program.start(),
            Context::Interior,
            &program.look_tables(&[], true, &mut || {}),
            &mut || {},
        );
        program.interior = closure
            .ready
            .into_iter()
            .find(|thread| matches!(program.code[thread.pc], Op::Accept))
            .map(|thread| Rc::unwrap_or_clone(thread.slots));
        Some(program)
    }

    fn start(&self) -> Thread {
        Thread {
            pc: self.entry,
            slots: Rc::new(vec![None; self.slots]),
        }
    }

    pub(super) fn find_in_window(
        &self,
        input: &[u16],
        offset: usize,
        window: &mut Window,
    ) -> Option<UnitMatch> {
        self.scan(input, offset, window.tables(self, input), &mut || {})
    }

    #[cfg(test)]
    fn find_from(&self, input: &[u16], offset: usize) -> Option<UnitMatch> {
        self.run(input, offset, &mut || {})
    }

    fn point(&self, raw: u32) -> Point {
        let folded = if self.uses_fold {
            codemirror_stream_parser::unicode_case_fold::fold(raw)
        } else {
            raw
        };
        Point { raw, folded }
    }

    #[cfg(test)]
    fn run(&self, input: &[u16], offset: usize, visit: &mut impl FnMut()) -> Option<UnitMatch> {
        let tables = self.look_tables(input, false, visit);
        self.scan(input, offset, &tables, visit)
    }

    fn scan(
        &self,
        input: &[u16],
        offset: usize,
        tables: &[Table],
        visit: &mut impl FnMut(),
    ) -> Option<UnitMatch> {
        // RegExpCursor handles Unicode lastIndex rewind and window cuts.
        let initial = self.start();
        let mut closure = Closure::new(self.code.len());
        let mut active: Vec<Thread> = Vec::new();
        let mut saved = None;
        let mut pos = offset;
        let mut prev = point_before(input, pos).map(|point| self.point(point));
        loop {
            let next = point_at(input, pos).map(|point| self.point(point));
            let ctx = Context::At { pos, prev, next };
            closure.seen.fill(false);
            for thread in active.drain(..) {
                closure.add(&self.code, thread, ctx, tables, visit);
            }
            if saved.is_none() {
                // Start a new match after every thread from earlier starts.
                closure.add(&self.code, initial.clone(), ctx, tables, visit);
            }
            for thread in closure.ready.drain(..) {
                match self.code[thread.pc] {
                    Op::Accept => {
                        // Retain this match but let higher-priority consumers
                        // keep running. Discard all lower-priority threads.
                        saved = Some(thread.slots);
                        break;
                    }
                    Op::Consume(atom, pc) => {
                        if next
                            .is_some_and(|point| self.atoms[atom].matches(point.raw, point.folded))
                        {
                            active.push(Thread { pc, ..thread });
                        }
                    }
                    _ => unreachable!("only terminal instructions are ready"),
                }
            }
            let Some(point) = next else { break };
            let astral = point.raw > 0xffff;
            if saved.is_none()
                && astral
                && let Some(template) = &self.interior
            {
                // An interior start ranks after every path from this lead, but
                // before any start at the next code point. Do not return yet if
                // a higher-priority thread can still consume.
                saved = Some(Rc::new(
                    template.iter().map(|slot| slot.map(|_| pos + 1)).collect(),
                ));
            }
            if saved.is_some() && active.is_empty() {
                break;
            }
            prev = next;
            pos += if astral { 2 } else { 1 };
        }
        let slots = saved?;
        let mut ranges = slots
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[start, end]| Some(start?..end?));
        Some(UnitMatch {
            range: ranges.next().flatten().expect("accept sets the full match"),
            captures: ranges.collect(),
        })
    }
}

struct Code {
    ops: Vec<Op>,
    limit: usize,
    behind: bool,
}

impl Code {
    fn new(limit: usize, behind: bool) -> Option<Self> {
        (limit > 0).then(|| Self {
            ops: vec![Op::Accept],
            limit,
            behind,
        })
    }

    fn emit(&mut self, op: Op) -> Option<Pc> {
        let pc = self.ops.len();
        if pc == self.limit {
            return None;
        }
        self.ops.push(op);
        Some(pc)
    }

    fn lower(&mut self, expr: &Expr, mut next: Pc) -> Option<Pc> {
        match expr {
            Expr::Sequence(parts) => {
                let mut rest = parts.as_slice();
                while let Some((last, prefix)) = rest.split_last() {
                    if !self.behind
                        && let Some((count, span, folded)) = copies::joined_suffix(rest)
                    {
                        next = self.emit(Op::Copy {
                            spans: Box::new([span]),
                            folded_members: if folded {
                                rest[rest.len() - count..]
                                    .iter()
                                    .map(|r| {
                                        let Expr::Reference(Target::Slots(g), _) = r else {
                                            unreachable!()
                                        };
                                        g[0] * 2
                                    })
                                    .collect()
                            } else {
                                Box::new([])
                            },
                            folded,
                            consuming: next,
                            empty: next,
                        })?;
                        rest = &rest[..rest.len() - count];
                    } else {
                        next = self.lower(last, next)?;
                        rest = prefix;
                    }
                }
                Some(next)
            }
            Expr::Alternatives(parts) => {
                let mut branches = parts.iter().rev();
                let last = self.lower(branches.next()?, next)?;
                branches.try_fold(last, |lower_priority, part| {
                    let first = self.lower(part, next)?;
                    self.emit(Op::Split(first, lower_priority))
                })
            }
            Expr::Capture(group, body) => {
                let reverse = usize::from(self.behind);
                let end = self.emit(Op::Save(2 * group + 1 - reverse, next))?;
                let body = self.lower(body, end)?;
                self.emit(Op::Save(2 * group + reverse, body))
            }
            Expr::Consume(atom) => self.emit(Op::Consume(*atom, next)),
            Expr::Assert(assertion) => self.emit(Op::Assert(*assertion, next)),
            Expr::Reference(Target::Slots(groups), folded) => self.emit(Op::Copy {
                spans: groups.iter().map(|g| (2 * g, 2 * g + 1)).collect(),
                folded_members: Box::new([]),
                folded: *folded,
                consuming: next,
                empty: next,
            }),
            Expr::Reference(..) | Expr::Look(_) => unreachable!("resolved during preparation"),
            Expr::Repeat {
                body,
                clear,
                min,
                max,
                greedy,
            } => {
                let exit = next;
                let nullable = body.nullable();
                let split = |body| {
                    if *greedy {
                        Op::Split(body, exit)
                    } else {
                        Op::Split(exit, body)
                    }
                };
                if let Some(max) = max {
                    for _ in *min..*max {
                        let body = self.optional_iteration(body, clear, next, nullable)?;
                        next = self.emit(split(body))?;
                    }
                } else {
                    // Patch the loop head after lowering the optional body.
                    let head = self.emit(Op::Accept)?;
                    let body = self.optional_iteration(body, clear, head, nullable)?;
                    self.ops[head] = split(body);
                    next = head;
                }
                for _ in 0..*min {
                    let body = self.iteration(body, clear, next)?;
                    if body == next {
                        // A no-op body emits nothing. Do not multiply the
                        // work of lowering it under nested exact counts.
                        break;
                    }
                    next = body;
                }
                Some(next)
            }
        }
    }

    fn optional_iteration(
        &mut self,
        expr: &Expr,
        clear: &Range<usize>,
        next: Pc,
        nullable: bool,
    ) -> Option<Pc> {
        let first = self.ops.len();
        let body = self.iteration(expr, clear, next)?;
        if !nullable {
            return Some(body);
        }
        let reject = self.emit(Op::Reject)?;
        let mut copies = vec![None; reject - first];
        self.guard_prefix(body, next, reject, first, &mut copies)
    }

    // Once the minimum is met, ECMAScript rejects an iteration that did not
    // advance. Redirect only the epsilon paths to its continuation. After a
    // consume, use the original suffix: progress is known without thread state.
    fn guard_prefix(
        &mut self,
        pc: Pc,
        exit: Pc,
        reject: Pc,
        first: Pc,
        copies: &mut [Option<Pc>],
    ) -> Option<Pc> {
        if pc == exit {
            return Some(reject);
        }
        // Only `exit` is outside the lowered body. Its nested loops already
        // require progress, so the epsilon graph here is acyclic.
        let index = pc - first;
        if let Some(copy) = copies[index] {
            return Some(copy);
        }
        let op = self.ops[pc].clone();
        let mut edge = |pc| self.guard_prefix(pc, exit, reject, first, copies);
        let guarded = match &op {
            Op::Split(a, b) => Op::Split(edge(*a)?, edge(*b)?),
            Op::Save(slot, next) => Op::Save(*slot, edge(*next)?),
            Op::Clear(slots, next) => Op::Clear(slots.clone(), edge(*next)?),
            Op::Assert(assertion, next) => Op::Assert(*assertion, edge(*next)?),
            Op::Copy {
                spans,
                folded_members,
                folded,
                consuming,
                empty,
            } => Op::Copy {
                spans: spans.clone(),
                folded_members: folded_members.clone(),
                folded: *folded,
                consuming: *consuming,
                empty: edge(*empty)?,
            },
            Op::Consume(..) | Op::Reject => return Some(pc),
            Op::Accept => unreachable!("iteration can only leave through its continuation"),
        };
        // Share unchanged paths, including nested guards that already reject
        // without consuming. Preserve the original order of all split edges.
        let copy = if op == guarded {
            pc
        } else {
            self.emit(guarded)?
        };
        copies[index] = Some(copy);
        Some(copy)
    }

    fn iteration(&mut self, expr: &Expr, clear: &Range<usize>, next: Pc) -> Option<Pc> {
        let body = self.lower(expr, next)?;
        if clear.is_empty() {
            Some(body)
        } else {
            // Clear only on entry to the body, never on the exit branch.
            self.emit(Op::Clear(clear.clone(), body))
        }
    }
}

#[derive(Clone)]
struct Thread {
    pc: Pc,
    slots: Rc<Slots>,
}

struct Closure {
    seen: Vec<bool>,
    stack: Vec<Thread>,
    ready: Vec<Thread>,
}

impl Closure {
    fn new(size: usize) -> Self {
        Self {
            seen: vec![false; size],
            stack: Vec::new(),
            ready: Vec::new(),
        }
    }

    fn add(
        &mut self,
        code: &[Op],
        thread: Thread,
        ctx: Context,
        tables: &[Table],
        visit: &mut impl FnMut(),
    ) {
        self.stack.push(thread);
        while let Some(mut thread) = self.stack.pop() {
            // Captures are outputs, not conditions. At one position only the
            // first thread at a PC can win; its future is identical to the
            // future of any lower-priority thread at that PC.
            if std::mem::replace(&mut self.seen[thread.pc], true) {
                continue;
            }
            visit();
            thread.pc = match code[thread.pc] {
                Op::Split(first, second) => {
                    self.stack.push(Thread {
                        pc: second,
                        slots: thread.slots.clone(),
                    });
                    first
                }
                Op::Save(slot, next) => {
                    Rc::make_mut(&mut thread.slots)[slot] = Some(ctx.pos());
                    next
                }
                Op::Clear(ref slots, next) => {
                    Rc::make_mut(&mut thread.slots)[slots.clone()].fill(None);
                    next
                }
                Op::Assert(Assertion::Look(id), next) => {
                    let table = &tables[id];
                    let Some(values) = table.at(ctx.pos()) else {
                        continue;
                    };
                    if !values.is_empty() {
                        for (slot, value) in Rc::make_mut(&mut thread.slots)[table.slots.clone()]
                            .iter_mut()
                            .zip(values)
                        {
                            *slot = look::position(*value);
                        }
                    }
                    next
                }
                Op::Assert(assertion, next) => {
                    if !ctx.allows(assertion) {
                        continue;
                    }
                    next
                }
                Op::Copy { .. } => unreachable!("only present in the copy replay"),
                Op::Reject => continue,
                Op::Consume(..) | Op::Accept => {
                    self.ready.push(thread);
                    continue;
                }
            };
            self.stack.push(thread);
        }
    }
}

#[derive(Clone, Copy)]
struct Point {
    raw: u32,
    folded: u32,
}

#[derive(Clone, Copy)]
enum Context {
    At {
        pos: usize,
        prev: Option<Point>,
        next: Option<Point>,
    },
    Interior,
}

impl Context {
    fn pos(self) -> usize {
        match self {
            Self::At { pos, .. } => pos,
            Self::Interior => 0,
        }
    }

    fn allows(self, assertion: Assertion) -> bool {
        let Self::At { prev, next, .. } = self else {
            return matches!(assertion, Assertion::Boundary { inverted: true, .. });
        };
        match assertion {
            Assertion::Look(_) => unreachable!("lookaround uses the window table"),
            Assertion::OutsidePair => true,
            Assertion::AdjacentCopy { folded } => prev.zip(next).is_some_and(|(a, b)| {
                if a.raw == b.raw {
                    return true;
                }
                folded
                    && a.raw <= 0xffff
                    && b.raw <= 0xffff
                    && codemirror_stream_parser::utf16::RegExp::folded_copy_eq(
                        &[a.raw as u16],
                        &[b.raw as u16],
                        true,
                    )
            }),
            Assertion::Begin { multiline } => {
                prev.is_none_or(|point| multiline && syntax::line_end(point.raw))
            }
            Assertion::End { multiline } => {
                next.is_none_or(|point| multiline && syntax::line_end(point.raw))
            }
            Assertion::Boundary {
                inverted,
                ignore_case,
            } => {
                let word =
                    |point: Point| syntax::word(if ignore_case { point.folded } else { point.raw });
                (prev.is_some_and(word) != next.is_some_and(word)) != inverted
            }
        }
    }
}

fn pair(high: u16, low: u16) -> Option<u32> {
    ((0xd800..=0xdbff).contains(&high) && (0xdc00..=0xdfff).contains(&low))
        .then(|| 0x10000 + (u32::from(high - 0xd800) << 10) + u32::from(low - 0xdc00))
}

fn inside_pair(input: &[u16], pos: usize) -> bool {
    pos > 0
        && matches!(
            input.get(pos - 1..=pos),
            Some([0xd800..=0xdbff, 0xdc00..=0xdfff])
        )
}

fn point_at(input: &[u16], pos: usize) -> Option<u32> {
    let first = *input.get(pos)?;
    Some(
        input
            .get(pos + 1)
            .and_then(|&second| pair(first, second))
            .unwrap_or(u32::from(first)),
    )
}

fn point_before(input: &[u16], pos: usize) -> Option<u32> {
    let last = *input.get(pos.checked_sub(1)?)?;
    Some(
        pos.checked_sub(2)
            .and_then(|before| pair(input[before], last))
            .unwrap_or(u32::from(last)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(pattern: &str) -> Program {
        Program::compile(&pattern.encode_utf16().collect::<Vec<_>>(), false).expect(pattern)
    }

    #[test]
    fn rejection_program_keeps_real_matches_and_may_admit_false_positives() {
        for (pattern, subjects) in [
            (r"^(a+)(?i:\1)$", &["aa", "aaaAAA"][..]),
            (r"^(?:(a)|(b))+\1\2$", &["abb", "baa"]),
            (r"^(?<s>a+)(\k<s>b)\2$", &["aabab", "aaaabaab"]),
        ] {
            let source: Vec<_> = pattern.encode_utf16().collect();
            let proof = Program::ascii_rejection(&source, false).unwrap();
            let mut exact = codemirror_stream_parser::utf16::RegExp::new(pattern, "mu").unwrap();
            for subject in subjects {
                let text: Vec<_> = subject.encode_utf16().collect();
                assert!(exact.try_test(&text).unwrap(), "{pattern} {subject}");
                assert!(proof.find_from(&text, 0).is_some(), "{pattern} {subject}");
            }
        }
        let source = r"^(a|aa)+(b|c)\2$".encode_utf16().collect::<Vec<_>>();
        let proof = Program::ascii_rejection(&source, false).unwrap();
        assert!(proof.find_from(&[97, 98, 99], 0).is_none());
        assert!(proof.find_from(&[97, 98, 98], 0).is_some());
        let look = r"^(a+)(?!\1)$".encode_utf16().collect::<Vec<_>>();
        assert!(Program::ascii_rejection(&look, false).is_none());
    }

    #[test]
    fn adjacent_scalar_copies_reject_in_linear_work_including_wide_windows() {
        for (body, tail, copy, equal, unequal) in [
            ("a", "(b|c)", r"\2", "bb", "bc"),
            ("α", "(?<v>β|π)", r"(?i:\k<v>)", "βΒ", "βΠ"),
            ("😀", "(.)", r"\2", "😃😃", "😃😄"),
        ] {
            let p = program(&format!(r"^({body}|{body}{body})+{tail}{copy}$"));
            for (end, matches) in [(equal, true), (unequal, false)] {
                let input: Vec<_> = format!("{}{end}", body.repeat(12288))
                    .encode_utf16()
                    .collect();
                let mut visits = 0;
                let result = p.run(&input, 0, &mut || visits += 1);
                assert!(visits <= p.code.len() * (input.len() + 1));
                assert_eq!(result.is_some(), matches);
                if let Some(hit) = result {
                    let at = input.len() - end.encode_utf16().count();
                    assert_eq!(hit.range, 0..input.len());
                    assert_eq!(
                        hit.captures,
                        [
                            Some(at - body.encode_utf16().count()..at),
                            Some(at..at + (input.len() - at) / 2)
                        ]
                    );
                }
            }
        }
    }

    #[test]
    fn every_simple_fold_keeps_the_original_capture_coordinates() {
        for (source, canonical) in codemirror_stream_parser::unicode_case_fold::mappings() {
            let original = char::from_u32(source).unwrap();
            let folded = char::from_u32(canonical).unwrap();
            let input = [original, folded].into_iter().collect::<String>();
            let units: Vec<_> = input.encode_utf16().collect();
            for operand in [source, canonical] {
                let pattern: Vec<_> = format!(r"(\u{{{operand:x}}})+").encode_utf16().collect();
                let hit = Program::compile(&pattern, true)
                    .unwrap()
                    .find_from(&units, 0)
                    .unwrap();
                assert_eq!(hit.range, 0..units.len(), "{operand:x}");
                assert_eq!(hit.captures, [Some(original.len_utf16()..units.len())]);
            }
        }
    }

    #[test]
    fn long_consuming_repeat_has_no_iteration_limit() {
        let input = vec![u16::from(b'a'); 20_000];
        let hit = program("(a+)").find_from(&input, 0).unwrap();
        assert_eq!(hit.range, 0..input.len());
        assert_eq!(hit.captures, vec![Some(0..input.len())]);
    }

    #[test]
    fn failing_ambiguous_loop_visits_each_instruction_at_most_once_per_position() {
        let folded = "(?:k|kk)*b".encode_utf16().collect::<Vec<_>>();
        for (vm, unit) in [
            (program("(?:a|aa)*b"), u16::from(b'a')),
            (program("(?:()|a|aa)*b"), u16::from(b'a')),
            (program("((a*?){1,3})*b"), u16::from(b'a')),
            (Program::compile(&folded, true).unwrap(), 0x212a),
            (
                program(r"(?:\p{sc=Unknown}|\p{scx=Zzzz}\p{sc=Unknown})*z"),
                0xe000,
            ),
            (
                program(r"(?:\p{Alpha}|\p{ID_Continue}\p{Alphabetic})*z"),
                u16::from(b'a'),
            ),
        ] {
            let mut previous = 0;
            for n in [1024, 2048, 4096, 8192] {
                let mut visits = 0;
                assert!(vm.run(&vec![unit; n], 0, &mut || visits += 1).is_none());
                assert!((n..=vm.code.len() * (n + 1)).contains(&visits));
                assert!(visits <= previous * 2 || previous == 0);
                previous = visits;
            }
        }
    }

    #[test]
    fn nested_exact_no_op_repeats_do_not_expand() {
        let pattern = format!("{}{}a+", "(?:".repeat(12), "){768}".repeat(12));
        assert_eq!(program(&pattern).code.len(), program("a+").code.len());
    }

    #[test]
    fn restarting_exec_can_repeat_failed_suffix_scans() {
        let vm = program("a.*z|a");
        let mut previous = 0;
        for n in [32, 64, 128] {
            let input = vec![u16::from(b'a'); n];
            let mut visits = 0;
            for offset in 0..n {
                let hit = vm.run(&input, offset, &mut || visits += 1).unwrap();
                assert_eq!(hit.range, offset..offset + 1);
            }
            assert!(visits >= n * n && visits <= vm.code.len() * (n + 1) * n);
            assert!(visits > previous * 3);
            previous = visits;
        }
    }

    #[test]
    fn nested_assertions_share_the_instruction_budget_and_linear_visit_bound() {
        for pattern in ["(?=(?<=a*)(?:(a)|(aa))*z).", "(?<!((?=a*)a|aa)*z)a+z"] {
            let vm = program(pattern);
            let size = vm.code.len() + vm.looks.iter().map(LookProgram::len).sum::<usize>();
            let mut previous = 0;
            for n in [512, 1024, 2048, 4096] {
                let mut visits = 0;
                assert!(vm.run(&vec![97; n], 0, &mut || visits += 1).is_none());
                assert!((n..=size * (n + 1)).contains(&visits));
                assert!(previous == 0 || visits <= previous * 2);
                previous = visits;
            }
        }
        assert!(
            Program::compile(
                &"(?=a{400})(?<=b{400})c+".encode_utf16().collect::<Vec<_>>(),
                false
            )
            .is_none()
        );
    }

    #[test]
    fn program_guard_rejects_expansion_not_input() {
        for pattern in [
            "(?:(?:ab){32}){32}c+",
            r"(?:\p{sc=Unknown}{32}){32}c+",
            r"(?:\P{ID_Continue}{32}){32}c+",
        ] {
            let expanded: Vec<_> = pattern.encode_utf16().collect();
            for ignore_case in [false, true] {
                assert!(Program::compile(&expanded, ignore_case).is_none());
            }
        }
        for pattern in [r"\p{sc=Unknown}+", r"\p{Alpha}+", r"\P{ID_Continue}+"] {
            assert_eq!(program(pattern).code.len(), program("a+").code.len());
        }
        assert_eq!(
            program("a{20,}")
                .find_from(&[u16::from(b'a'); 20], 0)
                .unwrap()
                .range,
            0..20
        );
    }
}
