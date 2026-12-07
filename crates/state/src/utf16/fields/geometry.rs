//! The slot resolver is independent of the coordinate system of the editor.
use super::*;
use crate::utf16::numeric;

#[derive(Clone, Copy)]
pub(in crate::utf16) enum Geometry<'a> {
    Unit(&'a Text, CandidateSelection<'a>),
    Number(&'a numeric::StateSnapshot),
}

#[derive(Clone, Copy)]
pub(super) enum Document<'a> {
    Unit(&'a Text),
    Number(
        &'a numeric::StateSnapshot,
        &'a OnceCell<Result<Text, crate::EditError>>,
    ),
}
impl<'a> Document<'a> {
    pub(super) fn checked(self) -> &'a Text {
        match self {
            Self::Unit(t) => t,
            Self::Number(s, cache) => project(cache.get_or_init(|| s.text().to_checked()).as_ref()),
        }
    }
    fn geometry(self, selection: CandidateSelection<'a>) -> Geometry<'a> {
        match self {
            Self::Unit(t) => Geometry::Unit(t, selection),
            Self::Number(s, _) => Geometry::Number(s),
        }
    }
}
fn project<T, E>(r: Result<T, E>) -> T {
    selection_view::require(r.map_err(|_| ConfigurationError::InvalidFieldData))
}

pub(super) enum Inputs<'a> {
    Unit {
        start: &'a EditorState,
        plan: &'a TransactionPlan,
        inverse: &'a ChangeSet,
    },
    Number {
        start: &'a numeric::EditorState,
        plan: &'a numeric::TransactionPlan,
        checked: &'a OnceCell<Result<TransactionPlan, crate::EditError>>,
        inverse: &'a OnceCell<Result<ChangeSet, crate::EditError>>,
    },
}
impl Inputs<'_> {
    pub(super) fn start(&self) -> &EditorState {
        match self {
            Self::Unit { start, .. } => start,
            Self::Number { start, .. } => project(start.to_checked()),
        }
    }
    pub(super) fn plan(&self) -> &TransactionPlan {
        match self {
            Self::Unit { plan, .. } => plan,
            Self::Number { plan, checked, .. } => {
                project(checked.get_or_init(|| plan.as_unit()).as_ref())
            }
        }
    }
    pub(super) fn inverse(&self) -> &ChangeSet {
        match self {
            Self::Unit { inverse, .. } => inverse,
            Self::Number {
                start,
                plan,
                inverse,
                ..
            } => project(
                inverse
                    .get_or_init(|| plan.changes.invert(start.snapshot().text()).to_checked())
                    .as_ref(),
            ),
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::utf16) struct ReadContext<'a> {
    pub(super) geometry: Geometry<'a>,
    pub(super) config: &'a StateConfig,
    pub(super) values: &'a dyn Values,
}

impl StateContext<'_> {
    pub(in crate::utf16) fn read_context(&self) -> ReadContext<'_> {
        ReadContext {
            geometry: self.text.geometry(self.selection.number()),
            config: self.config,
            values: self.values,
        }
    }
    pub(in crate::utf16) fn with_number<T>(
        &self,
        f: impl FnOnce(&numeric::StateContext<'_>) -> T,
    ) -> T {
        self.read_context().with_number(f)
    }
}

impl numeric::StateContext<'_> {
    pub(in crate::utf16) fn read_context(&self) -> ReadContext<'_> {
        ReadContext {
            geometry: Geometry::Number(self.snapshot),
            config: self.config,
            values: self.values,
        }
    }
    pub(in crate::utf16) fn with_checked<T>(
        &self,
        f: impl FnOnce(&StateContext<'_>) -> Result<T, ConfigurationError>,
    ) -> Result<T, ConfigurationError> {
        self.read_context().with_candidate(|s| s.with_view(f))
    }
}

