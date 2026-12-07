use std::{
    any::Any,
    fmt,
    sync::{Arc, LazyLock},
};

use codemirror_state::utf16::{EditorState, Extension, Facet};

use super::{
    super::events::{apply_handler_result, report_observer_result},
    TransactionStep, ViewException, ViewUpdate, Viewport,
    events::{EventHook, HostEvent, history_step},
    log_exception,
};

/// The accepted snapshot and last host geometry available at construction.
#[derive(Clone, Copy, Debug)]
pub struct PluginContext<'a> {
    pub state: &'a EditorState,
    pub viewport: &'a Viewport,
    pub focused: bool,
    pub host: &'a super::super::ViewHost,
}

/// An instance of a lossless view plugin. A failing update disables the
/// instance. The view destroys it then, or when its registration is removed.
/// Event callback errors do not disable the instance.
pub trait ViewPlugin: Send + Sync {
    fn update(&mut self, _update: &ViewUpdate) -> Result<(), ViewException> {
        Ok(())
    }

    /// Observe a routed event before any handler. Match the names of interest.
    fn observe_host_event(
        &mut self,
        _state: &EditorState,
        _event: &HostEvent<'_>,
    ) -> Result<(), ViewException> {
        Ok(())
    }

    /// Handle a routed event that has not been accepted or canceled.
    /// Match the names of interest and return `false` for other events.
    fn handle_host_event(
        &mut self,
        _state: &EditorState,
        _event: &mut HostEvent<'_>,
    ) -> Result<bool, ViewException> {
        Ok(false)
    }

    fn destroy(&mut self) -> Result<(), ViewException> {
        Ok(())
    }
}

trait BoundPlugin: ViewPlugin {
    fn value(&self) -> &dyn Any;
    fn value_mut(&mut self) -> &mut dyn Any;
}

impl<P: ViewPlugin + 'static> BoundPlugin for P {
    fn value(&self) -> &dyn Any {
        self
    }

    fn value_mut(&mut self) -> &mut dyn Any {
        self
    }
}

