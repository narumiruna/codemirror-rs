//! Immutable source and dialog state. Requests and timers belong to the view,
//! never to a historical state. A provider batch reaches the field by effect.
use super::*;
use crate::autocomplete::hosted_utf16::{SETTINGS, completion_active_request};
use codemirror_state::utf16::{StateField, StateFieldOptions};
use std::sync::{Mutex, OnceLock};

#[derive(Clone)]
enum Value {
    Idle,
    Pending(bool),
    Active(Active),
}
impl Value {
    fn read(p: &Phase) -> Self {
        match p {
            Phase::Idle => Self::Idle,
            Phase::Pending { explicit } => Self::Pending(*explicit),
            Phase::Running(r) => r.requested.map_or(Self::Idle, Self::Pending),
            Phase::Active(a) => Self::Active(a.clone()),
        }
    }
    fn phase(&self) -> Phase {
        match self {
            Self::Idle => Phase::Idle,
            Self::Pending(explicit) => Phase::Pending {
                explicit: *explicit,
            },
            Self::Active(a) => Phase::Active(a.clone()),
        }
    }
    fn same(&self, b: &Self) -> bool {
        match (self, b) {
            (Self::Idle, Self::Idle) => true,
            (Self::Pending(a), Self::Pending(b)) => a == b,
            (Self::Active(a), Self::Active(b)) => {
                Arc::ptr_eq(&a.result, &b.result)
                    && a.range == b.range
                    && a.limit == b.limit
                    && a.explicit == b.explicit
            }
            _ => false,
        }
    }
}
#[derive(Clone)]
struct Frozen {
    sources: Vec<(Callback, Value)>,
    ready: CompletionSession,
    origins: Vec<Callback>,
    anchor: Option<usize>,
    disabled: bool,
}
impl Frozen {
    fn read(s: &CompletionSourceSession) -> Self {
        Self {
            sources: s
                .sources
                .iter()
                .map(|v| (v.callback.clone(), Value::read(&v.phase)))
                .collect(),
            ready: s.ready.clone(),
            origins: s.displayed_sources.clone(),
            anchor: s.anchor,
            disabled: s.disabled,
        }
    }
    fn dialog(&self, s: &mut CompletionSourceSession) {
        s.ready = self.ready.clone();
        s.ready.bind_snapshot(&s.state);
        s.displayed_sources.clone_from(&self.origins);
        s.anchor = self.anchor;
        s.disabled = self.disabled;
    }
    fn load(&self, s: &mut CompletionSourceSession) {
        s.sources = self
            .sources
            .iter()
            .map(|(cb, v)| Source {
                callback: cb.clone(),
                phase: v.phase(),
            })
            .collect();
        self.dialog(s);
    }
    fn matches(&self, s: &CompletionSourceSession) -> bool {
        self.disabled == s.disabled
            && self.ready.publication() == s.ready.publication()
            && self.ready.selected_index() == s.ready.selected_index()
            && self.sources.len() == s.sources.len()
            && self
                .sources
                .iter()
                .zip(&s.sources)
                .all(|((a, p), b)| a.same(&b.callback) && p.same(&Value::read(&b.phase)))
    }
    fn options(&self) -> Option<&super::super::session_utf16::PublishedOptions> {
        (!self.disabled).then(|| self.ready.publication()).flatten()
    }
}

