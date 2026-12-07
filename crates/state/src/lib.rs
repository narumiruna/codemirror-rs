//! Text, selections, transactions, and undo history for a native editor.
//!
//! The main editor APIs use UTF-8 byte offsets and keep original line endings.
//! The separate [`utf16`] module supports lossless unit-coordinate edits.

use std::sync::Arc;

mod change;
mod change_by_range;
mod columns;
mod config_merge;
#[doc(hidden)]
pub mod extension;
mod field_value;
mod history_annotation;
mod history_policy;
mod js_number;
mod language_data;
#[doc(hidden)]
pub mod line_projection;
mod publication;
mod range_set;
mod selection;
mod serialization;
mod state_config;
mod syntax_error;
mod text;
mod transaction_filter;
mod transaction_merge;
mod transaction_meta;
mod transaction_validation;
pub mod utf16;
mod word;

pub use change::{Assoc, Change, ChangeDesc, ChangeSet, ChangeSpec, MapMode, RangeTouch};
pub use change_by_range::RangeEdit;
pub use columns::{count_column, find_column};
pub use config_merge::{
    ConfigIterableHost, ConfigMergeError, ConfigMergeHost, ConfigObject, ConfigReadHost,
    ConfigSymbol, ConfigValue, LiveConfigObject, OrdinaryConfigHost, combine_config,
    combine_config_entries, combine_config_iter_with_host, combine_config_objects,
    combine_config_try_values, combine_config_values, combine_config_with_host,
};
use extension::Extensions;
pub use extension::{
    APPEND_CONFIG, Compartment, ConfigurationError, Extension, Facet, FacetReader, Precedence,
    RECONFIGURE, ResolvedValues, StateContext, StateField, StateFieldOptions, StateFieldReader,
    StateUpdate, post_resolve,
};
pub use history_annotation::HistoryIsolation;
pub use history_policy::HistoryPolicy;
pub use language_data::{CommentTokens, LanguageData, language_data_provider};
pub use publication::StatePublication;
pub use range_set::{
    Range, RangeComparator, RangeCursor, RangeSet, RangeSetBuilder, RangeSetError, RangeSetUpdate,
    RangeValue, SpanIterator,
};
pub use selection::{EditorSelection, SelectionRange};
#[doc(hidden)]
pub use serialization::LogicalUtf16;
pub use serialization::{JsonField, SerializationError};
pub use state_config::{
    ALLOW_MULTIPLE_SELECTIONS, HISTORY_INFER_SELECTION, LINE_SEPARATOR, PHRASES,
    PRESERVE_REPLACEMENTS, PhraseMap, READ_ONLY, TAB_SIZE, TRANSACTION_DRAFT_SCOPES,
    TRANSACTION_TIMESTAMPS,
};
pub use syntax_error::SyntaxError;
pub use text::{Line, Text, TextCursor, TextLineCursor};
pub use transaction_filter::{
    ChangePermission, TransactionExtension, TransactionFilterResult, change_filter,
    transaction_extender, transaction_filter, transaction_spec_filter,
};
pub use transaction_merge::TransactionCoordinates;
pub use transaction_meta::{Annotation, AnnotationType, EffectMap, StateEffect, StateEffectType};
pub use transaction_validation::{TransactionConfiguration, TransactionValidation};
pub use word::{CharCategorizer, CharCategory, find_cluster_break, word_characters};

/// An invalid edit or selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditError {
    InvalidRange,
    OverlappingChanges,
    InvalidSelection,
    MismatchedLength,
    /// A prepared transaction belongs to another starting snapshot.
    MismatchedSnapshot,
    /// The replacement would make the document too long to address as a string.
    LengthOverflow,
    Configuration(ConfigurationError),
}

impl From<ConfigurationError> for EditError {
    fn from(error: ConfigurationError) -> Self {
        Self::Configuration(error)
    }
}

/// A group of changes in old-document coordinates with an optional new selection.
#[derive(Clone, Debug, Default)]
pub struct Transaction {
    changes: ChangeSet,
    selection: Option<EditorSelection>,
    effects: Vec<StateEffect>,
    annotations: Vec<Annotation>,
    scroll_into_view: bool,
    unfiltered: bool,
    preserve_spec_replacements: bool,
}

