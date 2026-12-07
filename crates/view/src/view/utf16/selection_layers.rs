//! Cursor and selection markers with host geometry in lossless UTF-16 units.

use std::sync::{Arc, LazyLock};

use codemirror_state::utf16::{EditorState, Extension, Facet, SelectionRange, StateField};

use super::super::selection_layers::{
    DrawConfig, LayerInput, resolve_draw_config, resolve_layers, resolve_markers, stock_layer,
};

pub use super::super::selection_layers::{
    DrawSelectionConfig, DrawSelectionMarkers, DrawSelectionOptions, LayerConfig, LayerKind,
    LayerMetadata, LayerRect, RectangleMarker, SelectionGeometry, SelectionPlatform,
};
pub use super::crosshair::{CrosshairInput, crosshair_cursor_active, crosshair_cursor_extension};
pub use super::rectangle::{
    CrosshairCursor, CrosshairModifier, RectangleHit, RectangleStartEvent, RectangularSelection,
    RectangularSelectionFilter, RectangularSelectionOptions, crosshair_cursor,
    rectangular_selection,
};

static DRAW_OPTIONS: LazyLock<Facet<DrawSelectionOptions, DrawConfig>> =
    LazyLock::new(|| Facet::new(resolve_draw_config));
static DRAW_CONFIG: LazyLock<StateField<DrawSelectionConfig>> = LazyLock::new(|| {
    // A filter can read fields before a command's proposed selection is
    // adoptable. Drawing options do not depend on that geometry.
    StateField::define_candidate_shared(
        |state| (*state.facet(&DRAW_OPTIONS)?).map(Arc::new),
        |_, update| (*update.state().facet(&DRAW_OPTIONS)?).map(Arc::new),
        Default::default(),
    )
});
static LAYERS: LazyLock<Facet<LayerInput, Vec<LayerInput>>> = LazyLock::new(Facet::collect);

/// Register the cursor and selection layers without a renderer. Conflicting
/// explicit `ios_selection_handles` values reject the resulting state.
pub fn draw_selection(options: DrawSelectionOptions) -> Extension {
    static DRAW_LAYERS: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            LAYERS.of(stock_layer(LayerKind::Cursor, true, "cm-cursorLayer")),
            LAYERS.of(stock_layer(
                LayerKind::Selection,
                false,
                "cm-selectionLayer",
            )),
        ])
    });
    Extension::group([
        DRAW_OPTIONS.of(options),
        Extension::from(&*DRAW_CONFIG),
        DRAW_LAYERS.clone(),
    ])
}

pub fn installed_draw_config(state: &EditorState) -> Option<DrawSelectionConfig> {
    state
        .context()
        .field(&DRAW_CONFIG)
        .expect("valid selection drawing field")
        .map(|config| *config)
}

/// Return stock defaults when drawing is not installed.
pub fn get_draw_selection_config(state: &EditorState) -> DrawSelectionConfig {
    installed_draw_config(state).unwrap_or_default()
}

/// Register metadata for a layer that the host paints separately.
pub fn layer(config: LayerConfig) -> Extension {
    LAYERS.of((LayerKind::Custom, config))
}

/// Return the configured layers in extension precedence order.
pub fn layer_metadata(state: &EditorState) -> Vec<LayerMetadata> {
    resolve_layers(
        &state
            .context()
            .facet(&LAYERS)
            .expect("valid layer metadata"),
    )
}

/// Ask the host for marker geometry for a range. Endpoints are code units,
/// including inside surrogate pairs. No geometry is inferred from text.
pub fn rectangle_markers_for_range(
    geometry: &mut impl SelectionGeometry,
    class: &str,
    range: SelectionRange,
) -> Vec<RectangleMarker> {
    RectangleMarker::for_offsets(geometry, class, range.from()..range.to(), range.assoc())
}

/// Compute markers from the supplied measurements. The host supplies focus,
/// blink animation, clipping, and platform drawing. It receives exact unit
/// offsets, not byte or scalar indices. Missing measurements omit markers.
pub fn draw_selection_markers(
    state: &EditorState,
    platform: SelectionPlatform,
    geometry: &mut impl SelectionGeometry,
) -> Option<DrawSelectionMarkers> {
    let config = installed_draw_config(state)?;
    let selection = state.selection();
    Some(resolve_markers(
        config,
        selection.main_index(),
        selection
            .ranges()
            .iter()
            .map(|r| (r.from()..r.to(), r.head(), r.assoc())),
        platform,
        geometry,
    ))
}
