//! Native extensions and style values from `@codemirror/theme-one-dark` 6.1.3.
//!
//! Install [`one_dark_theme`] for view roles, [`one_dark_highlighting`] for
//! syntax styles, or [`one_dark`] for both. Use separate [compartments](codemirror_state::Compartment)
//! to reconfigure the two parts independently. Use [`dark_appearance`] to select
//! dark appearance without installing stock paint. Read the current configuration
//! with [`view_style`], [`dark_appearance_enabled`], and [`highlighting_for`].
//! [`COLOR`], [`ONE_DARK_THEME`], [`ONE_DARK_HIGHLIGHT_STYLE`], and [`ONE_DARK`]
//! are also available as data.
//!
//! These extensions do not install a parser, widgets, or a renderer. The host
//! supplies the span tags and region scope, and owns focus, selection drawing,
//! and widget layout. For GPUI, pass [`Color::rgba32`] to `gpui::rgba`. The
//! view roles do not model arbitrary CSS selectors. Use [`view_color`] for
//! cascaded view color declarations, [`tooltip_surface_colors`] for ordinary
//! tooltip colors, [`tooltip_frame`] for body edges, [`tooltip_style`] for arrows,
//! [`tooltip_section_separator`] for grouped hover sections, and
//! [`completion_selection_colors`] for selected completion rows. These paint
//! queries honor installed, lowest-precedence base rules for folding, Find,
//! selection matches, tooltips, and completion. If the host draws a role without
//! its feature, queries with stock defaults use them only as fallbacks.
//! Host-supplied bracket marks have no implicit focused fill.
//! For shared paint order, call [`mount_highlight_root`] when each editor joins
//! and [`update_highlight_root`] after a state update. Use
//! [`fold_placeholder_frame_in_root`], [`search_match_paint_in_root`],
//! [`selection_match_paint_in_root`], [`bracket_match_paint_in_root`], [`tooltip_style_in_root`],
//! [`tooltip_surface_colors_in_root`], [`tooltip_frame_in_root`],
//! [`completion_selection_colors_in_root`], [`gutter_style_in_root`], [`editor_surface_colors_in_root`],
//! [`active_line_background_in_root`], [`selection_paint_in_root`],
//! [`drop_cursor_color_in_root`], or [`panel_style_in_root`].
//! A peer can change the order without changing this editor's state. Its
//! modules stay mounted when it closes. State-only queries use local order.
//! Use [`gutter_style`],
//! [`fold_placeholder_style`], [`panel_style`], and [`text_field_style`] for text,
//! fills, and borders. Use [`button_style`] for stock panel button paint,
//! [`special_char_foreground`] for replacement glyphs, [`snippet_field_background`]
//! for non-empty snippet fields, and [`snippet_field_position_style`] for empty
//! snippet fields. Use [`snippet_field_position_layout`] to place and hit-test
//! a stock empty marker with the host's text metrics.
//! Use [`lint_panel_row_style`] for Diagnostics list rows and
//! [`lint_active_range_background`] for the separate active range in the editor.
//! Use [`active_line_background`] for active body lines.
//! Use [`editor_focus_outline`] for the stock outline around the focused editor.
//! Use [`selection_paint`] for native line and drawn selection layers,
//! [`native_selection_background`] for selection paint by content target,
//! [`selection_handle_color`] for iOS selection handle fill, and
//! [`drop_cursor_color`] for the drag-and-drop insertion cursor.
//! Use [`match_paint`] for Find, selection-match, and bracket declarations.
//! Use [`search_match_paint`] for effective stock Find paint and
//! [`selection_match_paint`] for selection-match fragments, including
//! the transparent fill inside Find marks. Use [`bracket_match_paint`] for
//! effective bracket paint with the current focus.
//! The syntax resolver resolves properties on one span. Use [`InlineTextPaint`]
//! to propagate foreground and decoration through enclosing inline marks. One Dark's link and strike declarations set the line and reset
//! competing decoration style, color, and thickness at their own precedence.
//! Use [`highlight_runs_in_root`] to resolve a clipped text range across
//! nested syntax roots and untagged gaps. WAST spans can use an exact root
//! row or its language-data facet.
//!
//! See `docs/licenses/codemirror-theme-one-dark.txt` for the upstream MIT notice.

