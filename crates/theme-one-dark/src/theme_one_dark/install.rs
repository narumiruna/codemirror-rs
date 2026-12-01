use std::sync::{Arc, LazyLock};

use codemirror_view::{gutters::GutterSide, panels::PanelPlacement};

use crate::{
    EditorState, Extension, Facet,
    language::{self, HighlightLayer, HighlightProperties, HighlightTag, HighlightTheme},
};

use super::{
    ArrowBorderColors, ButtonStyle, Color, FoldPlaceholderFrame, FramedSurfaceStyle, GutterStyle,
    MatchPaint, MatchPaintRole, ONE_DARK_HIGHLIGHT_STYLE, ONE_DARK_THEME, Stroke, SurfaceStyle,
    TRANSPARENT, TooltipStyle, ViewColorProperty, ViewColorRole, ViewStyle,
    match_styles::MatchStyles, rgb, view_colors::ViewColors,
};

/// Optional foreground and background for the editor surface. An absent
/// color leaves that property to a lower-priority layer or the host.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EditorSurfaceColors {
    pub foreground: Option<Color>,
    pub background: Option<Color>,
}

#[derive(Clone, Copy)]
enum ViewLayer {
    OneDark,
    EditorSurface(EditorSurfaceColors),
    ViewColor(ViewColorRole, ViewColorProperty, Color),
    MatchPaint(MatchPaintRole, MatchPaint),
}

#[derive(Default)]
struct ViewConfiguration {
    one_dark: bool,
    colors: ViewColors,
    matches: MatchStyles,
}

type ViewStyles = Facet<ViewLayer, ViewConfiguration>;
type HighlightLayers = Facet<HighlightLayer<'static>, Vec<HighlightLayer<'static>>>;

static VIEW: LazyLock<ViewStyles> = LazyLock::new(|| {
    Facet::new(|layers: &[&ViewLayer]| {
        let mut config = ViewConfiguration::default();
        for layer in layers {
            match **layer {
                ViewLayer::OneDark => {
                    config.one_dark = true;
                    config.matches.add_one_dark();
                    config.colors.add_one_dark();
                }
                ViewLayer::EditorSurface(colors) => {
                    for (property, color) in [
                        (ViewColorProperty::Foreground, colors.foreground),
                        (ViewColorProperty::Background, colors.background),
                    ] {
                        if let Some(color) = color {
                            config.colors.add(ViewColorRole::Editor, property, color);
                        }
                    }
                }
                ViewLayer::ViewColor(role, property, color) => {
                    config.colors.add(role, property, color)
                }
                ViewLayer::MatchPaint(role, paint) => config.matches.add(role, paint),
            }
        }
        config
    })
});
static HIGHLIGHTS: LazyLock<HighlightLayers> = LazyLock::new(|| {
    Facet::new(|inputs: &[&HighlightLayer<'static>]| {
        let mut layers: Vec<_> = inputs.iter().map(|&&layer| layer).collect();
        let stock = ONE_DARK_HIGHLIGHT_STYLE;
        let is_stock = |style: &language::HighlightStyle<'_>| {
            style.shares_rule_storage_with(&stock) && *style == stock
        };
        // Both stock registrations mount the same CSS module upstream. A
        // separate module with the same rules does not share that rank.
        if let Some(fallback) = layers
            .iter()
            .position(|layer| matches!(layer, HighlightLayer::Fallback(style) if is_stock(style)))
            && let Some(active) = layers
                .iter()
                .position(|layer| matches!(layer, HighlightLayer::Active(style) if is_stock(style)))
            && fallback < active
        {
            layers[fallback..=active].rotate_right(1);
        }
        layers
    })
});
static DARK_APPEARANCE: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|layers| !layers.is_empty()));
static DARK: LazyLock<Extension> = LazyLock::new(|| DARK_APPEARANCE.of(()));
static THEME: LazyLock<Extension> =
    LazyLock::new(|| Extension::group([VIEW.of(ViewLayer::OneDark), dark_appearance()]));
