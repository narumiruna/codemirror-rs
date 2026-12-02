use codemirror_state::{
    Assoc, CharCategory, EditError,
    utf16::{EditorState, SelectionRange, TransactionPlan},
};

use super::{cluster_motion::move_while, move_selection};

/// Move each caret by one logical subword, or collapse a nonempty range to
/// its edge in `direction`. Skip leading space, then move over a camel-case
/// subword, word punctuation such as underscores, or other punctuation.
/// Use document order without visual bidi, host atomic ranges, or locale
/// dictionary segmentation. Return `None` if the selection and caret
/// association do not change.
pub fn cursor_subword_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, false, |range| {
        move_subword(state, range, direction)
    })
}

/// Extend each selection by one logical subword. Keep its anchor unless
/// an undirectional range must swap its endpoints to extend in `direction`.
/// Use the same boundaries as [`cursor_subword_logical`].
pub fn select_subword_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, true, |range| {
        move_subword(state, range, direction)
    })
}

#[derive(PartialEq, Eq)]
enum Category {
    Normal(CharCategory),
    WordPunctuation,
}

fn move_subword(
    state: &EditorState,
    range: SelectionRange,
    direction: Assoc,
) -> Result<SelectionRange, EditError> {
    use Category::{Normal, WordPunctuation};
    use CharCategory::{Space, Word};

    let forward = direction == Assoc::After;
    // The pin resolves word rules at `from`, even for a directed selection.
    // The acronym lookahead also counts traversed units from `from`, not `head`.
    let categorizer = state.char_categorizer(range.from());
    let mut ahead = range.from();
    let mut category = Normal(Space);
    let mut previous_lower = None;
    let mut done = false;
    move_while(state.text(), range, direction, |cluster| {
        if done {
            return Ok(false);
        }
        let current = match categorizer.category(cluster) {
            Word if cluster[0] < 128 && !cluster.iter().copied().all(is_ascii_alphanumeric) => {
                WordPunctuation
            }
            normal => Normal(normal),
        };
        if category == Normal(Space) {
            category = current;
        } else if current != category {
            return Ok(false);
        }
        if forward {
            ahead += cluster.len();
        }
        if category == Normal(Word) {
            let lower = is_lowercase_form(cluster);
            match (forward, previous_lower, lower) {
                (true, Some(true), false) | (false, Some(false), true) => return Ok(false),
                (true, Some(false), false) if ahead < state.text().len() => {
                    // Read one document unit, even if it splits a surrogate pair.
                    // If it is a stored break, the pin sees the output separator.
                    let next = state.slice_doc(ahead..ahead + 1)?;
                    if categorizer.category(&next) == Word && is_lowercase_form(&next) {
                        return Ok(false);
                    }
                }
                (false, Some(true), false) => done = true,
                _ => {}
            }
            previous_lower = Some(lower);
        }
        Ok(true)
    })
}

fn is_ascii_alphanumeric(unit: u16) -> bool {
    matches!(unit, 0x30..=0x39 | 0x41..=0x5a | 0x61..=0x7a)
}

fn is_lowercase_form(units: &[u16]) -> bool {
    char::decode_utf16(units.iter().copied()).all(|point| {
        point
            .ok()
            .is_none_or(|ch| ch.to_lowercase().eq(std::iter::once(ch)))
    })
}