impl Transaction {
    pub fn new(changes: ChangeSet) -> Self {
        Self {
            changes,
            ..Self::default()
        }
    }

    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }

    /// Replace the changes in the transaction without changing its other data.
    pub fn with_changes(mut self, changes: ChangeSet) -> Self {
        self.changes = changes;
        self
    }

    pub fn selection(&self) -> Option<&EditorSelection> {
        self.selection.as_ref()
    }

    pub fn effects(&self) -> &[StateEffect] {
        &self.effects
    }

    #[doc(hidden)]
    pub fn prepend_annotation(mut self, annotation: Annotation) -> Self {
        self.annotations.insert(0, annotation);
        self
    }

    pub fn annotations(&self) -> &[Annotation] {
        &self.annotations
    }

    pub fn annotation<T: Send + Sync + 'static>(&self, kind: &AnnotationType<T>) -> Option<&T> {
        kind.first_value(&self.annotations)
    }

    pub fn with_effects(mut self, effects: impl IntoIterator<Item = StateEffect>) -> Self {
        self.effects.extend(effects);
        self
    }

    pub fn with_annotation(mut self, annotation: Annotation) -> Self {
        self.annotations.push(annotation);
        self
    }

    pub fn scroll_into_view(&self) -> bool {
        self.scroll_into_view
    }

    pub fn with_scroll_into_view(mut self) -> Self {
        self.scroll_into_view = true;
        self
    }

    /// Bypass change and transaction filters. Extenders still run.
    pub fn without_filtering(mut self) -> Self {
        self.unfiltered = true;
        self
    }

    pub fn with_selection(mut self, selection: EditorSelection) -> Self {
        self.selection = Some(selection);
        self
    }
}

/// The effective changes after validation and any no-op removal.
#[derive(Debug)]
pub struct AppliedEdit {
    pub forward: ChangeSet,
    /// Revert the accepted changes. Requires the edited document's byte length.
    pub inverse: ChangeSet,
}

/// The non-text data needed to roll back an accepted update.
#[doc(hidden)]
pub struct StateCheckpoint {
    selection: EditorSelection,
    extensions: Extensions,
    publications: Vec<Arc<dyn StatePublication>>,
}

impl StateCheckpoint {
    /// Restore the original state. The caller must pass the exact inverse of
    /// the accepted text edit, or `None` if the text did not change.
    pub fn restore(self, state: &mut EditorState, inverse: Option<&ChangeSet>) {
        if let Some(inverse) = inverse {
            inverse.apply(&mut state.text);
        }
        state.selection = self.selection;
        state.extensions = self.extensions;
        state.publications = self.publications;
    }
}

/// The authoritative text and selection, with no dependency on a view.
#[derive(Clone, Debug)]
pub struct EditorState {
    text: Text,
    selection: EditorSelection,
    extensions: Extensions,
    publications: Vec<Arc<dyn StatePublication>>,
}

impl EditorState {
    pub fn new(source: impl Into<String>) -> Self {
        Self::from_text(Text::new(source))
    }

    /// Use an existing document without copying its storage or changing its bytes.
    /// The selection starts at byte zero and there are no extensions.
    pub fn from_text(text: Text) -> Self {
        Self {
            text,
            selection: EditorSelection::single(0, 0),
            extensions: Extensions::default(),
            publications: Vec::new(),
        }
    }

    /// Create a state with an initial set of extensions.
    pub fn with_extensions(
        source: impl Into<String>,
        extension: Extension,
    ) -> Result<Self, ConfigurationError> {
        Self::with_text_extensions(Text::new(source), extension)
    }

    fn with_text_extensions(text: Text, extension: Extension) -> Result<Self, ConfigurationError> {
        let mut state = Self::from_text(text);
        state.extensions = Extensions::create(extension, &state.text, &state.selection)?;
        Ok(state)
    }

