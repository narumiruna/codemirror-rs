//! Headless composition planning from `@codemirror/view` 6.44.0.
//! See `docs/licenses/codemirror-view.txt`.

use std::ops::Range;

use codemirror_state::{
    Assoc, EditError, Transaction,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, RangeEdit, SelectionRange, Text,
        TransactionPlan,
    },
};

use super::{
    CompositionPhase,
    input::{at_atomic_edge, validate_replacement},
};

/// Plan the deletion that can precede the first composition edit. Call once
/// on the start notification (or first update if the host did not get a start).
/// Do not call if the platform already prepares the selection.
///
/// Supply the measured block start at each endpoint of the main selection,
/// in UTF-16 units. Use whole blocks, not wrapped rows. If the endpoints are
/// in different blocks, delete all nonempty selections with one `input`
/// transaction. The old selection maps through the deletions without a reveal.
/// A read-only state, main caret, or missing or shared block produces no plan.
/// Dispatch `plan.as_spec()` against this state before planning further edits.
/// The host owns session tracking; this function does not run input handlers.
pub fn plan_composition_start(
    state: &EditorState,
    mut block_start_at: impl FnMut(usize) -> Option<usize>,
) -> Result<Option<TransactionPlan>, EditError> {
    let selection = state.selection();
    let main = selection.main();
    if state.context().read_only()? || main.is_empty() {
        return Ok(None);
    }
    let [Some(first), Some(last)] = [block_start_at(main.from()), block_start_at(main.to())] else {
        return Ok(None);
    };
    if first == last {
        return Ok(None);
    }
    let changes = ChangeSet::of(
        state.text().len(),
        selection
            .ranges()
            .iter()
            .filter(|range| !range.is_empty())
            .map(|range| Change::new(range.from()..range.to(), Text::default())),
    )?;
    Ok(Some(label(TransactionPlan::new(changes), "input", false)))
}

/// An edit from the host's input method editor (IME). All positions count UTF-16 units.
#[derive(Clone, Debug)]
pub struct CompositionInput<'a> {
    /// The replacement range in the old document.
    pub range: Range<usize>,
    /// The exact replacement, including stored breaks and lone surrogates.
    pub text: &'a Text,
    /// The main selection after the primary edit alone, if known.
    pub selection: Option<SelectionRange>,
    /// The active composition node's range in the old document. If it or the
    /// post-edit selection is absent, use the logical line at the main head.
    pub node: Option<Range<usize>>,
    /// The first or a later edit in this host-tracked session.
    pub phase: CompositionPhase,
}

/// Plan the default edit without running ordinary input handlers or State hooks.
/// At a skipped atomic edge, use one caret after the replacement. Otherwise,
/// when the replacement ends within ten units of the main range's end, repeat
/// it at eligible secondary ranges. Match the old text using the state's output
/// separator. Skip candidates outside the document or touching the composition
/// node. Each replacement preserves the inserted text's stored lines and units.
///
/// A supplied selection shifts by each matching secondary range's offset and
/// clips at zero. If replication is not attempted, a supplied selection
/// replaces only the main range, leaving other ranges at their old offsets
/// before normalization. Without a supplied selection, map the old ranges
/// through the edit.
///
/// The plan requests a reveal and carries `input.type.compose.start` for the
/// first edit or `input.type.compose` for a later one. Dispatch `plan.as_spec()`
/// against the same state to run the hooks. Read-only states produce no plan.
/// Invalid supplied replacement, node, or selection coordinates return an error.
pub fn plan_composition_input(
    state: &EditorState,
    input: CompositionInput<'_>,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.context().read_only()? {
        return Ok(None);
    }
    validate_replacement(state, &input.range, input.text, input.selection)?;
    if input
        .node
        .as_ref()
        .is_some_and(|r| r.start > r.end || r.end > state.text().len())
    {
        return Err(EditError::InvalidRange);
    }
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(input.range.clone(), input.text.clone())],
    )?;
    let selection = state.selection();
    let plan = if at_atomic_edge(state, &input.range)? {
        let end = input.range.start + input.text.len();
        TransactionPlan {
            selection: Some(EditorSelection::single(end, end)),
            ..TransactionPlan::new(changes)
        }
    } else if selection.ranges().len() > 1 && input.range.end.abs_diff(selection.main().to()) <= 10
    {
        repeat_composition(state, &input, changes)?
    } else {
        TransactionPlan {
            selection: input
                .selection
                .map(|next| selection.replace_range(next, None))
                .transpose()?,
            ..TransactionPlan::new(changes)
        }
    };
    let event = match input.phase {
        CompositionPhase::Start => "input.type.compose.start",
        CompositionPhase::Continue => "input.type.compose",
    };
    Ok(Some(label(plan, event, true)))
}

fn repeat_composition(
    state: &EditorState,
    input: &CompositionInput<'_>,
    primary: ChangeSet,
) -> Result<TransactionPlan, EditError> {
    let main = state.selection().main();
    let doc = state.text();
    let node = match (&input.selection, &input.node) {
        (Some(_), Some(node)) => node.clone(),
        _ => {
            doc.line_at(main.head())
                .ok_or(EditError::InvalidSelection)?
                .range
        }
    };
    // The pin uses the rendered width, not the original range's size. A
    // multi-unit separator can match literal content at a secondary caret.
    let replaced = state.slice_doc(input.range.clone())?;
    let unchanged = ChangeSet::of(doc.len(), [])?;
    let edit = state.change_by_range(|range| {
        let (changes, selection) = if range.from() == main.from() && range.to() == main.to() {
            (primary.clone(), input.selection)
        } else {
            let shift = |pos: usize| {
                if range.to() < main.to() {
                    pos.checked_sub(main.to() - range.to())
                } else {
                    pos.checked_add(range.to() - main.to())
                }
            };
            let target = shift(input.range.end)
                .filter(|&to| to <= doc.len())
                .and_then(|to| to.checked_sub(replaced.len()).map(|from| from..to));
            if let Some(target) = target
                && (target.end < node.start || target.start > node.end)
                && state.slice_doc(target.clone())? == replaced
            {
                let changes = ChangeSet::of(doc.len(), [Change::new(target, input.text.clone())])?;
                let selection = input
                    .selection
                    .map(|next| {
                        let offset = |pos| {
                            shift(pos)
                                .or_else(|| (range.to() < main.to()).then_some(0))
                                .ok_or(EditError::LengthOverflow)
                        };
                        Ok::<_, EditError>(SelectionRange::new(
                            offset(next.anchor())?,
                            offset(next.head())?,
                        ))
                    })
                    .transpose()?;
                (changes, selection)
            } else {
                (unchanged.clone(), Some(range))
            }
        };
        let selection = match selection {
            Some(next) => next,
            None => range.map(changes.desc(), Assoc::Before)?,
        };
        Ok(RangeEdit {
            changes,
            selection,
            effects: Vec::new(),
        })
    })?;
    Ok(edit.into_plan())
}

fn label(mut plan: TransactionPlan, event: &str, scroll: bool) -> TransactionPlan {
    plan.annotations
        .push(Transaction::user_event_annotation().of(event.to_owned()));
    plan.scroll_into_view = scroll;
    plan
}