mod decoration;
pub mod decoration_plan;
mod focus_outline;
mod highlight;
mod install;
mod match_styles;
mod runs;
mod selection;
mod snippet_position;
mod stock_cascade;
pub mod utf16;
mod view_colors;

pub use decoration::{InlineTextPaint, TextStroke};
pub use focus_outline::{
    FocusOutline, editor_focus_outline, editor_focus_outline_in_root, override_editor_focus_outline,
};
pub use highlight::{
    Color, HighlightLayer, HighlightStyle, ONE_DARK_HIGHLIGHT_STYLE, TextDecoration,
    TextDecorationColor, TextDecorationStyle, TextDecorationThickness, highlight_style,
    layered_highlight_style,
};
pub use install::{
    active_line_background, active_line_background_in_root, bracket_match_paint,
    bracket_match_paint_in_root, button_style, completion_selection_colors,
    completion_selection_colors_in_root, dark_appearance, dark_appearance_enabled,
    editor_surface_colors, editor_surface_colors_in_root, fold_placeholder_frame,
    fold_placeholder_frame_in_root, fold_placeholder_style, gutter_style, gutter_style_in_root,
    highlight_configuration, highlight_layer, highlighting_for, highlighting_for_language,
    lint_active_range_background, lint_panel_row_style, match_paint, mount_highlight_root,
    one_dark, one_dark_highlighting, one_dark_theme, override_editor_surface, override_match_paint,
    override_view_color, panel_style, panel_style_in_root, search_match_paint,
    search_match_paint_in_root, selection_match_paint, selection_match_paint_in_root,
    snippet_field_background, special_char_foreground, text_field_style, tooltip_frame,
    tooltip_frame_in_root, tooltip_section_separator, tooltip_style, tooltip_style_in_root,
    tooltip_surface_colors, tooltip_surface_colors_in_root, update_highlight_root, view_color,
    view_style,
};
pub use match_styles::{MatchOutline, MatchPaint, MatchPaintRole};
pub use runs::highlight_runs_in_root;
pub use selection::{
    FocusedContentPaint, NativeSelectionTarget, SelectionPaint, drop_cursor_color,
    drop_cursor_color_in_root, focused_content_paint, focused_content_paint_in_root,
    native_selection_background, native_selection_background_in_root, selection_handle_color,
    selection_paint, selection_paint_in_root,
};
pub use snippet_position::{
    SnippetFieldPositionLayout, SnippetFieldPositionStyle, snippet_field_position_layout,
    snippet_field_position_style,
};
pub use view_colors::{EditorSurfaceColors, ViewColorProperty, ViewColorRole};

const fn rgb(rgb: u32) -> Color {
    Color::from_rgba32((rgb << 8) | 0xff)
}

/// The named colors exported as `color` by One Dark.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Palette {
    pub chalky: Color,
    pub coral: Color,
    pub cyan: Color,
    pub invalid: Color,
    pub ivory: Color,
    pub stone: Color,
    pub malibu: Color,
    pub sage: Color,
    pub whiskey: Color,
    pub violet: Color,
    pub dark_background: Color,
    pub highlight_background: Color,
    pub background: Color,
    pub tooltip_background: Color,
    pub selection: Color,
    pub cursor: Color,
}

pub const COLOR: Palette = Palette {
    chalky: rgb(0xe5c07b),
    coral: rgb(0xe06c75),
    cyan: rgb(0x56b6c2),
    invalid: rgb(0xffffff),
    ivory: rgb(0xabb2bf),
    stone: rgb(0x7d8799),
    malibu: rgb(0x61afef),
    sage: rgb(0x98c379),
    whiskey: rgb(0xd19a66),
    violet: rgb(0xc678dd),
    dark_background: rgb(0x21252b),
    highlight_background: rgb(0x2c313a),
    background: rgb(0x282c34),
    tooltip_background: rgb(0x353a42),
    selection: rgb(0x3e4451),
    cursor: rgb(0x528bff),
};

