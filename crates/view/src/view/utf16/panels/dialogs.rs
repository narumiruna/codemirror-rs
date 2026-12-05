//! Host-rendered prompts based on `showDialog` and `getDialog` in
//! `@codemirror/view` 6.44.0. See `docs/licenses/codemirror-view.txt`.
//!
//! The host draws the label, optional input, submit button, and close button
//! as inert content. It validates and collects form values, routes actions,
//! and moves actual focus. There are no DOM nodes, selectors, or promises.

use std::sync::{Arc, LazyLock};

use codemirror_history::utf16::INVERTED_EFFECTS;
use codemirror_state::utf16::{
    EditorState, Extension, StateEffect, StateEffectType, StateField, StateFieldOptions,
    TransactionSpec,
};

use super::{
    EditorView, Panel, PanelFactory, PanelId, PanelPlacement, SHOW_PANEL, ViewUpdate,
    get_panel_by_id,
};

pub use crate::panels::DialogInputKind;

/// Initial focus policy for the built-in prompt. It does not move focus.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DialogFocus {
    #[default]
    None,
    /// Select the input, or focus the submit button if there is no input.
    First,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogFocusTarget {
    SelectInput,
    SubmitButton,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DialogInput {
    pub kind: DialogInputKind,
    /// Empty uses `input`.
    pub name: Vec<u16>,
    pub value: Vec<u16>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DialogConfig {
    pub placement: PanelPlacement,
    /// One exact class token per entry. These are lookup keys, not markup.
    pub classes: Vec<Vec<u16>>,
    pub focus: DialogFocus,
    pub label: Vec<u16>,
    pub input: Option<DialogInput>,
    /// Empty uses `OK`.
    pub submit_label: Vec<u16>,
}

/// The identity of one opening, also used by the panel registry.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DialogId(PanelId);

impl DialogId {
    pub fn panel_id(self) -> PanelId {
        self.0
    }

    /// Dismiss programmatically. This does not request a focus change.
    pub fn close(self) -> StateEffect {
        self.finish(DialogOutcome::Dismissed, false)
    }

    /// Dismiss from the host's Escape or close button action.
    pub fn cancel(self) -> StateEffect {
        self.finish(DialogOutcome::Dismissed, true)
    }

    /// Close from the host's Enter or submit action. Put this effect in the
    /// same transaction as any edit that consumes the supplied form data.
    pub fn submit(self, submission: DialogSubmission) -> StateEffect {
        self.finish(DialogOutcome::Submitted(submission), true)
    }

    fn finish(self, outcome: DialogOutcome, restore_editor_focus_if_inside: bool) -> StateEffect {
        DIALOG_CHANGE.of(DialogChange::Finish(DialogCompletion {
            id: self,
            outcome,
            restore_editor_focus_if_inside,
        }))
    }
}

/// A mounted, host-rendered prompt. Fields use exact UTF-16 code units,
/// including lone surrogates. No field is interpreted as HTML or script.
#[derive(Debug)]
pub struct Dialog {
    id: DialogId,
    config: Arc<DialogConfig>,
    close_label: Vec<u16>,
}

impl Panel for Dialog {}

impl Dialog {
    pub fn id(&self) -> DialogId {
        self.id
    }

    pub fn config(&self) -> &DialogConfig {
        &self.config
    }

    /// Accessibility label from the mounted state's `close` phrase.
    pub fn close_label(&self) -> &[u16] {
        &self.close_label
    }

    /// Apply only when mounting the prompt, not on every view update.
    pub fn initial_focus(&self) -> Option<DialogFocusTarget> {
        match self.config.focus {
            DialogFocus::None => None,
            DialogFocus::First if self.config.input.is_some() => {
                Some(DialogFocusTarget::SelectInput)
            }
            DialogFocus::First => Some(DialogFocusTarget::SubmitButton),
        }
    }
}

/// Ordered form data supplied by the host. Names can repeat.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DialogSubmission {
    pub fields: Vec<(Vec<u16>, Vec<u16>)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DialogOutcome {
    Submitted(DialogSubmission),
    Dismissed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DialogCompletion {
    pub id: DialogId,
    pub outcome: DialogOutcome,
    /// Move focus back to the editor only if focus was inside this prompt.
    pub restore_editor_focus_if_inside: bool,
}

#[derive(Debug)]
pub struct DialogRequest {
    pub id: DialogId,
    effects: Vec<StateEffect>,
}

impl DialogRequest {
    pub fn transaction(&self) -> TransactionSpec<'_> {
        TransactionSpec {
            effects: &self.effects,
            ..TransactionSpec::default()
        }
    }
}

/// Prepare an opening for the host to dispatch. The first accepted opening
/// installs the field if necessary. Each request has a distinct identity.
/// Subsequent openings are at the front of the dialog registrations.
///
/// Draw the label, optional input, and buttons as literal text and controls.
/// The host validates input and routes Enter to [`DialogId::submit`] and
/// Escape or the close button to [`DialogId::cancel`]. The host moves focus
/// using [`Dialog::initial_focus`] and [`DialogCompletion`]. This API does
/// not use DOM content factories, promise results, or an automatic cleanup
/// transaction.
///
/// ```
/// use codemirror_state::utf16::{EditorSelection, EditorState, Text, TransactionSpec};
/// use codemirror_view::view::utf16::{EditorView, panels::{
///     DialogConfig, dialog_completions, dialog_panel, show_dialog,
/// }};
///
/// let mut view = EditorView::new(EditorState::new(Text::default(),
///     EditorSelection::single(0, 0)).unwrap());
/// let request = show_dialog(view.state(), DialogConfig {
///     label: "Continue?".encode_utf16().collect(),
///     ..DialogConfig::default()
/// });
/// view.dispatch(&[request.transaction()]).unwrap();
/// assert!(dialog_panel(&view, request.id.panel_id()).is_some());
/// let update = view.dispatch(&[TransactionSpec {
///     effects: &[request.id.close()],
///     ..TransactionSpec::default()
/// }]).unwrap();
/// assert_eq!(dialog_completions(&update).next().unwrap().id, request.id);
/// ```
pub fn show_dialog(state: &EditorState, mut config: DialogConfig) -> DialogRequest {
    if let Some(input) = config.input.as_mut().filter(|input| input.name.is_empty()) {
        input.name = "input".encode_utf16().collect();
    }
    if config.submit_label.is_empty() {
        config.submit_label = "OK".encode_utf16().collect();
    }
    let id = DialogId(PanelId::new());
    let config = Arc::new(config);
    let factory = PanelFactory::with_id(id.0, config.placement, {
        let config = config.clone();
        move |state| Dialog {
            id,
            config: config.clone(),
            close_label: state.phrase(&b"close".map(u16::from), &[]),
        }
    });
    let install = dialog_state(state)
        .is_none()
        .then(|| Extension::from(&*DIALOGS).append());
    let open = DIALOG_CHANGE.of(DialogChange::Open(
        Registration { factory, config },
        Insert::Front,
    ));
    DialogRequest {
        id,
        effects: install.into_iter().chain([open]).collect(),
    }
}

/// Borrow a mounted dialog by its panel group ID. Other panel types do not
/// match. Use this with [`super::panel_groups`] to draw all open dialogs.
pub fn dialog_panel(view: &EditorView, id: PanelId) -> Option<&Dialog> {
    get_panel_by_id(view, id)
}

/// Find the newest mounted dialog with the given exact class token. The
/// default `cm-dialog` and `cm-panel` tokens match all dialogs on either side.
pub fn get_dialog<'a>(view: &'a EditorView, class: &[u16]) -> Option<&'a Dialog> {
    if class.is_empty()
        || class
            .iter()
            .any(|unit| matches!(unit, 0x09 | 0x0a | 0x0c | 0x0d | 0x20))
    {
        return None;
    }
    let any_dialog = class.iter().copied().eq("cm-dialog".encode_utf16())
        || class.iter().copied().eq("cm-panel".encode_utf16());
    dialog_state(view.state())?.open.iter().find_map(|entry| {
        if any_dialog || entry.config.classes.iter().any(|token| token == class) {
            dialog_panel(view, entry.factory.id())
        } else {
            None
        }
    })
}

