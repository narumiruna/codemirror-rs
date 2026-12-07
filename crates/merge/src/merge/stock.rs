//! Package-facing UTF-16 operations. Commands dispatch and return a boolean.
//! The planning APIs in the parent module do not dispatch.
use std::sync::Arc;

use super::{Side, Utf16OriginalDocUpdate, utf16_unified};
use crate::{
    ConfigurationError, EditError,
    utf16::{ChangeSet, EditorState, StateEffect, Text, TransactionPlan},
};

mod deletion;
pub mod numeric;
pub use deletion::{DeletionCallback, DeletionHost, DeletionSurface};
mod pair;
mod pane;
pub use super::diff::raw::{Change, DiffOptions, diff, presentable_diff};
mod chunk;
pub use super::{
    uncollapse_unchanged_utf16 as uncollapse_unchanged,
    update_original_doc_utf16 as update_original_doc,
};
pub use chunk::{Chunk, ChunkArray};
pub(super) use chunk::{descriptors, publish};
pub use pair::{
    Editor, MeasurementError, MergeView, PaneConfig, Presentation, Reconfigure, Siblings,
    merge_view_siblings,
};

/// A new query result retains its snapshot's chunk array, including an empty array.
#[derive(Clone, Debug)]
pub struct Chunks {
    pub chunks: ChunkArray,
    pub side: Side,
}

pub fn get_chunks(state: &EditorState) -> Result<Option<Chunks>, ConfigurationError> {
    if let Some(pane) = state.field(&pane::FIELD)? {
        return Ok(Some(pane.field.clone()));
    }
    Ok(utf16_unified::fields(state)?.map(|merge| Chunks {
        chunks: merge.public_chunks.clone(),
        side: Side::B,
    }))
}

/// Install the unified comparison. Passing a shared original preserves its identity.
pub fn unified_merge_view(
    original: impl Into<Arc<Text>>,
    config: super::Utf16UnifiedMergeConfig,
) -> crate::utf16::Extension {
    unified_merge_view_with_policy(original, config, config.diff.into())
}

/// Stock string form. Split LF and CRLF without normalizing lone CR or surrogate units.
pub fn unified_merge_view_from_units(
    original: &[u16],
    config: super::Utf16UnifiedMergeConfig,
) -> Result<crate::utf16::Extension, EditError> {
    Ok(unified_merge_view(
        utf16_unified::original_text(original)?,
        config,
    ))
}

/// Install stock original/chunk publication with an explicit diff configuration.
pub fn unified_merge_view_with_policy(
    original: impl Into<Arc<Text>>,
    config: super::Utf16UnifiedMergeConfig,
    policy: super::Utf16DiffPolicy,
) -> crate::utf16::Extension {
    utf16_unified::install(original.into(), config, policy, true)
}

pub fn get_original_doc(state: &EditorState) -> Result<Arc<Text>, ConfigurationError> {
    utf16_unified::fields(state)?
        .map(|m| m.original.clone())
        .ok_or(ConfigurationError::MissingField)
}

/// Unlike the revision-bound planner, the pin stores the resulting text in the effect.
pub fn original_doc_change_effect(
    state: &EditorState,
    changes: ChangeSet,
) -> Result<StateEffect, EditError> {
    let original = get_original_doc(state)?;
    let doc = if changes.is_empty() && changes.length() == original.len() {
        original
    } else {
        Arc::new(changes.apply(&original)?)
    };
    Ok(update_original_doc().of(Utf16OriginalDocUpdate::from_shared(doc, changes)))
}

fn run(view: &Editor, plan: Option<TransactionPlan>) -> Result<bool, EditError> {
    if let Some(plan) = plan {
        view.dispatch(&[plan.as_spec()])?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn chunk_action(view: &Editor, position: Option<usize>, accept: bool) -> Result<bool, EditError> {
    let state = view.state();
    // The pin requires ChunkField first, and originalDoc only on a hit.
    let field = get_chunks(&state)?.ok_or(ConfigurationError::MissingField)?;
    let at = position.unwrap_or_else(|| state.selection().main().head());
    let Some(c) = i64::try_from(at).ok().and_then(|at| {
        field
            .chunks
            .iter()
            .find(|c| (c.from_b..=c.end_b()).contains(&at))
    }) else {
        return Ok(false);
    };
    let original = get_original_doc(&state)?;
    let draft = state.text();
    let (source, source_end, source_to, dest_from, dest_to, dest_len) = if accept {
        (
            c.from_b,
            c.end_b(),
            c.to_b,
            c.from_a,
            c.to_a,
            original.len(),
        )
    } else {
        (c.from_a, c.end_a(), c.to_a, c.from_b, c.to_b, draft.len())
    };
    // Text.sliceString clips; ChangeSet.of checks its destination. In
    // particular, do not clip dest_from into a successful insertion at EOF.
    let source_len = if accept { draft.len() } else { original.len() } as i64;
    let range = source.clamp(0, source_len) as usize..source_end.clamp(0, source_len) as usize;
    let mut units = if accept {
        state.slice_doc(range)?
    } else {
        original.slice_units(range, &[10])?
    };
    if source != source_to && dest_to <= dest_len as i64 {
        units.extend_from_slice(state.line_break());
    }
    let dest = usize::try_from(dest_from).map_err(|_| EditError::InvalidRange)?
        ..usize::try_from(dest_to.min(dest_len as i64)).map_err(|_| EditError::InvalidRange)?;
    let insert = if accept {
        Text::from_units(&units)?
    } else {
        state.to_text(&units)?
    };
    let changes = ChangeSet::of(dest_len, [crate::utf16::Change::new(dest, insert)])?;
    run(
        view,
        Some(utf16_unified::action_plan(
            &state,
            if accept { Side::A } else { Side::B },
            changes,
            original_doc_change_effect,
        )?),
    )
}

pub fn accept_chunk(view: &Editor, position: Option<usize>) -> Result<bool, EditError> {
    chunk_action(view, position, true)
}
pub fn reject_chunk(view: &Editor, position: Option<usize>) -> Result<bool, EditError> {
    chunk_action(view, position, false)
}

fn navigate(view: &Editor, forward: bool) -> Result<bool, EditError> {
    let state = view.state();
    let Some(field) = get_chunks(&state)? else {
        return Ok(false);
    };
    run(
        view,
        super::utf16_navigation::move_by_range(&state, field.chunks.len(), forward, |i| {
            let c = &field.chunks[i];
            if field.side == Side::A {
                c.from_a..c.to_a
            } else {
                c.from_b..c.to_b
            }
        })?,
    )
}
pub fn go_to_next_chunk(view: &Editor) -> Result<bool, EditError> {
    navigate(view, true)
}
pub fn go_to_previous_chunk(view: &Editor) -> Result<bool, EditError> {
    navigate(view, false)
}
