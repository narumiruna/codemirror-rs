//! Commands that can use the stored Number selection without addressing
//! every endpoint in the document. Never truncate an endpoint for a lookup.
use super::{CommentTokens, delete::trailing_whitespace};
use crate::bindings::CommandId;
use codemirror_state::{
    Assoc, EditError, Transaction,
    utf16::{
        READ_ONLY,
        numeric::{self, EditorSelection as Sel, EditorState, SelectionRange, TransactionPlan},
    },
};
use codemirror_view::view::bidi::Direction;

mod brackets;
mod comment;
mod motion;
pub use motion::{Horizontal, add_cursor, boundary, horizontal, page, vertical};

/// Syntax movement with no registered parse tree. The pin resolves both
/// directions to the empty root at zero, even in a nonempty document.
pub fn empty_tree_motion(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    syntax_motion(state, direction, extend, |_| Ok(0.))
}

/// Resolve syntax at the effective Number head; extension retains the actual anchor.
pub fn syntax_motion(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
    mut target: impl FnMut(f64) -> Result<f64, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let before = state.snapshot().selection();
    let forward = direction == Assoc::After;
    let ranges = before
        .ranges()
        .iter()
        .map(|r| {
            let r = r.ok_or(EditError::InvalidSelection)?;
            let flip = extend && r.undirectional() && (r.head() >= r.anchor()) != forward;
            let end = target(if flip { r.anchor() } else { r.head() })?;
            let anchor = if !extend {
                end
            } else if flip {
                r.head()
            } else {
                r.anchor()
            };
            Ok(SelectionRange::range(
                anchor,
                end,
                None,
                None,
                if forward { -1. } else { 1. },
            ))
        })
        .collect::<Result<_, EditError>>()?;
    let selection = Sel::create(ranges, before.main_index())?;
    if selection.equals(before, !extend)? {
        return Ok(None);
    }
    selection_plan(state, selection, true).map(Some)
}

fn identity(length: f64) -> Result<TransactionPlan, EditError> {
    Ok(TransactionPlan::new(numeric::ChangeSet::replace(
        length,
        0.,
        0.,
        Default::default(),
    )?))
}
pub fn selection_plan(
    state: &EditorState,
    selection: Sel,
    reveal: bool,
) -> Result<TransactionPlan, EditError> {
    let mut p = identity(state.snapshot().text().length())?;
    p.selection = Some(selection);
    p.scroll_into_view = reveal;
    p.annotations
        .push(Transaction::user_event_annotation().of("select".into()));
    Ok(p)
}
fn logical_motion(
    state: &EditorState,
    forward: bool,
    extend: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    let doc = state.snapshot().text();
    let before = state.snapshot().selection();
    let mut ranges = Vec::with_capacity(before.ranges().len());
    for r in before.ranges() {
        let r = r.ok_or(EditError::InvalidSelection)?;
        if !extend && !r.is_empty() {
            ranges.push(SelectionRange::cursor(
                if forward { r.to } else { r.from },
                0.,
                None,
                None,
            ));
            continue;
        }
        let (anchor, head) = if extend && r.undirectional() && (r.head() >= r.anchor()) != forward {
            (r.head(), r.anchor())
        } else {
            (r.anchor(), r.head())
        };
        let line = doc.line_at(head).map_err(numeric::Error::from)?;
        let end = if forward && head == line.to {
            (head + 1.).min(doc.length())
        } else if !forward && head == line.from {
            (head - 1.).max(0.)
        } else {
            line.from
                + numeric::find_cluster_break(
                    &line.text,
                    head - line.from,
                    if forward { Assoc::After } else { Assoc::Before },
                    true,
                )
                .ok_or(EditError::InvalidSelection)?
        };
        ranges.push(SelectionRange::range(
            if extend { anchor } else { end },
            end,
            None,
            None,
            if forward { -1. } else { 1. },
        ));
    }
    let selection = Sel::create(ranges, before.main_index())?;
    if selection.equals(before, !extend)? {
        return Ok(None);
    }
    selection_plan(state, selection, true).map(Some)
}

fn collapse(selection: &Sel, forward: bool) -> Result<Sel, EditError> {
    let ranges = selection
        .ranges()
        .iter()
        .map(|r| {
            let r = r.ok_or(EditError::InvalidSelection)?;
            if r.is_empty() {
                return Err(EditError::InvalidSelection);
            }
            Ok(SelectionRange::cursor(
                if forward { r.to } else { r.from },
                0.,
                None,
                None,
            ))
        })
        .collect::<Result<_, _>>()?;
    Sel::create(ranges, selection.main_index())
}

