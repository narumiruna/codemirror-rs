//! Fold commands over supplied line blocks. Positions count UTF-16 units.

use std::ops::Range;

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, EditorState, StateEffect, TransactionPlan},
};
use codemirror_view::view::utf16::ANNOUNCE;

use super::{
    code_folding, find_fold, fold_effect, fold_state, foldable, folded_ranges, unfold_effect,
};

pub use crate::fold::{FoldCommand, fold_keymap};

impl FoldCommand {
    /// Plan a keymap command. Supply the inclusive bounds of the displayed
    /// line block that contains the requested position. Geometry comes from
    /// the current view; this method does not measure or dispatch.
    pub fn plan_utf16(
        self,
        state: &EditorState,
        line_block_at: impl FnMut(usize) -> Option<Range<usize>>,
    ) -> Result<Option<TransactionPlan>, EditError> {
        match self {
            Self::FoldCode => fold_code(state, line_block_at),
            Self::UnfoldCode => unfold_code(state, line_block_at),
            Self::FoldAll => fold_all(state, line_block_at),
            Self::UnfoldAll => unfold_all(state),
        }
    }
}

/// Fold the first selected displayed line with a foldable range.
pub fn fold_code(
    state: &EditorState,
    mut line_block_at: impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Option<TransactionPlan>, EditError> {
    let range = selected_lines(state, &mut line_block_at)?
        .into_iter()
        .find_map(|line| foldable(state, line));
    finish(
        state,
        range.map_or_else(Vec::new, |range| explicit(state, range, true).into()),
    )
}

/// Unfold the earliest range touching each selected displayed line.
pub fn unfold_code(
    state: &EditorState,
    mut line_block_at: impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.context().field(fold_state())?.is_none() {
        return Ok(None);
    }
    let effects = selected_lines(state, &mut line_block_at)?
        .into_iter()
        .filter_map(|line| find_fold(state, line))
        .flat_map(|range| explicit(state, range, false))
        .collect();
    finish(state, effects)
}

/// Fold top-level ranges, skipping each fold's end block before continuing.
pub fn fold_all(
    state: &EditorState,
    mut line_block_at: impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Option<TransactionPlan>, EditError> {
    let mut effects = Vec::new();
    let mut pos = 0;
    while pos < state.text().len() {
        let line = line_block(state, &mut line_block_at, pos)?;
        let end = if let Some(range) = foldable(state, line.clone()) {
            let end = line_block(state, &mut line_block_at, range.end)?.end;
            effects.push(fold_effect().of(range));
            end
        } else {
            line.end
        };
        if end < pos {
            return Err(EditError::InvalidRange);
        }
        pos = end + 1;
    }
    finish(state, effects)
}

/// Unfold all stored ranges in layer order. No geometry is needed.
pub fn unfold_all(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    let mut effects = Vec::new();
    folded_ranges(state).between(0, state.text().len(), |fold| {
        effects.push(unfold_effect().of(fold.from..fold.to));
        true
    });
    finish(state, effects)
}

/// Unfold an existing range on each selected block or find a foldable
/// range on that block or an earlier block that extends into it.
pub fn toggle_fold(
    state: &EditorState,
    mut line_block_at: impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Option<TransactionPlan>, EditError> {
    let mut effects = Vec::new();
    for block in selected_lines(state, &mut line_block_at)? {
        if let Some(range) = find_fold(state, block.clone()) {
            effects.extend(explicit(state, range, false));
            continue;
        }
        let start = block.start;
        let mut line = block;
        loop {
            if let Some(range) = foldable(state, line.clone())
                && range.end > start
            {
                effects.extend(explicit(state, range, true));
                break;
            }
            let Some(previous) = line.start.checked_sub(1) else {
                break;
            };
            line = line_block(state, &mut line_block_at, previous)?;
        }
    }
    finish(state, effects)
}

fn line_block(
    state: &EditorState,
    at: &mut impl FnMut(usize) -> Option<Range<usize>>,
    pos: usize,
) -> Result<Range<usize>, EditError> {
    at(pos)
        .filter(|line| line.start <= pos && pos <= line.end && line.end <= state.text().len())
        .ok_or(EditError::InvalidRange)
}

fn selected_lines(
    state: &EditorState,
    at: &mut impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Vec<Range<usize>>, EditError> {
    let mut lines = Vec::<Range<usize>>::new();
    for range in state.selection().ranges() {
        let head = range.head();
        if !lines
            .iter()
            .any(|line| line.start <= head && head <= line.end)
        {
            lines.push(line_block(state, at, head)?);
        }
    }
    Ok(lines)
}

fn explicit(state: &EditorState, range: Range<usize>, folding: bool) -> [StateEffect; 2] {
    let from = state
        .text()
        .line_at(range.start)
        .expect("valid fold start")
        .number;
    let to = state
        .text()
        .line_at(range.end)
        .expect("valid fold end")
        .number;
    let phrase = |text: &str| state.phrase(&text.encode_utf16().collect::<Vec<_>>(), &[]);
    let mut announcement = phrase(if folding {
        "Folded lines"
    } else {
        "Unfolded lines"
    });
    announcement.extend(format!(" {from} ").encode_utf16());
    announcement.extend(phrase("to"));
    announcement.extend(format!(" {to}.").encode_utf16());
    let effect = if folding {
        fold_effect()
    } else {
        unfold_effect()
    };
    [effect.of(range), ANNOUNCE.of(announcement)]
}

fn finish(
    state: &EditorState,
    mut effects: Vec<StateEffect>,
) -> Result<Option<TransactionPlan>, EditError> {
    if effects.is_empty() {
        return Ok(None);
    }
    if state.context().field(fold_state())?.is_none() {
        effects.push(code_folding().append());
    }
    Ok(Some(TransactionPlan {
        effects,
        ..TransactionPlan::new(ChangeSet::of(state.text().len(), [])?)
    }))
}
