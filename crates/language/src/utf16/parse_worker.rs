//! A view-owned idle parser. The host supplies wake delivery and clock signals;
//! the view plugin observes accepted edits, focus, selection, and geometry.

use std::sync::{Arc, Mutex};

use codemirror_state::{EditError, utf16::Extension};
use codemirror_view::view::utf16::{
    EditorView, PluginContext, ViewException, ViewPlugin, ViewPluginType, ViewUpdate,
};

/// A parser whose idle method dispatches and observes its own publication.
pub trait IdleParser: Send + Sized + 'static {
    type Ticket;
    type Step;
    type Clock<'a>;
    type Error: From<EditError>;

    /// Bind at plugin construction when the parser needs to see geometry or
    /// other updates before the host first requests a wake. Custom workers
    /// that require the full view can keep the first-poll binding instead.
    fn from_context(_context: PluginContext<'_>) -> Result<Option<Self>, EditError> {
        Ok(None)
    }
    fn bind(view: &EditorView) -> Result<Self, EditError>;
    fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError>;
    fn pending(&self) -> Option<Self::Ticket>;
    fn run(
        &mut self,
        view: &mut EditorView,
        ticket: &Self::Ticket,
        rounds: usize,
        clock: Self::Clock<'_>,
    ) -> Result<Option<Self::Step>, Self::Error>;
}

struct Instance<W>(Arc<Mutex<Option<W>>>);

impl<W: IdleParser> ViewPlugin for Instance<W> {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        if let Some(worker) = self.0.lock().unwrap().as_mut() {
            worker
                .update(update)
                .map_err(|e| ViewException::new(format!("parse worker update: {e:?}")))?;
        }
        Ok(())
    }
}

/// Install one binding per worker type. After installation, poll `pending` to
/// request a host wake and call `run` to deliver it. Do not also forward view
/// updates manually. Removing the binding drops its work with the plugin.
pub struct ParseWorker<W> {
    lookup: Box<Lookup<W>>,
    binding: Extension,
    lazy: bool,
}

type Slot<W> = Arc<Mutex<Option<W>>>;
type Lookup<W> = dyn Fn(&EditorView) -> Option<Slot<W>> + Send + Sync;

impl<W: IdleParser> Default for ParseWorker<W> {
    fn default() -> Self {
        let plugin = ViewPluginType::define(|context, _| {
            let worker = W::from_context(context)
                .map_err(|e| ViewException::new(format!("parse worker setup: {e:?}")))?;
            Ok(Instance(Arc::new(Mutex::new(worker))))
        });
        let binding = plugin.of(());
        Self {
            lookup: Box::new(move |view| view.plugin(&plugin).map(|p| p.0.clone())),
            binding,
            lazy: true,
        }
    }
}

impl<W: IdleParser> ParseWorker<W> {
    /// Bind a typed handle to an existing view service. The service must own
    /// the slot and forward updates except during the worker's own dispatch.
    pub fn shared(
        binding: Extension,
        lookup: impl Fn(&EditorView) -> Option<Arc<Mutex<Option<W>>>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            binding,
            lookup: Box::new(lookup),
            lazy: false,
        }
    }

    /// Install the parser attachment and its update listener together.
    pub fn with_syntax(&self, syntax: Extension) -> Extension {
        Extension::group([syntax, self.binding.clone()])
    }

    /// Return pending work. Bind first-poll parsers to the current view.
    pub fn pending(&self, view: &EditorView) -> Result<Option<W::Ticket>, EditError> {
        let Some(instance) = (self.lookup)(view) else {
            return Ok(None);
        };
        let mut slot = instance.lock().unwrap();
        if self.lazy && slot.is_none() {
            *slot = Some(W::bind(view)?);
        }
        Ok(slot.as_ref().and_then(W::pending))
    }

    pub fn run(
        &self,
        view: &mut EditorView,
        ticket: &W::Ticket,
        rounds: usize,
        clock: W::Clock<'_>,
    ) -> Result<Option<W::Step>, W::Error> {
        let Some(slot) = (self.lookup)(view) else {
            return Ok(None);
        };
        // The worker already observes its own synchronous dispatch. Do not
        // hold the lock or feed that update to the same worker twice. If
        // dispatch replaces the plugin, this slot belongs to the old instance.
        let Some(mut worker) = slot.lock().unwrap().take() else {
            return Ok(None);
        };
        let result = worker.run(view, ticket, rounds, clock);
        *slot.lock().unwrap() = Some(worker);
        result
    }
}