/// Plan an operation on an unprojectable source. Character, group, subword,
/// and row motion collapse nonempty ranges before consulting layout. A
/// command that needs unavailable geometry returns an error, not a fake hit.
pub fn plan(
    id: CommandId,
    state: &EditorState,
    direction: Option<Direction>,
) -> Result<Option<TransactionPlan>, EditError> {
    use CommandId::*;
    let snapshot = state.snapshot();
    let end = snapshot.text().length();
    let before = snapshot.selection();
    let main = || before.main().ok_or(EditError::InvalidSelection);
    let selection = match id {
        CursorCharForwardLogical
        | CursorCharBackwardLogical
        | SelectCharForwardLogical
        | SelectCharBackwardLogical => {
            return logical_motion(
                state,
                matches!(id, CursorCharForwardLogical | SelectCharForwardLogical),
                matches!(id, SelectCharForwardLogical | SelectCharBackwardLogical),
            );
        }
        SelectAll => Sel::single(0., end),
        CursorDocStart => Sel::single(0., 0.),
        CursorDocEnd => Sel::single(end, end),
        SelectDocStart => Sel::single(main()?.anchor(), 0.),
        SelectDocEnd => Sel::single(main()?.anchor(), end),
        SimplifySelection if before.ranges().len() > 1 => before.as_single(),
        SimplifySelection if !main()?.is_empty() => Sel::single(main()?.head(), main()?.head()),
        SimplifySelection => return Ok(None),
        // These commands check readOnly before looking up a line or a caret.
        DeleteCharBackward
        | DeleteCharBackwardStrict
        | DeleteCharForward
        | DeleteGroupBackward
        | DeleteGroupForward
        | DeleteGroupForwardWin
        | DeleteLine
        | DeleteLineBoundaryBackward
        | DeleteLineBoundaryForward
        | DeleteToLineStart
        | DeleteToLineEnd
        | LineComment
        | LineUncomment
        | ToggleLineComment
        | ToggleBlockCommentByLine
        | MoveLineUp
        | MoveLineDown
        | CopyLineUp
        | CopyLineDown
        | SplitLine
        | IndentLess
        | IndentMore
        | IndentSelection
        | InsertBlankLine
        | InsertNewlineAndIndent
            if *state.facet(&READ_ONLY)? =>
        {
            return Ok(None);
        }
        InsertTab
            if before
                .ranges()
                .iter()
                .any(|r| r.is_some_and(|r| !r.is_empty()))
                && *state.facet(&READ_ONLY)? =>
        {
            return Ok(None);
        }
        CursorMatchingBracket | SelectMatchingBracket => {
            return brackets::matching(state, id == SelectMatchingBracket);
        }
        DeleteTrailingWhitespace => {
            if *state.facet(&READ_ONLY)? {
                return Ok(None);
            }
            return Ok(trailing_whitespace(&snapshot.text().to_checked()?)?
                .as_ref()
                .map(Into::into));
        }
        TransposeChars
            if *state.facet(&READ_ONLY)?
                || before.ranges().iter().all(|r| {
                    r.is_some_and(|r| !r.is_empty() || r.head() == 0. || r.head() == end)
                }) =>
        {
            return Ok(None);
        }
        BlockComment | BlockUncomment | ToggleBlockComment | ToggleComment => {
            let tokens = |pos| -> Result<_, EditError> {
                Ok(state
                    .context()
                    .language_data_objects(pos, 1.)?
                    .into_iter()
                    .find_map(|r| r.get_shared::<CommentTokens>("commentTokens")))
            };
            if id == ToggleComment {
                let line = snapshot
                    .text()
                    .line_at(main()?.from)
                    .map_err(numeric::Error::from)?;
                let config = tokens(line.from)?;
                if config
                    .is_none_or(|c| c.line.as_ref().is_none_or(Vec::is_empty) && c.block.is_none())
                {
                    return Ok(None);
                }
            }
            if *state.facet(&READ_ONLY)? {
                return Ok(None);
            }
            if id != ToggleComment {
                return comment::block(state, id);
            }
            return Err(EditError::InvalidSelection);
        }
        _ => {
            let forward = match id {
                CursorCharRight | CursorGroupRight | CursorCharLeft | CursorGroupLeft => {
                    let Some(dir) = direction else {
                        return Ok(None);
                    };
                    (dir == Direction::Ltr) == matches!(id, CursorCharRight | CursorGroupRight)
                }
                CursorCharForward
                | CursorGroupForward
                | CursorGroupForwardWin
                | CursorSubwordForward
                | CursorLineDown => true,
                CursorCharBackward | CursorGroupBackward | CursorSubwordBackward | CursorLineUp => {
                    false
                }
                _ => return Err(EditError::InvalidSelection),
            };
            collapse(before, forward)?
        }
    };
    selection_plan(state, selection, id != SelectAll).map(Some)
}
