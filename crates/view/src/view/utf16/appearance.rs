use std::sync::LazyLock;

use codemirror_state::utf16::{EditorState, Extension, Facet};

static APPEARANCE: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|inputs| !inputs.is_empty()));
static DARK: LazyLock<Extension> = LazyLock::new(|| APPEARANCE.of(()));

/// Request dark base paint without installing a view theme or syntax colors.
pub fn dark_appearance() -> Extension {
    DARK.clone()
}

/// The lossless state's current stock appearance request.
pub fn dark_appearance_enabled(state: &EditorState) -> bool {
    *state.facet(&APPEARANCE).expect("static appearance facet")
}
