use super::{EditorState, Sel, SelectionRange, TransactionPlan, selection_plan};
use codemirror_language::utf16::match_number_brackets;
use codemirror_state::{Assoc, EditError};

pub(super) fn matching(
    state: &EditorState,
    extend: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    let before = state.snapshot().selection();
    let mut found = false;
    let mut ranges = Vec::new();
    for r in before.ranges() {
        let range = r.ok_or(EditError::InvalidSelection)?;
        let h = range.head();
        let mut next = range;
        for (pos, dir) in [
            (Some(h), Assoc::Before),
            (Some(h), Assoc::After),
            ((h > 0.).then_some(h - 1.), Assoc::After),
            (
                (h < state.snapshot().text().length()).then_some(h + 1.),
                Assoc::Before,
            ),
        ] {
            if let Some(pos) = pos
                && let Some(pair) = match_number_brackets(state, pos, dir)?
            {
                if let Some(end) = pair.end {
                    let target = if pair.start.start == h {
                        end.end
                    } else {
                        end.start
                    };
                    found = true;
                    next = if extend {
                        SelectionRange::new(range.anchor(), target)
                    } else {
                        SelectionRange::cursor(target, 0., None, None)
                    };
                }
                break;
            }
        }
        ranges.push(next);
    }
    if !found {
        return Ok(None);
    }
    selection_plan(state, Sel::create(ranges, before.main_index())?, true).map(Some)
}