/// Foreground text and background fill colors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceStyle {
    pub foreground: Color,
    pub background: Color,
}

/// Resolved paint for an option in the stock Diagnostics list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LintPanelRowStyle {
    /// Row text color and its own fill, separate from the panel fill.
    pub surface: SurfaceStyle,
    /// Underline an existing action access key, not the whole button label.
    pub underline_action_key: bool,
}

/// A stroke's width and color. Convert the width from CSS pixels to native logical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stroke {
    pub width_px: u8,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanelStyle {
    pub foreground: Color,
    pub background: Color,
    /// The bottom border of a panel at the top of the editor.
    pub top_border: Stroke,
    /// The top border of a panel at the bottom of the editor.
    pub bottom_border: Stroke,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchMatchStyle {
    pub background: Color,
    /// Stroke around the match that does not change text layout.
    pub outline: Stroke,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FramedSurfaceStyle {
    pub foreground: Color,
    pub background: Color,
    /// `None` sets `border: none`; it does not mean to keep a default border.
    pub border: Option<Stroke>,
}

/// Resolved paint for a `.cm-button`, such as Find Next or a dialog submit button.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ButtonStyle {
    pub foreground: Color,
    /// The two stops of an opaque, vertical gradient, from top to bottom.
    pub gradient: [Color; 2],
    /// A uniform stroke on all four edges.
    pub border: Stroke,
    /// The radius of all four corners, in CSS pixels.
    pub border_radius_px: u8,
}

/// Resolved paint for a gutter wrapper and its active-line cells.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GutterStyle {
    /// Wrapper fill and the text color of ordinary gutter cells.
    pub surface: SurfaceStyle,
    /// Active cell text and fill. Draw this fill over the wrapper fill.
    pub active_line: SurfaceStyle,
    /// A separator on the physical left edge, if present.
    pub border_left: Option<Stroke>,
    /// A separator on the physical right edge, if present.
    pub border_right: Option<Stroke>,
}

/// The stock inline fold widget's visible frame and horizontal spacing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldPlaceholderFrame {
    pub surface: SurfaceStyle,
    /// Physical top, right, bottom, and left strokes, in that order.
    pub edges: [Option<Stroke>; 4],
    /// Margin outside each horizontal edge, not part of the hit box.
    pub inline_margin_px: u8,
    /// Padding inside each horizontal edge, in addition to its stroke.
    pub inline_padding_px: u8,
    /// Multiply by the widget's font size in the host's layout units.
    pub corner_radius_em: f32,
}

/// Resolved strokes on the physical edges of a tooltip body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TooltipFrame {
    pub top: Option<Stroke>,
    pub right: Option<Stroke>,
    pub bottom: Option<Stroke>,
    pub left: Option<Stroke>,
}

/// Colors of the top and bottom edges of one tooltip arrow layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ArrowBorderColors {
    pub top: Color,
    pub bottom: Color,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TooltipStyle {
    pub background: Color,
    /// `None` sets `border: none`; it does not mean to keep a default border.
    pub border: Option<Stroke>,
    /// Border colors for the arrow's `:before` layer.
    pub arrow_before: ArrowBorderColors,
    /// Border colors for the arrow's `:after` layer.
    pub arrow_after: ArrowBorderColors,
}