impl ReadContext<'_> {
    pub(in crate::utf16) fn field_value(&self, key: Key) -> Result<Value, ConfigurationError> {
        self.values
            .get(key)?
            .ok_or(ConfigurationError::MissingField)
    }
    pub(in crate::utf16) fn with_candidate<T>(
        &self,
        f: impl FnOnce(&StateContext<'_, CandidateSelection<'_>>) -> Result<T, ConfigurationError>,
    ) -> Result<T, ConfigurationError> {
        let cache = OnceCell::new();
        let checked;
        let (text, selection) = match self.geometry {
            Geometry::Unit(t, s) => (Document::Unit(t), s),
            Geometry::Number(s) => {
                checked = s.selection().to_checked().ok();
                (
                    Document::Number(s, &cache),
                    checked.as_ref().map_or_else(
                        || CandidateSelection::Numeric(s.selection()),
                        CandidateSelection::Checked,
                    ),
                )
            }
        };
        let state = StateContext {
            text,
            selection,
            config: self.config,
            values: self.values,
        };
        if matches!(self.geometry, Geometry::Number(_)) {
            selection_view::partial(|| f(&state))
        } else {
            f(&state)
        }
    }

    pub(in crate::utf16) fn with_number<T>(
        &self,
        f: impl FnOnce(&numeric::StateContext<'_>) -> T,
    ) -> T {
        let snapshot;
        let snapshot = match self.geometry {
            Geometry::Number(s) => s,
            Geometry::Unit(text, selection) => {
                snapshot = numeric::StateSnapshot::from_parts(
                    text.clone().into(),
                    selection.as_numeric().into_owned(),
                    self.config,
                );
                &snapshot
            }
        };
        f(&numeric::StateContext {
            snapshot,
            values: self.values,
            config: self.config,
        })
    }
}

pub(in crate::utf16) enum UpdateContext<'a> {
    Unit(&'a CandidateUpdate<'a>),
    Number {
        update: &'a numeric::FieldUpdate<'a>,
        start: &'a numeric::EditorState,
        plan: &'a numeric::TransactionPlan,
        candidate: &'a OnceCell<CandidateIdentity>,
    },
}

impl UpdateContext<'_> {
    pub(in crate::utf16) fn with_candidate<T>(
        &self,
        f: impl FnOnce(&CandidateUpdate<'_>) -> Result<T, ConfigurationError>,
    ) -> Result<T, ConfigurationError> {
        match self {
            Self::Unit(tr) => f(tr),
            Self::Number {
                update,
                start,
                plan,
                candidate,
            } => update.state.read_context().with_candidate(|state| {
                f(&StateUpdate {
                    inputs: &Inputs::Number {
                        start,
                        plan,
                        checked: &OnceCell::new(),
                        inverse: &OnceCell::new(),
                    },
                    state: *state,
                    candidate,
                })
            }),
        }
    }
    pub(in crate::utf16) fn with_number<T>(
        &self,
        f: impl FnOnce(&numeric::FieldUpdate<'_>) -> Result<T, ConfigurationError>,
    ) -> Result<T, ConfigurationError> {
        match self {
            Self::Number { update, .. } => f(update),
            Self::Unit(tr) => {
                let origin = tr.start().context();
                let start = origin.read_context();
                let result = ReadContext {
                    geometry: tr.state.text.geometry(tr.state.selection),
                    config: tr.state.config,
                    values: tr.state.values,
                };
                let plan = tr.transaction();
                let selection = match (&plan.selection, &plan.pending_selection) {
                    (Some(sel), _) => sel.into(),
                    (_, Some(sel)) => sel.as_numeric().clone(),
                    _ => (&plan
                        .new_selection(tr.start())
                        .map_err(|_| ConfigurationError::InvalidFieldData)?)
                        .into(),
                };
                start.with_number(|start| {
                    result.with_number(|state| {
                        f(&numeric::FieldUpdate {
                            start,
                            state,
                            changes: &(&plan.changes).into(),
                            new_selection: &selection,
                            effects: &plan.effects,
                            annotations: &plan.annotations,
                            scroll_into_view: plan.scroll_into_view,
                        })
                    })
                })
            }
        }
    }
}
