//! Lossless UTF-16 text and headless edits, separate from native byte positions.
//!
//! Use this path when an input can contain lone surrogates or a position can
//! split a surrogate pair. Do not pass its offsets to the UTF-8 byte APIs.
//! This state retains input settings for line breaks, multiple selections, and
//! transaction hooks. It supports mapped effects, annotations, inverse edits,
//! lossless JSON, and typed fields. Use [`Extension`] and [`Compartment`] to
//! group settings by priority and change them through transactions.

use std::sync::{Arc, Weak};

use crate::{Assoc, ConfigurationError, EditError};

mod cluster;
mod columns;
mod configuration;
mod cursor;
mod effects;
mod facets;
mod fields;
mod hooks;
mod input;
mod language_data;
pub mod numeric;
mod phrases;
mod prepared;
mod range_edit;
mod ranges;
mod selection;
mod spec;
mod text;
mod wire;
mod word;

pub use crate::{
    LanguageData, Precedence, StateFieldReader,
    change::utf16_changes::{Change, ChangeDesc, ChangeSet},
    config_merge::{
        ConfigIterableHost, ConfigMergeError, ConfigMergeHost, ConfigObject, ConfigReadHost,
        ConfigSymbol, ConfigValue, LiveConfigObject, OrdinaryConfigHost,
        combine_config_iter_with_host, combine_config_objects, combine_config_try_values,
        combine_config_unit_entries as combine_config_entries,
        combine_config_units as combine_config, combine_config_values, combine_config_with_host,
    },
};
pub use cluster::find_cluster_break;
pub use columns::{count_column, find_column};
use configuration::Configuration;
pub use configuration::{APPEND_CONFIG, Compartment, Extension, RECONFIGURE};
pub use cursor::{Direction, LineCursor, TextCursor};
pub use effects::{EffectMap, EffectMapping, StateEffect, StateEffectType};
pub use facets::{Facet, FacetDependencies, FacetOptions, FacetReader, READ_ONLY, TAB_SIZE};
use fields::FieldValues;
pub use fields::{
    CandidateIdentity, CandidateSelection, CandidateUpdate, FieldRegistration, ResolvedState,
    SelectionRanges, SelectionView, StateContext, StateField, StateFieldOptions, StateUpdate,
};
pub use hooks::{
    CHANGE_FILTER, CandidateFilterResult, ChangeFilter, TRANSACTION_EXTENDER, TRANSACTION_FILTER,
    TransactionExtender, TransactionExtension, TransactionFilter, TransactionFilterResult,
};
pub use input::{ChangeSpec, StateConfig, TextInput};
pub use language_data::{
    LANGUAGE_DATA, LanguageDataProvider, LanguageDataSource, NumberLanguageDataProvider,
    language_data_provider, language_data_provider_number, language_data_provider_with_side,
};
pub use phrases::{PHRASES, PhraseMap};
pub use prepared::PreparedTransaction;
pub use range_edit::{RangeEdit, SelectionEdit};
pub use ranges::{RangeSet, RangeSetBuilder, UnitRange};
pub use selection::{EditorSelection, SelectionRange};
pub use spec::{
    ChangePermission, PendingSelection, TransactionChanges, TransactionPlan, TransactionSpec,
};
pub use text::{Line, Text, Units};
pub use wire::{JsonField, read_json_string, write_json_string};
pub use word::CharCategorizer;

/// A lossless document with a selection, measured in UTF-16 units.
/// Cloning shares the snapshot. Equality compares cached field and facet
/// values by allocation identity. Use [`Self::same_snapshot`] to compare
/// the snapshots themselves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditorState(Arc<Snapshot>);

/// Exact identity of a snapshot without keeping its contents alive.
#[derive(Clone, Debug)]
pub struct SnapshotIdentity(Weak<Snapshot>);