    pub fn context(&self) -> StateContext<'_> {
        self.extensions.context(&self.text, &self.selection)
    }

    #[doc(hidden)]
    pub fn has_reconfiguration(&self, transaction: &Transaction) -> bool {
        !matches!(
            self.extensions.prepare_reconfiguration(transaction),
            Ok(None)
        )
    }

    pub fn compartment(&self, compartment: &Compartment) -> Option<&Extension> {
        self.extensions.compartment(compartment)
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    pub fn selection(&self) -> &EditorSelection {
        &self.selection
    }

    /// Set the selection without running transaction filters.
    pub fn set_selection(&mut self, selection: EditorSelection) -> Result<(), EditError> {
        self.update(
            Transaction::default()
                .with_selection(selection)
                .without_filtering(),
        )
    }

    /// Apply an edit without recording history. Use history for undoable edits.
    /// Errors leave the state unchanged.
    pub fn update(&mut self, transaction: Transaction) -> Result<(), EditError> {
        self.apply(transaction).map(|_| ())
    }

    /// Apply the filtered transaction and report the accepted text edit.
    pub fn apply(&mut self, transaction: Transaction) -> Result<Option<AppliedEdit>, EditError> {
        let transaction = self.filter_transaction(transaction)?;
        self.apply_resolved(transaction)
    }

    #[doc(hidden)]
    pub fn checkpoint(&self) -> StateCheckpoint {
        StateCheckpoint {
            selection: self.selection.clone(),
            extensions: self.extensions.clone(),
            publications: self.publications.clone(),
        }
    }

    fn refresh_publication_fields(
        &mut self,
        effect: Option<StateEffect>,
    ) -> Result<ChangeDesc, EditError> {
        let transaction = Transaction::default().with_add_to_history(false);
        let changes = transaction.changes().desc(self.text.len())?;
        if let Some(effect) = effect {
            let filtered = self.filter_transaction(transaction.with_effects([effect.clone()]))?;
            // This commit has no document, selection, history or view-event
            // transition. Never apply a filter replacement as a publication.
            if !filtered.changes().is_empty()
                || filtered.selection().is_some()
                || filtered.scroll_into_view()
                || !matches!(filtered.effects(), [accepted] if effect.same_value(accepted))
            {
                return Err(EditError::MismatchedSnapshot);
            }
            self.apply_resolved(filtered)?;
            return Ok(changes);
        }
        let current = (&self.text, &self.selection);
        let extensions = self
            .extensions
            .update(current, current, &transaction, &changes, None)?;
        self.extensions = extensions;
        Ok(changes)
    }

    /// Apply a transaction after the caller has run its filters and extenders.
    pub fn apply_resolved(
        &mut self,
        transaction: Transaction,
    ) -> Result<Option<AppliedEdit>, EditError> {
        self.apply_with_replacement_policy(transaction, false)
    }

    #[doc(hidden)]
    pub fn apply_with_replacement_policy(
        &mut self,
        mut transaction: Transaction,
        force_preserve_replacements: bool,
    ) -> Result<Option<AppliedEdit>, EditError> {
        let source = &self.text;
        transaction.check_candidate(source)?;
        transaction_validation::validate_before(self.context(), &transaction)?;
        let reconfiguration = self.extensions.prepare_reconfiguration(&transaction)?;
        transaction_validation::validate_configuration(
            self.context(),
            &transaction,
            reconfiguration.as_ref(),
        )?;
        let preserve_replacements = force_preserve_replacements
            || transaction.preserves_replacements()
            || (self.extensions.active()
                && *self.context().facet(&state_config::PRESERVE_REPLACEMENTS)?)
            || reconfiguration
                .as_ref()
                .is_some_and(|config| config.has_facet(&state_config::PRESERVE_REPLACEMENTS));
        let changes = &mut transaction.changes;
        if !preserve_replacements {
            changes.remove_noops(source);
        }
        let selection = match transaction.selection.clone() {
            Some(selection) => selection,
            None => {
                let selection = self.selection.map(changes);
                selection.check(|pos| changes.is_boundary_after(source, pos))?;
                selection
            }
        };
        let selection = if selection.ranges().len() > 1 && !self.allows_multiple_selections() {
            selection.as_single()
        } else {
            selection
        };
        let inverse = (!changes.is_empty()).then(|| changes.invert(source));
        let changes = &transaction.changes;
        if self.extensions.active()
            || reconfiguration.is_some()
            || transaction_validation::has_validation(&transaction)
        {
            let desc = changes.desc(source.len())?;
            let mut text = self.text.clone();
            changes.apply(&mut text);
            let reconfigured = reconfiguration.is_some();
            let extensions = self.extensions.update(
                (&self.text, &self.selection),
                (&text, &selection),
                &transaction,
                &desc,
                reconfiguration,
            )?;
            if !changes.is_empty() {
                self.publications.clear();
            } else if reconfigured {
                let start = self.extensions.context(&self.text, &self.selection);
                let next = extensions.context(&text, &selection);
                self.publications
                    .retain(|publication| publication.retain(&start, &next));
            }
            self.text = text;
            self.extensions = extensions;
        } else {
            if !changes.is_empty() {
                self.publications.clear();
            }
            changes.apply(&mut self.text);
        }
        self.selection = selection;
        Ok(inverse.map(|inverse| AppliedEdit {
            forward: transaction.changes,
            inverse,
        }))
    }
}
