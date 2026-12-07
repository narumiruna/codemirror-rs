//! State-configured view plugins from CodeMirror view 6.44.0.

use std::{
    any::Any,
    sync::{Arc, LazyLock},
};

use crate::{EditorState, Extension, Facet};

use super::{
    ViewException, ViewPlugin, ViewUpdate,
    events::{EventHook, HistoryInput, HostEvent, handler_result, observer_result, run_default},
    log_exception,
};

type Listener = Arc<dyn Fn(&ViewUpdate<'_>) -> Result<(), ViewException> + Send + Sync>;
static UPDATE_LISTENERS: LazyLock<Facet<Listener, Vec<Listener>>> = LazyLock::new(Facet::collect);

/// Observe accepted updates after installed plugins. A listener error goes to
/// the exception sink. It does not disable the listener or roll back the edit.
pub fn update_listener(
    listener: impl Fn(&ViewUpdate<'_>) -> Result<(), ViewException> + Send + Sync + 'static,
) -> Extension {
    UPDATE_LISTENERS.of(Arc::new(listener))
}

pub(super) fn has_listeners(state: &EditorState) -> bool {
    !state
        .context()
        .facet(&UPDATE_LISTENERS)
        .expect("typed update listener facet")
        .is_empty()
}

pub(super) fn notify_listeners(update: &ViewUpdate<'_>) {
    for listener in update
        .state
        .context()
        .facet(&UPDATE_LISTENERS)
        .expect("typed update listener facet")
        .iter()
    {
        if let Err(error) = listener(update) {
            log_exception(update.state, &error.with_context("view update listener"));
        }
    }
}

/// A weak binding to one editor's host. It is not part of editor state.
/// A control can keep this binding and queue work on the host from a later
/// callback, without borrowing the view or keeping the host alive.
#[derive(Clone, Debug, Default)]
pub struct ViewHost(Option<std::sync::Weak<dyn Any + Send + Sync>>);

impl ViewHost {
    pub fn bind<T: Any + Send + Sync>(host: &Arc<T>) -> Self {
        let erased: Arc<dyn Any + Send + Sync> = host.clone();
        Self(Some(Arc::downgrade(&erased)))
    }

    pub fn get<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.0.as_ref()?.upgrade()?.downcast().ok()
    }
}

/// Accepted state and host properties of the view constructing a plugin.
#[derive(Clone, Copy)]
pub struct PluginContext<'a> {
    pub state: &'a EditorState,
    pub viewport: &'a super::Viewport,
    pub focused: bool,
    pub host: &'a ViewHost,
}

impl<'a> PluginContext<'a> {
    pub fn from_update(update: &ViewUpdate<'a>, host: &'a ViewHost) -> Self {
        Self {
            state: update.state,
            viewport: update.viewport,
            focused: update.focused,
            host,
        }
    }
}

