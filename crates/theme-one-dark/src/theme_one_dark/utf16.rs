//! One Dark's typed view colors and syntax highlighter for lossless states.
//!
//! The host selects visible syntax scopes and draws the editor. The installed
//! view style supplies the pinned theme's roles, not arbitrary CSS or a native
//! renderer. Keep the view theme and syntax highlighter independent.

use std::sync::{Arc, LazyLock};

use codemirror_state::utf16::{EditorState, Extension, Facet};
use codemirror_view::view::{
    gutters::GutterSide,
    panels::PanelPlacement,
    stock_paint::{PaintLayer, ViewPaint, utf16::PAINT_LAYERS as PAINT},
    utf16::selection_layers::{SelectionPlatform, installed_draw_config},
};

use crate::language::{
    self, HighlightContext, HighlightLayer, HighlightPaintRoot, HighlightProperties, HighlightTag,
    HighlightTheme,
};

use super::{
    FramedSurfaceStyle, GutterStyle, SurfaceStyle,
    focus_outline::{editor_focus_outline_from, focus_outline_layer},
    install::{gutter_style_from, panel_style_from, text_field_style_from, tooltip_surface},
    selection::{
        drop_cursor_color_from, focused_content_paint_from, native_selection_background_from,
        selection_paint_from,
    },
    stock_cascade::{self, PaintConfiguration, local_view, shared_view},
    view_colors::{ViewColorLayer, ViewColors},
};

pub use codemirror_view::view::utf16::{dark_appearance, dark_appearance_enabled};

pub use super::{
    COLOR, Color, EditorSurfaceColors, FocusOutline, FocusedContentPaint, NativeSelectionTarget,
    ONE_DARK_HIGHLIGHT_STYLE, ONE_DARK_THEME, SelectionPaint, ViewColorProperty, ViewColorRole,
    ViewStyle,
};

mod stock;
pub use stock::*;

const VIEW: PaintLayer = PaintLayer::View(ViewPaint::OneDark);
static HIGHLIGHTS: LazyLock<Facet<HighlightLayer<'static>, Vec<HighlightLayer<'static>>>> =
    LazyLock::new(Facet::collect);
static COLORS: LazyLock<Facet<ViewColorLayer, ViewColors>> = LazyLock::new(|| {
    Facet::new(|layers: &[&ViewColorLayer]| {
        let mut colors = ViewColors::default();
        for layer in layers {
            colors.add_layer(**layer);
        }
        colors
    })
});
static THEME: LazyLock<Extension> =
    LazyLock::new(|| Extension::group([PAINT.of(VIEW), dark_appearance()]));
static HIGHLIGHTING: LazyLock<Extension> =
    LazyLock::new(|| highlight_layer(HighlightLayer::Active(ONE_DARK_HIGHLIGHT_STYLE)));

/// Install stock One Dark view paint and request dark appearance.
pub fn one_dark_theme() -> Extension {
    THEME.clone()
}

/// Install the One Dark syntax highlighter without changing appearance.
pub fn one_dark_highlighting() -> Extension {
    HIGHLIGHTING.clone()
}

/// Install both independent parts of the One Dark extension.
pub fn one_dark() -> Extension {
    Extension::group([one_dark_theme(), one_dark_highlighting()])
}

/// Read the stock declarations when the One Dark view theme is installed.
/// This does not resolve the host's custom view roles or inherited paint.
pub fn view_style(state: &EditorState) -> Option<&'static ViewStyle> {
    layers(state).contains(&VIEW).then_some(&ONE_DARK_THEME)
}

/// Set either editor surface color. The first declaration for each color
/// wins in extension precedence order. This does not change appearance.
pub fn override_editor_surface(colors: EditorSurfaceColors) -> Extension {
    Extension::group(stock_cascade::surface_layers(colors).map(|layer| PAINT.of(layer)))
}

/// Read the editor surface colors after applying the installed layers.
pub fn editor_surface_colors(state: &EditorState) -> EditorSurfaceColors {
    stock_cascade::editor_surface(local_view(&layers(state)))
}

/// Resolve surface colors after other editors have mounted in the same root.
pub fn editor_surface_colors_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
) -> EditorSurfaceColors {
    stock_cascade::editor_surface(shared_view(root, &layers(state)))
}

/// Resolve gutter wrapper and active cell colors and physical separator edges.
#[must_use]
pub fn gutter_style(state: &EditorState, side: GutterSide) -> GutterStyle {
    gutter_style_from(
        dark_appearance_enabled(state),
        side,
        local_view(&layers(state)),
    )
}

