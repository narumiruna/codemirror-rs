//! Query synchronization for a host-rendered stock Search form.

use codemirror_state::{
    EditError,
    utf16::{EditorState, Transaction, TransactionPlan},
};

use super::{
    QueryCommand, QueryCommandResult, RegExpCommandError, SearchOptions, SearchPanelInput,
    SearchQuery, SearchTarget, get_search_query,
    query_state::{SET_QUERY, effect_plan},
    search_panel_open, set_search_query,
};

/// The editable fields of the stock Search panel, in lossless UTF-16 units.
/// The replacement value is retained even if the panel hides its controls.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchPanelFields {
    pub search: Vec<u16>,
    pub replacement: Vec<u16>,
    pub case_sensitive: bool,
    pub regexp: bool,
    pub whole_word: bool,
}

impl From<&SearchQuery> for SearchPanelFields {
    fn from(query: &SearchQuery) -> Self {
        let options = query.options();
        Self {
            search: query.search().to_vec(),
            replacement: query.replacement_text().to_vec(),
            case_sensitive: options.case_sensitive,
            regexp: options.regexp,
            whole_word: options.whole_word,
        }
    }
}

/// A text field that can run a command on Enter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchPanelField {
    Search,
    Replacement,
}

/// The query form for one open stock Search panel. The host renders the
/// fields, handles focus and key bindings, and dispatches transaction plans.
/// The model preserves raw units. The host enforces any single-line input rules.
/// Discard the form when the panel closes and mount a new one on reopen.
#[derive(Debug)]
pub struct SearchPanelForm {
    fields: SearchPanelFields,
    query: SearchQuery,
    shows_replacement: bool,
}

impl SearchPanelForm {
    /// Seed the fields from the installed query. Return `None` if the panel
    /// is closed. Replacement controls are visible only if the state is
    /// writable at mount time. This visibility does not change until reopen.
    pub fn mount(state: &EditorState) -> Option<Self> {
        search_panel_open(state).then(|| {
            let query = get_search_query(state);
            Self {
                fields: (&query).into(),
                query,
                shows_replacement: !state.read_only(),
            }
        })
    }

    pub fn fields(&self) -> &SearchPanelFields {
        &self.fields
    }

    /// Copy host input into these fields before calling [`Self::commit`].
    /// Editing the fields alone does not change the installed query.
    pub fn fields_mut(&mut self) -> &mut SearchPanelFields {
        &mut self.fields
    }

    pub fn shows_replacement(&self) -> bool {
        self.shows_replacement
    }

    /// Commit the current fields on a text field change or keyup, or on a
    /// checkbox change. Use the pinned query equality: a literal flag alone
    /// does not cause a commit, but a custom match test does. When a commit
    /// occurs, the new query has neither option, even if the input is invalid.
    /// Record the query in the form before dispatching the returned plan.
    pub fn commit(&mut self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        let query = SearchQuery::from_input(
            &self.fields.search,
            SearchOptions {
                case_sensitive: self.fields.case_sensitive,
                regexp: self.fields.regexp,
                whole_word: self.fields.whole_word,
                literal: false,
            },
        )
        .with_replacement(&self.fields.replacement);
        if query == self.query {
            return Ok(None);
        }
        let plan = effect_plan(state, vec![set_search_query(query.clone())])?;
        self.query = query;
        Ok(Some(plan))
    }

    /// Follow accepted query effects in order while the panel is open.
    /// An effect equal to the last form query leaves pending field edits
    /// intact. Return `true` if the host must write the new values to its
    /// controls. Document and selection changes alone do not rewrite them.
    pub fn update(&mut self, transaction: &Transaction) -> bool {
        let mut changed = false;
        for query in transaction
            .effects
            .iter()
            .filter_map(|effect| effect.get(&SET_QUERY))
        {
            if query != &self.query {
                self.fields = query.into();
                self.query = query.clone();
                changed = true;
            }
        }
        changed
    }

    /// Run the stock Enter action for the focused field after any host key
    /// bindings decline it. Use the installed query, not pending edits.
    /// In Search, Shift selects the previous match instead of the next.
    /// In Replacement, Enter always runs Replace Next. Consume Enter even
    /// without an update (`Some(Unhandled)`); return `None` for a hidden
    /// replacement field.
    pub fn enter(
        &self,
        target: &dyn SearchTarget,
        field: SearchPanelField,
        shift: bool,
    ) -> Result<Option<QueryCommandResult>, RegExpCommandError> {
        let (command, input) = match field {
            SearchPanelField::Search => (
                if shift {
                    QueryCommand::FindPrevious
                } else {
                    QueryCommand::FindNext
                },
                SearchPanelInput::Focused,
            ),
            SearchPanelField::Replacement if self.shows_replacement => {
                (QueryCommand::ReplaceNext, SearchPanelInput::Unfocused)
            }
            SearchPanelField::Replacement => return Ok(None),
        };
        command.run(target, input).map(Some)
    }
}