static HIGHLIGHTING: LazyLock<Extension> =
    LazyLock::new(|| highlight_layer(HighlightLayer::Active(ONE_DARK_HIGHLIGHT_STYLE)));

/// Enable dark appearance without installing any view-role declarations or highlight rules.
/// Queries that include base appearance, such as [`gutter_style`], [`panel_style`],
/// and [`tooltip_surface_colors`], use their dark defaults. Appearance stays dark
/// until all dark contributions, including those from [`one_dark_theme`], are removed.
pub fn dark_appearance() -> Extension {
    DARK.clone()
}

/// Report whether the installed extensions select dark appearance.
pub fn dark_appearance_enabled(state: &EditorState) -> bool {
    *state
        .context()
        .facet(&DARK_APPEARANCE)
        .expect("static appearance facet")
}

/// Install One Dark's view roles and set the appearance to dark. Does not install a highlighter.
pub fn one_dark_theme() -> Extension {
    THEME.clone()
}

/// Install One Dark as an active, unscoped highlighter. Does not change the view appearance.
pub fn one_dark_highlighting() -> Extension {
    HIGHLIGHTING.clone()
}

/// Install both the view theme and the highlighter, like upstream `oneDark`.
pub fn one_dark() -> Extension {
    Extension::group([one_dark_theme(), one_dark_highlighting()])
}

/// Register a [language highlight layer](language::HighlightLayer) in the same
/// precedence order as One Dark. To use the setup fallback in this stack,
/// pass the layer from the setup editor.
///
/// If the same unmodified [`ONE_DARK_HIGHLIGHT_STYLE`] is registered as both
/// active and fallback, the first registration sets its paint precedence.
/// A separate definition with equal rules does not share that precedence.
/// A fallback registration alone does not activate One Dark when another
/// highlighter is active.
///
/// A [`HighlightLayer::Resolved`] input applies the same properties to every span.
pub fn highlight_layer(layer: HighlightLayer<'static>) -> Extension {
    HIGHLIGHTS.of(layer)
}

/// Set either editor surface color in extension precedence order. The first
/// value for each color wins. This does not enable One Dark, change appearance,
/// or declare colors on other roles. A light tooltip can inherit the resolved
/// editor foreground through [`tooltip_surface_colors`].
pub fn override_editor_surface(colors: EditorSurfaceColors) -> Extension {
    VIEW.of(ViewLayer::EditorSurface(colors))
}

/// Read the editor surface colors after applying the installed layers.
pub fn editor_surface_colors(state: &EditorState) -> EditorSurfaceColors {
    let config = state.context().facet(&VIEW).expect("static view facet");
    EditorSurfaceColors {
        foreground: config
            .colors
            .resolve(ViewColorRole::Editor, ViewColorProperty::Foreground),
        background: config
            .colors
            .resolve(ViewColorRole::Editor, ViewColorProperty::Background),
    }
}

/// Set one paint color without installing a theme, changing appearance, or
/// creating the visual role. The first rule for the same role and property
/// wins. Focused selections and placed panels are more specific than the
/// corresponding general roles.
pub fn override_view_color(
    role: ViewColorRole,
    property: ViewColorProperty,
    color: Color,
) -> Extension {
    VIEW.of(ViewLayer::ViewColor(role, property, color))
}

/// Read the declared color for a view role, including stock and host rules.
/// If the result is `None`, use the host's own default. This query does not
/// compute inherited text colors or decide which UI elements are present.
/// Use [`gutter_style`], [`panel_style`], and [`tooltip_surface_colors`] for paint
/// that includes base appearance. Use [`super::selection_paint`],
/// [`fold_placeholder_style`], and [`active_line_background`] for effective
/// selection, fold, and active-line paint.
pub fn view_color(
    state: &EditorState,
    role: ViewColorRole,
    property: ViewColorProperty,
) -> Option<Color> {
    state
        .context()
        .facet(&VIEW)
        .expect("static view facet")
        .colors
        .resolve(role, property)
}

