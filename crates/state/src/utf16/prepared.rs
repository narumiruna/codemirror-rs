//! Source-bound transaction candidates and their lazy result state.

use std::sync::{Arc, OnceLock};

use crate::EditError;

use super::{
    CandidateSelection, ChangeSet, Configuration, EditorSelection, EditorState, FieldValues,
    StateContext, Text, Transaction, TransactionPlan, numeric,
};

#[derive(Debug)]
enum Evaluated {
    Checked(EditorState, ChangeSet),
    Numeric(Box<NumericResult>),
}

#[derive(Debug)]
struct NumericResult {
    text: Arc<Text>,
    configuration: Configuration,
    selection: numeric::EditorSelection,
    fields: FieldValues,
}

/// A read-only transaction candidate tied to its exact starting snapshot.
///
/// Get a final candidate from [`EditorState::prepare_transaction`]. Inspect
/// its plan or projections without running field or facet callbacks. Use
/// [`Self::state`] to evaluate the result without publishing it, or consume
/// the candidate with [`Self::apply`] to accept it. Dropping the candidate
/// does not notify fields. `apply` cannot take a different source state.
///
/// ```compile_fail
/// # fn drop_source(source: codemirror_state::utf16::EditorState)
/// #     -> Result<(), codemirror_state::EditError> {
/// let prepared = source.prepare_transaction(&[])?;
/// drop(source); // The prepared transaction still borrows this snapshot.
/// prepared.apply()?;
/// # Ok(())
/// # }
/// ```
#[must_use = "a prepared transaction only notifies fields when applied"]
#[derive(Debug)]
pub struct PreparedTransaction<'a> {
    start: &'a EditorState,
    plan: TransactionPlan,
    document: OnceLock<Result<Arc<Text>, EditError>>,
    result: OnceLock<Result<Evaluated, EditError>>,
}

impl<'a> PreparedTransaction<'a> {
    pub(super) fn new(start: &'a EditorState, plan: TransactionPlan) -> Self {
        Self {
            start,
            plan,
            document: OnceLock::new(),
            result: OnceLock::new(),
        }
    }

