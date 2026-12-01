use std::sync::LazyLock;

use crate::{EditorState, Extension, Facet};

use super::{Stroke, rgb};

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

static FOCUS_OUTLINE: LazyLock<Facet<FocusOutline, FocusOutline>> =
    LazyLock::new(|| Facet::new(|layers| layers.first().map_or(STOCK, |outline| **outline)));

/// Set the outline for the focused editor root (`&.cm-focused`).
/// The first declaration in extension precedence order wins. `Hidden`
/// replaces the stock outline; if you use it, provide another visible focus
/// indicator. This extension does not change focus or appearance.
pub fn override_editor_focus_outline(outline: FocusOutline) -> Extension {
    FOCUS_OUTLINE.of(outline)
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
    if !focused {
        return FocusOutline::Hidden;
    }
    *state
        .context()
        .facet(&FOCUS_OUTLINE)
        .expect("static focus outline facet")
}
