use std::collections::HashSet;

use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, Line, SelectionRange, Text},
};

use super::{BidiSpan, Direction, move_visually_utf16};

type AcceptCluster<'a> = &'a mut dyn FnMut(&[u16]) -> bool;

/// Move by one visual cluster, or by a group when `accept` is set.
/// Pass each candidate's exact UTF-16 units to `accept`. Always take the
/// first step. After that, stop before the first rejection.
/// A stored line break is one `[0x000A]` step, including between empty lines.
/// Return `start` unchanged if there is no step at the document edge.
///
/// `line_order` receives each visited stored line and its contiguous units.
/// Return the line's base direction and the order from
/// [`bidi_spans_utf16`](super::bidi_spans_utf16) for that line and direction.
/// `forward` follows the starting line's base direction for the whole walk,
/// even when a later line supplies an order in a different direction.
/// Atomic ranges are the caller's responsibility.
///
/// Return [`EditError::InvalidSelection`] for a head outside the text.
/// Propagate errors from `line_order` before calling `accept` for that step.
///
/// The pinned walk can cycle, for example when an isolate splits a surrogate
/// pair in an RTL line. In a group, return [`EditError::InvalidRange`] on the
/// first accepted step that revisits a head with the same association and
/// bidi level on that line. Do not wait for a stateful predicate to reject a
/// later step. Single-step calls still return the pinned step.
pub fn move_by_char_utf16(
    text: &Text,
    start: SelectionRange,
    forward: bool,
    mut line_order: impl FnMut(&Line, &[u16]) -> Result<(Direction, Vec<BidiSpan>), EditError>,
    mut accept: Option<AcceptCluster<'_>>,
) -> Result<SelectionRange, EditError> {
    let mut line = text
        .line_at(start.head())
        .ok_or(EditError::InvalidSelection)?;
    let mut units = line.text.to_units();
    let (direction, mut spans) = line_order(&line, &units)?;
    let mut cursor = start;
    let mut first = true;
    let mut seen = HashSet::new();
    loop {
        if accept.is_some()
            && !seen.insert((
                cursor.head(),
                cursor.assoc().map(|side| side == Assoc::After),
                cursor.bidi_level(),
            ))
        {
            return Err(EditError::InvalidRange);
        }

        let (next, crossed) = if let Some(step) =
            move_visually_utf16(&units, line.range.start, &spans, direction, cursor, forward)
        {
            (step.selection, step.moved_over)
        } else {
            let adjacent = if forward {
                line.number + 1
            } else {
                line.number - 1
            };
            let Some(other) = text.line(adjacent) else {
                return Ok(cursor);
            };
            line = other;
            units = line.text.to_units();
            (_, spans) = line_order(&line, &units)?;
            seen.clear();
            let (head, assoc) = if forward {
                (line.range.start, Assoc::Before)
            } else {
                (line.range.end, Assoc::After)
            };
            (
                EditorSelection::cursor(head, Some(assoc), None, None),
                &[u16::from(b'\n')][..],
            )
        };
        let Some(accept) = &mut accept else {
            return Ok(next);
        };
        if !accept(crossed) && !first {
            return Ok(cursor);
        }
        cursor = next;
        first = false;
    }
}
