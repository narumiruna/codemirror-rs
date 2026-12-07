use std::{any::Any, fmt, sync::Arc};

/// A diagnostic's optional native `renderMessage` callback. The producer and
/// the host agree on the host view and element types. This lets a diagnostic
/// create a native element without putting a UI toolkit in the state crate.
/// Invoke it when creating a panel row or tooltip, not on each state update.
#[derive(Clone)]
pub struct DiagnosticMessageRenderer(Arc<dyn Any + Send + Sync>);

type Render<V, E> = Box<dyn Fn(&V) -> E + Send + Sync>;

impl DiagnosticMessageRenderer {
    pub fn new<V: 'static, E: 'static>(render: impl Fn(&V) -> E + Send + Sync + 'static) -> Self {
        let callback: Render<V, E> = Box::new(render);
        Self(Arc::new(callback))
    }

    /// Return `None` if the callback targets another host. In that case
    /// display the literal diagnostic message.
    pub fn render<V: 'static, E: 'static>(&self, view: &V) -> Option<E> {
        self.0.downcast_ref::<Render<V, E>>().map(|f| f(view))
    }
}

impl fmt::Debug for DiagnosticMessageRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiagnosticMessageRenderer")
            .finish_non_exhaustive()
    }
}

impl PartialEq for DiagnosticMessageRenderer {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for DiagnosticMessageRenderer {}
