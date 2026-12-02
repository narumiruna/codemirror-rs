use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, SelectionRange, Text, find_cluster_break},
};

/// Walk the pinned View's clusters with one level-zero span per stored line.
pub(super) fn move_while(
    text: &Text,
    mut cursor: SelectionRange,
    direction: Assoc,
    mut take: impl FnMut(&[u16]) -> Result<bool, EditError>,
) -> Result<SelectionRange, EditError> {
    let forward = direction == Assoc::After;
    let doc_edge = if forward { text.len() } else { 0 };
    let toward = if forward { Assoc::Before } else { Assoc::After };
    while cursor.head() != doc_edge {
        let line = text
            .line_at(cursor.head())
            .ok_or(EditError::InvalidSelection)?;
        let units = line.text.to_units();
        let mut at = cursor.head() - line.range.start;
        let edge = if forward { units.len() } else { 0 };
        while at != edge {
            let next = find_cluster_break(&units, at, direction, true)
                .ok_or(EditError::InvalidSelection)?;
            if !take(&units[at.min(next)..at.max(next)])? {
                return Ok(cursor);
            }
            let (assoc, bidi) = if next == edge {
                (direction, None)
            } else {
                (toward, Some(0))
            };
            cursor = EditorSelection::cursor(line.range.start + next, Some(assoc), bidi, None);
            at = next;
        }
        // Traversal sees one LF at a stored break, regardless of the output separator.
        if cursor.head() == doc_edge || !take(&[u16::from(b'\n')])? {
            break;
        }
        let next = if forward {
            line.range.end + 1
        } else {
            line.range.start - 1
        };
        cursor = EditorSelection::cursor(next, Some(toward), None, None);
    }
    Ok(cursor)
}