type Factory<A, P> = dyn Fn(PluginContext<'_>, &A) -> Result<P, ViewException> + Send + Sync;
type Create =
    dyn Fn(PluginContext<'_>) -> Result<Box<dyn BoundPlugin>, ViewException> + Send + Sync;

/// A typed definition. Each view owns its own instance of the selected binding.
pub struct ViewPluginType<A, P> {
    identity: Arc<()>,
    create: Arc<Factory<A, P>>,
}

impl<A, P> Clone for ViewPluginType<A, P> {
    fn clone(&self) -> Self {
        Self {
            identity: self.identity.clone(),
            create: self.create.clone(),
        }
    }
}

impl<A: Send + Sync + 'static, P: ViewPlugin + 'static> ViewPluginType<A, P> {
    pub fn define(
        create: impl Fn(PluginContext<'_>, &A) -> Result<P, ViewException> + Send + Sync + 'static,
    ) -> Self {
        Self {
            identity: Arc::new(()),
            create: Arc::new(create),
        }
    }

    /// Bind a constructor argument. The first binding in extension precedence
    /// order wins for a definition. Cloning a binding keeps its instance alive
    /// across configuration changes. Calling `of` again creates a new binding.
    pub fn of(&self, argument: A) -> Extension {
        let create = self.create.clone();
        PLUGINS.of(Arc::new(Spec {
            identity: self.identity.clone(),
            source: SpecSource::Plugin(Box::new(move |context| {
                Ok(Box::new(create(context, &argument)?))
            })),
        }))
    }
}

struct Spec {
    identity: Arc<()>,
    source: SpecSource,
}

enum SpecSource {
    Plugin(Box<Create>),
    Hook(EventHook),
}

pub(super) fn event_extension(hook: EventHook) -> Extension {
    // A shared facet keeps static hooks and live instances in precedence order.
    PLUGINS.of(Arc::new(Spec {
        identity: Arc::new(()),
        source: SpecSource::Hook(hook),
    }))
}

type Specs = Vec<Arc<Spec>>;
static PLUGINS: LazyLock<Facet<Arc<Spec>, Specs>> = LazyLock::new(|| {
    Facet::define(
        |inputs: &[&Arc<Spec>]| {
            let mut specs: Specs = Vec::new();
            for &input in inputs {
                if !specs
                    .iter()
                    .any(|spec| Arc::ptr_eq(&spec.identity, &input.identity))
                {
                    specs.push(input.clone());
                }
            }
            specs
        },
        |options| {
            options.compare(|a, b| {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
            })
        },
    )
});

#[derive(Default)]
pub(super) struct Plugins {
    entries: Vec<Entry>,
}

impl fmt::Debug for Plugins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plugins")
            .field("bindings", &self.entries.len())
            .finish()
    }
}

struct Entry {
    spec: Arc<Spec>,
    instance: Instance,
}

enum Instance {
    New,
    Live(Box<dyn BoundPlugin>),
    Hook,
    Disabled,
}

impl Plugins {
    pub(super) fn observe_host_event(&mut self, state: &EditorState, event: &HostEvent<'_>) {
        for entry in &mut self.entries {
            let result = match (&entry.spec.source, &mut entry.instance) {
                (SpecSource::Hook(EventHook::Observe(name, observe)), Instance::Hook)
                    if name == event.name() =>
                {
                    observe(state, event)
                }
                (_, Instance::Live(plugin)) => plugin.observe_host_event(state, event),
                _ => continue,
            };
            report_observer_result(result, |error| {
                log_exception(state, error);
            });
        }
    }

    pub(super) fn handle_host_event(
        &mut self,
        state: &EditorState,
        event: &mut HostEvent<'_>,
    ) -> (bool, Option<TransactionStep>) {
        for entry in &mut self.entries {
            if event.default_prevented() {
                break;
            }
            let result = match (&entry.spec.source, &mut entry.instance) {
                (SpecSource::Hook(EventHook::Handle(name, handle)), Instance::Hook)
                    if name == event.name() =>
                {
                    handle(state, event)
                }
                (SpecSource::Hook(EventHook::History), Instance::Hook) => {
                    match history_step(state, event) {
                        Ok(Some(step)) => return (true, Some(step)),
                        Ok(None) => continue,
                        Err(error) => Err(error),
                    }
                }
                (_, Instance::Live(plugin)) => plugin.handle_host_event(state, event),
                _ => continue,
            };
            if apply_handler_result(event, result, |error| {
                log_exception(state, error);
            }) {
                return (true, None);
            }
        }
        (false, None)
    }

    pub(super) fn get<A, P: ViewPlugin + 'static>(
        &self,
        kind: &ViewPluginType<A, P>,
    ) -> Option<&P> {
        let entry = self
            .entries
            .iter()
            .find(|entry| Arc::ptr_eq(&entry.spec.identity, &kind.identity))?;
        match &entry.instance {
            Instance::Live(plugin) => plugin.value().downcast_ref(),
            _ => None,
        }
    }

    pub(super) fn get_mut<A, P: ViewPlugin + 'static>(
        &mut self,
        kind: &ViewPluginType<A, P>,
    ) -> Option<&mut P> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| Arc::ptr_eq(&entry.spec.identity, &kind.identity))?;
        match &mut entry.instance {
            Instance::Live(plugin) => plugin.value_mut().downcast_mut(),
            _ => None,
        }
    }

    pub(super) fn refresh(&mut self, context: PluginContext<'_>, update: Option<&ViewUpdate>) {
        let specs = context
            .state
            .facet(&PLUGINS)
            .expect("typed view plugin facet");
        if self.entries.len() != specs.len()
            || self
                .entries
                .iter()
                .zip(specs.iter())
                .any(|(entry, spec)| !Arc::ptr_eq(&entry.spec, spec))
        {
            let mut old = std::mem::take(&mut self.entries);
            self.entries.extend(specs.iter().map(|spec| {
                old.iter()
                    .position(|entry| Arc::ptr_eq(&entry.spec, spec))
                    .map_or_else(
                        || Entry {
                            spec: spec.clone(),
                            instance: Instance::New,
                        },
                        |index| old.remove(index),
                    )
            }));
            for mut entry in old {
                entry.destroy(context.state);
            }
        }
        for entry in &mut self.entries {
            match &mut entry.instance {
                Instance::New => {
                    entry.instance = match &entry.spec.source {
                        SpecSource::Plugin(create) => match create(context) {
                            Ok(plugin) => Instance::Live(plugin),
                            Err(error) => {
                                log_exception(
                                    context.state,
                                    &error.with_context("view plugin construction"),
                                );
                                Instance::Disabled
                            }
                        },
                        SpecSource::Hook(_) => Instance::Hook,
                    };
                }
                Instance::Live(plugin) => {
                    if let Some(update) = update
                        && let Err(error) = plugin.update(update)
                    {
                        log_exception(context.state, &error.with_context("view plugin update"));
                        let _ = plugin.destroy();
                        entry.instance = Instance::Disabled;
                    }
                }
                Instance::Hook | Instance::Disabled => {}
            }
        }
    }

    pub(super) fn clear(&mut self, state: &EditorState) {
        for mut entry in self.entries.drain(..) {
            entry.destroy(state);
        }
    }
}

impl Entry {
    fn destroy(&mut self, state: &EditorState) {
        if let Instance::Live(mut plugin) =
            std::mem::replace(&mut self.instance, Instance::Disabled)
            && let Err(error) = plugin.destroy()
        {
            log_exception(state, &error.with_context("view plugin destruction"));
        }
    }
}
