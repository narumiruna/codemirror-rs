//! Project only at the editor boundary. Fragment reads and LR states always
//! refer to the original unit arena, never to its published byte ranges.
use super::parser::PARSER;
use crate::{
    ChangeDesc, Text,
    language::{
        lezer::UnitIndex,
        line_projection::{NormalizedInput, NormalizedOffsets},
    },
};
use codemirror_syntax::session::{GoBodyFragments, RecoveringSession};
use std::ops::Range;

pub(crate) struct ByteInput {
    index: UnitIndex,
    offsets: NormalizedOffsets,
    length: usize,
    lone_cr_breaks: bool,
    strict: bool,
}

impl ByteInput {
    pub(crate) fn new(
        text: &Text,
        lone_cr_breaks: bool,
        strict: bool,
        previous: Option<(&Self, &GoBodyFragments, &ChangeDesc)>,
    ) -> Option<(Self, RecoveringSession)> {
        // An anonymous declaration repeat can be reused even without a block.
        // Only the input length determines whether the pin opens its cursor.
        let threshold = PARSER.raw().buffer_length().saturating_mul(4);
        if text.len() <= threshold {
            return None;
        }
        let input = NormalizedInput::for_text(text, lone_cr_breaks);
        let (index, units) = UnitIndex::new(&input.text);
        if units.len() <= threshold {
            return None;
        }
        let next = Self {
            index,
            offsets: input.offsets,
            length: units.len(),
            lone_cr_breaks,
            strict,
        };
        let mut session = RecoveringSession::new_go_units(PARSER.raw(), units, strict);
        let gaps = previous.into_iter().flat_map(|(old, _, desc)| {
            desc.gaps()
                .map(|(a, b)| (old.unit_range(a), next.unit_range(b)))
        });
        session.track_go_bodies(previous.map(|(_, f, _)| f), gaps);
        Some((next, session))
    }
    pub(crate) fn byte(&self, at: usize) -> usize {
        self.offsets.original_byte(self.index.byte_at(at))
    }
    pub(crate) fn unit(&self, byte: usize) -> usize {
        self.index
            .unit_at_boundary(self.offsets.normalized_byte(byte))
    }
    fn unit_range(&self, r: Range<usize>) -> Range<usize> {
        self.unit(r.start)..self.unit(r.end)
    }
    pub(crate) fn cutoff_after(&self, start: usize, n: usize) -> usize {
        let at = self.unit(start).saturating_add(n).min(self.length);
        let byte = self.byte(at);
        if self.unit(byte) < at {
            self.byte(at + 1)
        } else {
            byte
        }
    }
    pub(crate) fn rebind(
        &mut self,
        job: &mut RecoveringSession,
        text: &Text,
        changes: &ChangeDesc,
    ) -> bool {
        let fragments = job.go_body_fragments();
        if job.position().is_some() {
            // The live parser checks its observed units and compares the prefix.
            let input = NormalizedInput::for_text(text, self.lone_cr_breaks);
            let (index, units) = UnitIndex::new(&input.text);
            let next = Self {
                index,
                offsets: input.offsets,
                length: units.len(),
                ..*self
            };
            let Some((first, _)) = changes.changed_ranges().next() else {
                return false;
            };
            let boundary = self.unit(first.start).min(next.unit(first.start));
            if job.rebind_unread_unit_tail(units, boundary) {
                *self = next;
                return true;
            }
        } else if !fragments.is_empty()
            && let Some((next, session)) = Self::new(
                text,
                self.lone_cr_breaks,
                self.strict,
                Some((self, &fragments, changes)),
            )
        {
            *self = next;
            *job = session;
            return true;
        }
        false
    }
}

pub(super) struct ByteCache {
    input: ByteInput,
    fragments: GoBodyFragments,
}
impl std::fmt::Debug for ByteCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Go byte body fragments")
    }
}

pub(super) fn attached(
    text: &Text,
    lone_cr_breaks: bool,
    strict: bool,
    previous: Option<(&ByteCache, &ChangeDesc)>,
) -> Option<Result<(super::parser::Parsed, ByteCache), codemirror_syntax::ParseError>> {
    let (input, mut job) = ByteInput::new(
        text,
        lone_cr_breaks,
        strict,
        previous.map(|(c, d)| (&c.input, &c.fragments, d)),
    )?;
    Some(
        job.advance(input.length, usize::MAX)
            .map_err(|err| err.map_offset(|p| input.byte(p)))
            .map(|advance| {
                let (mut raw, complete) = advance.output.expect("Go EOF output");
                debug_assert!(complete);
                raw.project_go_body_bytes(|p| input.byte(p));
                let syntax = super::super::lezer::SyntaxTree::from_raw(raw);
                let nodes = super::parser::published_nodes(&syntax);
                let recovered = nodes.iter().any(|n| n.term == 0);
                let cache = ByteCache {
                    input,
                    fragments: job.go_body_fragments(),
                };
                (
                    super::parser::Parsed {
                        nodes,
                        recovered,
                        verified: true,
                        cache: None,
                    },
                    cache,
                )
            }),
    )
}