pub(super) fn exact_view_color(
    state: &EditorState,
    role: ViewColorRole,
    property: ViewColorProperty,
) -> Option<Color> {
    state
        .context()
        .facet(&VIEW)
        .expect("static view facet")
        .colors
        .exact(role, property)
}

/// Resolve the background fill of a body line marked by `highlightActiveLine`.
/// One Dark and host declarations take precedence over the stock light or dark
/// fill. A transparent declaration stays transparent. The fill is the same
/// when the editor has focus and when it does not.
///
/// This query does not install active-line highlighting or pick the lines to
/// paint. Use [`codemirror_view::view::ViewHighlight::ActiveLine`] to project
/// those lines. For the active gutter cell, use [`gutter_style`].
#[must_use]
pub fn active_line_background(state: &EditorState) -> Color {
    view_color(
        state,
        ViewColorRole::ActiveLine,
        ViewColorProperty::Background,
    )
    .unwrap_or_else(|| {
        Color::from_rgba32(if dark_appearance_enabled(state) {
            0x99ee_ff33
        } else {
            0xccee_ff44
        })
    })
}

/// Resolve the text color of a stock `.cm-specialChar` replacement glyph.
/// One Dark uses the base dark color. This does not install special-character
/// highlighting or apply to a custom replacement without that class.
#[must_use]
pub fn special_char_foreground(state: &EditorState) -> Color {
    rgb(if dark_appearance_enabled(state) {
        0xff7788
    } else {
        0xff0000
    })
}

/// Resolve the stock fill of a non-empty autocomplete snippet field.
/// Light appearance uses translucent black. Dark appearance, including
/// One Dark, uses translucent white. This is the field's own fill, not
/// a composite with the editor background or selection.
/// The host supplies the field ranges. This query does not style the
/// position marker for an empty field or draw any marks.
#[must_use]
pub fn snippet_field_background(state: &EditorState) -> Color {
    Color::from_rgba32(if dark_appearance_enabled(state) {
        0xffff_ff22
    } else {
        0x0000_0022
    })
}

/// Resolve the stock background of an existing active Diagnostics panel mark
/// (`.cm-lintRange-active`). Use this fill for the non-empty range returned by
/// `codemirror_lint::lint_panel_active_mark`. One Dark uses the dark stock fill
/// without overriding it. The result is an RGBA declaration, not composited
/// paint. This query does not select a row, create a mark, or draw it.
#[must_use]
pub fn lint_active_range_background(state: &EditorState) -> Color {
    Color::from_rgba32(if dark_appearance_enabled(state) {
        0x8671_4a80
    } else {
        0xffdd_9980
    })
}

/// Resolve the paint of a gutter wrapper on `side` and its active-line cells.
/// An active cell inherits the resolved gutter text color unless it declares
/// its own. Its background is a separate fill, not a replacement for the
/// wrapper fill. Use [`override_view_color`] to override either role.
///
/// The stock light appearance draws a one-pixel separator on the physical
/// right edge for `Before` and the left edge for `After`, even in right-to-left
/// text. Dark appearance (including One Dark) draws no separator. A border
/// color override recolors an existing separator but does not create one.
/// This function does not install gutters, choose an active row, or set layout.
#[must_use]
pub fn gutter_style(state: &EditorState, side: GutterSide) -> GutterStyle {
    use ViewColorProperty::{Background, BorderLeft, BorderRight, Foreground};
    use ViewColorRole::{ActiveLineGutter, Gutter};

    let config = state.context().facet(&VIEW).expect("static view facet");
    let colors = &config.colors;
    let dark = dark_appearance_enabled(state);
    let (foreground, background, active_background) = if dark {
        (0xcccccc, 0x333338, 0x222227)
    } else {
        (0x6c6c6c, 0xf5f5f5, 0xe2f2ff)
    };
    let foreground = colors
        .resolve(Gutter, Foreground)
        .unwrap_or(rgb(foreground));
    let separator = |property| Stroke {
        width_px: 1,
        color: colors.resolve(Gutter, property).unwrap_or(rgb(0xdddddd)),
    };
    GutterStyle {
        surface: SurfaceStyle {
            foreground,
            background: colors
                .resolve(Gutter, Background)
                .unwrap_or(rgb(background)),
        },
        active_line: SurfaceStyle {
            foreground: colors
                .resolve(ActiveLineGutter, Foreground)
                .unwrap_or(foreground),
            background: colors
                .resolve(ActiveLineGutter, Background)
                .unwrap_or(rgb(active_background)),
        },
        border_left: (!dark && side == GutterSide::After).then(|| separator(BorderLeft)),
        border_right: (!dark && side == GutterSide::Before).then(|| separator(BorderRight)),
    }
}

