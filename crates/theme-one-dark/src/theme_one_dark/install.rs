use std::sync::{Arc, LazyLock};

use codemirror_view::{
    gutters::GutterSide,
    panels::PanelPlacement,
    stock_paint::{BasePaint, PAINT_LAYERS, PaintLayer, PaintProperty, ViewPaint},
};

use crate::{
    EditorState, Extension, Facet,
    language::{
        self, HighlightLayer, HighlightPaintRoot, HighlightProperties, HighlightTag,
        HighlightTheme,
        language::brackets::{FOCUSED_BRACKET_BACKGROUNDS, FocusedBracketBackgrounds},
    },
};

use super::{
    ArrowBorderColors, ButtonStyle, Color, EditorSurfaceColors, FoldPlaceholderFrame,
    FramedSurfaceStyle, GutterStyle, LintPanelRowStyle, MatchOutline, MatchPaint, MatchPaintRole,
    ONE_DARK_HIGHLIGHT_STYLE, ONE_DARK_THEME, Stroke, SurfaceStyle, TRANSPARENT, TooltipFrame,
    TooltipStyle, ViewColorProperty, ViewColorRole, ViewStyle,
    match_styles::MatchStyles,
    rgb,
    stock_cascade::{self, PaintConfiguration, layers, local_view, mounted_view, shared_view},
    view_colors::{ViewColorLayer, ViewColors},
};

#[derive(Clone, Copy)]
enum ViewLayer {
    OneDark,
    Color(ViewColorLayer),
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
                }
                ViewLayer::Color(layer) => config.colors.add_layer(layer),
                ViewLayer::MatchPaint(role, paint) => config.matches.add(role, paint),
            }
        }
        config
    })
});
static HIGHLIGHTS: LazyLock<HighlightLayers> = LazyLock::new(Facet::collect);
static THEME: LazyLock<Extension> = LazyLock::new(|| {
    Extension::group([
        VIEW.of(ViewLayer::OneDark),
        PAINT_LAYERS.of(PaintLayer::View(ViewPaint::OneDark)),
        dark_appearance(),
        FOCUSED_BRACKET_BACKGROUNDS.of(FocusedBracketBackgrounds {
            matching: Some(ONE_DARK_THEME.matching_bracket),
            nonmatching: Some(ONE_DARK_THEME.nonmatching_bracket),
        }),
    ])
});
static HIGHLIGHTING: LazyLock<Extension> =
    LazyLock::new(|| highlight_layer(HighlightLayer::Active(ONE_DARK_HIGHLIGHT_STYLE)));

pub use codemirror_view::view::{dark_appearance, dark_appearance_enabled};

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
/// See [`language::highlighting_for`] for paint precedence and fallback selection.
///
/// A [`HighlightLayer::Resolved`] input applies the same properties to every span.
pub fn highlight_layer(layer: HighlightLayer<'static>) -> Extension {
    Extension::group([HIGHLIGHTS.of(layer), PAINT_LAYERS.of(PaintLayer::Syntax)])
}

/// Set either editor surface color in extension precedence order. The first
/// value for each color wins. This does not enable One Dark, change appearance,
/// or declare colors on other roles. A light tooltip can inherit the resolved
/// editor foreground through [`tooltip_surface_colors`].
pub fn override_editor_surface(colors: EditorSurfaceColors) -> Extension {
    Extension::group(stock_cascade::surface_layers(colors).map(|layer| PAINT_LAYERS.of(layer)))
}

/// Read the editor surface colors after applying the installed layers.
pub fn editor_surface_colors(state: &EditorState) -> EditorSurfaceColors {
    stock_cascade::editor_surface(local_view(&layers(state)))
}

/// Like [`editor_surface_colors`], but use the mounted root order for each color.
/// Call [`mount_highlight_root`] when the editor joins and [`update_highlight_root`]
/// after its state changes. Closing a peer does not restore the prior order.
pub fn editor_surface_colors_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
) -> EditorSurfaceColors {
    stock_cascade::editor_surface(mounted_view(root, &layers(state)))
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
    if let Some(key) = stock_cascade::view_property(role, property) {
        stock_cascade::declaration(key, color)
    } else {
        VIEW.of(ViewLayer::Color(ViewColorLayer(role, property, color)))
    }
}

