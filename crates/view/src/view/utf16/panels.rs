//! Host-rendered panel registration on a lossless view.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use std::{
    any::Any,
    collections::HashSet,
    sync::{Arc, LazyLock},
};

use codemirror_state::utf16::{EditorState, Extension, Facet};

use super::{EditorView, PluginContext, ViewException, ViewPlugin, ViewPluginType, ViewUpdate};

mod dialogs;

pub use super::super::panels::{PanelId, PanelPlacement};
pub use dialogs::{
    Dialog, DialogCompletion, DialogConfig, DialogFocus, DialogFocusTarget, DialogId, DialogInput,
    DialogInputKind, DialogOutcome, DialogRequest, DialogSubmission, dialog_completions,
    dialog_history, dialog_panel, get_dialog, show_dialog,
};

/// A panel instance owned by one view. The host draws the panel and routes
/// its input and focus. Lifecycle callbacks do not dispatch transactions.
pub trait Panel: Send + Sync + 'static {
    fn mount(&mut self) {}
    fn update(&mut self, _update: &ViewUpdate) {}
    fn destroy(&mut self) {}

    /// Override the side when the view groups the panels. The view groups
    /// them at mount and on updates whose registrations differ from the
    /// initial list. Returning `None` keeps the factory's side.
    fn placement(&self, _state: &EditorState) -> Option<PanelPlacement> {
        None
    }
}

trait Instance: Panel {
    fn value(&self) -> &dyn Any;
    fn value_mut(&mut self) -> &mut dyn Any;
}

impl<P: Panel> Instance for P {
    fn value(&self) -> &dyn Any {
        self
    }
    fn value_mut(&mut self) -> &mut dyn Any {
        self
    }
}

type Create = dyn Fn(PluginContext<'_>) -> (PanelPlacement, Box<dyn Instance>) + Send + Sync;

/// The identity, side, and constructor of a host-rendered panel. Clones
/// retain the instance across changes to the registration order.
#[derive(Clone)]
pub struct PanelFactory {
    id: PanelId,
    create: Arc<Create>,
}

impl PanelFactory {
    pub fn new<P: Panel>(
        placement: PanelPlacement,
        create: impl Fn(&EditorState) -> P + Send + Sync + 'static,
    ) -> Self {
        Self::with_context(placement, move |context| create(context.state))
    }

    fn with_id<P: Panel>(
        id: PanelId,
        placement: PanelPlacement,
        create: impl Fn(&EditorState) -> P + Send + Sync + 'static,
    ) -> Self {
        Self {
            id,
            create: Arc::new(move |context| (placement, Box::new(create(context.state)))),
        }
    }

    /// Construct the panel with the accepted state and host properties of its owning view.
    pub fn with_context<P: Panel>(
        placement: PanelPlacement,
        create: impl Fn(PluginContext<'_>) -> P + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: PanelId::new(),
            create: Arc::new(move |context| (placement, Box::new(create(context)))),
        }
    }

    /// Pick a constructor and side from the accepted state each time this
    /// factory creates an instance. The outer factory's ID identifies the
    /// live panel. A retained instance does not run the selector again.
    pub fn select(select: impl Fn(&EditorState) -> Self + Send + Sync + 'static) -> Self {
        Self {
            id: PanelId::new(),
            create: Arc::new(move |context| (select(context.state).create)(context)),
        }
    }

    pub fn id(&self) -> PanelId {
        self.id
    }
}

type PanelInputs = Vec<Option<PanelFactory>>;

/// Register a panel constructor, or `None` for no panel. Each ID can occur
/// once; the first input wins. The view constructs panels in facet order and
/// keeps their instances until their IDs are removed.
pub static SHOW_PANEL: LazyLock<Facet<Option<PanelFactory>, PanelInputs>> = LazyLock::new(|| {
    Facet::define(
        |inputs: &[&Option<PanelFactory>]| {
            let mut seen = HashSet::new();
            inputs
                .iter()
                .filter(|input| input.as_ref().is_none_or(|factory| seen.insert(factory.id)))
                .map(|input| (*input).clone())
                .collect()
        },
        |options| {
            options.enables(|_| PANEL_TRACKING.clone());
            options.compare(|a: &PanelInputs, b| {
                let id = |p: &Option<PanelFactory>| p.as_ref().map(PanelFactory::id);
                a.iter().map(id).eq(b.iter().map(id))
            });
        },
    )
});

static PANELS: LazyLock<ViewPluginType<(), Panels>> = LazyLock::new(|| {
    ViewPluginType::define(|context, &()| {
        let mut panels = Panels {
            host: context.host.clone(),
            ..Default::default()
        };
        panels.sync(context, None);
        Ok(panels)
    })
});
static PANEL_TRACKING: LazyLock<Extension> = LazyLock::new(|| PANELS.of(()));

/// Borrow the panel created by this factory in the current view. Return
/// `None` if the panel is closed or if `P` is not its instance type.
pub fn get_panel<'a, P: Panel>(view: &'a EditorView, factory: &PanelFactory) -> Option<&'a P> {
    get_panel_by_id(view, factory.id())
}

