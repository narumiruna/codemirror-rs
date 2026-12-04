//! Headless fold gutter from `@codemirror/language` 6.13.1.
//! See `docs/licenses/codemirror-language.txt` for the upstream MIT notice.

use std::{
    ops::{Range, RangeInclusive},
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, EditorState, Extension, Facet, TransactionPlan},
};

use super::{code_folding, find_fold, fold_effect, foldable, unfold_effect};

pub use crate::fold::{FOLD_GUTTER_CLASS, FoldGutterState};

/// Format a marker or spacer using the current state. Return lossless plain
/// text in place of the stock text and title.
pub type FoldMarkerFormatter = Arc<dyn Fn(&EditorState, FoldGutterState) -> Vec<u16> + Send + Sync>;

#[derive(Clone)]
pub struct FoldGutterConfig {
    pub open_text: Vec<u16>,
    pub closed_text: Vec<u16>,
    pub format_marker: Option<FoldMarkerFormatter>,
}

impl Default for FoldGutterConfig {
    fn default() -> Self {
        Self {
            open_text: "⌄".encode_utf16().collect(),
            closed_text: "›".encode_utf16().collect(),
            format_marker: None,
        }
    }
}

static CONFIG: LazyLock<Facet<FoldGutterConfig, Option<FoldGutterConfig>>> =
    LazyLock::new(|| Facet::new(|inputs: &[&FoldGutterConfig]| inputs.first().copied().cloned()));

/// Enable one headless fold gutter column and install the fold field.
/// The first gutter configuration in extension precedence order wins.
pub fn fold_gutter(config: FoldGutterConfig) -> Extension {
    Extension::group([CONFIG.of(config), code_folding()])
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FoldGutterMarker {
    /// Open means the block can be folded. Closed means a fold can be removed.
    pub state: FoldGutterState,
    pub text: Vec<u16>,
    /// The translated stock title, or `None` when a formatter supplies text.
    pub title: Option<Vec<u16>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FoldGutterRow {
    /// UTF-16 bounds of the input line or block. The marker is at `line.start`.
    pub line: Range<usize>,
    pub marker: FoldGutterMarker,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FoldGutterProjection {
    /// The closed marker as a sample, not a measured width.
    pub spacer: FoldGutterMarker,
    /// Only lines with a marker, in the requested order.
    pub rows: Vec<FoldGutterRow>,
}

/// Project the one-based inclusive range of stored logical lines. CR and LF
/// units within a stored line do not start new rows. An empty range returns
/// only the spacer. The host chooses which lines to request.
///
/// Return `Ok(None)` if the gutter is disabled, or `EditError::InvalidRange`
/// if an enabled gutter receives a nonempty request outside the document.
pub fn fold_gutter_projection(
    state: &EditorState,
    lines: RangeInclusive<usize>,
) -> Result<Option<FoldGutterProjection>, EditError> {
    let config = state.facet(&CONFIG)?;
    let Some(config) = config.as_ref() else {
        return Ok(None);
    };
    let text = state.text();
    if !lines.is_empty() && (*lines.start() == 0 || *lines.end() > text.line_count()) {
        return Err(EditError::InvalidRange);
    }
    let blocks = lines.map(|number| text.line(number).expect("validated line number").range);
    Ok(Some(project(state, config, blocks)))
}

/// Project caller-supplied line blocks in their input order. Endpoints count
/// UTF-16 units and are inclusive for fold lookup. Empty blocks are valid.
/// Return `Ok(None)` if disabled or `EditError::InvalidRange` for reversed or
/// out-of-bounds blocks when enabled. This does not measure or hide lines.
pub fn fold_gutter_projection_for_blocks(
    state: &EditorState,
    blocks: &[Range<usize>],
) -> Result<Option<FoldGutterProjection>, EditError> {
    let config = state.facet(&CONFIG)?;
    let Some(config) = config.as_ref() else {
        return Ok(None);
    };
    for block in blocks {
        check_block(state, block)?;
    }
    Ok(Some(project(state, config, blocks.iter().cloned())))
}

/// Plan toggling the fold for one current line block. Use a stored line's
/// range or supply a layout block as in [`fold_gutter_projection_for_blocks`].
/// Return `Ok(None)` if disabled or if the block has no marker. Propagate
/// `EditError::InvalidRange` for an invalid block when enabled.
///
/// The plan has one fold or unfold effect and no document edit, selection,
/// announcement, or scroll request. The host applies it to this snapshot.
pub fn plan_fold_gutter_click(
    state: &EditorState,
    block: Range<usize>,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.facet(&CONFIG)?.is_none() {
        return Ok(None);
    }
    check_block(state, &block)?;
    let Some((kind, range)) = candidate(state, block) else {
        return Ok(None);
    };
    let effect = match kind {
        FoldGutterState::Open => fold_effect().of(range),
        FoldGutterState::Closed => unfold_effect().of(range),
    };
    Ok(Some(TransactionPlan {
        effects: vec![effect],
        ..TransactionPlan::new(ChangeSet::of(state.text().len(), [])?)
    }))
}

fn check_block(state: &EditorState, block: &Range<usize>) -> Result<(), EditError> {
    if block.start <= block.end && block.end <= state.text().len() {
        Ok(())
    } else {
        Err(EditError::InvalidRange)
    }
}

fn candidate(state: &EditorState, line: Range<usize>) -> Option<(FoldGutterState, Range<usize>)> {
    find_fold(state, line.clone())
        .map(|range| (FoldGutterState::Closed, range))
        .or_else(|| foldable(state, line).map(|range| (FoldGutterState::Open, range)))
}

fn project(
    state: &EditorState,
    config: &FoldGutterConfig,
    blocks: impl Iterator<Item = Range<usize>>,
) -> FoldGutterProjection {
    let spacer = marker(state, config, FoldGutterState::Closed);
    let rows = blocks
        .filter_map(|line| {
            let (kind, _) = candidate(state, line.clone())?;
            Some(FoldGutterRow {
                line,
                marker: marker(state, config, kind),
            })
        })
        .collect();
    FoldGutterProjection { spacer, rows }
}

fn marker(
    state: &EditorState,
    config: &FoldGutterConfig,
    kind: FoldGutterState,
) -> FoldGutterMarker {
    let (text, title) = if let Some(format) = &config.format_marker {
        (format(state, kind), None)
    } else {
        let (text, phrase) = match kind {
            FoldGutterState::Open => (&config.open_text, "Fold line"),
            FoldGutterState::Closed => (&config.closed_text, "Unfold line"),
        };
        let phrase: Vec<_> = phrase.encode_utf16().collect();
        (text.clone(), Some(state.phrase(&phrase, &[])))
    };
    FoldGutterMarker {
        state: kind,
        text,
        title,
    }
}
