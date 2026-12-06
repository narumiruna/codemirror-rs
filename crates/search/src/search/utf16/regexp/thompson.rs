//! Ordered Thompson search over code points read directly from UTF-16 units.

use std::{ops::Range, rc::Rc};

use super::UnitMatch;
use crate::search::regexp::MAX_PATTERN_BYTES;

mod property_tables;
mod syntax;

use syntax::{Assertion, Atom, Expr};

const MAX_SOURCE_UNITS: usize = MAX_PATTERN_BYTES;
const MAX_INSTRUCTIONS: usize = 768;

type Pc = usize;
type Slots = Vec<Option<usize>>;

#[derive(Clone, PartialEq)]
enum Op {
    Accept,
    Reject,
    Consume(usize, Pc),
    Assert(Assertion, Pc),
    Split(Pc, Pc),
    Save(usize, Pc),
    Clear(Range<usize>, Pc),
}

pub(super) struct Program {
    code: Vec<Op>,
    atoms: Vec<Atom>,
    entry: Pc,
    slots: usize,
    uses_fold: bool,
    interior: Option<Slots>,
}

impl Program {
    pub(super) fn compile(source: &[u16], ignore_case: bool) -> Option<Self> {
        let parsed = syntax::parse(source, ignore_case)?;
        let mut code = Code(vec![Op::Accept]);
        let end = code.emit(Op::Save(1, 0))?;
        let body = code.lower(&parsed.body, end)?;
        let entry = code.emit(Op::Save(0, body))?;
        let mut program = Self {
            code: code.0,
            atoms: parsed.atoms,
            entry,
            slots: 2 * parsed.groups,
            uses_fold: parsed.uses_fold,
            interior: None,
        };
        // No atom can consume at a pair interior. Neither surrogate half is
        // a word character, even with folding. Probe only the epsilon paths:
        // anchors and \b fail, and \B succeeds. Every set slot is empty.
        let mut closure = Closure::new(program.code.len());
        closure.add(
            &program.code,
            program.start(),
            Context::Interior,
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

    pub(super) fn find_from(&self, input: &[u16], offset: usize) -> Option<UnitMatch> {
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

    fn run(&self, input: &[u16], offset: usize, visit: &mut impl FnMut()) -> Option<UnitMatch> {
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
                closure.add(&self.code, thread, ctx, visit);
            }
            if saved.is_none() {
                // Start a new match after every thread from earlier starts.
                closure.add(&self.code, initial.clone(), ctx, visit);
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

struct Code(Vec<Op>);

impl Code {
    fn emit(&mut self, op: Op) -> Option<Pc> {
        let pc = self.0.len();
        if pc == MAX_INSTRUCTIONS {
            return None;
        }
        self.0.push(op);
        Some(pc)
    }

    fn lower(&mut self, expr: &Expr, mut next: Pc) -> Option<Pc> {
        match expr {
            Expr::Sequence(parts) => parts
                .iter()
                .rev()
                .try_fold(next, |next, part| self.lower(part, next)),
            Expr::Alternatives(parts) => {
                let mut branches = parts.iter().rev();
                let last = self.lower(branches.next()?, next)?;
                branches.try_fold(last, |lower_priority, part| {
                    let first = self.lower(part, next)?;
                    self.emit(Op::Split(first, lower_priority))
                })
            }
            Expr::Capture(group, body) => {
                let end = self.emit(Op::Save(2 * group + 1, next))?;
                let body = self.lower(body, end)?;
                self.emit(Op::Save(2 * group, body))
            }
            Expr::Consume(atom) => self.emit(Op::Consume(*atom, next)),
            Expr::Assert(assertion) => self.emit(Op::Assert(*assertion, next)),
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
                    self.0[head] = split(body);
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
        let first = self.0.len();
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
        let op = self.0[pc].clone();
        let mut edge = |pc| self.guard_prefix(pc, exit, reject, first, copies);
        let guarded = match &op {
            Op::Split(a, b) => Op::Split(edge(*a)?, edge(*b)?),
            Op::Save(slot, next) => Op::Save(*slot, edge(*next)?),
            Op::Clear(slots, next) => Op::Clear(slots.clone(), edge(*next)?),
            Op::Assert(assertion, next) => Op::Assert(*assertion, edge(*next)?),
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

    fn add(&mut self, code: &[Op], thread: Thread, ctx: Context, visit: &mut impl FnMut()) {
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
                Op::Assert(assertion, next) => {
                    if !ctx.allows(assertion) {
                        continue;
                    }
                    next
                }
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
