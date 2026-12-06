use codemirror_view::view::stock_paint::{FocusOutlineStroke, PAINT_LAYERS, PaintLayer, ViewPaint};

use crate::{EditorState, Extension, language::HighlightPaintRoot};

use super::{Color, Stroke, rgb, stock_cascade};

/// Paint for an outline around the editor root, outside its layout box.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusOutline {
    /// Draw no editor root outline.
    Hidden,
    Dotted(Stroke),
    Solid(Stroke),
}

const STOCK: FocusOutline = FocusOutline::Dotted(Stroke {
    width_px: 1,
    color: rgb(0x212121),
});

pub(super) fn focus_outline_layer(outline: FocusOutline) -> PaintLayer {
    let stroke = match outline {
        FocusOutline::Hidden => FocusOutlineStroke::Hidden,
        FocusOutline::Dotted(stroke) => {
            FocusOutlineStroke::Dotted(stroke.width_px, stroke.color.rgba32())
        }
        FocusOutline::Solid(stroke) => {
            FocusOutlineStroke::Solid(stroke.width_px, stroke.color.rgba32())
        }
    };
    PaintLayer::View(ViewPaint::focus_outline(stroke))
}

/// Set the outline for the focused editor root (`&.cm-focused`).
/// The first declaration in extension precedence order wins. `Hidden`
/// replaces the stock outline; if you use it, provide another visible focus
/// indicator. This extension does not change focus or appearance.
pub fn override_editor_focus_outline(outline: FocusOutline) -> Extension {
    PAINT_LAYERS.of(focus_outline_layer(outline))
}

/// Resolve the editor root outline. Pass `focused` when the editor content
/// has focus, not when a panel control or other widget has focus.
///
/// Without a host declaration, the focused outline is one dotted pixel in
/// `#212121` in light, dark, and One Dark appearance. The stock outline has
/// no offset. This query does not model native focus rings on controls,
/// arbitrary CSS outlines, or forced colors. The host owns focus and drawing.
#[must_use]
pub fn editor_focus_outline(state: &EditorState, focused: bool) -> FocusOutline {
    editor_focus_outline_from(
        focused,
        stock_cascade::local_view(&stock_cascade::layers(state)),
    )
}

/// Like [`editor_focus_outline`], with the paint order of the mounted root.
/// A peer editor's declaration applies only if this editor installed it too.
#[must_use]
pub fn editor_focus_outline_in_root(
    root: &HighlightPaintRoot<'_>,
    state: &EditorState,
    focused: bool,
) -> FocusOutline {
    editor_focus_outline_from(
        focused,
        stock_cascade::mounted_view(root, &stock_cascade::layers(state)),
    )
}

pub(super) fn editor_focus_outline_from(
    focused: bool,
    mut layers: impl Iterator<Item = ViewPaint>,
) -> FocusOutline {
    if !focused {
        return FocusOutline::Hidden;
    }
    let stroke = |width_px, rgba| Stroke {
        width_px,
        color: Color::from_rgba32(rgba),
    };
    layers
        .find_map(|layer| {
            let ViewPaint::FocusOutline(rule) = layer else {
                return None;
            };
            Some(match rule.stroke {
                FocusOutlineStroke::Hidden => FocusOutline::Hidden,
                FocusOutlineStroke::Dotted(width, rgba) => {
                    FocusOutline::Dotted(stroke(width, rgba))
                }
                FocusOutlineStroke::Solid(width, rgba) => FocusOutline::Solid(stroke(width, rgba)),
            })
        })
        .unwrap_or(STOCK)
}