/// Read the declared color for a view role from One Dark and host layers.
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
    let config = state.context().facet(&VIEW).expect("static view facet");
    stock_cascade::declared_color(&config.colors, local_view(&layers(state)), role, property)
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
    active_line_background_from(state, local_view(&layers(state)))
}

/// Like [`active_line_background`], but use the mounted root order for the fill.
#[must_use]
pub fn active_line_background_in_root(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Color {
    active_line_background_from(state, mounted_view(root, &layers(state)))
}

fn active_line_background_from(
    state: &EditorState,
    paint: impl Iterator<Item = ViewPaint>,
) -> Color {
    stock_cascade::color_from(paint, PaintProperty::ActiveLineFill, None).unwrap_or_else(|| {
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
/// The host supplies the field ranges. Use [`super::snippet_field_position_style`]
/// for an empty field.
#[must_use]
pub fn snippet_field_background(state: &EditorState) -> Color {
    Color::from_rgba32(if dark_appearance_enabled(state) {
        0xffff_ff22
    } else {
        0x0000_0022
    })
}

/// Resolve the stock paint of an existing Diagnostics list option.
/// Use the row parent's text color for `inherited_foreground` and set
/// `selected` when the option is the list's active descendant. Pass the host's
/// selection text and fill as `focused_selection` only when the list itself has
/// focus. Focus on the editor or on a descendant button does not count.
///
/// An unselected row has a transparent fill. A selected row uses the system
/// selection colors with list focus, or inherits the text color and uses the
/// stock light or dark fill otherwise. One Dark uses the stock dark rule. Only
/// a selected row underlines existing action access keys, regardless of focus.
/// This query does not select rows, set focus, or style the action buttons.
#[must_use]
pub fn lint_panel_row_style(
    state: &EditorState,
    inherited_foreground: Color,
    selected: bool,
    focused_selection: Option<SurfaceStyle>,
) -> LintPanelRowStyle {
    let surface = if selected {
        focused_selection.unwrap_or_else(|| SurfaceStyle {
            foreground: inherited_foreground,
            background: rgb(if dark_appearance_enabled(state) {
                0x2e343e
            } else {
                0xdddddd
            }),
        })
    } else {
        SurfaceStyle {
            foreground: inherited_foreground,
            background: TRANSPARENT,
        }
    };
    LintPanelRowStyle {
        surface,
        underline_action_key: selected,
    }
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
/// Use [`gutter_style_in_root`] for shared paint order.
#[must_use]
pub fn gutter_style(state: &EditorState, side: GutterSide) -> GutterStyle {
    gutter_style_from(state, side, local_view(&layers(state)))
}

/// Like [`gutter_style`], but use mounted root order for wrapper fill and text,
/// separator colors, and active cell fill. An active cell without its own text
/// color inherits the resolved wrapper text. Separator width does not change.
/// Call [`mount_highlight_root`] when the editor joins and [`update_highlight_root`]
/// after its state changes. A peer can change paint, and closing it does not
/// restore the previous order. If no mounted declaration applies to a property,
/// use the state-only paint for it.
#[must_use]
pub fn gutter_style_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    side: GutterSide,
) -> GutterStyle {
    gutter_style_from(state, side, mounted_view(root, &layers(state)))
}

fn gutter_style_from(
    state: &EditorState,
    side: GutterSide,
    paint: impl Iterator<Item = ViewPaint> + Clone,
) -> GutterStyle {
    use PaintProperty::{ActiveLineGutterFill, GutterFill, GutterLeft, GutterRight, GutterText};
    use ViewColorProperty::Foreground;
    use ViewColorRole::ActiveLineGutter;

    let dark = dark_appearance_enabled(state);
    let (foreground, background, active_background) = if dark {
        (0xcccccc, 0x333338, 0x222227)
    } else {
        (0x6c6c6c, 0xf5f5f5, 0xe2f2ff)
    };
    let color = |property, fallback| {
        stock_cascade::color_from(paint.clone(), property, None).unwrap_or(rgb(fallback))
    };
    let foreground = color(GutterText, foreground);
    let separator = |property| Stroke {
        width_px: 1,
        color: color(property, 0xdddddd),
    };
    GutterStyle {
        surface: SurfaceStyle {
            foreground,
            background: color(GutterFill, background),
        },
        active_line: SurfaceStyle {
            foreground: view_color(state, ActiveLineGutter, Foreground).unwrap_or(foreground),
            background: color(ActiveLineGutterFill, active_background),
        },
        border_left: (!dark && side == GutterSide::After).then(|| separator(GutterLeft)),
        border_right: (!dark && side == GutterSide::Before).then(|| separator(GutterRight)),
    }
}

/// Resolve the text color, fill, and stock border of an existing fold placeholder.
/// The base placeholder has the same paint in light and dark appearance.
/// One Dark removes its border. A foreground or background declaration
/// from [`override_view_color`] takes precedence in the usual order.
/// At equal lowest rank the installed fold base competes with One Dark.
/// Use [`fold_placeholder_frame`] for per-edge overrides and inline spacing.
/// Folding, widget layout, and hit testing are separate.
#[must_use]
pub fn fold_placeholder_style(state: &EditorState) -> FramedSurfaceStyle {
    stock_cascade::fold_style(stock_cascade::local_view(&stock_cascade::layers(state)))
}

/// Resolve an existing stock fold placeholder in a shared paint root. Call
/// [`mount_highlight_root`] when an editor joins and [`update_highlight_root`]
/// after it changes state. A peer's mount can change the paint without
/// changing this editor's state. Closing a peer does not remove its modules.
#[must_use]
pub fn fold_placeholder_frame_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
) -> FoldPlaceholderFrame {
    fold_frame(stock_cascade::shared_view(
        root,
        &stock_cascade::layers(state),
    ))
}

/// Resolve the stock inline fold widget's paint and spacing. Edge colors
/// follow extension precedence and can be transparent. They do not create
/// a stroke when One Dark removes the stock border. Custom widgets use their
/// own layout. The host measures the label and draws the frame.
#[must_use]
pub fn fold_placeholder_frame(state: &EditorState) -> FoldPlaceholderFrame {
    fold_frame(stock_cascade::local_view(&stock_cascade::layers(state)))
}

fn fold_frame(paint: impl Iterator<Item = ViewPaint> + Clone) -> FoldPlaceholderFrame {
    use PaintProperty::{FoldBottom, FoldLeft, FoldRight, FoldTop};

    let style = stock_cascade::fold_style(paint.clone());
    let edges = [FoldTop, FoldRight, FoldBottom, FoldLeft].map(|edge| {
        style.border.map(|stroke| Stroke {
            color: stock_cascade::fold_color(paint.clone(), edge),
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
    panel_style_from(state, placement, local_view(&layers(state)))
}

/// Like [`panel_style`], but use the mounted root order for the panel surface
/// and the connecting edge's color. Border width still follows this editor's
/// appearance and theme. Host-only placed surface overrides remain local.
#[must_use]
pub fn panel_style_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    placement: PanelPlacement,
) -> FramedSurfaceStyle {
    panel_style_from(state, placement, mounted_view(root, &layers(state)))
}

fn panel_style_from(
    state: &EditorState,
    placement: PanelPlacement,
    paint: impl Iterator<Item = ViewPaint> + Clone,
) -> FramedSurfaceStyle {
    use ViewColorProperty::{Background, BorderBottom, BorderTop, Foreground};
    use ViewColorRole::{BottomPanel, TopPanel};

    let config = state.context().facet(&VIEW).expect("static view facet");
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
    let color =
        |property| stock_cascade::declared_color(&config.colors, paint.clone(), role, property);
    FramedSurfaceStyle {
        foreground: color(Foreground).unwrap_or(rgb(foreground)),
        background: color(Background).unwrap_or(rgb(background)),
        border: border.map(|stroke| Stroke {
            color: color(edge).unwrap_or(stroke.color),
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
/// An installed tooltip base rule competes at lowest precedence. In light
/// appearance with no tooltip foreground, the tooltip inherits the editor
/// foreground, or `inherited_foreground` if the editor does not declare one.
/// Dark appearance defaults the tooltip foreground to white instead.
///
/// The result also supplies the text color of ordinary completion rows.
/// It does not resolve selected rows, borders, or arrows, or create a tooltip.
/// Use [`completion_selection_colors`] for the selected row.
#[must_use]
pub fn tooltip_surface_colors(state: &EditorState, inherited_foreground: Color) -> SurfaceStyle {
    tooltip_surface(state, inherited_foreground, local_view(&layers(state)))
}

/// Like [`tooltip_surface_colors`], but use the shared order in `root` for
/// the tooltip body. Inherited foreground still comes from this editor or its host.
#[must_use]
pub fn tooltip_surface_colors_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    inherited_foreground: Color,
) -> SurfaceStyle {
    tooltip_surface(
        state,
        inherited_foreground,
        shared_view(root, &layers(state)),
    )
}

fn tooltip_surface(
    state: &EditorState,
    inherited_foreground: Color,
    paint: impl Iterator<Item = ViewPaint> + Clone,
) -> SurfaceStyle {
    let dark = dark_appearance_enabled(state);
    let color = |property| stock_cascade::view_color(paint.clone(), dark, property, false);
    SurfaceStyle {
        foreground: color(PaintProperty::TooltipText).unwrap_or_else(|| {
            if dark {
                rgb(0xffffff)
            } else {
                view_color(state, ViewColorRole::Editor, ViewColorProperty::Foreground)
                    .unwrap_or(inherited_foreground)
            }
        }),
        background: color(PaintProperty::TooltipFill)
            .unwrap_or_else(|| tooltip_base(dark).background),
    }
}

/// Resolve the colors of a selected completion row. Pass `disabled` when
/// the host renders an older list while results are pending. A winning
/// selected-row declaration (including One Dark) applies to both states.
/// An installed completion base can win at lowest precedence.
/// This is paint only; it does not enable input on a disabled row.
#[must_use]
pub fn completion_selection_colors(state: &EditorState, disabled: bool) -> SurfaceStyle {
    completion_selection(
        dark_appearance_enabled(state),
        disabled,
        local_view(&layers(state)),
    )
}

/// Like [`completion_selection_colors`], but use the shared order in `root`
/// for selected rows in the active or pending completion list.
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

fn completion_selection(
    dark: bool,
    disabled: bool,
    paint: impl Iterator<Item = ViewPaint> + Clone,
) -> SurfaceStyle {
    let color = |property| stock_cascade::view_color(paint.clone(), dark, property, disabled);
    SurfaceStyle {
        foreground: color(PaintProperty::CompletionText).unwrap_or(rgb(0xffffff)),
        background: color(PaintProperty::CompletionFill)
            .unwrap_or_else(|| stock_cascade::completion_background(dark, disabled)),
    }
}

/// Resolve the solid edges of the stock tooltip body in local extension order.
/// A color override does not create an edge in dark appearance, including One Dark.
/// Arrows, separators between tooltip sections, and diagnostic severity stripes are separate.
#[must_use]
pub fn tooltip_frame(state: &EditorState) -> TooltipFrame {
    tooltip_frame_from(dark_appearance_enabled(state), local_view(&layers(state)))
}

/// Like [`tooltip_frame`], but resolve edge colors in the mounted order in `root`.
/// Call [`mount_highlight_root`] when an editor joins and [`update_highlight_root`]
/// after it changes state. A peer's mount can change a light edge's color without
/// changing this editor's state. Closing a peer does not restore the prior order.
#[must_use]
pub fn tooltip_frame_in_root(root: &HighlightPaintRoot<'_>, state: &EditorState) -> TooltipFrame {
    tooltip_frame_from(
        dark_appearance_enabled(state),
        shared_view(root, &layers(state)),
    )
}

fn tooltip_frame_from(dark: bool, paint: impl Iterator<Item = ViewPaint> + Clone) -> TooltipFrame {
    use PaintProperty::{TooltipBottom, TooltipLeft, TooltipRight, TooltipTop};

    let border = tooltip_base(dark).border;
    let edge = |property| {
        border.map(|stroke| Stroke {
            color: stock_cascade::view_color(paint.clone(), dark, property, false)
                .unwrap_or(stroke.color),
            ..stroke
        })
    };
    TooltipFrame {
        top: edge(TooltipTop),
        right: edge(TooltipRight),
        bottom: edge(TooltipBottom),
        left: edge(TooltipLeft),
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
    tooltip_style_from(dark_appearance_enabled(state), local_view(&layers(state)))
}

/// Like [`tooltip_style`], but use the shared order in `root` for the tooltip
/// fill and arrow colors. Use [`tooltip_frame_in_root`] for body edge colors.
#[must_use]
pub fn tooltip_style_in_root(root: &HighlightPaintRoot<'_>, state: &EditorState) -> TooltipStyle {
    tooltip_style_from(
        dark_appearance_enabled(state),
        shared_view(root, &layers(state)),
    )
}

fn tooltip_style_from(dark: bool, paint: impl Iterator<Item = ViewPaint> + Clone) -> TooltipStyle {
    use PaintProperty::*;

    let base = tooltip_base(dark);
    let color = |property, fallback| {
        stock_cascade::view_color(paint.clone(), dark, property, false).unwrap_or(fallback)
    };
    TooltipStyle {
        background: color(TooltipFill, base.background),
        border: base.border,
        arrow_before: ArrowBorderColors {
            top: color(ArrowBeforeTop, base.arrow_before.top),
            bottom: color(ArrowBeforeBottom, base.arrow_before.bottom),
        },
        arrow_after: ArrowBorderColors {
            top: color(ArrowAfterTop, base.arrow_after.top),
            bottom: color(ArrowAfterBottom, base.arrow_after.bottom),
        },
    }
}

const LIGHT_TOOLTIP_BORDER: Stroke = Stroke {
    width_px: 1,
    color: rgb(0xbbbbbb),
};

pub(super) fn tooltip_base(dark: bool) -> TooltipStyle {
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
    use MatchPaintRole::*;

    let outline_stroke = |outline| match outline {
        MatchOutline::Hidden => None,
        MatchOutline::Solid(stroke) => Some((stroke.width_px, stroke.color.rgba32())),
    };
    let fill_property = match role {
        SearchMatch => Some(PaintProperty::FindFill),
        SelectedSearchMatch => Some(PaintProperty::SelectedFindFill),
        SelectionMatch => Some(PaintProperty::SelectionMatchFill),
        _ => None,
    };
    if let Some(property) = fill_property {
        let fill = paint
            .background
            .map(|fill| stock_cascade::declaration(property, fill));
        let outline = paint.outline.map(|outline| {
            let stroke = outline_stroke(outline);
            let module = if role == SelectionMatch {
                ViewPaint::selection_match_outline(stroke)
            } else {
                ViewPaint::find_outline(role == SelectedSearchMatch, stroke)
            };
            PAINT_LAYERS.of(PaintLayer::View(module))
        });
        return Extension::group(fill.into_iter().chain(outline));
    }
    let (matched, focused) = match role {
        MatchingBracket => (true, false),
        NonmatchingBracket => (false, false),
        FocusedMatchingBracket => (true, true),
        FocusedNonmatchingBracket => (false, true),
        _ => unreachable!("not a bracket role"),
    };
    let declaration = VIEW.of(ViewLayer::MatchPaint(role, paint));
    let fill = paint.background.map(|fill| {
        let module = stock_cascade::declaration(bracket_fill_property(matched, focused), fill);
        if focused {
            Extension::group([
                FOCUSED_BRACKET_BACKGROUNDS.of(FocusedBracketBackgrounds {
                    matching: matched.then_some(fill),
                    nonmatching: (!matched).then_some(fill),
                }),
                module,
            ])
        } else {
            module
        }
    });
    let outline = paint.outline.map(|outline| {
        PAINT_LAYERS.of(PaintLayer::View(ViewPaint::bracket_outline(
            matched,
            focused,
            outline_stroke(outline),
        )))
    });
    Extension::group(std::iter::once(declaration).chain(fill).chain(outline))
}

fn bracket_fill_property(matched: bool, focused: bool) -> PaintProperty {
    match (matched, focused) {
        (true, false) => PaintProperty::MatchingBracketFill,
        (false, false) => PaintProperty::NonmatchingBracketFill,
        (true, true) => PaintProperty::FocusedMatchingBracketFill,
        (false, true) => PaintProperty::FocusedNonmatchingBracketFill,
    }
}

/// Read the installed One Dark and host paint for a mark. For a selected
/// Find match or a focused bracket, a more specific declaration wins before
/// the general role is considered. If no declaration applies, use the host default.
/// Read with the appropriate role for the current focus and match state.
/// This function does not decide which marks are visible or how they overlap.
/// Use [`search_match_paint`], [`selection_match_paint`], and [`bracket_match_paint`]
/// to include the base paint of stock marks.
pub fn match_paint(state: &EditorState, role: MatchPaintRole) -> MatchPaint {
    resolve_match_paint(state, role, false, local_view(&layers(state)))
}

fn resolve_match_paint(
    state: &EditorState,
    role: MatchPaintRole,
    stock: bool,
    modules: impl Iterator<Item = ViewPaint> + Clone,
) -> MatchPaint {
    use MatchPaintRole::*;
    let mut paint = state
        .context()
        .facet(&VIEW)
        .expect("static view facet")
        .matches
        .resolve(role);
    paint.outline = match role {
        SearchMatch | SelectedSearchMatch => {
            stock_cascade::find_outline(modules.clone(), role == SelectedSearchMatch)
        }
        SelectionMatch => stock_cascade::selection_match_outline(modules.clone()),
        _ => paint.outline,
    };
    if paint.background.is_none() {
        paint.background = match role {
            SearchMatch | SelectedSearchMatch => {
                let selected = role == SelectedSearchMatch;
                // Only One Dark and typed overrides use the more specific
                // compound selector. Both base Find selectors have the
                // specificity of the ordinary rule.
                if selected
                    && let Some(fill) = stock_cascade::color_from(
                        modules.clone(),
                        PaintProperty::SelectedFindFill,
                        None,
                    )
                {
                    Some(fill)
                } else {
                    stock_cascade::color_from(
                        modules,
                        PaintProperty::FindFill,
                        stock.then(|| {
                            (
                                BasePaint::Find,
                                stock_cascade::find_background(
                                    dark_appearance_enabled(state),
                                    selected,
                                ),
                            )
                        }),
                    )
                }
            }
            SelectionMatch => stock_cascade::color_from(
                modules,
                PaintProperty::SelectionMatchFill,
                stock.then_some((
                    BasePaint::SelectionMatch,
                    stock_cascade::SELECTION_MATCH_BACKGROUND,
                )),
            ),
            _ => None,
        };
    }
    paint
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
    search_match(state, selected, local_view(&layers(state)))
}

/// Like [`search_match_paint`], but use the shared order in `root` for
/// ordinary and selected fills and outlines. A more specific selected
/// declaration still wins per property. Mount the editor before querying.
#[must_use]
pub fn search_match_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    selected: bool,
) -> MatchPaint {
    search_match(state, selected, shared_view(root, &layers(state)))
}

fn search_match(
    state: &EditorState,
    selected: bool,
    modules: impl Iterator<Item = ViewPaint> + Clone,
) -> MatchPaint {
    let role = if selected {
        MatchPaintRole::SelectedSearchMatch
    } else {
        MatchPaintRole::SearchMatch
    };
    let declared = resolve_match_paint(state, role, true, modules);
    let background = declared.background.unwrap_or_else(|| {
        stock_cascade::find_background(dark_appearance_enabled(state), selected)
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
    selection_match(state, inside_find, local_view(&layers(state)))
}

/// Like [`selection_match_paint`], but use the shared order in `root` for
/// competing fills and outlines. A fragment inside a Find mark still has a
/// transparent fill. Mount the editor before querying.
#[must_use]
pub fn selection_match_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    inside_find: bool,
) -> MatchPaint {
    selection_match(state, inside_find, shared_view(root, &layers(state)))
}

fn selection_match(
    state: &EditorState,
    inside_find: bool,
    modules: impl Iterator<Item = ViewPaint> + Clone,
) -> MatchPaint {
    let declared = resolve_match_paint(state, MatchPaintRole::SelectionMatch, true, modules);
    let background = if inside_find {
        TRANSPARENT
    } else {
        declared
            .background
            .unwrap_or(stock_cascade::SELECTION_MATCH_BACKGROUND)
    };
    MatchPaint {
        background: Some(background),
        ..declared
    }
}

/// Resolve the paint of an existing stock bracket mark. Pass `matched` for
/// `.cm-matchingBracket` and `focused` when the editor has focus.
///
/// With focus, the first focused background declaration wins, including
/// stock bracket matching at lowest precedence. A general outline still
/// applies unless a focused declaration changes or hides it. Without focus,
/// only general declarations apply. If no extension supplies a focused fill,
/// use the stock color, even for a host-supplied bracket mark.
/// This query does not produce bracket marks or set focus.
#[must_use]
pub fn bracket_match_paint(state: &EditorState, matched: bool, focused: bool) -> MatchPaint {
    let context = state.context();
    let mut paint = context
        .facet(&VIEW)
        .expect("static view facet")
        .matches
        .resolve_bracket(matched, focused);
    if focused {
        paint.background = context
            .facet(&FOCUSED_BRACKET_BACKGROUNDS)
            .expect("static bracket facet")
            .get(matched)
            .or(paint.background);
    }
    paint
}

/// Like [`bracket_match_paint`], but resolve fills and outlines in the shared
/// order in `root`. Mount the editor before querying. Focused declarations
/// still take precedence over general declarations.
#[must_use]
pub fn bracket_match_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    matched: bool,
    focused: bool,
) -> MatchPaint {
    let mut paint = bracket_match_paint(state, matched, focused);
    let layers = layers(state);
    let stock = FocusedBracketBackgrounds::STOCK
        .get(matched)
        .filter(|_| focused)
        .map(|fill| (BasePaint::Brackets, fill));
    paint.background = stock_cascade::color_from(
        shared_view(root, &layers),
        bracket_fill_property(matched, focused),
        stock,
    )
    .or(paint.background);
    paint.outline = stock_cascade::bracket_outline(mounted_view(root, &layers), matched, focused);
    paint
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

/// Mount an editor's typed syntax and stock view modules when it joins the
/// root. Use one root per independent paint surface, not one per editor.
pub fn mount_highlight_root(root: &mut HighlightPaintRoot<'static>, state: &EditorState) {
    paint_configuration(state).mount(root);
}

/// Update the root after a change to one editor's state. A change to the
/// ordered module list, including a theme move relative to a syntax module,
/// remounts that list. The same list does not remount, even if a peer changed
/// paint order in the root. Document and appearance alone are not modules.
pub fn update_highlight_root(
    root: &mut HighlightPaintRoot<'static>,
    before: &EditorState,
    after: &EditorState,
) {
    paint_configuration(after).update(root, &paint_configuration(before));
}

fn paint_configuration(state: &EditorState) -> PaintConfiguration {
    PaintConfiguration {
        paint: stock_cascade::layers(state),
        syntax: state
            .context()
            .facet(&HIGHLIGHTS)
            .expect("static highlight facet"),
    }
}

/// Read the installed layers in extension precedence order and their native
/// appearance. Pass them to [`language::highlighting_for`] for per-state paint.
/// For shared paint order, call [`mount_highlight_root`] when an editor joins
/// and [`update_highlight_root`] after a state update. Use the current layers
/// and appearance to resolve a span with [`HighlightPaintRoot::highlighting_for`].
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