/// Resolve the text color, fill, and stock border of an existing fold placeholder.
/// The base placeholder has the same paint in light and dark appearance.
/// One Dark removes its border. A foreground or background declaration
/// from [`override_view_color`] takes precedence in the usual order.
/// Use [`fold_placeholder_frame`] for per-edge overrides and inline spacing.
/// Folding, widget layout, and hit testing are separate.
#[must_use]
pub fn fold_placeholder_style(state: &EditorState) -> FramedSurfaceStyle {
    use ViewColorProperty::{Background, Foreground};
    use ViewColorRole::FoldPlaceholder;

    let config = state.context().facet(&VIEW).expect("static view facet");
    FramedSurfaceStyle {
        foreground: config
            .colors
            .resolve(FoldPlaceholder, Foreground)
            .unwrap_or(rgb(0x888888)),
        background: config
            .colors
            .resolve(FoldPlaceholder, Background)
            .unwrap_or(rgb(0xeeeeee)),
        border: (!config.one_dark).then_some(Stroke {
            width_px: 1,
            color: rgb(0xdddddd),
        }),
    }
}

/// Resolve the stock inline fold widget's paint and spacing. Edge colors
/// follow extension precedence and can be transparent. They do not create
/// a stroke when One Dark removes the stock border. Custom widgets use their
/// own layout. The host measures the label and draws the frame.
#[must_use]
pub fn fold_placeholder_frame(state: &EditorState) -> FoldPlaceholderFrame {
    use ViewColorProperty::{BorderBottom, BorderLeft, BorderRight, BorderTop};
    use ViewColorRole::FoldPlaceholder;

    let style = fold_placeholder_style(state);
    let edges = [BorderTop, BorderRight, BorderBottom, BorderLeft].map(|edge| {
        style.border.map(|stroke| Stroke {
            color: view_color(state, FoldPlaceholder, edge).unwrap_or(stroke.color),
            ..stroke
        })
    });
    FoldPlaceholderFrame {
        surface: SurfaceStyle {
            foreground: style.foreground,
            background: style.background,
        },
        edges,
        inline_margin_px: 1,
        inline_padding_px: 1,
        corner_radius_em: 0.2,
    }
}

/// Resolve the text color, fill, and connecting border of one panel group.
/// Draw the border on the bottom edge of a top group or the top edge of a
/// bottom group. Light appearance has a one-pixel border; dark appearance
/// has none unless One Dark is installed, which draws a two-pixel border.
/// [`override_view_color`] recolors that border without changing its width or
/// adding another edge. Placed panel declarations override general ones.
///
/// This is the same paint for internal and external containers. It does not
/// create a panel. Use [`text_field_style`] for stock text fields inside it.
#[must_use]
pub fn panel_style(state: &EditorState, placement: PanelPlacement) -> FramedSurfaceStyle {
    use ViewColorProperty::{Background, BorderBottom, BorderTop, Foreground};
    use ViewColorRole::{BottomPanel, TopPanel};

    let config = state.context().facet(&VIEW).expect("static view facet");
    let colors = &config.colors;
    let dark = dark_appearance_enabled(state);
    let (foreground, background) = if dark {
        (0xffffff, 0x333338)
    } else {
        (0x000000, 0xf5f5f5)
    };
    let stock = ONE_DARK_THEME.panels;
    let (role, edge, one_dark_border) = match placement {
        PanelPlacement::Top => (TopPanel, BorderBottom, stock.top_border),
        PanelPlacement::Bottom => (BottomPanel, BorderTop, stock.bottom_border),
    };
    let border = if config.one_dark {
        Some(one_dark_border)
    } else {
        (!dark).then_some(Stroke {
            width_px: 1,
            color: rgb(0xdddddd),
        })
    };
    FramedSurfaceStyle {
        foreground: colors.resolve(role, Foreground).unwrap_or(rgb(foreground)),
        background: colors.resolve(role, Background).unwrap_or(rgb(background)),
        border: border.map(|stroke| Stroke {
            color: colors.resolve(role, edge).unwrap_or(stroke.color),
            ..stroke
        }),
    }
}