/// Native roles for the properties set by `oneDarkTheme`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewStyle {
    /// This theme's appearance. Use [`dark_appearance_enabled`] to query the state.
    pub dark: bool,
    /// Editor root (`&`).
    pub editor: SurfaceStyle,
    /// Native text caret (`.cm-content`'s `caret-color`), unless the host hides it.
    pub caret: Color,
    /// Drawn cursor (`.cm-cursor`'s left border color).
    pub cursor: Color,
    /// Drag-and-drop insertion cursor (`.cm-dropCursor`'s left border color).
    pub drop_cursor: Color,
    /// Background of drawn selections and visible native text selections.
    /// One Dark sets this color both with and without focus.
    pub selection: Color,
    /// Editor panels (`.cm-panels`) and their connecting borders.
    pub panels: PanelStyle,
    /// Search result (`.cm-searchMatch`).
    pub search_match: SearchMatchStyle,
    /// Current search result (`.cm-searchMatch.cm-searchMatch-selected`).
    pub selected_search_match: SearchMatchStyle,
    /// Background of the active line (`.cm-activeLine`).
    pub active_line: Color,
    /// Background of text equal to the selection (`.cm-selectionMatch`).
    pub selection_match: Color,
    /// Matching bracket background, only while the editor has focus.
    pub matching_bracket: Color,
    /// Nonmatching bracket background, only while the editor has focus.
    pub nonmatching_bracket: Color,
    /// Editor gutters (`.cm-gutters`).
    pub gutters: FramedSurfaceStyle,
    /// Background of the active line in the gutter (`.cm-activeLineGutter`).
    pub active_line_gutter: Color,
    /// Placeholder for folded code (`.cm-foldPlaceholder`).
    pub fold_placeholder: FramedSurfaceStyle,
    /// Editor tooltip (`.cm-tooltip`) and the layers of its arrow.
    pub tooltip: TooltipStyle,
    /// Item with an `aria-selected` attribute in the completion tooltip.
    pub selected_completion: SurfaceStyle,
}

/// Native roles and highlighter for the combined `oneDark` export.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OneDarkPreset {
    pub view: ViewStyle,
    pub highlight: HighlightLayer,
}

/// The combined One Dark preset. The highlighter also works without the view theme.
pub const ONE_DARK: OneDarkPreset = OneDarkPreset {
    view: ONE_DARK_THEME,
    highlight: HighlightLayer::OneDark,
};

const PANEL_STROKE: Stroke = Stroke {
    width_px: 2,
    color: rgb(0x000000),
};
const SEARCH_OUTLINE: Stroke = Stroke {
    width_px: 1,
    color: rgb(0x457dff),
};
const TRANSPARENT: Color = Color::from_rgba32(0x0000_0000);

/// The One Dark view styles, including alpha values and border overrides.
pub const ONE_DARK_THEME: ViewStyle = ViewStyle {
    dark: true,
    editor: SurfaceStyle {
        foreground: COLOR.ivory,
        background: COLOR.background,
    },
    caret: COLOR.cursor,
    cursor: COLOR.cursor,
    drop_cursor: COLOR.cursor,
    selection: COLOR.selection,
    panels: PanelStyle {
        foreground: COLOR.ivory,
        background: COLOR.dark_background,
        top_border: PANEL_STROKE,
        bottom_border: PANEL_STROKE,
    },
    search_match: SearchMatchStyle {
        background: Color::from_rgba32(0x72a1_ff59),
        outline: SEARCH_OUTLINE,
    },
    selected_search_match: SearchMatchStyle {
        background: Color::from_rgba32(0x6199_ff2f),
        outline: SEARCH_OUTLINE,
    },
    active_line: Color::from_rgba32(0x6699_ff0b),
    selection_match: Color::from_rgba32(0xaafe_661a),
    matching_bracket: Color::from_rgba32(0xbad0_f847),
    nonmatching_bracket: Color::from_rgba32(0xbad0_f847),
    gutters: FramedSurfaceStyle {
        foreground: COLOR.stone,
        background: COLOR.background,
        border: None,
    },
    active_line_gutter: COLOR.highlight_background,
    fold_placeholder: FramedSurfaceStyle {
        foreground: rgb(0xdddddd),
        background: TRANSPARENT,
        border: None,
    },
    tooltip: TooltipStyle {
        background: COLOR.tooltip_background,
        border: None,
        arrow_before: ArrowBorderColors {
            top: TRANSPARENT,
            bottom: TRANSPARENT,
        },
        arrow_after: ArrowBorderColors {
            top: COLOR.tooltip_background,
            bottom: COLOR.tooltip_background,
        },
    },
    selected_completion: SurfaceStyle {
        foreground: COLOR.ivory,
        background: COLOR.highlight_background,
    },
};
