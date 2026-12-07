use std::sync::LazyLock;

use crate::{
    EditError,
    language::{highlighting_for, lezer::parse_unit_highlights},
    utf16::{EditorState, Extension, Facet, theme_one_dark::highlight_configuration},
};

use super::{
    DeletionWidget, DeletionWidgetConfig, DeletionWidgetLine, Side, SyntaxPaint,
    Utf16MergeDeletedGap, Utf16UnifiedMergeDeletionState, Utf16UnifiedWidget,
    unified_merge_state_utf16,
};

/// Paint the first mounted body rather than resolving its offsets against the
/// latest chunks. A host can keep these runs with its custom controls.
pub fn mounted_deletion_lines_utf16(
    body: &Utf16UnifiedWidget,
) -> Result<Vec<DeletionWidgetLine>, EditError> {
    let state = &body.creation_state;
    let (layers, appearance) = highlight_configuration(state);
    let mut syntax = SyntaxPaint::default();
    if body.syntax_highlight
        && !layers.is_empty()
        && let (Some(first), Some(last)) = (body.lines.first(), body.lines.last())
    {
        let source = body
            .original
            .slice_units(first.range.start..last.range.end, &[10])?;
        if let Some(parsed) = parse_unit_highlights(state, &source)? {
            syntax = SyntaxPaint::resolve(
                parsed.highlights(0..source.len()).expect("whole slice"),
                |tags| highlighting_for(&layers, tags, None, appearance),
            );
        }
    }
    Ok(syntax.lines(
        body.lines
            .iter()
            .map(|line| (line.range.clone(), line.changed.clone())),
    ))
}

static CONFIG: LazyLock<Facet<DeletionWidgetConfig, DeletionWidgetConfig>> =
    LazyLock::new(|| Facet::new(DeletionWidgetConfig::first));

impl DeletionWidgetConfig {
    /// Install deletion paint options in a lossless editor. The first installation wins.
    pub fn extension_utf16(self) -> Extension {
        CONFIG.of(self)
    }
}

/// Lossless counterpart of [`super::unified_merge_deletion_widget`]. All ranges use
/// original UTF-16 units. The gap retains the existing widget's translated units.
/// A direct parse of the slice uses the active parser even with a cold viewport.
pub fn unified_merge_deletion_widget_utf16(
    state: &EditorState,
    index: usize,
    deletions: &mut Utf16UnifiedMergeDeletionState,
) -> Result<Option<DeletionWidget<Utf16MergeDeletedGap>>, EditError> {
    let config = state.facet(&CONFIG)?;
    let Some(block) = deletions.plan(
        state,
        index,
        config.highlight_changes,
        config.allow_inline_diffs,
    )?
    else {
        return Ok(None);
    };
    let merge = unified_merge_state_utf16(state)?.expect("block requires a merge");
    let chunk = &merge.chunks()[index];
    let range = chunk.range(Side::A);
    let end = chunk.end(Side::A);
    let original = merge.original();
    let (layers, appearance) = highlight_configuration(state);
    let mut syntax = SyntaxPaint::default();
    if config.syntax_highlight_deletions
        && !layers.is_empty()
        && !block.lines.is_empty()
        && block.gap.is_none()
        && range.len() <= config.syntax_highlight_deletions_max_length
        && original.line_at(end).unwrap().number - original.line_at(range.start).unwrap().number
            <= super::GAP_LINE_DISTANCE
    {
        let text = original.slice_units(range.start..end, &[u16::from(b'\n')])?;
        if let Some(parsed) = parse_unit_highlights(state, &text)? {
            syntax = SyntaxPaint::resolve(
                parsed.highlights(0..text.len()).expect("whole slice"),
                |tags| highlighting_for(&layers, tags, None, appearance),
            );
        }
    }
    let lines = syntax.lines(
        block
            .lines
            .into_iter()
            .map(|line| (line.range, line.changed)),
    );
    Ok(Some(DeletionWidget {
        at: block.at,
        lines,
        gap: block.gap,
    }))
}