/// Resolve the stock text, fill, and uniform border of a `.cm-textfield`.
/// Pass the computed colors of the field's immediate parent, not the colors
/// of the outer panel. The field inherits the parent's foreground in both
/// appearances. Dark appearance (including One Dark) also inherits the
/// parent's fill, even if it is transparent. Light appearance uses white.
///
/// The color is the field's own fill, not a composite with the parent. The
/// one-pixel stroke is separate from the platform focus outline. This query
/// does not create or lay out fields, or model direct CSS overrides on them.
#[must_use]
pub fn text_field_style(state: &EditorState, parent: SurfaceStyle) -> FramedSurfaceStyle {
    let dark = dark_appearance_enabled(state);
    FramedSurfaceStyle {
        foreground: parent.foreground,
        background: if dark {
            parent.background
        } else {
            rgb(0xffffff)
        },
        border: Some(Stroke {
            width_px: 1,
            color: rgb(if dark { 0x555555 } else { 0xc0c0c0 }),
        }),
    }
}

/// Resolve the stock text, gradient, and border of a `.cm-button`.
/// Pass the immediate parent's computed text color and set `pressed` while
/// the button is active. Focus and hover alone do not change the gradient.
/// One Dark uses the dark appearance's button rules without changing them.
/// This does not model native focus outlines, platform styles, or CSS overrides
/// on the button itself. The host owns the button's layout and interactions.
#[must_use]
pub fn button_style(
    state: &EditorState,
    inherited_foreground: Color,
    pressed: bool,
) -> ButtonStyle {
    let stops = match (dark_appearance_enabled(state), pressed) {
        (false, false) => [0xeff1f5, 0xd9d9df],
        (false, true) => [0xb4b4b4, 0xd0d3d6],
        (true, false) => [0x393939, 0x111111],
        (true, true) => [0x111111, 0x333333],
    };
    ButtonStyle {
        foreground: inherited_foreground,
        gradient: stops.map(rgb),
        border: Stroke {
            width_px: 1,
            color: rgb(0x888888),
        },
        border_radius_px: 1,
    }
}

/// Resolve the foreground and fill of a tooltip body, including the completion menu.
/// A tooltip declaration overrides its light or dark base color. In light
/// appearance with no tooltip foreground, the tooltip inherits the editor
/// foreground, or `inherited_foreground` if the editor does not declare one.
/// Dark appearance defaults the tooltip foreground to white instead.
///
/// The result also supplies the text color of ordinary completion rows.
/// It does not resolve selected rows, borders, or arrows, or create a tooltip.
/// Use [`completion_selection_colors`] for the selected row.
#[must_use]
pub fn tooltip_surface_colors(state: &EditorState, inherited_foreground: Color) -> SurfaceStyle {
    use ViewColorProperty::{Background, Foreground};
    use ViewColorRole::{Editor, Tooltip};

    let config = state.context().facet(&VIEW).expect("static view facet");
    let colors = &config.colors;
    let dark = dark_appearance_enabled(state);
    let base_background = tooltip_base(dark).background;
    SurfaceStyle {
        foreground: colors.resolve(Tooltip, Foreground).unwrap_or_else(|| {
            if dark {
                rgb(0xffffff)
            } else {
                colors
                    .resolve(Editor, Foreground)
                    .unwrap_or(inherited_foreground)
            }
        }),
        background: colors
            .resolve(Tooltip, Background)
            .unwrap_or(base_background),
    }
}

