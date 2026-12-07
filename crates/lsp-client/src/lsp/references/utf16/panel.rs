use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicUsize, Ordering},
};

use crate::{
    Assoc, MapMode,
    utf16::{
        ChangeSet, EditorSelection, EditorState, Extension, StateEffectType, StateField,
        StateFieldOptions, Text, TransactionPlan,
    },
    view::utf16::{
        EditorView, ViewUpdate,
        panels::{Panel, PanelFactory, PanelId, PanelPlacement, SHOW_PANEL, get_panel},
    },
};

use super::{
    FeatureError, LspError, Utf16DocumentId, Utf16DocumentWorkspace, Utf16ReferenceLocation,
    Utf16ReferencesRequest, Utf16ServerReference, stale,
};

/// A host-rendered Find References panel. The rows are fixed at reply time.
/// Activation maps the selected start to its current draft position.
#[derive(Clone)]
pub struct Utf16ReferencePanel {
    factory: PanelFactory,
    request: Arc<Utf16ReferencesRequest>,
    entries: Arc<[Utf16ReferenceLocation]>,
    selected: usize,
    // Per-mounted instance, not part of the shared state field. Invalidate retained actions on destroy.
    live_selection: Option<Arc<AtomicUsize>>,
}

impl Utf16ReferencePanel {
    pub fn id(&self) -> PanelId {
        self.factory.id()
    }

    /// All rows have previews. File headers do not count as rows.
    pub fn entries(&self) -> &[Utf16ReferenceLocation] {
        &self.entries
    }

    pub(crate) fn selection_is_live(&self) -> bool {
        self.live_selection
            .as_ref()
            .is_some_and(|i| i.load(Ordering::Relaxed) == self.selected)
    }

    pub fn selected_document(&self) -> &Utf16DocumentId {
        self.request.targets[&self.entries[self.selected].uri].id()
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    /// Handle a key in the current panel. The host owns focus and input.
    pub fn key_action(
        &self,
        state: &EditorState,
        key: &str,
    ) -> Option<Utf16ReferencePanelKeyAction> {
        let panel = current(state).filter(|panel| panel.id() == self.id())?;
        let last = panel.entries.len() - 1;
        let selected = panel.selected;
        let index = match key {
            "Escape" => return Some(Utf16ReferencePanelKeyAction::Update(self.close(state))),
            "Enter" => return Some(Utf16ReferencePanelKeyAction::Activate),
            "ArrowUp" | "PageUp" => selected.checked_sub(1).unwrap_or(last),
            "ArrowDown" | "PageDown" => {
                if selected == last {
                    0
                } else {
                    selected + 1
                }
            }
            "Home" => 0,
            "End" => last,
            _ => return None,
        };
        Some(self.select_row(state, index).map_or(
            Utf16ReferencePanelKeyAction::Keep,
            Utf16ReferencePanelKeyAction::Update,
        ))
    }

    /// Select a row without moving the editor selection. Effects for a closed
    /// or replaced panel do not change its replacement.
    pub fn select_row(&self, state: &EditorState, index: usize) -> Option<TransactionPlan> {
        let panel = current(state)?;
        (panel.id() == self.id() && index < panel.entries.len() && index != panel.selected)
            .then(|| plan(state, PanelEffect::Select(self.id(), index)))
    }

    /// Build a cursor and scroll plan for the current draft of the selected
    /// target. Apply it only to the editor attached to the returned ID. The
    /// host owns file display and focus. Neither the panel nor its preview
    /// rows change. A closed or reopened document is rejected.
    pub fn activate<'a>(
        &'a self,
        workspace: &Utf16DocumentWorkspace,
        target_state: &EditorState,
    ) -> Result<(&'a Utf16DocumentId, TransactionPlan), FeatureError> {
        let query = &self.request;
        if !self.selection_is_live() || workspace.file(&query.id).is_none() {
            return Err(stale(workspace, query.id.uri(), query.version));
        }
        let location = &self.entries[self.selected];
        let uri = location.uri.as_str();
        let snapshot = &query.targets[uri];
        let target = query
            .target(workspace, uri)?
            .filter(|target| target.file.draft() == target_state.text())
            .ok_or_else(|| stale(workspace, uri, snapshot.version))?;
        let start = location
            .preview
            .as_ref()
            .expect("panel entry has preview")
            .source_range
            .start;
        let offset = target
            .changes
            .map_pos(start, Assoc::After, MapMode::Simple)
            .ok_or(LspError::InvalidChangeSet)?;
        let mut plan = empty_plan(target_state);
        plan.selection = Some(EditorSelection::single(offset, offset));
        plan.scroll_into_view = true;
        Ok((snapshot.id(), plan))
    }

    fn close(&self, state: &EditorState) -> TransactionPlan {
        plan(state, PanelEffect::Close(self.id()))
    }
}