/// Read finished prompts in accepted step and effect order. Repeated finishes
/// for a closed ID do nothing. Removing the field dismisses its open prompts
/// without submission or focus requests. Apply this report once per published
/// update, before discarding any focused dialog controls.
///
/// Replacing or dropping a view outside an update has no transaction report;
/// the host tears down the controls when their panels are no longer live.
pub fn dialog_completions(update: &ViewUpdate) -> impl Iterator<Item = DialogCompletion> + '_ {
    update.transactions().iter().flat_map(|step| {
        if let Some(state) = dialog_state(&step.transaction().state) {
            return state.finished.clone();
        }
        dialog_state(step.start()).map_or_else(Vec::new, |previous| {
            previous
                .open
                .iter()
                .map(|entry| DialogCompletion {
                    id: entry.id(),
                    outcome: DialogOutcome::Dismissed,
                    restore_editor_focus_if_inside: false,
                })
                .collect()
        })
    })
}

/// Opt in to undo and redo of dialog changes with installed UTF-16 history.
/// Install this with history before opening the first prompt. Undo restores
/// the same prompt and stack position. Redo dismisses instead of submitting
/// again. Configuration replacement itself is not reversible.
pub fn dialog_history() -> Extension {
    DIALOG_HISTORY.clone()
}

#[derive(Clone)]
struct Registration {
    factory: PanelFactory,
    config: Arc<DialogConfig>,
}