// after_resolve gets the complete candidate, so source callbacks see every
// resolved facet. Discard the plan inputs before publishing this field.
struct Inputs {
    changes: ChangeDesc,
    effects: Vec<StateEffect>,
    kind: Interaction,
    selection: bool,
    picked: Option<Annotation>,
}
struct Transition {
    value: Frozen,
    classes: Vec<(Interaction, bool)>,
    worker_event: Option<Interaction>,
    batch: bool,
}
#[derive(Default)]
pub(in crate::autocomplete) struct Record {
    inputs: Mutex<Option<Inputs>>,
    value: OnceLock<Transition>,
}
static RESULT: LazyLock<StateEffectType<Arc<Frozen>>> = LazyLock::new(StateEffectType::new);
pub(in crate::autocomplete) static FIELD: LazyLock<StateField<Record>> = LazyLock::new(|| {
    StateField::define(
        |_| Ok(Record::default()),
        |_, tr| {
            let plan = tr.transaction();
            let kind = if plan.is_user_event("input.type") {
                Interaction::Typing
            } else if plan.is_user_event("delete.backward") {
                Interaction::Backward
            } else if plan.selection.is_some() {
                Interaction::Reset
            } else {
                Interaction::Other
            };
            Ok(Record {
                inputs: Mutex::new(Some(Inputs {
                    changes: tr.changes().clone(),
                    effects: plan.effects.clone(),
                    kind,
                    selection: plan.selection.is_some(),
                    picked: plan
                        .is_user_event("input.complete")
                        .then(|| {
                            plan.annotations
                                .iter()
                                .find(|a| a.get(picked_completion()).is_some())
                                .cloned()
                        })
                        .flatten(),
                })),
                value: OnceLock::new(),
            })
        },
        StateFieldOptions::<Record>::default().after_resolve(|record, old, start, state| {
            let Some(input) = record.inputs.lock().unwrap().take() else {
                return Ok(());
            };
            let transition = advance(old.and_then(|r| r.value.get()), start, state, input)
                .map_err(|_| ConfigurationError::InvalidFieldData)?;
            let _ = record.value.set(transition);
            Ok(())
        }),
    )
});
fn advance(
    previous: Option<&Transition>,
    start: &EditorState,
    state: &EditorState,
    input: Inputs,
) -> Result<Transition, EditError> {
    let settings = state.facet(&SETTINGS)?;
    let settings = settings
        .first()
        .ok_or(ConfigurationError::InvalidFieldData)?;
    let config = super::super::config_utf16::apply(state, settings.source)?;
    let compare = settings.compare.clone();
    let mut s = CompletionSourceSession::empty(
        state,
        settings.source,
        config,
        Box::new(move |a, b| compare(a, b)),
    );
    if let Some(p) = previous {
        p.value.load(&mut s);
    }
    s.ready.select_on_open = config.select_on_open;
    let step = SourceStep {
        previous_pos: cursor(start),
        changes: &input.changes,
        selection_set: input.selection,
        effects: &input.effects,
    };
    let mut classes = Vec::new();
    let result = input.effects.iter().rev().find_map(|e| e.get(&RESULT));
    let batch = result.is_some()
        && input.effects.len() == 1
        && input.changes.is_empty()
        && !input.selection;
    let worker_event = if !batch {
        let activate = activation(state)?;
        let typing = input.kind == Interaction::Typing && config.activate_on_typing;
        s.update_sources(
            &step,
            input.kind,
            || {
                let class = classify(
                    input.kind,
                    typing,
                    input
                        .picked
                        .as_ref()
                        .and_then(|a| a.get(picked_completion())),
                    activate.as_ref(),
                );
                classes.push(class);
                class
            },
            None,
        )?
        .then_some(input.kind)
    } else {
        None
    };
    for e in &input.effects {
        if let Some(open) = completion_active_request(e) {
            if open {
                s.start_completion(Duration::ZERO);
            } else {
                s.close_completion_at(Duration::ZERO);
            }
        }
        if let Some(f) = e.get(&RESULT) {
            f.load(&mut s);
        }
    }
    Ok(Transition {
        value: Frozen::read(&s),
        classes,
        worker_event,
        batch,
    })
}

pub(in crate::autocomplete) fn restore(
    s: &mut CompletionSourceSession,
    state: &EditorState,
    now: Duration,
) -> Result<(), EditError> {
    if let Some(r) = state.field(&FIELD)?
        && let Some(t) = r.value.get()
    {
        t.value.load(s);
        s.schedule(now);
        s.shown_at = s.anchor.map(|_| now);
    }
    Ok(())
}