impl SnapshotIdentity {
    /// Whether this identity names the supplied snapshot.
    pub fn matches(&self, state: &EditorState) -> bool {
        self.0.as_ptr() == Arc::as_ptr(&state.0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Snapshot {
    text: Arc<Text>,
    selection: EditorSelection,
    configuration: Configuration,
    fields: FieldValues,
}

impl EditorState {
    /// Create one headless state. Like an editor without extensions, retain
    /// only the main selection after validating its bounds.
    pub fn new(text: Text, selection: EditorSelection) -> Result<Self, EditError> {
        Self::from_configuration(
            text,
            selection,
            Configuration::from_settings(StateConfig::default())?,
        )
    }

    /// Create a state and retain `config` for later edits and JSON encoding.
    /// Parse raw units with the configured separator. Preserve the logical
    /// lines of structured text without parsing them again. Create registered
    /// fields after validating and normalizing the selection.
    pub fn new_with_config(
        doc: TextInput<'_>,
        selection: EditorSelection,
        config: StateConfig,
    ) -> Result<Self, EditError> {
        let configuration = Configuration::from_settings(config)?;
        Self::from_configuration(
            doc.parse(&configuration.settings)?,
            selection,
            configuration,
        )
    }

    /// Create a state from ordered groups, precedence levels, and compartments.
    /// Resolve static text and selection policies before creating fields.
    pub fn new_with_extensions(
        doc: TextInput<'_>,
        selection: EditorSelection,
        extensions: Extension,
    ) -> Result<Self, EditError> {
        let configuration = Configuration::from_extension(extensions)?;
        Self::from_configuration(
            doc.parse(&configuration.settings)?,
            selection,
            configuration,
        )
    }

    fn from_configuration(
        text: Text,
        selection: EditorSelection,
        configuration: Configuration,
    ) -> Result<Self, EditError> {
        let multiple = configuration.settings.allow_multiple_selections();
        let mut state = Self::with_document(Arc::new(text), selection, configuration, multiple)?;
        Arc::make_mut(&mut state.0).fields = FieldValues::create(&state)?;
        Ok(state)
    }

    fn with_document(
        text: Arc<Text>,
        selection: EditorSelection,
        configuration: Configuration,
        multiple: bool,
    ) -> Result<Self, EditError> {
        selection.check(text.len())?;
        let selection = if multiple {
            selection
        } else {
            selection.into_single()
        };
        Ok(Self(Arc::new(Snapshot {
            text,
            selection,
            configuration,
            fields: FieldValues::default(),
        })))
    }

    /// Whether these handles share the same snapshot, not just equal contents.
    pub fn same_snapshot(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Bind data to this exact source without retaining its document or fields.
    pub fn snapshot_identity(&self) -> SnapshotIdentity {
        SnapshotIdentity(Arc::downgrade(&self.0))
    }

    /// The resolved settings. Cloning these settings does not retain the
    /// original extension groups or live compartment overrides.
    pub fn config(&self) -> &StateConfig {
        &self.0.configuration.settings
    }

    /// The document. Updates with no replacement sections share this document
    /// even when split unchanged sections make the transaction report a change.
    pub fn text(&self) -> &Text {
        &self.0.text
    }

    pub fn selection(&self) -> &EditorSelection {
        &self.0.selection
    }

    pub fn context(&self) -> StateContext<'_> {
        self.0.fields.context(self)
    }

    /// Read a field by definition identity. An unregistered field returns `None`.
    pub fn field<T: Send + Sync + 'static>(
        &self,
        field: &StateFieldReader<T>,
    ) -> Result<Option<Arc<T>>, ConfigurationError> {
        self.context().field(field)
    }

    /// Read the configured output or its default when no provider is active.
    pub fn facet<T: Send + Sync + 'static>(
        &self,
        facet: &FacetReader<T>,
    ) -> Result<Arc<T>, ConfigurationError> {
        self.context().facet(facet)
    }

    /// Prepare an edit and its inverse without changing this snapshot. An
    /// explicit selection is measured in the new document. Otherwise map
    /// the saved selection through the changes with the default association.
    /// A `ChangeSet` already contains structured text and is not parsed again.
    /// This low-level operation updates fields but does not run transaction
    /// filters or extenders. To run those hooks, use [`Self::update_specs`].
    pub fn update(
        &self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
    ) -> Result<Transaction, EditError> {
        if self.config().fields.is_empty() && self.config().facets.is_empty() {
            return self.apply_document(changes, selection);
        }
        TransactionPlan {
            selection,
            ..TransactionPlan::new(changes.clone())
        }
        .apply(self)
    }

    fn updated_document(&self, changes: &ChangeSet) -> Result<Arc<Text>, EditError> {
        if changes.length() != self.text().len() {
            return Err(EditError::MismatchedLength);
        }
        // The pin applies only replacement sections. The flag for split
        // unchanged sections does not imply a new document.
        if changes.desc().changed_ranges().next().is_none() {
            Ok(self.0.text.clone())
        } else {
            changes.apply(self.text()).map(Arc::new)
        }
    }

    fn apply_document(
        &self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
    ) -> Result<Transaction, EditError> {
        let text = self.updated_document(changes)?;
        let selection = match selection {
            Some(selection) => selection,
            None => self.selection().map(changes, Assoc::Before)?,
        };
        // State 6.7.6 uses the start policy even when the config changes.
        let state = Self::with_document(
            text,
            selection,
            self.0.configuration.clone(),
            self.config().allow_multiple_selections(),
        )?;
        Ok(Transaction {
            state,
            inverse: changes.invert(self.text())?,
            effects: Vec::new(),
            annotations: Vec::new(),
            scroll_into_view: false,
        })
    }
}

/// A new snapshot and the edit that restores the original text. The inverse
/// does not restore the selection, configuration, or field values.
#[derive(Clone, Debug)]
pub struct Transaction {
    pub state: EditorState,
    pub inverse: ChangeSet,
    pub effects: Vec<StateEffect>,
    pub annotations: Vec<crate::Annotation>,
    pub scroll_into_view: bool,
}

impl Transaction {
    /// Whether the accepted description is nonempty. Equal-text replacements
    /// and split unchanged wire sections count as changes.
    pub fn doc_changed(&self) -> bool {
        !self.inverse.is_empty()
    }