impl Registration {
    fn id(&self) -> DialogId {
        DialogId(self.factory.id())
    }
}

#[derive(Clone)]
enum Insert {
    Front,
    // Put this dialog back before the first surviving entry below it.
    Before(Vec<DialogId>),
}

#[derive(Clone)]
enum DialogChange {
    Open(Registration, Insert),
    Finish(DialogCompletion),
}

static DIALOG_CHANGE: LazyLock<StateEffectType<DialogChange>> = LazyLock::new(StateEffectType::new);

#[derive(Default)]
struct DialogState {
    open: Arc<Vec<Registration>>,
    finished: Vec<DialogCompletion>,
    inverse: Vec<StateEffect>,
}

impl DialogState {
    fn accept(previous: &Arc<Self>, effects: &[StateEffect]) -> Arc<Self> {
        let mut next = Self {
            open: previous.open.clone(),
            ..Self::default()
        };
        for effect in effects
            .iter()
            .filter_map(|effect| effect.get(&DIALOG_CHANGE))
        {
            match effect {
                DialogChange::Open(entry, position) if next.index(entry.id()).is_none() => {
                    let index = match position {
                        Insert::Front => 0,
                        Insert::Before(ids) => ids
                            .iter()
                            .find_map(|&id| next.index(id))
                            .unwrap_or(next.open.len()),
                    };
                    Arc::make_mut(&mut next.open).insert(index, entry.clone());
                    next.inverse.push(entry.id().close());
                }
                DialogChange::Finish(completion) => {
                    if let Some(index) = next.index(completion.id) {
                        let entry = Arc::make_mut(&mut next.open).remove(index);
                        let before = next.open[index..].iter().map(Registration::id).collect();
                        next.inverse.push(
                            DIALOG_CHANGE.of(DialogChange::Open(entry, Insert::Before(before))),
                        );
                        next.finished.push(completion.clone());
                    }
                }
                DialogChange::Open(..) => {}
            }
        }
        if next.inverse.is_empty() && previous.inverse.is_empty() {
            previous.clone()
        } else {
            next.inverse.reverse();
            Arc::new(next)
        }
    }

    fn index(&self, id: DialogId) -> Option<usize> {
        self.open.iter().position(|entry| entry.id() == id)
    }
}

static DIALOGS: LazyLock<StateField<DialogState>> = LazyLock::new(|| {
    StateField::define_shared(
        |_| Ok(Arc::new(DialogState::default())),
        |previous, update| Ok(DialogState::accept(previous, &update.transaction().effects)),
        StateFieldOptions::<DialogState>::default().provide(|field| {
            SHOW_PANEL.compute_many(
                |deps| deps.field(&field),
                move |state| {
                    Ok(state
                        .field(&field)?
                        .iter()
                        .flat_map(|dialogs| dialogs.open.iter())
                        .map(|entry| Some(entry.factory.clone()))
                        .collect())
                },
            )
        }),
    )
});

static DIALOG_HISTORY: LazyLock<Extension> = LazyLock::new(|| {
    Extension::group([
        (&*DIALOGS).into(),
        INVERTED_EFFECTS.of(Arc::new(|update| {
            Ok(update
                .state()
                .field(&DIALOGS)?
                .map_or_else(Vec::new, |state| state.inverse.clone()))
        })),
    ])
});

fn dialog_state(state: &EditorState) -> Option<Arc<DialogState>> {
    state.context().field(&DIALOGS).expect("typed dialog field")
}
