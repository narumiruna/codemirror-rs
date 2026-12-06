//! Cold subset of `@lezer/common` 1.5.7 `Tree.build` (MIT).
//! Consume the ordinary LR tape backwards, before discarding repeat records.
//! Offsets are absolute UTF-16 units. Absolute positions let balancing move
//! edges without translating them; there are no reused objects in this path.

use super::{ParseError, Parser, SyntaxTree, Work};
use crate::tokenize::LOOKAHEAD_MARGIN;

mod balance;
mod lookup;
mod publish;
pub(super) use lookup::Layout;
pub use lookup::{ColdMountBoundary, ColdMountLookup};
#[cfg(test)]
mod test_rows;
#[cfg(test)]
pub(crate) use test_rows::probe;

pub(super) const BUFFER: usize = 1024;
const CUTOFF: usize = 2500;
const WORDS: usize = 4;

type Packed = [u16; WORDS];

#[derive(Clone, Copy)]
pub(crate) struct Record {
    pub(crate) id: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    // Includes this record. Zero is a lookahead marker (-4 on the wire).
    pub(crate) size: usize,
}

#[derive(Debug)]
struct Object {
    start: usize,
    end: usize,
    // Pinned nodeSize for balancing with the object's own type.
    weight: usize,
    body: Body,
}

#[derive(Debug)]
enum Body {
    Tree {
        term: usize,
        children: Vec<usize>,
        ahead: usize,
    },
    Buffer(Vec<Packed>),
}

struct Frame {
    record: Record,
    floor: usize,
    children: Vec<usize>, // In reverse order until the frame closes.
    ahead: usize,
    group_start: usize,
    group_end: usize,
    group_ahead: usize,
}