/// Resolve the colors of a selected completion row. Pass `disabled` when
/// the host renders an older list while results are pending. An explicit
/// selected-row declaration (including One Dark) applies to both states.
/// This is paint only; it does not enable input on a disabled row.
#[must_use]
pub fn completion_selection_colors(state: &EditorState, disabled: bool) -> SurfaceStyle {
    use ViewColorProperty::{Background, Foreground};
    use ViewColorRole::SelectedCompletion;

    let config = state.context().facet(&VIEW).expect("static view facet");
    let background = match (dark_appearance_enabled(state), disabled) {
        (false, false) => 0x1177cc,
        (false, true) => 0x777777,
        (true, false) => 0x334477,
        (true, true) => 0x444444,
    };
    SurfaceStyle {
        foreground: config
            .colors
            .resolve(SelectedCompletion, Foreground)
            .unwrap_or(rgb(0xffffff)),
        background: config
            .colors
            .resolve(SelectedCompletion, Background)
            .unwrap_or(rgb(background)),
    }
}

/// Resolve each edge of the stock tooltip body border.
/// A color override does not create an edge in dark appearance.
/// Arrows and separators between tooltip sections are separate.
#[must_use]
pub fn tooltip_frame(state: &EditorState) -> super::TooltipFrame {
    use ViewColorProperty::{BorderBottom, BorderLeft, BorderRight, BorderTop};
    use ViewColorRole::Tooltip;

    let config = state.context().facet(&VIEW).expect("static view facet");
    let border = tooltip_base(dark_appearance_enabled(state)).border;
    let edge = |property| {
        border.map(|stroke| Stroke {
            color: config
                .colors
                .resolve(Tooltip, property)
                .unwrap_or(stroke.color),
            ..stroke
        })
    };
    super::TooltipFrame {
        top: edge(BorderTop),
        right: edge(BorderRight),
        bottom: edge(BorderBottom),
        left: edge(BorderLeft),
    }
}

/// Resolve the stock top border of a rendered section in the shared hover tooltip.
/// Pass the current zero-based section index, not the source or tooltip ID.
/// In light appearance all sections after the first get a separator. Dark
/// appearance, including One Dark, does not draw any section separators.
/// This does not apply to the tooltip body, its arrow, or independent tooltips.
#[must_use]
pub fn tooltip_section_separator(state: &EditorState, section_index: usize) -> Option<Stroke> {
    (section_index > 0 && !dark_appearance_enabled(state)).then_some(LIGHT_TOOLTIP_BORDER)
}

/// Resolve tooltip fill, the stock body border, and each arrow layer's two
/// colors. A body declaration changes the fill, not the arrow colors. Set
/// arrow colors separately with [`override_view_color`]. This query does not
/// set an arrow size or require a host to draw one.
///
/// Use `arrow_before.top` and `arrow_after.top` above the anchor, and the
/// `bottom` colors below it. The body border follows the stock light/dark
/// rules. Use [`tooltip_frame`] for body-edge overrides and
/// [`tooltip_surface_colors`] for text.
#[must_use]
pub fn tooltip_style(state: &EditorState) -> TooltipStyle {
    use ViewColorProperty::{Background, BorderBottom, BorderTop};
    use ViewColorRole::{Tooltip, TooltipArrowAfter, TooltipArrowBefore};

    let config = state.context().facet(&VIEW).expect("static view facet");
    let colors = &config.colors;
    let base = tooltip_base(dark_appearance_enabled(state));
    let arrow = |role, defaults: ArrowBorderColors| ArrowBorderColors {
        top: colors.resolve(role, BorderTop).unwrap_or(defaults.top),
        bottom: colors
            .resolve(role, BorderBottom)
            .unwrap_or(defaults.bottom),
    };
    TooltipStyle {
        background: colors
            .resolve(Tooltip, Background)
            .unwrap_or(base.background),
        border: base.border,
        arrow_before: arrow(TooltipArrowBefore, base.arrow_before),
        arrow_after: arrow(TooltipArrowAfter, base.arrow_after),
    }
}