type Factory<A, P> = dyn Fn(PluginContext<'_>, &A) -> Result<P, ViewException> + Send + Sync;
type Create =
    dyn Fn(PluginContext<'_>) -> Result<Box<dyn BoundPlugin>, ViewException> + Send + Sync;

trait BoundPlugin {
    fn value(&self) -> &dyn Any;
    fn update(&mut self, update: &ViewUpdate<'_>) -> Result<(), ViewException>;
    fn observe_host_event(
        &mut self,
        state: &EditorState,
        event: &HostEvent<'_>,
    ) -> Result<(), ViewException>;
    fn handle_host_event(
        &mut self,
        state: &EditorState,
        event: &mut HostEvent<'_>,
    ) -> Result<bool, ViewException>;
    fn destroy(&mut self);
}

impl<P: ViewPlugin + 'static> BoundPlugin for P {
    fn value(&self) -> &dyn Any {
        self
    }
    fn update(&mut self, update: &ViewUpdate<'_>) -> Result<(), ViewException> {
        self.try_update(update)
    }
    fn observe_host_event(
        &mut self,
        state: &EditorState,
        event: &HostEvent<'_>,
    ) -> Result<(), ViewException> {
        ViewPlugin::observe_host_event(self, state, event)
    }
    fn handle_host_event(
        &mut self,
        state: &EditorState,
        event: &mut HostEvent<'_>,
    ) -> Result<bool, ViewException> {
        ViewPlugin::handle_host_event(self, state, event)
    }
    fn destroy(&mut self) {
        ViewPlugin::destroy(self);
    }
}

/// A typed plugin definition shared by editor states. The view owns each
/// constructed instance; no mutable plugin state is shared between views.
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
        create: impl Fn(&EditorState, &A) -> Result<P, ViewException> + Send + Sync + 'static,
    ) -> Self {
        Self::define_with_context(move |context, arg| create(context.state, arg))
    }

    /// Bind the constructor to the view's accepted snapshot, viewport, and focus.
    pub fn define_with_context(
        create: impl Fn(PluginContext<'_>, &A) -> Result<P, ViewException> + Send + Sync + 'static,
    ) -> Self {
        Self {
            identity: Arc::new(()),
            create: Arc::new(create),
        }
    }

    /// Bind the constructor argument. When the same definition occurs more
    /// than once, the highest-priority binding wins. Keep this extension to
    /// preserve the instance across reconfiguration. A fresh `of` creates
    /// a fresh binding, even if its argument compares equal.
    pub fn of(&self, argument: A) -> Extension {
        let create = self.create.clone();
        PLUGINS.of(Arc::new(Spec {
            identity: self.identity.clone(),
            source: SpecSource::Plugin(Box::new(move |state| {
                Ok(Box::new(create(state, &argument)?))
            })),
        }))
    }
}

enum SpecSource {
    Plugin(Box<Create>),
    Hook(EventHook),
}

struct Spec {
    identity: Arc<()>,
    source: SpecSource,
}

pub(super) fn event_extension(hook: EventHook) -> Extension {
    // The same facet as the configured plugins keeps both kinds of callback
    // in extension precedence order without an extra instance for a hook.
    PLUGINS.of(Arc::new(Spec {
        identity: Arc::new(()),
        source: SpecSource::Hook(hook),
    }))
}

pub(super) fn run_static_host_event(
    state: &EditorState,
    event: &mut HostEvent<'_>,
    default: impl FnOnce(&mut HostEvent<'_>) -> bool,
) -> bool {
    let specs = state
        .context()
        .facet(&PLUGINS)
        .expect("typed view plugin facet");
    let hooks = || {
        specs.iter().filter_map(|spec| match &spec.source {
            SpecSource::Hook(hook) => Some(hook),
            SpecSource::Plugin(_) => None,
        })
    };
    for hook in hooks() {
        hook.observe(state, event);
    }
    for hook in hooks() {
        if event.default_prevented() {
            return false;
        }
        if hook.handle(state, event, None) {
            return true;
        }
    }
    run_default(event, default)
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
pub(super) struct ConfiguredPlugins {
    entries: Vec<Entry>,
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

impl ConfiguredPlugins {
    pub(super) fn is_empty(&self) -> bool {
        // Static event hooks don't require a clone of the previous state.
        self.entries
            .iter()
            .all(|entry| matches!(entry.instance, Instance::Hook))
    }

    pub(super) fn observe_host_event(&mut self, state: &EditorState, event: &HostEvent<'_>) {
        for entry in &mut self.entries {
            match (&entry.spec.source, &mut entry.instance) {
                (SpecSource::Hook(hook), Instance::Hook) => hook.observe(state, event),
                (_, Instance::Live(plugin)) => {
                    observer_result(state, plugin.observe_host_event(state, event))
                }
                _ => {}
            }
        }
    }

    pub(super) fn handle_host_event(
        &mut self,
        state: &EditorState,
        event: &mut HostEvent<'_>,
        replay: &mut dyn FnMut(HistoryInput) -> bool,
    ) -> bool {
        for entry in &mut self.entries {
            if event.default_prevented() {
                return false;
            }
            let accepted = match (&entry.spec.source, &mut entry.instance) {
                (SpecSource::Hook(hook), Instance::Hook) => {
                    hook.handle(state, event, Some(&mut *replay))
                }
                (_, Instance::Live(plugin)) => {
                    let result = plugin.handle_host_event(state, event);
                    handler_result(state, event, result)
                }
                _ => false,
            };
            if accepted {
                return true;
            }
        }
        false
    }

    pub(super) fn get<A, P: ViewPlugin + 'static>(
        &self,
        kind: &ViewPluginType<A, P>,
    ) -> Option<&P> {
        let entry = self
            .entries
            .iter()
            .find(|entry| Arc::ptr_eq(&entry.spec.identity, &kind.identity))?;
        let Instance::Live(plugin) = &entry.instance else {
            return None;
        };
        plugin.value().downcast_ref()
    }

    pub(super) fn refresh(&mut self, context: PluginContext<'_>, update: Option<&ViewUpdate<'_>>) {
        let state = context.state;
        let specs = state
            .context()
            .facet(&PLUGINS)
            .expect("typed view plugin facet");
        if !(self.entries.len() == specs.len()
            && self
                .entries
                .iter()
                .zip(specs.iter())
                .all(|(entry, spec)| Arc::ptr_eq(&entry.spec, spec)))
        {
            let mut old = std::mem::take(&mut self.entries);
            self.entries.extend(specs.iter().map(|spec| {
                if let Some(i) = old.iter().position(|entry| Arc::ptr_eq(&entry.spec, spec)) {
                    old.remove(i)
                } else {
                    Entry {
                        spec: spec.clone(),
                        instance: Instance::New,
                    }
                }
            }));
            for mut removed in old {
                removed.destroy();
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
                                    state,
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
                        log_exception(state, &error.with_context("view plugin update"));
                        entry.destroy();
                    }
                }
                Instance::Hook | Instance::Disabled => {}
            }
        }
    }

    pub(super) fn clear(&mut self) {
        for mut entry in self.entries.drain(..) {
            entry.destroy();
        }
    }
}

impl Entry {
    fn destroy(&mut self) {
        if let Instance::Live(mut plugin) =
            std::mem::replace(&mut self.instance, Instance::Disabled)
        {
            plugin.destroy();
        }
    }
}

impl Drop for ConfiguredPlugins {
    fn drop(&mut self) {
        self.clear();
    }
}