impl Frame {
    fn new(record: Record, floor: usize, ahead: usize) -> Self {
        Self {
            record,
            floor,
            children: Vec::new(),
            ahead,
            group_start: 0,
            group_end: record.end,
            group_ahead: ahead,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Pack {
    size: usize,
    skip: usize,
    start: usize,
}

struct Builder<'a> {
    tape: [&'a [Record]; 2],
    pos: usize,
    objects: Vec<Object>,
    named: usize,
    end: usize,
    ahead: usize,
    exact_flat_records: bool,
    work: &'a Work,
}

pub(crate) fn build(
    parser: &Parser,
    tape: [&[Record]; 2],
    end: usize,
    work: &Work,
) -> Result<Option<SyntaxTree>, ParseError> {
    build_with_layout(parser, tape, end, work, false)
}

pub(crate) fn build_with_layout(
    parser: &Parser,
    tape: [&[Record]; 2],
    end: usize,
    work: &Work,
    retain: bool,
) -> Result<Option<SyntaxTree>, ParseError> {
    let mut builder = Builder::new(parser, tape, end, work);
    let root = builder.build(usize::from(parser.top_rule[1]))?;
    let mut tree = builder.publish(root, parser)?;
    if retain && let Some(tree) = &mut tree {
        tree.cold_layout = Some(Box::new(Layout {
            objects: builder.objects,
            root,
            named: builder.named,
        }));
    }
    Ok(tree)
}

impl<'a> Builder<'a> {
    fn new(parser: &Parser, tape: [&'a [Record]; 2], end: usize, work: &'a Work) -> Self {
        Self {
            tape,
            pos: tape[0].len() + tape[1].len(),
            objects: Vec::new(),
            named: parser.names.len(),
            end,
            ahead: 0,
            exact_flat_records: true,
            work,
        }
    }

    fn spend(&self, units: usize) -> Result<(), ParseError> {
        self.work.spend(self.end, units)
    }

    fn push<T>(&self, items: &mut Vec<T>, item: T) -> Result<(), ParseError> {
        self.work.push(self.end, items, item)
    }

    fn read(&self, pos: usize) -> Result<Record, ParseError> {
        self.spend(1)?;
        let [prefix, suffix] = self.tape;
        Ok(if let Some(&record) = prefix.get(pos - 1) {
            record
        } else {
            suffix[pos - 1 - prefix.len()]
        })
    }

    fn build(&mut self, top: usize) -> Result<usize, ParseError> {
        let mut stack = Vec::new();
        let record = Record {
            id: top,
            start: 0,
            end: self.end,
            size: 0,
        };
        self.push(&mut stack, Frame::new(record, 0, 0))?;
        loop {
            let depth = stack.len().checked_sub(2); // Exclude the synthetic top.
            let parent = stack.last_mut().expect("top frame");
            if self.pos == parent.floor {
                let node = self.finish_frame(stack.pop().expect("top frame"))?;
                if let Some(parent) = stack.last_mut() {
                    self.push(&mut parent.children, node)?;
                    continue;
                }
                return Ok(node);
            }
            let record = self.read(self.pos)?;
            let repeat = (parent.record.id >= self.named).then_some(parent.record.id);
            if Some(record.id) == repeat && !record.is_marker() {
                // Same-type repeat boundaries don't open another frame.
                if parent.group_end.saturating_sub(record.end) >= BUFFER {
                    self.repeat_leaf(parent, record.end)?;
                    parent.group_start = parent.children.len();
                    parent.group_end = record.end;
                    parent.group_ahead = self.ahead;
                }
                self.pos -= 1;
            } else if depth.is_some_and(|depth| depth > CUTOFF) {
                if let Some(node) = self.flat(parent.floor, record)? {
                    self.push(&mut parent.children, node)?;
                }
            } else if record.is_marker() {
                if record.size == 0 {
                    self.ahead = record.id;
                }
                self.pos -= 1;
            } else if record.end - record.start <= BUFFER
                && let Some(pack) = self.find_pack(parent.floor, repeat, record.end)?
            {
                let node = self.copy_pack(pack, record.end)?;
                self.push(&mut parent.children, node)?;
            } else {
                // Try packing first. Only explicit nodes increase build depth.
                let floor = self.pos - record.size;
                debug_assert!(floor >= parent.floor);
                self.pos -= 1;
                self.push(&mut stack, Frame::new(record, floor, self.ahead))?;
            }
        }
    }

    fn find_pack(
        &self,
        floor: usize,
        repeat: Option<usize>,
        end: usize,
    ) -> Result<Option<Pack>, ParseError> {
        let mut fork = self.pos;
        let mut pack = Pack::default();
        let mut result = Pack::default();
        let min = end.saturating_sub(BUFFER);
        while fork > floor {
            let record = self.read(fork)?;
            if record.is_marker() {
                break;
            }
            if Some(record.id) == repeat {
                result = pack;
                pack.size += 1;
                pack.skip += 1;
                fork -= 1;
                continue;
            }
            let start = fork - record.size;
            if start < floor || record.start < min {
                break;
            }
            pack.size += record.size;
            pack.start = record.start;
            pack.skip += usize::from(record.id >= self.named);
            fork -= 1;
            while fork > start {
                let child = self.read(fork)?;
                pack.skip += usize::from(child.is_marker() || child.id >= self.named);
                fork -= 1;
            }
        }
        if repeat.is_none() || fork == floor {
            result = pack;
        }
        Ok((result.size > 1).then_some(result))
    }

    fn copy_pack(&mut self, pack: Pack, end: usize) -> Result<usize, ParseError> {
        let mut index = pack.size - pack.skip;
        self.spend(index + 2)?;
        let mut data = vec![[0; WORDS]; index];
        let floor = self.pos - pack.size;
        let mut pending: Vec<(usize, usize, Record)> = Vec::new();
        loop {
            while let Some(&(stop, end_index, record)) = pending.last() {
                if stop != self.pos {
                    break;
                }
                pending.pop();
                self.spend(1)?;
                index -= 1;
                data[index] = record.packed(pack.start, end_index);
            }
            if self.pos == floor {
                debug_assert!(pending.is_empty() && index == 0);
                return self.object(pack.start, end, 1, Body::Buffer(data));
            }
            let record = self.read(self.pos)?;
            self.pos -= 1;
            if record.size == 0 {
                self.ahead = record.id;
            } else if !record.is_marker() && record.id < self.named {
                let stop = self.pos + 1 - record.size;
                self.push(&mut pending, (stop, index, record))?;
            }
        }
    }

    fn flat(&mut self, floor: usize, mut record: Record) -> Result<Option<usize>, ParseError> {
        let mut leaves = Vec::new();
        let mut stop_at = None;
        loop {
            if record.size <= 1 || record.is_marker() {
                if stop_at.is_some_and(|stop| record.start < stop) {
                    break;
                }
                if stop_at.is_none() {
                    stop_at = record.end.checked_sub(BUFFER);
                }
                // The pin emits even special records as raw words here.
                self.push(&mut leaves, record)?;
            }
            self.pos -= 1;
            if self.pos == floor {
                break;
            }
            record = self.read(self.pos)?;
        }
        let Some(left) = leaves.last() else {
            return Ok(None);
        };
        let start = left.start;
        let end = leaves[0].end;
        // Keep the pinned words for layout comparisons, but check the source
        // records before narrowing. A wide token can appear empty or too short,
        // and a lookahead marker can narrow to a real grammar term.
        let offsets = start..=start + usize::from(u16::MAX);
        self.spend(2 * leaves.len() + 2)?;
        let data = leaves
            .into_iter()
            .rev()
            .enumerate()
            .map(|(i, record)| {
                self.exact_flat_records &= !record.is_marker()
                    && offsets.contains(&record.start)
                    && offsets.contains(&record.end);
                record.packed(start, i + 1)
            })
            .collect();
        self.object(start, end, 1, Body::Buffer(data)).map(Some)
    }

    fn repeat_leaf(&mut self, frame: &mut Frame, start: usize) -> Result<(), ParseError> {
        self.spend(2 + 2 * (frame.children.len() - frame.group_start))?;
        let children = frame.children.drain(frame.group_start..).rev().collect();
        let object = self.tree(
            frame.record.id,
            start,
            frame.group_end,
            children,
            frame.group_ahead,
        )?;
        self.push(&mut frame.children, object)
    }

    fn finish_frame(&mut self, mut frame: Frame) -> Result<usize, ParseError> {
        let balance = frame.group_start > 0;
        if balance && frame.group_start < frame.children.len() {
            let start = frame.record.start;
            self.repeat_leaf(&mut frame, start)?;
        }
        self.spend(frame.children.len())?;
        frame.children.reverse();
        let Record { id, start, end, .. } = frame.record;
        if balance {
            self.balance(id, start, end, frame.children)
        } else {
            self.tree(id, start, end, frame.children, frame.ahead)
        }
    }

    fn tree_term(&self, object: usize) -> Option<usize> {
        match self.objects[object].body {
            Body::Tree { term, .. } => Some(term),
            Body::Buffer(_) => None,
        }
    }

    fn tree(
        &mut self,
        term: usize,
        start: usize,
        end: usize,
        children: Vec<usize>,
        ahead: usize,
    ) -> Result<usize, ParseError> {
        let mut weight = 1;
        if term >= self.named {
            for &child in &children {
                self.spend(1)?;
                if self.tree_term(child) != Some(term) {
                    weight = 1;
                    break;
                }
                weight += self.objects[child].weight;
            }
        }
        let ahead = if ahead.saturating_sub(end) > LOOKAHEAD_MARGIN {
            ahead
        } else {
            0
        };
        self.object(
            start,
            end,
            weight,
            Body::Tree {
                term,
                children,
                ahead,
            },
        )
    }

    fn object(
        &mut self,
        start: usize,
        end: usize,
        weight: usize,
        body: Body,
    ) -> Result<usize, ParseError> {
        let id = self.objects.len();
        self.work.push(
            self.end,
            &mut self.objects,
            Object {
                start,
                end,
                weight,
                body,
            },
        )?;
        Ok(id)
    }
}

impl Record {
    // Audited cutoff tape only. This stands for Lezer's -1 record, never
    // for a named node or packed words. The cold builder never reads it.
    pub(crate) const REUSE: usize = usize::MAX;
    pub(crate) const CONTEXT: usize = usize::MAX - 1;

    pub(crate) fn is_marker(self) -> bool {
        matches!(self.size, 0 | Self::CONTEXT)
    }

    fn packed(self, start: usize, limit: usize) -> Packed {
        // Match Uint16Array conversion, including flat leaves wider than 65535.
        [
            self.id as u16,
            self.start.wrapping_sub(start) as u16,
            self.end.wrapping_sub(start) as u16,
            (limit * WORDS) as u16,
        ]
    }
}