const LIGHT_TOOLTIP_BORDER: Stroke = Stroke {
    width_px: 1,
    color: rgb(0xbbbbbb),
};

fn tooltip_base(dark: bool) -> TooltipStyle {
    let background = rgb(if dark { 0x333338 } else { 0xf5f5f5 });
    let before = if dark {
        background
    } else {
        LIGHT_TOOLTIP_BORDER.color
    };
    let after = if dark { TRANSPARENT } else { background };
    TooltipStyle {
        background,
        border: (!dark).then_some(LIGHT_TOOLTIP_BORDER),
        arrow_before: ArrowBorderColors {
            top: before,
            bottom: before,
        },
        arrow_after: ArrowBorderColors {
            top: after,
            bottom: after,
        },
    }
}

/// Set match paint properties without installing any marks or changing the
/// editor's appearance or syntax styles. The first declaration for each
/// property and role in extension precedence order wins. More specific
/// roles still override the general ones for properties they set.
pub fn override_match_paint(role: MatchPaintRole, paint: MatchPaint) -> Extension {
    VIEW.of(ViewLayer::MatchPaint(role, paint))
}

/// Read the installed paint for a mark, including One Dark and host overrides.
/// For a selected Find match or a focused bracket, an unset property comes
/// from its general role. If it is also unset there, use the host default.
/// Read with the appropriate role for the current focus and match state.
/// This function does not decide which marks are visible or how they overlap.
/// Use [`search_match_paint`], [`selection_match_paint`], and [`bracket_match_paint`]
/// to include the base paint of stock marks.
pub fn match_paint(state: &EditorState, role: MatchPaintRole) -> MatchPaint {
    state
        .context()
        .facet(&VIEW)
        .expect("static view facet")
        .matches
        .resolve(role)
}

/// Resolve the paint of an existing stock Find mark. Pass `selected` when
/// the mark has the `.cm-searchMatch-selected` class, including matches
/// selected in secondary ranges. Focus does not change the paint.
///
/// A selected declaration takes precedence over a general declaration for
/// each property. If neither sets a background, use the stock light or dark
/// fill. The stock outline is absent; One Dark adds a stroke. An explicit
/// transparent fill or hidden outline is preserved. This query does not
/// open the Find panel, produce marks, or decide which matches are selected.
#[must_use]
pub fn search_match_paint(state: &EditorState, selected: bool) -> MatchPaint {
    let role = if selected {
        MatchPaintRole::SelectedSearchMatch
    } else {
        MatchPaintRole::SearchMatch
    };
    let declared = match_paint(state, role);
    let background = declared.background.unwrap_or_else(|| {
        Color::from_rgba32(match (dark_appearance_enabled(state), selected) {
            (false, false) => 0xffff_0054,
            (false, true) => 0xff6a_0054,
            (true, false) => 0x00ff_ff8a,
            (true, true) => 0xff00_ff8a,
        })
    });
    MatchPaint {
        background: Some(background),
        ..declared
    }
}

/// Resolve the paint of an existing stock selection-match fragment.
/// Pass `inside_find` for a fragment drawn inside a Find match. Such a
/// fragment has a transparent background, even if the general selection-match
/// role declares a fill. Its outline is unchanged. Outside a Find mark,
/// the background falls back to the stock Search fill in either appearance.
/// The host chooses the fragments; this query does not split ranges or draw marks.
#[must_use]
pub fn selection_match_paint(state: &EditorState, inside_find: bool) -> MatchPaint {
    let declared = match_paint(state, MatchPaintRole::SelectionMatch);
    let background = if inside_find {
        TRANSPARENT
    } else {
        declared
            .background
            .unwrap_or(Color::from_rgba32(0x99ff_7780))
    };
    MatchPaint {
        background: Some(background),
        ..declared
    }
}

