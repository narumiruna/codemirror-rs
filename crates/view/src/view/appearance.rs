use std::sync::LazyLock;

use crate::{EditorState, Extension, Facet};

static APPEARANCE: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|inputs| !inputs.is_empty()));
static DARK: LazyLock<Extension> = LazyLock::new(|| APPEARANCE.of(()));

/// Request dark base paint without installing theme declarations or highlights.
/// The appearance is dark while at least one request is present.
pub fn dark_appearance() -> Extension {
    DARK.clone()
}

/// Read the editor's appearance request for stock view paint.
pub fn dark_appearance_enabled(state: &EditorState) -> bool {
    *state
        .context()
        .facet(&APPEARANCE)
        .expect("static appearance facet")
}
