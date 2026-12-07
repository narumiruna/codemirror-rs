//! Native render callbacks. CSS class rules become style callbacks and DOM
//! children become GPUI elements. Callbacks run on the window thread.
use codemirror_rs::{
    autocomplete::utf16::PickedCompletion,
    utf16::{EditorState, Extension, Facet, view::EditorView},
};
use gpui::{AnyElement, Bounds, Div, Pixels, Point};
use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

pub type TooltipStyle = Arc<dyn Fn(&EditorState, Div) -> Div + Send + Sync>;
pub type OptionStyle = Arc<dyn Fn(&PickedCompletion, Div) -> Div + Send + Sync>;
/// A rendered option fragment and its contribution to the option's name.
/// Use an empty string for decorative or accessibility-hidden content.
/// Include significant spaces as for an inline text alternative.
pub struct OptionFragment {
    pub element: AnyElement,
    pub accessible_text: String,
}

pub type OptionContent = Arc<
    dyn Fn(&PickedCompletion, &EditorView, &[Range<usize>]) -> Option<OptionFragment> + Send + Sync,
>;
pub type SectionHeader = Arc<dyn Fn(&[u16]) -> Option<AnyElement> + Send + Sync>;
pub type InfoPosition = Arc<dyn Fn(InfoBounds) -> Point<Pixels> + Send + Sync>;

#[derive(Clone, Copy)]
pub struct InfoBounds {
    pub list: Bounds<Pixels>,
    pub option: Bounds<Pixels>,
    pub info: Bounds<Pixels>,
    pub space: Bounds<Pixels>,
}

#[derive(Clone, Default)]
pub struct CompletionAppearance {
    pub tooltip_style: Option<TooltipStyle>,
    pub option_style: Option<OptionStyle>,
    /// Ascending positions; stock icon = 20, label = 50, detail = 80. Custom
    /// children at the same position precede the stock child.
    pub add_to_options: Vec<(i32, OptionContent)>,
    pub section_header: Option<SectionHeader>,
    pub info: Option<super::InfoFactory>,
    /// Return the window coordinates at which to place the measured pane.
    pub position_info: Option<InfoPosition>,
}
static APPEARANCE: LazyLock<Facet<CompletionAppearance, Vec<CompletionAppearance>>> =
    LazyLock::new(Facet::collect);
impl CompletionAppearance {
    pub fn extension(self) -> Extension {
        APPEARANCE.of(self)
    }
}
pub(crate) fn appearance(view: &EditorView) -> Vec<CompletionAppearance> {
    view.state().facet(&APPEARANCE).unwrap_or_default().to_vec()
}
