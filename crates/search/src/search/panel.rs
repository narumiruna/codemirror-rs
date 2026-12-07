use std::{
    any::Any,
    sync::{Arc, LazyLock},
};

use crate::{
    ConfigurationError, EditorState, Extension, Facet, StateContext, StateField,
    view::{
        EditorView, PluginContext, ViewPlugin, ViewPluginType, ViewUpdate,
        panels::{PanelPlacement, get_panel},
    },
};

use super::query_state::search_panel_id;

/// A custom search panel instance. The view owns the instance and calls its
/// lifecycle hooks. The host supplies content, input, and focus.
pub trait SearchPanel: Any {
    /// The custom panel's side. `None` means bottom, independent of stock panel settings.
    fn placement(&self) -> Option<PanelPlacement> {
        None
    }

    /// Called once after creation for the registered search panel.
    fn mount(&mut self) {}

    /// Called on view updates that retain this panel, including reconfiguration.
    fn update(&mut self, _update: &ViewUpdate<'_>) {}

    /// Called once when this panel closes or its view lifecycle ends.
    fn destroy(&mut self) {}
}

type Factory = Arc<dyn Fn(PluginContext<'_>) -> Box<dyn SearchPanel> + Send + Sync>;

type FactoryConfig = Result<Option<Factory>, ConfigurationError>;
static FACTORY: LazyLock<Facet<Factory, FactoryConfig>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Factory]| match inputs.split_first() {
        None => Ok(None),
        Some((first, rest)) if rest.iter().all(|other| Arc::ptr_eq(first, other)) => {
            Ok(Some((*first).clone()))
        }
        Some(_) => Err(ConfigurationError::InvalidFieldData),
    })
});
static FACTORY_CONFIG: LazyLock<StateField<()>> =
    LazyLock::new(|| StateField::new(check_factory, |_, update| check_factory(update.state())));

fn check_factory(state: &StateContext<'_>) -> Result<(), ConfigurationError> {
    has_factory(state).map(|_| ())
}

/// Set the factory for the next search panel in a view. Reusing the same
/// extension is allowed; conflicting factories reject the configuration.
/// This also installs query state.
///
/// The factory receives the accepted open state. An open panel retains its
/// instance and placement across configuration changes. A close and reopen
/// uses the new factory and placement. Without a factory, the host manages
/// the stock panel. Set placement with [`super::search_panel_placement`].
pub fn search_panel_factory<P: SearchPanel>(
    create: impl Fn(&EditorState) -> P + Send + Sync + 'static,
) -> Extension {
    search_panel_view_factory(move |context| create(context.state))
}

/// Construct one panel in its owning view after an open state is accepted.
/// The context is borrowed only for construction. An open panel survives
/// reconfiguration; closing or destroying the view destroys that instance.
/// Read it from the owning view with [`get_search_panel`].
pub fn search_panel_view_factory<P: SearchPanel>(
    create: impl Fn(PluginContext<'_>) -> P + Send + Sync + 'static,
) -> Extension {
    Extension::group([
        FACTORY.of(Arc::new(move |context| Box::new(create(context)))),
        FACTORY_CONFIG.extension(),
        super::query_state::search_installation(),
    ])
}

pub(super) fn has_factory(state: &StateContext<'_>) -> Result<bool, ConfigurationError> {
    state
        .facet(&FACTORY)?
        .as_ref()
        .as_ref()
        .map(Option::is_some)
        .map_err(|error| *error)
}

// Reuse the binding so that a factory or placement change cannot reset the
// live view plugin. The search field provides this for both install paths.
static TRACKER: LazyLock<ViewPluginType<(), SearchPanelLifecycle>> = LazyLock::new(|| {
    ViewPluginType::define_with_context(|context, &()| {
        let mut lifecycle = SearchPanelLifecycle {
            instance: None,
            host: context.host.clone(),
            side: None,
            regroup: false,
        };
        if registered(context.state) {
            lifecycle.mount(context);
        }
        Ok(lifecycle)
    })
});
static LIFECYCLE: LazyLock<Extension> = LazyLock::new(|| TRACKER.of(()));

/// Borrow the live custom panel for rendering, not its configuration in state.
pub fn get_search_panel<P: SearchPanel, M: Clone>(view: &EditorView<M>) -> Option<&P> {
    let instance = view.plugin(&TRACKER)?.instance.as_deref()?;
    (instance as &dyn Any).downcast_ref()
}

/// The side to render in this view. A custom panel can select its side at construction.
pub fn mounted_search_panel_placement<M: Clone>(view: &EditorView<M>) -> Option<PanelPlacement> {
    view.plugin(&TRACKER)?.side
}

pub(super) fn lifecycle() -> Extension {
    LIFECYCLE.clone()
}

struct SearchPanelLifecycle {
    instance: Option<Box<dyn SearchPanel>>,
    host: crate::view::ViewHost,
    side: Option<PanelPlacement>,
    regroup: bool,
}

impl SearchPanelLifecycle {
    fn mount(&mut self, context: PluginContext<'_>) {
        let factory = context
            .state
            .context()
            .facet(&FACTORY)
            .expect("search panel factory facet");
        if let Some(create) = factory
            .as_ref()
            .as_ref()
            .expect("valid search panel factory")
        {
            self.instance = Some(create(context));
        }
        self.place(context.state);
        if let Some(panel) = &mut self.instance {
            panel.mount();
        }
    }

    fn place(&mut self, state: &EditorState) {
        self.side = match &self.instance {
            Some(panel) => Some(panel.placement().unwrap_or_default()),
            None => get_panel(state, search_panel_id()).map(|p| p.placement()),
        };
    }
}

impl ViewPlugin for SearchPanelLifecycle {
    fn update(&mut self, update: &ViewUpdate<'_>) {
        use crate::view::panels::{Panel, active_panels};
        // The pin tests registrations against the initial array, not the last array.
        // Changing only a declared side does not change the constructors in that array.
        if !self.regroup {
            self.regroup = !active_panels(update.start_state)
                .iter()
                .map(Panel::id)
                .eq(active_panels(update.state).iter().map(Panel::id));
        }
        if !registered(update.state) {
            self.destroy();
        } else if self.side.is_none() {
            let host = self.host.clone();
            self.mount(PluginContext::from_update(update, &host));
        } else {
            // A retained stock panel does not adopt a newly configured factory.
            if let Some(panel) = &mut self.instance {
                panel.update(update);
            }
            if self.regroup {
                self.place(update.state);
            }
        }
    }

    fn destroy(&mut self) {
        self.side = None;
        if let Some(mut panel) = self.instance.take() {
            panel.destroy();
        }
    }
}

fn registered(state: &EditorState) -> bool {
    get_panel(state, search_panel_id()).is_some()
}