/// Borrow a mounted panel for a host control event. End the borrow before dispatch.
pub fn get_panel_mut<'a, P: Panel>(
    view: &'a mut EditorView,
    factory: &PanelFactory,
) -> Option<&'a mut P> {
    view.plugin_mut(&PANELS)?
        .entries
        .iter_mut()
        .find(|entry| entry.id == factory.id())?
        .instance
        .value_mut()
        .downcast_mut()
}

fn get_panel_by_id<P: Panel>(view: &EditorView, id: PanelId) -> Option<&P> {
    view.plugin(&PANELS)?
        .entries
        .iter()
        .find(|entry| entry.id == id)?
        .instance
        .value()
        .downcast_ref()
}

/// The panel IDs to draw, in order within each built-in group.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PanelGroups {
    pub top: Vec<PanelId>,
    pub bottom: Vec<PanelId>,
}

/// Project the live groups. This does not create or size either container.
pub fn panel_groups(view: &EditorView) -> PanelGroups {
    let mut groups = PanelGroups::default();
    if let Some(panels) = view.plugin(&PANELS) {
        for entry in &panels.entries {
            match entry.placement {
                PanelPlacement::Top => groups.top.push(entry.id),
                PanelPlacement::Bottom => groups.bottom.push(entry.id),
            }
        }
    }
    groups
}

#[derive(Default)]
struct Panels {
    host: super::super::ViewHost,
    entries: Vec<Entry>,
    initial_input: Option<Arc<PanelInputs>>,
}

struct Entry {
    id: PanelId,
    factory_side: PanelPlacement,
    placement: PanelPlacement,
    instance: Box<dyn Instance>,
}

impl Entry {
    fn update(&mut self, update: &ViewUpdate, regroup: bool) {
        self.instance.update(update);
        if regroup {
            self.placement = self
                .instance
                .placement(update.state())
                .unwrap_or(self.factory_side);
        }
    }
}

impl Panels {
    fn sync(&mut self, context: PluginContext<'_>, update: Option<&ViewUpdate>) {
        let state = context.state;
        let input = state.facet(&SHOW_PANEL).expect("typed panel facet");
        // The pinned tracker compares with its initial inputs, not the
        // inputs from the previous update.
        let initial = self.initial_input.get_or_insert_with(|| input.clone());
        let regroup = !Arc::ptr_eq(initial, &input);
        let factories = input.iter().flatten();
        if self
            .entries
            .iter()
            .map(|p| p.id)
            .eq(factories.clone().map(|p| p.id))
        {
            if let Some(update) = update {
                for entry in &mut self.entries {
                    entry.update(update, regroup);
                }
            }
            return;
        }
        let mut old = std::mem::take(&mut self.entries);
        let mut fresh = Vec::new();
        for factory in factories {
            if let Some(index) = old.iter().position(|entry| entry.id == factory.id) {
                let mut entry = old.remove(index);
                if let Some(update) = update {
                    entry.update(update, regroup);
                }
                self.entries.push(entry);
            } else {
                let (factory_side, instance) = (factory.create)(context);
                let placement = instance.placement(state).unwrap_or(factory_side);
                fresh.push(self.entries.len());
                self.entries.push(Entry {
                    id: factory.id,
                    factory_side,
                    placement,
                    instance,
                });
            }
        }
        Self::destroy_entries(&mut old);
        for index in fresh {
            self.entries[index].instance.mount();
        }
    }

    fn destroy_entries(entries: &mut [Entry]) {
        for side in [PanelPlacement::Top, PanelPlacement::Bottom] {
            for entry in entries.iter_mut().filter(|entry| entry.placement == side) {
                entry.instance.destroy();
            }
        }
    }
}

impl ViewPlugin for Panels {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        let host = self.host.clone();
        self.sync(
            PluginContext {
                state: update.state(),
                viewport: update.viewport(),
                focused: update.focused(),
                host: &host,
            },
            Some(update),
        );
        Ok(())
    }

    fn destroy(&mut self) -> Result<(), ViewException> {
        Self::destroy_entries(&mut self.entries);
        self.entries.clear();
        Ok(())
    }
}