// The field already evaluated active result mapping, validity, ranking and
// selection. Only outstanding requests still need to observe the accepted step.
pub(in crate::autocomplete) fn observe(
    s: &mut CompletionSourceSession,
    step: &TransactionStep,
    now: Duration,
) -> Result<(), EditError> {
    if !s.is_current(step.start()) {
        return Err(EditError::MismatchedSnapshot);
    }
    let state = &step.transaction().state;
    let record = state
        .field(&FIELD)?
        .ok_or(ConfigurationError::InvalidFieldData)?;
    let t = record
        .value
        .get()
        .ok_or(ConfigurationError::InvalidFieldData)?;
    let changes = step.changes().desc();
    s.state = state.clone();
    s.last_host_time = now;
    s.config = super::super::config_utf16::apply(state, s.base_config)?;
    let update = |(kind, activate)| SourceUpdate {
        state: state.clone(),
        previous_pos: cursor(step.start()),
        kind,
        activate,
    };
    let mut previous = std::mem::take(&mut s.sources);
    let engaged = previous.iter().any(|source| !source.phase.is_idle());
    for (i, (cb, value)) in t.value.sources.iter().enumerate() {
        let prior = if let Some(old) = previous.iter_mut().find(|v| cb.same(&v.callback)) {
            std::mem::take(&mut old.phase)
        } else if let Some(i) = s.detached.iter().position(|d| cb.same(&d.callback)) {
            let mut r = s.detached.swap_remove(i).running;
            r.requested = engaged.then_some(false);
            Phase::Running(r)
        } else {
            Phase::Idle
        };
        let phase = if let Phase::Running(_) = prior {
            if let Some(class) = t.classes.get(i) {
                prior.update(&update(*class), changes)?
            } else {
                prior
            }
        } else {
            value.phase()
        };
        s.sources.push(Source {
            callback: cb.clone(),
            phase,
        });
    }
    for Source { callback, phase } in previous {
        if let Phase::Running(running) = phase {
            let mut running = running;
            running.requested = None;
            s.detached.push(Detached { callback, running });
        }
    }
    if let Some(kind) = t.worker_event {
        let tr = step.transaction();
        let picked = tr
            .is_user_event("input.complete")
            .then(|| tr.annotation(picked_completion()))
            .flatten();
        let class = classify(
            kind,
            kind == Interaction::Typing && s.config.activate_on_typing,
            picked,
            activation(state)?.as_ref(),
        );
        let st = SourceStep {
            previous_pos: cursor(step.start()),
            changes,
            selection_set: step.selection_set(),
            effects: &step.transaction().effects,
        };
        s.observe_update(&st, &update(class), changes, now);
    }
    if !t.batch {
        for open in step
            .transaction()
            .effects
            .iter()
            .filter_map(completion_active_request)
        {
            if open {
                s.start_completion(now);
            } else {
                s.close_completion_at(now);
            }
        }
    }
    t.value.dialog(s);
    if s.anchor.is_some() {
        s.shown_at.get_or_insert(now);
    } else {
        s.shown_at = None;
    }
    Ok(())
}

pub(in crate::autocomplete) fn publication(
    s: &CompletionSourceSession,
) -> Result<Option<StateEffect>, EditError> {
    let r = s.state.field(&FIELD)?;
    if r.as_ref().and_then(|r| r.value.get()).map_or_else(
        || s.status() == CompletionStatus::Inactive,
        |t| t.value.matches(s),
    ) {
        return Ok(None);
    }
    Ok(Some(RESULT.of(Arc::new(Frozen::read(s)))))
}

/// Completion status in this immutable editor snapshot, independent of the view.
pub fn completion_status(state: &EditorState) -> CompletionStatus {
    let r = state.field(&FIELD).expect("typed completion field");
    let Some(v) = r.as_ref().and_then(|r| r.value.get()) else {
        return CompletionStatus::Inactive;
    };
    if v.value
        .sources
        .iter()
        .any(|(_, p)| matches!(p, Value::Pending(_)))
    {
        CompletionStatus::Pending
    } else if v.value.options().is_some() {
        CompletionStatus::Active
    } else {
        CompletionStatus::Inactive
    }
}
/// Options available to commands. A retained disabled list contributes no items.
pub fn current_completions(state: &EditorState) -> Arc<[Arc<PickedCompletion>]> {
    state
        .field(&FIELD)
        .expect("typed completion field")
        .and_then(|r| Some(r.value.get()?.value.options()?.0.clone()))
        .unwrap_or_default()
}
/// The selected option's global index, or `None` for a disabled or unselected dialog.
pub fn selected_completion_index(state: &EditorState) -> Option<usize> {
    let r = state.field(&FIELD).expect("typed completion field")?;
    let v = &r.value.get()?.value;
    v.options()?;
    v.ready.selected_index()
}
/// The original source item selected in this snapshot.
pub fn selected_completion(state: &EditorState) -> Option<Arc<PickedCompletion>> {
    let i = selected_completion_index(state)?;
    current_completions(state).get(i).cloned()
}