/// Resolve the paint of an existing stock bracket mark. Pass `matched` for
/// `.cm-matchingBracket` and `focused` when the editor has focus.
///
/// With focus, a focused declaration takes precedence over the stock fill,
/// which in turn takes precedence over a general declaration. A general
/// outline still applies unless a focused declaration changes or hides it.
/// The stock fill is the same in light and dark appearance. Without focus,
/// only general declarations apply. The native cascade uses the stock fill
/// as a fallback. It does not model ties between browser base stylesheets.
/// This query does not produce bracket marks or set focus.
#[must_use]
pub fn bracket_match_paint(state: &EditorState, matched: bool, focused: bool) -> MatchPaint {
    state
        .context()
        .facet(&VIEW)
        .expect("static view facet")
        .matches
        .resolve_bracket(matched, focused)
}

/// Read the installed stock One Dark roles. Use [`editor_surface_colors`],
/// [`view_color`], and [`match_paint`] to include host overrides for those roles.
pub fn view_style(state: &EditorState) -> Option<&'static ViewStyle> {
    state
        .context()
        .facet(&VIEW)
        .expect("static view facet")
        .one_dark
        .then_some(&ONE_DARK_THEME)
}

/// Resolve one span with the installed native layers in extension precedence order.
/// [`dark_appearance`] and [`one_dark_theme`] select dark layers. Without either,
/// this stack uses light appearance. The host supplies the region's scope tag.
/// Only an appearance mismatch makes an active layer inactive: an unmatched tag or
/// scope still suppresses fallback. See [`language::highlighting_for`].
#[must_use]
pub fn highlighting_for(
    state: &EditorState,
    tags: &[HighlightTag],
    scope: Option<&HighlightTag>,
) -> HighlightProperties {
    let (layers, theme) = highlight_configuration(state);
    language::highlighting_for(&layers, tags, scope, theme)
}

/// Resolve the installed layers for a parsed native span. Pass `None` if
/// the parser configuration for the span is not known. See
/// [`language::highlighting_for_language`].
#[must_use]
pub fn highlighting_for_language(
    state: &EditorState,
    tags: &[HighlightTag],
    language: Option<language::LanguageId>,
) -> HighlightProperties {
    let (layers, theme) = highlight_configuration(state);
    language::highlighting_for_language(&layers, tags, language, theme)
}

/// Read the installed layers in effective paint order and their native appearance.
/// The active stock One Dark layer uses the rank of an earlier registration
/// of the same style as a fallback. See [`highlight_layer`].
#[must_use]
pub fn highlight_configuration(
    state: &EditorState,
) -> (Arc<Vec<HighlightLayer<'static>>>, HighlightTheme) {
    let theme = if dark_appearance_enabled(state) {
        HighlightTheme::Dark
    } else {
        HighlightTheme::Light
    };
    let layers = state
        .context()
        .facet(&HIGHLIGHTS)
        .expect("static highlight facet");
    (layers, theme)
}

#[cfg(test)]
mod tests {
    use crate::{Compartment, Transaction};

    use super::*;

    #[test]
    fn appearance_only_does_not_install_stock_roles_or_highlighting() {
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions("", slot.of(one_dark())).unwrap();
        let bare = EditorState::new("");
        assert!(dark_appearance_enabled(&state));
        assert!(view_style(&state).is_some());
        assert!(!highlight_configuration(&state).0.is_empty());

        state
            .update(Transaction::default().with_effects([slot.reconfigure(dark_appearance())]))
            .unwrap();
        assert!(dark_appearance_enabled(&state));
        assert!(!dark_appearance_enabled(&bare));
        assert!(view_style(&state).is_none());
        assert_eq!(
            editor_surface_colors(&state),
            EditorSurfaceColors::default()
        );
        assert_eq!(
            match_paint(&state, MatchPaintRole::SearchMatch),
            MatchPaint::default()
        );
        let (layers, appearance) = highlight_configuration(&state);
        assert!(layers.is_empty());
        assert_eq!(appearance, HighlightTheme::Dark);
    }
}
