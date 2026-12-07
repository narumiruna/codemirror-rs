use codemirror_state::utf16::Facet;
use codemirror_view::view::utf16::decorations::DecorationSet;
use gpui::{AnyElement, App, Bounds, Pixels, Window};
use std::any::Any;
mod mounted;
pub(crate) use mounted::WidgetTree;
use std::sync::{Arc, LazyLock};

/// An immutable description of an inline or block widget. The same handle
/// survives mapping. A replacement description can have different dimensions.
pub trait NativeWidget: Any + Send + Sync {
    fn measure(&self, available: f32) -> [f32; 2];
    /// Height of a block widget before it is measured in a rendered region.
    fn estimated_height(&self) -> Option<f32> {
        None
    }
    /// A new description of the same concrete type can keep this body
    /// without an update when all rendering and event behavior is equal.
    fn equivalent(&self, _other: &dyn NativeWidget) -> bool {
        false
    }
    /// Use a canvas body when `mount` returns `None`.
    fn paint(&self, _bounds: Bounds<Pixels>, _window: &mut Window) {}
    fn mount(&self, _window: &mut Window, _cx: &mut App) -> Option<Box<dyn MountedWidget>> {
        None
    }
}

/// Per-occurrence host state, confined to the UI thread. Drop releases it
/// when a widget leaves the rendered document or the editor is destroyed.
/// Return false from `update` to replace the mounted instance.
pub trait MountedWidget {
    fn element(&mut self, window: &mut Window, cx: &mut App) -> AnyElement;
    fn update(&mut self, _next: &dyn NativeWidget, _window: &mut Window, _cx: &mut App) -> bool {
        false
    }
}
#[derive(Clone)]
pub struct Widget(Arc<dyn NativeWidget>);
impl Widget {
    pub fn new(w: impl NativeWidget) -> Self {
        Self(Arc::new(w))
    }
    pub(crate) fn estimated_height(&self, fallback: f32) -> f32 {
        self.0
            .estimated_height()
            .filter(|h| h.is_finite() && *h >= 0.)
            .unwrap_or(fallback)
    }
    pub(crate) fn measure(&self, width: f32) -> [f32; 2] {
        self.0.measure(width)
    }
    pub(crate) fn paint(&self, b: Bounds<Pixels>, w: &mut Window) {
        self.0.paint(b, w);
    }
}
impl PartialEq for Widget {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.as_ref().type_id() == other.0.as_ref().type_id()
                && self.0.equivalent(other.0.as_ref()))
    }
}

/// The direct decoration sets of a mounted editor, in extension precedence order.
/// Static inputs and state-field providers share this facet across editor instances.
pub static DECORATIONS: LazyLock<Facet<DecorationSet<Widget>, Vec<DecorationSet<Widget>>>> =
    LazyLock::new(Facet::collect);