/// Resolve wrapper and cell declarations in the shared paint root.
#[must_use]
pub fn gutter_style_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    side: GutterSide,
) -> GutterStyle {
    gutter_style_from(
        dark_appearance_enabled(state),
        side,
        stock_cascade::mounted_view(root, &layers(state)),
    )
}

/// Resolve the colors and connecting border of a top or bottom panel group.
#[must_use]
pub fn panel_style(state: &EditorState, placement: PanelPlacement) -> FramedSurfaceStyle {
    let paint = layers(state);
    panel_style_from(
        dark_appearance_enabled(state),
        paint.contains(&VIEW),
        &colors(state),
        placement,
        local_view(&paint),
    )
}

/// Resolve panel paint after a peer changes mounted declaration order.
#[must_use]
pub fn panel_style_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    placement: PanelPlacement,
) -> FramedSurfaceStyle {
    let paint = layers(state);
    panel_style_from(
        dark_appearance_enabled(state),
        paint.contains(&VIEW),
        &colors(state),
        placement,
        stock_cascade::mounted_view(root, &paint),
    )
}

/// Resolve a stock panel text field. Pass the immediate parent's colors,
/// including a transparent background when only an ancestor paints the fill.
#[must_use]
pub fn text_field_style(state: &EditorState, parent: SurfaceStyle) -> FramedSurfaceStyle {
    text_field_style_from(dark_appearance_enabled(state), parent)
}

/// Resolve ordinary tooltip colors, including inherited light tooltip text.
#[must_use]
pub fn tooltip_surface_colors(state: &EditorState, inherited_foreground: Color) -> SurfaceStyle {
    tooltip_surface(
        dark_appearance_enabled(state),
        inherited_foreground,
        local_view(&layers(state)),
    )
}

/// Resolve tooltip declarations and inherited editor text in the same root.
#[must_use]
pub fn tooltip_surface_colors_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    inherited_foreground: Color,
) -> SurfaceStyle {
    tooltip_surface(
        dark_appearance_enabled(state),
        inherited_foreground,
        stock_cascade::mounted_view(root, &layers(state)),
    )
}

/// Resolve draw-selection and native caret paint. The host supplies focus,
/// platform, and geometry. This does not install selection rendering.
pub fn selection_paint(
    state: &EditorState,
    focused: bool,
    platform: SelectionPlatform,
) -> SelectionPaint {
    selection_paint_from(
        dark_appearance_enabled(state),
        installed_draw_config(state).is_some(),
        focused,
        platform,
        local_view(&layers(state)),
    )
}

/// Like [`selection_paint`], with the shared root's paint order.
pub fn selection_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    focused: bool,
    platform: SelectionPlatform,
) -> SelectionPaint {
    selection_paint_from(
        dark_appearance_enabled(state),
        installed_draw_config(state).is_some(),
        focused,
        platform,
        shared_view(root, &layers(state)),
    )
}

/// Resolve the native selection fill by target without requiring a renderer.
/// See [`super::native_selection_background`] for the selector boundaries.
#[must_use]
pub fn native_selection_background(
    state: &EditorState,
    platform: SelectionPlatform,
    target: NativeSelectionTarget,
) -> Option<Color> {
    native_selection_background_from(
        installed_draw_config(state).is_some(),
        platform,
        target,
        local_view(&layers(state)),
    )
}

/// Like [`native_selection_background`], with the shared root's paint order.
#[must_use]
pub fn native_selection_background_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    platform: SelectionPlatform,
    target: NativeSelectionTarget,
) -> Option<Color> {
    native_selection_background_from(
        installed_draw_config(state).is_some(),
        platform,
        target,
        shared_view(root, &layers(state)),
    )
}

/// Resolve native selection and caret paint for a separately focused control.
/// See [`super::focused_content_paint`] for the platform-specific behavior.
#[must_use]
pub fn focused_content_paint(
    state: &EditorState,
    platform: SelectionPlatform,
    system_selection: Color,
) -> FocusedContentPaint {
    focused_content_paint_from(
        dark_appearance_enabled(state),
        installed_draw_config(state).is_some(),
        platform,
        system_selection,
        local_view(&layers(state)),
    )
}

/// Like [`focused_content_paint`], with the shared root's paint order.
#[must_use]
pub fn focused_content_paint_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    platform: SelectionPlatform,
    system_selection: Color,
) -> FocusedContentPaint {
    focused_content_paint_from(
        dark_appearance_enabled(state),
        installed_draw_config(state).is_some(),
        platform,
        system_selection,
        shared_view(root, &layers(state)),
    )
}

