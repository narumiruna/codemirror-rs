use std::{borrow::Cow, ops::Range};

use crate::{
    Text,
    language::{
        lezer::{SyntaxTree, TreeFragment},
        line_projection::{NormalizedInput, NormalizedOffsets},
    },
};

/// The logical input and its mapping to the original UTF-8 byte offsets.
pub(in crate::language) struct Input<'a> {
    pub(in crate::language) text: Cow<'a, str>,
    offsets: NormalizedOffsets,
    source: &'a str,
}

impl<'a> Input<'a> {
    pub(in crate::language) fn new(source: &'a str, normalize_lone_cr: bool) -> Self {
        Self::from_normalized(
            source,
            NormalizedInput::with_lone_cr_breaks(source, normalize_lone_cr),
        )
    }

    pub(super) fn for_editor_lines(lines: &'a Text) -> Self {
        Self::from_normalized(lines.as_str(), NormalizedInput::for_text(lines, false))
    }

    fn from_normalized(source: &'a str, input: NormalizedInput<'a>) -> Self {
        Self {
            text: input.text,
            offsets: input.offsets,
            source,
        }
    }

    pub(in crate::language) fn byte(&self, at: usize) -> usize {
        self.offsets.original_byte(at)
    }

    pub(super) fn logical_range(&self, range: Range<usize>) -> Range<usize> {
        self.offsets.normalized_byte(range.start)..self.offsets.normalized_byte(range.end)
    }

    pub(in crate::language) fn fragment<'t>(
        &self,
        tree: &'t SyntaxTree,
        mut end: usize,
    ) -> TreeFragment<'t> {
        // An edit next to a CR can form or split a CRLF at the boundary.
        // Do not claim that CR as part of the unchanged logical prefix.
        if end > 0 && self.source.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        let end = self.offsets.normalized_byte(end);
        TreeFragment {
            tree,
            old_range: 0..end,
            new_range: 0..end,
        }
    }
}