    /// The source of the changes and the starting field values.
    pub fn start(&self) -> &'a EditorState {
        self.start
    }

    /// The changes, explicit selection, and metadata for this candidate.
    pub fn plan(&self) -> &TransactionPlan {
        &self.plan
    }

    /// The edited document, without resolving fields or facets. If there
    /// are no replacement sections, return the starting document itself.
    /// The result state uses this same document.
    pub fn new_doc(&self) -> Result<&Text, EditError> {
        self.document().map(Arc::as_ref)
    }

    fn document(&self) -> Result<&Arc<Text>, EditError> {
        self.document
            .get_or_init(|| self.start.updated_document(&self.plan.changes))
            .as_ref()
            .map_err(|error| *error)
    }

    /// The proposed selection before normalization, without resolving fields
    /// or facets.
    pub fn new_selection(&self) -> Result<EditorSelection, EditError> {
        self.plan.new_selection(self.start)
    }

    /// Evaluate the candidate's result and report whether it reconfigures
    /// extensions. An invalid result returns its error. Like [`Self::state`],
    /// this caches the result without notifying accepted-update observers.
    pub fn reconfigured(&self) -> Result<bool, EditError> {
        self.evaluated()?;
        Ok(super::Configuration::has_changes(&self.plan.effects))
    }

    /// Evaluate and cache the candidate's result, including any error.
    /// This does not call field `after_update` hooks. A subsequent read or
    /// application of this candidate uses the same result.
    pub fn state(&self) -> Result<&EditorState, EditError> {
        match self.evaluated()? {
            Evaluated::Checked(state, _) => Ok(state),
            Evaluated::Numeric(_) => Err(EditError::InvalidSelection),
        }
    }

    /// Read the evaluated result without adopting it as a checked editor. A
    /// candidate-aware field can use the exact Number selection. Fields and
    /// computed facets that require checked geometry fail explicitly.
    pub fn result_context(&self) -> Result<StateContext<'_, CandidateSelection<'_>>, EditError> {
        Ok(match self.evaluated()? {
            Evaluated::Checked(s, _) => s.0.fields.candidate_context(
                s.text(),
                CandidateSelection::Checked(s.selection()),
                s.config(),
            ),
            Evaluated::Numeric(s) => s.fields.candidate_context(
                &s.text,
                CandidateSelection::Numeric(&s.selection),
                &s.configuration.settings,
            ),
        })
    }

    pub(super) fn number_state(&self) -> Result<numeric::EditorState, EditError> {
        Ok(match self.evaluated()? {
            Evaluated::Checked(s, _) => s.into(),
            Evaluated::Numeric(s) => numeric::EditorState::from_resolved(
                numeric::StateSnapshot::from_parts(
                    s.text.as_ref().clone().into(),
                    s.selection.clone(),
                    &s.configuration.settings,
                ),
                s.configuration.clone(),
                s.fields.clone(),
            ),
        })
    }

    fn evaluated(&self) -> Result<&Evaluated, EditError> {
        self.result
            .get_or_init(|| self.evaluate())
            .as_ref()
            .map_err(|e| *e)
    }

    /// Apply to the bound starting snapshot without running transaction
    /// hooks again. Notify fields only after successful result evaluation.
    pub fn apply(self) -> Result<Transaction, EditError> {
        self.evaluated()?;
        let Evaluated::Checked(state, inverse) =
            self.result.into_inner().expect("result evaluated")?
        else {
            return Err(EditError::InvalidSelection);
        };
        state.0.fields.notify_update(self.start, &state)?;
        Ok(Transaction {
            state,
            inverse,
            effects: self.plan.effects,
            annotations: self.plan.annotations,
            scroll_into_view: self.plan.scroll_into_view,
        })
    }

    /// Return the resolved mutable plan and discard any cached result.
    /// Applying the plan evaluates its fields again.
    pub fn into_plan(self) -> TransactionPlan {
        self.plan
    }

    fn evaluate(&self) -> Result<Evaluated, EditError> {
        let start = self.start;
        let current = &start.0.configuration;
        let replacement = current.next(&self.plan.effects)?;
        let configuration = replacement.as_ref().unwrap_or(current).clone();
        self.plan.check(start)?;
        let text = self.document()?.clone();
        // State 6.7.6 applies the starting policy even when configuration changes.
        let multiple = start.config().allow_multiple_selections();
        let selection = match (&self.plan.selection, &self.plan.pending_selection) {
            (None, Some(raw)) => {
                let raw = if multiple {
                    raw.as_numeric().clone()
                } else {
                    raw.as_numeric().as_single()
                };
                raw.to_checked().map_err(|_| raw)
            }
            _ => Ok(self.new_selection()?),
        };
        let inverse = self.plan.changes.invert(start.text())?;
        let reconfigured = replacement
            .as_ref()
            .map(|config| FieldValues::reconfigure(start, &config.settings))
            .transpose()?;
        let previous = reconfigured.as_ref().unwrap_or(&start.0.fields);
        let selection = match selection {
            Ok(selection) => selection,
            Err(selection) => {
                let fields = previous.update_numeric(
                    start,
                    &text,
                    &configuration.settings,
                    &selection,
                    &self.plan,
                    &inverse,
                )?;
                return Ok(Evaluated::Numeric(Box::new(NumericResult {
                    text,
                    configuration,
                    selection,
                    fields,
                })));
            }
        };
        let mut state = EditorState::with_document(text, selection, configuration, multiple)?;
        let fields = previous.update(start, &state, &self.plan, &inverse)?;
        Arc::make_mut(&mut state.0).fields = fields;
        state.0.fields.notify_resolved(start, &state)?;
        Ok(Evaluated::Checked(state, inverse))
    }
}