/// Set the focused editor root outline without changing focus or appearance.
/// See [`super::override_editor_focus_outline`] for the paint and focus policy.
pub fn override_editor_focus_outline(outline: FocusOutline) -> Extension {
    PAINT.of(focus_outline_layer(outline))
}

/// Resolve paint for the editor root. Pass `true` only when its content is focused.
#[must_use]
pub fn editor_focus_outline(state: &EditorState, focused: bool) -> FocusOutline {
    editor_focus_outline_from(focused, local_view(&layers(state)))
}

/// Like [`editor_focus_outline`], with the paint order of the mounted root.
#[must_use]
pub fn editor_focus_outline_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    focused: bool,
) -> FocusOutline {
    editor_focus_outline_from(focused, stock_cascade::mounted_view(root, &layers(state)))
}

/// Resolve the existing drop cursor's left border without installing tracking.
pub fn drop_cursor_color(state: &EditorState) -> Color {
    drop_cursor_color_from(local_view(&layers(state)))
}

/// Like [`drop_cursor_color`], with the shared root's paint order.
pub fn drop_cursor_color_in_root(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Color {
    drop_cursor_color_from(shared_view(root, &layers(state)))
}

/// Set one role color without installing a theme or creating the role.
/// The first rule for the same role and property wins.
pub fn override_view_color(
    role: ViewColorRole,
    property: ViewColorProperty,
    color: Color,
) -> Extension {
    if let Some(key) = stock_cascade::view_property(role, property) {
        PAINT.of(stock_cascade::color_layer(key, color))
    } else {
        COLORS.of(ViewColorLayer(role, property, color))
    }
}

/// Read the winning typed declaration, not inherited or stock base paint.
/// Focused selections and placed panels take priority over general roles.
pub fn view_color(
    state: &EditorState,
    role: ViewColorRole,
    property: ViewColorProperty,
) -> Option<Color> {
    stock_cascade::declared_color(&colors(state), local_view(&layers(state)), role, property)
}

/// Like [`view_color`], but use mounted order for editor surface, caret,
/// cursor, selection, panel, active-line, fold, tooltip, arrow, selected
/// completion, gutter wrapper, and active gutter fill declarations.
/// Host-only role/property pairs use local precedence. Call
/// [`mount_highlight_root`] and [`update_highlight_root`] to keep that order current.
pub fn view_color_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    role: ViewColorRole,
    property: ViewColorProperty,
) -> Option<Color> {
    stock_cascade::declared_color(
        &colors(state),
        shared_view(root, &layers(state)),
        role,
        property,
    )
}

/// Register a typed syntax highlight layer in extension order.
pub fn highlight_layer(layer: HighlightLayer<'static>) -> Extension {
    Extension::group([HIGHLIGHTS.of(layer), PAINT.of(PaintLayer::Syntax)])
}

/// Read the installed syntax layers and appearance for local or shared paint.
pub fn highlight_configuration(
    state: &EditorState,
) -> (Arc<Vec<HighlightLayer<'static>>>, HighlightTheme) {
    let layers = state.facet(&HIGHLIGHTS).expect("static highlight facet");
    let appearance = if dark_appearance_enabled(state) {
        HighlightTheme::Dark
    } else {
        HighlightTheme::Light
    };
    (layers, appearance)
}

/// Resolve syntax properties in the current lossless state. Use the syntax
/// root's scope and language identity in `context` when they are known.
pub fn highlighting_for_context(
    state: &EditorState,
    tags: &[HighlightTag],
    context: Option<HighlightContext>,
) -> HighlightProperties {
    let (layers, appearance) = highlight_configuration(state);
    language::highlighting_for_context(&layers, tags, context, appearance)
}

/// Mount an editor's syntax and stock theme modules when it joins the root.
pub fn mount_highlight_root(root: &mut HighlightPaintRoot<'static>, state: &EditorState) {
    paint_configuration(state).mount(root);
}

/// Update a shared root after an accepted state update. Remount if the
/// ordered module list changes, including a theme move relative to syntax.
/// An identical list does not remount.
pub fn update_highlight_root(
    root: &mut HighlightPaintRoot<'static>,
    before: &EditorState,
    after: &EditorState,
) {
    paint_configuration(after).update(root, &paint_configuration(before));
}

fn paint_configuration(state: &EditorState) -> PaintConfiguration {
    PaintConfiguration {
        paint: layers(state),
        syntax: state.facet(&HIGHLIGHTS).expect("static highlight facet"),
    }
}

fn colors(state: &EditorState) -> Arc<ViewColors> {
    state.facet(&COLORS).expect("static color facet")
}

fn layers(state: &EditorState) -> Arc<Vec<PaintLayer>> {
    state.facet(&PAINT).expect("static paint facet")
}
