use codemirror_view::{
    selection_layers::{SelectionPlatform, installed_draw_config},
    stock_paint::{PaintProperty, ViewPaint},
};

use crate::{EditorState, language::HighlightPaintRoot};

use super::{
    Color, TRANSPARENT, ViewColorProperty, ViewColorRole, dark_appearance_enabled, rgb,
    stock_cascade::{color_from, layers, local_view, mounted_view},
    view_color,
};

/// Resolve the left border color of an existing drag-and-drop insertion cursor.
/// One Dark and host declarations take precedence over the stock black color.
/// The fallback stays black in both appearances, unlike the drawn text caret.
/// This query does not install tracking or decide marker geometry or visibility.
/// Use [`codemirror_view::selection_layers::drop_cursor_marker`] for the marker.
#[must_use]
pub fn drop_cursor_color(state: &EditorState) -> Color {
    drop_cursor_color_from(local_view(&layers(state)))
}

/// Like [`drop_cursor_color`], but use the mounted root order for the stroke color.
#[must_use]
pub fn drop_cursor_color_in_root(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Color {
    drop_cursor_color_from(mounted_view(root, &layers(state)))
}

pub(super) fn drop_cursor_color_from(paint: impl Iterator<Item = ViewPaint>) -> Color {
    color_from(paint, PaintProperty::DropCursorLeft, None).unwrap_or(rgb(0x000000))
}

/// Resolve the fill of an existing iOS selection handle and its knob.
/// Both use the editor's text color, not the caret or selection background.
/// Pass the host's inherited text color if the editor does not set one.
/// This does not install handles or decide their visibility or geometry.
/// Use [`codemirror_view::selection_layers::draw_selection_markers`] for markers.
#[must_use]
pub fn selection_handle_color(state: &EditorState, inherited_foreground: Color) -> Color {
    view_color(state, ViewColorRole::Editor, ViewColorProperty::Foreground)
        .unwrap_or(inherited_foreground)
}

/// Resolved paint for the native editor content and the `drawSelection` layers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectionPaint {
    /// Background for drawn selection rectangles. `None` if drawing is not installed.
    pub drawn_selection: Option<Color>,
    /// Color for drawn carets. `None` if drawing is not installed or the view is blurred.
    pub drawn_cursor: Option<Color>,
    /// Caret color for native editor content. Transparent when drawing is installed.
    pub native_caret: Color,
    /// Native selection background. `None` leaves it to the host. A transparent
    /// value suppresses native paint when the main selection is drawn instead.
    pub native_selection: Option<Color>,
}

/// Resolve selection and caret paint for editor content, not embedded controls.
/// Use the current focus and the same platform as `draw_selection_markers`.
/// When focused, the `FocusedSelection` declaration (including One Dark) or
/// the stock focused fill wins over any general `Selection` declaration.
/// On iOS the native main selection stays visible with `drawSelection` installed.
/// This query does not produce markers or decide caret blink, geometry, or whether
/// the platform shows a native caret in the current focus state.
#[must_use]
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

/// Like [`selection_paint`], but use the mounted root order for the caret
/// colors and selection fills. Focus, the draw-selection extension, and
/// platform suppression still belong to this editor.
#[must_use]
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
        mounted_view(root, &layers(state)),
    )
}

pub(super) fn selection_paint_from(
    dark: bool,
    drawn: bool,
    focused: bool,
    platform: SelectionPlatform,
    paint: impl Iterator<Item = ViewPaint> + Clone,
) -> SelectionPaint {
    use PaintProperty::{
        ContentCaret, CursorLeft, FocusedSelectionFill, NativeSelectionFill, SelectionFill,
    };

    let color = |property| color_from(paint.clone(), property, None);
    SelectionPaint {
        drawn_selection: drawn.then(|| {
            let (property, base) = match (focused, dark) {
                (false, false) => (SelectionFill, 0xd9d9d9),
                (false, true) => (SelectionFill, 0x222222),
                (true, false) => (FocusedSelectionFill, 0xd7d4f0),
                (true, true) => (FocusedSelectionFill, 0x223333),
            };
            color(property).unwrap_or(rgb(base))
        }),
        drawn_cursor: (drawn && focused)
            .then(|| color(CursorLeft).unwrap_or(rgb(if dark { 0xdddddd } else { 0x000000 }))),
        native_caret: if drawn {
            TRANSPARENT
        } else {
            color(ContentCaret).unwrap_or(rgb(if dark { 0xffffff } else { 0x000000 }))
        },
        native_selection: if drawn && platform != SelectionPlatform::Ios {
            Some(TRANSPARENT)
        } else {
            color(NativeSelectionFill)
        },
    }
}