    /// Whether an accepted effect replaced, appended, or reconfigured the
    /// extension configuration. This includes no-op reconfigurations, such
    /// as setting the same extension or updating an uninstalled compartment.
    pub fn reconfigured(&self) -> bool {
        Configuration::has_changes(&self.effects)
    }

    /// Match the first user event or one of its dot-separated subtypes.
    /// A missing or empty annotation never matches.
    pub fn is_user_event(&self, event: &str) -> bool {
        crate::transaction_meta::matches_event_name(&self.annotations, event)
    }

    /// Read the first stock user event as exact UTF-16 units, including an explicit empty label.
    pub fn user_event_units(&self) -> Option<std::borrow::Cow<'_, [u16]>> {
        self.annotations
            .iter()
            .find_map(crate::Annotation::user_event_name_units)
    }

    /// Match an exact unit label or one of its dot-separated subtypes.
    pub fn is_user_event_units(&self, event: &[u16]) -> bool {
        self.user_event_units()
            .is_some_and(|label| crate::transaction_meta::event_matches_units(&label, event))
    }

    /// Read the first annotation for this key.
    pub fn annotation<T: Send + Sync + 'static>(
        &self,
        key: &crate::AnnotationType<T>,
    ) -> Option<&T> {
        key.first_value(&self.annotations)
    }
}

// Type-erased metadata compares by value identity, the same rule used by
// the state config for callback identity.
impl PartialEq for Transaction {
    fn eq(&self, other: &Self) -> bool {
        self.state == other.state
            && self.inverse == other.inverse
            && self.scroll_into_view == other.scroll_into_view
            && self.effects.len() == other.effects.len()
            && self
                .effects
                .iter()
                .zip(&other.effects)
                .all(|(a, b)| a.same_value(b))
            && self.annotations.len() == other.annotations.len()
            && self
                .annotations
                .iter()
                .zip(&other.annotations)
                .all(|(a, b)| a.same_value(b))
    }
}

impl Eq for Transaction {}

/// Read at a UTF-16 code unit index. A valid pair returns one supplementary
/// code point. An unpaired surrogate, or a position on a low surrogate,
/// returns that unit's value. An index outside the input returns `None`.
pub fn code_point_at(text: &[u16], index: usize) -> Option<u32> {
    let [first, tail @ ..] = text.get(index..)? else {
        return None;
    };
    match (*first, tail.first().copied()) {
        (lead @ 0xd800..=0xdbff, Some(trail @ 0xdc00..=0xdfff)) => {
            Some(0x10000 + ((u32::from(lead) - 0xd800) << 10) + u32::from(trail) - 0xdc00)
        }
        (unit, _) => Some(u32::from(unit)),
    }
}

/// Return the number of UTF-16 units for a Unicode code point.
pub const fn code_point_size(code: u32) -> usize {
    if code < 0x10000 { 1 } else { 2 }
}

/// Encode one Unicode code point without allocating. This accepts surrogate
/// values and rejects values greater than `0x10ffff`. For State's unchecked
/// number arithmetic, use [`numeric::from_code_point`].
pub fn from_code_point(code: u32) -> Option<impl ExactSizeIterator<Item = u16>> {
    let units = match code {
        0..=0xffff => [code as u16, 0],
        0x10000..=0x10ffff => {
            let offset = code - 0x10000;
            [
                0xd800 + (offset >> 10) as u16,
                0xdc00 + (offset & 0x3ff) as u16,
            ]
        }
        _ => return None,
    };
    Some(units.into_iter().take(code_point_size(code)))
}
