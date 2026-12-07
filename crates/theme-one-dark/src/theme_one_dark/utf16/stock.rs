//! Paint of stock widgets and marks in lossless states.

use super::super::{
    FoldPlaceholderFrame, MatchPaint, MatchPaintRole, SurfaceStyle, TooltipFrame, TooltipStyle,
    install::{
        completion_selection, fold_frame, search_match, selection_match, tooltip_frame_from,
        tooltip_style_from,
    },
    stock_cascade::{self, local_view, shared_view},
};
use super::{PAINT, dark_appearance_enabled, layers};
use crate::language::HighlightPaintRoot;
use codemirror_state::utf16::{EditorState, Extension};
use codemirror_view::view::stock_paint::ViewPaint;

/// Set individual fill and outline declarations without installing a mark.
pub fn override_match_paint(role: MatchPaintRole, paint: MatchPaint) -> Extension {
    Extension::group(stock_cascade::match_layers(role, paint).map(|layer| PAINT.of(layer)))
}

/// Resolve the stock fold placeholder's surface and edges.
#[must_use]
pub fn fold_placeholder_frame(state: &EditorState) -> FoldPlaceholderFrame {
    fold_frame(local_view(&layers(state)))
}

/// Like [`fold_placeholder_frame`], using the mounted root order.
#[must_use]
pub fn fold_placeholder_frame_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
) -> FoldPlaceholderFrame {
    fold_frame(shared_view(root, &layers(state)))
}

/// Resolve a selected completion row in an active or pending list.
#[must_use]
pub fn completion_selection_colors(state: &EditorState, disabled: bool) -> SurfaceStyle {
    completion_selection(
        dark_appearance_enabled(state),
        disabled,
        local_view(&layers(state)),
    )
}

/// Like [`completion_selection_colors`], using the mounted root order.
#[must_use]
pub fn completion_selection_colors_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    disabled: bool,
) -> SurfaceStyle {
    completion_selection(
        dark_appearance_enabled(state),
        disabled,
        shared_view(root, &layers(state)),
    )
}

/// Resolve the edges of the stock tooltip body.
#[must_use]
pub fn tooltip_frame(state: &EditorState) -> TooltipFrame {
    tooltip_frame_from(dark_appearance_enabled(state), local_view(&layers(state)))
}

/// Like [`tooltip_frame`], using the mounted root order.
#[must_use]
pub fn tooltip_frame_in_root(root: &HighlightPaintRoot<'_>, state: &EditorState) -> TooltipFrame {
    tooltip_frame_from(
        dark_appearance_enabled(state),
        shared_view(root, &layers(state)),
    )
}

/// Resolve the tooltip fill and arrow colors.
#[must_use]
pub fn tooltip_style(state: &EditorState) -> TooltipStyle {
    tooltip_style_from(dark_appearance_enabled(state), local_view(&layers(state)))
}

/// Like [`tooltip_style`], using the mounted root order.
#[must_use]
pub fn tooltip_style_in_root(root: &HighlightPaintRoot<'_>, state: &EditorState) -> TooltipStyle {
    tooltip_style_from(
        dark_appearance_enabled(state),
        shared_view(root, &layers(state)),
    )
}

/// Resolve an ordinary or selected Find mark.
#[must_use]
pub fn search_match_paint(state: &EditorState, selected: bool) -> MatchPaint {
    search_match(
        dark_appearance_enabled(state),
        selected,
        local_view(&layers(state)),
    )
}

/// Like [`search_match_paint`], using the mounted root order.
#[must_use]
pub fn search_match_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    selected: bool,
) -> MatchPaint {
    search_match(
        dark_appearance_enabled(state),
        selected,
        shared_view(root, &layers(state)),
    )
}

/// Resolve a selection match, including fragments inside a Find mark.
#[must_use]
pub fn selection_match_paint(state: &EditorState, inside_find: bool) -> MatchPaint {
    selection_match(inside_find, local_view(&layers(state)))
}

/// Like [`selection_match_paint`], using the mounted root order.
#[must_use]
pub fn selection_match_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    inside_find: bool,
) -> MatchPaint {
    selection_match(inside_find, shared_view(root, &layers(state)))
}

/// Resolve a matching or nonmatching bracket mark for the current focus.
#[must_use]
pub fn bracket_match_paint(state: &EditorState, matched: bool, focused: bool) -> MatchPaint {
    bracket_match(matched, focused, local_view(&layers(state)))
}

/// Like [`bracket_match_paint`], using the mounted root order.
#[must_use]
pub fn bracket_match_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    matched: bool,
    focused: bool,
) -> MatchPaint {
    bracket_match(matched, focused, shared_view(root, &layers(state)))
}

fn bracket_match(
    matched: bool,
    focused: bool,
    modules: impl Iterator<Item = ViewPaint> + Clone,
) -> MatchPaint {
    MatchPaint {
        outline: stock_cascade::bracket_outline(modules.clone(), matched, focused),
        background: stock_cascade::bracket_background(modules, matched, focused, None),
    }
}
