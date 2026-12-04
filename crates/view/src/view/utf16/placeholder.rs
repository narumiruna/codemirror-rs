use std::sync::{Arc, LazyLock};

use codemirror_state::{
    ConfigurationError,
    utf16::{EditorState, Extension, Facet, UnitRange},
};

use super::decorations::{Decoration, DecorationSet, WidgetSpec};

type Label = Arc<[u16]>;

#[derive(Clone)]
struct Placeholder {
    label: Label,
    widget: Option<Decoration<Label>>,
}

static PLACEHOLDERS: LazyLock<Facet<Placeholder, Vec<Placeholder>>> = LazyLock::new(Facet::collect);

/// Install a plain-text placeholder without converting its UTF-16 units.
/// An empty label sets the accessibility value but adds no widget. Cloning
/// the returned extension does not register another placeholder.
pub fn placeholder_extension(label: impl Into<Arc<[u16]>>) -> Extension {
    let label = label.into();
    let widget = (!label.is_empty()).then(|| {
        Decoration::widget(
            label.clone(),
            WidgetSpec {
                side: 1,
                ..WidgetSpec::default()
            },
        )
    });
    PLACEHOLDERS.of(Placeholder { label, widget })
}

/// A label for the host's accessible editor and the separate widget sets in
/// precedence order. Hosts draw the widgets without pointer events and hide
/// them from accessibility. The widgets do not contribute document units.
#[derive(Debug)]
pub struct PlaceholderProjection {
    pub aria_placeholder: Option<Arc<[u16]>>,
    pub widgets: Vec<DecorationSet<Arc<[u16]>>>,
}

/// Read the first label even for a nonempty document. Project nonempty
/// placeholder widgets only while the editor document has no units.
pub fn placeholder_projection(
    state: &EditorState,
) -> Result<PlaceholderProjection, ConfigurationError> {
    let labels = state.facet(&PLACEHOLDERS)?;
    let widgets = if state.text().is_empty() {
        labels
            .iter()
            .filter_map(|entry| entry.widget.clone())
            .map(|widget| {
                DecorationSet::new(state.text(), vec![UnitRange::new(0, 0, widget)], false)
                    .expect("placeholder widget at document start")
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(PlaceholderProjection {
        aria_placeholder: labels.first().map(|entry| entry.label.clone()),
        widgets,
    })
}