impl Panel for Utf16ReferencePanel {
    fn mount(&mut self) {
        self.live_selection = Some(Arc::new(AtomicUsize::new(self.selected)));
    }
    fn destroy(&mut self) {
        if let Some(selected) = self.live_selection.take() {
            selected.store(usize::MAX, Ordering::Relaxed);
        }
    }
    fn update(&mut self, update: &ViewUpdate) {
        if let Some(panel) = current(update.state()).filter(|panel| panel.id() == self.id()) {
            self.selected = panel.selected;
            if let Some(selected) = &self.live_selection {
                selected.store(self.selected, Ordering::Relaxed);
            }
        }
    }
}

/// A handled panel key. Unrecognized keys return `None` from `key_action`.
#[derive(Debug)]
pub enum Utf16ReferencePanelKeyAction {
    Keep,
    Update(TransactionPlan),
    /// Resolve the selected reference with [`Utf16ReferencePanel::activate`].
    Activate,
}

impl Utf16ReferencesRequest {
    /// Consume this request and plan a bottom panel in the requesting editor.
    /// Keep the current panel if the reply contains no previews. The editor
    /// must still show the accepted source draft when the plan is adopted.
    pub fn resolve_panel(
        self,
        state: &EditorState,
        workspace: &Utf16DocumentWorkspace,
        result: Option<&[Utf16ServerReference]>,
    ) -> Result<Option<TransactionPlan>, FeatureError> {
        let Some(mut entries) = self.resolve(workspace, result)? else {
            return Ok(None);
        };
        entries.retain(|entry| entry.preview.is_some());
        if entries.is_empty() {
            return Ok(None);
        }
        if workspace.file(&self.id).map(|file| file.draft()) != Some(state.text()) {
            return Err(stale(workspace, self.id.uri(), self.version));
        }
        let factory = PanelFactory::new(PanelPlacement::Bottom, |state| {
            current(state).expect("registered References panel has state")
        });
        let panel = Utf16ReferencePanel {
            factory,
            request: Arc::new(self),
            entries: entries.into(),
            selected: 0,
            live_selection: None,
        };
        let mut plan = plan(state, PanelEffect::Open(panel, state.text().clone()));
        if field(state).is_none() {
            plan.effects
                .push(Extension::from(&*REFERENCE_PANEL).append());
        }
        Ok(Some(plan))
    }
}

/// Borrow the registered bottom panel from a view. The host draws the rows.
pub fn get_reference_panel_utf16(view: &EditorView) -> Option<&Utf16ReferencePanel> {
    let panel = current(view.state())?;
    get_panel(view, &panel.factory)
}

/// Close the current panel, if open. This does not cancel pending requests.
pub fn close_reference_panel_utf16(state: &EditorState) -> Option<TransactionPlan> {
    current(state).map(|panel| panel.close(state))
}

fn empty_plan(state: &EditorState) -> TransactionPlan {
    TransactionPlan::new(ChangeSet::of(state.text().len(), []).expect("valid text length"))
}

fn plan(state: &EditorState, effect: PanelEffect) -> TransactionPlan {
    let mut plan = empty_plan(state);
    plan.effects.push(PANEL_EFFECT.of(effect));
    plan
}

fn field(state: &EditorState) -> Option<Arc<Option<Utf16ReferencePanel>>> {
    state
        .field(&REFERENCE_PANEL)
        .expect("valid reference panel field")
}

fn current(state: &EditorState) -> Option<Utf16ReferencePanel> {
    field(state)?.as_ref().clone()
}

enum PanelEffect {
    Open(Utf16ReferencePanel, Text),
    Select(PanelId, usize),
    Close(PanelId),
}

static PANEL_EFFECT: LazyLock<StateEffectType<PanelEffect>> = LazyLock::new(StateEffectType::new);
static REFERENCE_PANEL: LazyLock<StateField<Option<Utf16ReferencePanel>>> = LazyLock::new(|| {
    StateField::define_shared(
        |_| Ok(Arc::new(None)),
        |old, update| {
            for effect in &update.transaction().effects {
                match effect.get(&PANEL_EFFECT) {
                    Some(PanelEffect::Open(panel, source)) if source == update.state().text() => {
                        return Ok(Arc::new(Some(panel.clone())));
                    }
                    Some(PanelEffect::Select(id, selected)) => {
                        if let Some(panel) = old.as_ref().as_ref().filter(|panel| panel.id() == *id)
                        {
                            return Ok(Arc::new(Some(Utf16ReferencePanel {
                                selected: *selected,
                                ..panel.clone()
                            })));
                        }
                    }
                    Some(PanelEffect::Close(id))
                        if old.as_ref().as_ref().is_some_and(|panel| panel.id() == *id) =>
                    {
                        return Ok(Arc::new(None));
                    }
                    _ => (),
                }
            }
            Ok(old.clone())
        },
        StateFieldOptions::default().provide(|field| {
            SHOW_PANEL.from_field(field, |panel: &Option<Utf16ReferencePanel>| {
                panel.as_ref().map(|p| p.factory.clone())
            })
        }),
    )
});
