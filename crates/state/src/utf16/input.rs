use std::{collections::BTreeMap, num::NonZeroUsize, ops::Range, sync::Arc};

use crate::{EditError, field_value::Key};

use super::{
    Change, ChangePermission, ChangeSet, EditorSelection, EditorState, Extension,
    FieldRegistration, PhraseMap, StateEffect, Text, Transaction, TransactionChanges,
    TransactionExtension, TransactionFilterResult, TransactionPlan, TransactionSpec,
    facets::{FacetGroup, Provider},
    hooks::{Callback, ChangeFilterFn, ExtenderFn, FilterFn},
    phrases::Phrases,
    word::WordCharacters,
};

const LF: u16 = b'\n' as u16;
const CR: u16 = b'\r' as u16;

/// Settings shared by a lossless state and its successor states.
///
/// Clones share registered callbacks and field definitions. Equality compares
/// them by identity in registration order. State JSON does not store the
/// config. Named field codecs can preserve field values; otherwise restoring
/// with this config creates fresh fields.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StateConfig {
    line_separator: Arc<[u16]>,
    allow_multiple_selections: bool,
    read_only: Option<bool>,
    tab_size: Option<NonZeroUsize>,
    pub(super) change_filters: Vec<Callback<ChangeFilterFn>>,
    pub(super) filters: Vec<Callback<FilterFn>>,
    pub(super) extenders: Vec<Callback<ExtenderFn>>,
    pub(super) word_characters: Vec<Callback<WordCharacters>>,
    pub(super) fields: Vec<FieldRegistration>,
    pub(super) facets: BTreeMap<Key, FacetGroup>,
    pub(super) phrases: Vec<Phrases>,
}

impl StateConfig {
    /// A nonempty separator is a literal sequence of UTF-16 units. An empty
    /// separator splits raw input on CRLF, CR, and LF, and writes breaks as LF.
    /// If `allow_multiple_selections` is false, keep only the main range.
    pub fn new(line_separator: &[u16], allow_multiple_selections: bool) -> Self {
        Self {
            line_separator: line_separator.into(),
            allow_multiple_selections,
            ..Self::default()
        }
    }

    /// Create an effect to replace the entire lossless configuration. Pass
    /// it in [`TransactionSpec::effects`]. Only the last replacement in
    /// the accepted effects takes effect, followed by any later appends.
    /// The effect does not map positions.
    /// To keep existing settings or fields, include them in the replacement.
    ///
    /// The starting config still controls hooks, raw insertions, and selection
    /// normalization for this transaction. New fields and changed custom
    /// initializers run on the starting document and selection, with the new
    /// field registrations. Other surviving fields keep their old value as
    /// input to the update. All result fields then update once.
    ///
    /// Use [`Extension::reconfigure`] to include groups and compartments.
    pub fn reconfigure(self) -> StateEffect {
        Extension::from(self).reconfigure()
    }

    /// Append settings and field registrations. The first explicit tab size,
    /// read-only policy, and nonempty line separator win. Any config can
    /// enable multiple selections. Duplicate field definitions and callback
    /// identities retain their first position; the first custom initializer wins.
    /// A later root replacement discards this append.
    pub fn append(self) -> StateEffect {
        Extension::from(self).append()
    }

    pub(super) fn append_config(&mut self, added: &Self) {
        self.append_settings(added);
        for field in &added.fields {
            field.clone().register(&mut self.fields);
        }
    }

    pub(super) fn append_settings(&mut self, added: &Self) {
        if self.line_separator.is_empty() {
            self.line_separator.clone_from(&added.line_separator);
        }
        self.allow_multiple_selections |= added.allow_multiple_selections;
        self.read_only = self.read_only.or(added.read_only);
        self.tab_size = self.tab_size.or(added.tab_size);
        append_unique(&mut self.change_filters, &added.change_filters);
        append_unique(&mut self.filters, &added.filters);
        append_unique(&mut self.extenders, &added.extenders);
        append_unique(&mut self.word_characters, &added.word_characters);
        append_unique(&mut self.phrases, &added.phrases);
        for group in added.facets.values() {
            for provider in &group.providers {
                self.add_provider(provider.clone());
            }
        }
    }

    pub(super) fn add_provider(&mut self, provider: Arc<Provider>) {
        let group = self
            .facets
            .entry(provider.definition.key)
            .or_insert_with(|| FacetGroup {
                definition: provider.definition.clone(),
                providers: Vec::new(),
            });
        if !group
            .providers
            .iter()
            .any(|existing| existing.key == provider.key)
        {
            group.providers.push(provider);
        }
    }

    /// Set the read-only policy for commands. Direct updates still apply.
    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = Some(read_only);
        self
    }

    /// Set the tab stop width used by commands. The default is four columns.
    pub fn with_tab_size(mut self, tab_size: NonZeroUsize) -> Self {
        self.tab_size = Some(tab_size);
        self
    }

    /// Register a field or a custom initializer returned by `StateField::init`.
    /// Fields run in first registration order unless a callback reads a later
    /// field, which runs on demand. Registering the same field twice does not
    /// run it twice. The first custom initializer for each field wins.
    pub fn with_field(mut self, field: impl Into<FieldRegistration>) -> Self {
        field.into().register(&mut self.fields);
        self
    }

    /// Append a filter that reads the starting state and the merged, unfiltered
    /// proposal. Filters run in registration order during transaction resolution.
    pub fn with_change_filter(
        mut self,
        filter: impl Fn(&EditorState, &TransactionPlan) -> ChangePermission + Send + Sync + 'static,
    ) -> Self {
        self.change_filters.push(Callback(Arc::new(filter)));
        self
    }

    /// Append a filter that can replace the transaction or resolve fresh
    /// specs. Transaction filters run in reverse registration order.
    pub fn with_transaction_filter(
        mut self,
        filter: impl Fn(&EditorState, TransactionPlan) -> Result<TransactionFilterResult, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.filters.push(Callback(Arc::new(filter)));
        self
    }

    /// Append a metadata-only hook. Extenders run in reverse registration
    /// order, even when a spec bypasses filters. In each pass all extenders
    /// read the same candidate, without the other additions from that pass.
    pub fn with_transaction_extender(
        mut self,
        extend: impl Fn(&EditorState, &TransactionPlan) -> TransactionExtension + Send + Sync + 'static,
    ) -> Self {
        self.extenders.push(Callback(Arc::new(extend)));
        self
    }

    /// Append a word-character provider to use when positional language data
    /// supplies no typed `wordChars` value. The first fallback to return a
    /// value wins, even for an empty list.
    pub fn with_word_characters(
        mut self,
        provider: impl Fn(&EditorState, usize) -> Option<Arc<[u16]>> + Send + Sync + 'static,
    ) -> Self {
        self.word_characters.push(Callback(Arc::new(provider)));
        self
    }

    /// Register an ordered translation map. For each phrase, the first
    /// registered map that has a value wins. Clones share the same identity.
    pub fn with_phrases(mut self, phrases: Arc<PhraseMap>) -> Self {
        append_unique(&mut self.phrases, &[Phrases(phrases)]);
        self
    }

    pub(super) fn read_only(&self) -> bool {
        self.read_only.unwrap_or(false)
    }

    pub(super) fn tab_size(&self) -> NonZeroUsize {
        self.tab_size.unwrap_or(NonZeroUsize::new(4).unwrap())
    }

    pub(super) fn line_break(&self) -> &[u16] {
        let configured = self.line_separator();
        if configured.is_empty() {
            &[LF]
        } else {
            configured
        }
    }

    pub fn line_separator(&self) -> &[u16] {
        &self.line_separator
    }

    pub fn allow_multiple_selections(&self) -> bool {
        self.allow_multiple_selections
    }
}

fn append_unique<T: Clone + PartialEq>(target: &mut Vec<T>, added: &[T]) {
    for value in added {
        if !target.contains(value) {
            target.push(value.clone());
        }
    }
}

/// Raw units to split using the state's separator, or text with logical
/// line boundaries already assigned.
#[derive(Clone, Copy, Debug)]
pub enum TextInput<'a> {
    Units(&'a [u16]),
    Text(&'a Text),
}

impl TextInput<'_> {
    pub(super) fn parse(self, config: &StateConfig) -> Result<Text, EditError> {
        match self {
            Self::Units(units) => split_lines(units, config.line_separator()),
            Self::Text(text) => Ok(text.clone()),
        }
    }
}

/// Replace a UTF-16 range with raw units or with structured text. Use empty
/// input for a deletion. Positions refer to the document before the edit.
#[derive(Clone, Debug)]
pub struct ChangeSpec<'a> {
    pub range: Range<usize>,
    pub insert: TextInput<'a>,
}

impl EditorState {
    /// The read-only command policy. This does not prevent direct updates.
    pub fn read_only(&self) -> bool {
        self.config().read_only()
    }

    /// The configured tab stop width in columns.
    pub fn tab_size(&self) -> NonZeroUsize {
        self.config().tab_size()
    }

    /// The unit separator used to write a stored break, or LF by default.
    pub fn line_break(&self) -> &[u16] {
        self.config().line_break()
    }

    /// Copy a unit range using this state's output separator. Only stored
    /// breaks are replaced. The range is in the document before rendering.
    pub fn slice_doc(&self, range: Range<usize>) -> Result<Vec<u16>, EditError> {
        self.text().slice_units(range, self.line_break())
    }

    /// Parse raw UTF-16 units as text using this state's separator.
    pub fn to_text(&self, units: &[u16]) -> Result<Text, EditError> {
        TextInput::Units(units).parse(self.config())
    }

    /// Parse each input and bind the changes to this document's length.
    /// All ranges refer to the original document, as in [`ChangeSet::of`].
    pub fn changes(&self, specs: &[ChangeSpec<'_>]) -> Result<ChangeSet, EditError> {
        self.changes_for_len(self.text().len(), specs)
    }

    pub(super) fn changes_for_len(
        &self,
        length: usize,
        specs: &[ChangeSpec<'_>],
    ) -> Result<ChangeSet, EditError> {
        let changes = specs
            .iter()
            .map(|spec| {
                Ok(Change::new(
                    spec.range.clone(),
                    spec.insert.parse(self.config())?,
                ))
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        ChangeSet::of(length, changes)
    }

    /// Parse, resolve, and apply these changes as a single filtered transaction.
    /// Pass an explicit selection in the proposed document, or `None` to map
    /// the current selection through the accepted changes. To skip filters,
    /// use [`Self::resolve_transaction_unfiltered`]. To skip filters and
    /// extenders but still update fields, use the low-level [`Self::update`].
    pub fn update_specs(
        &self,
        specs: &[ChangeSpec<'_>],
        selection: Option<EditorSelection>,
    ) -> Result<Transaction, EditError> {
        self.resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(specs)),
            selection: selection.as_ref(),
            ..TransactionSpec::default()
        }])?
        .apply(self)
    }
}

pub(super) fn split_lines(source: &[u16], separator: &[u16]) -> Result<Text, EditError> {
    let mut lines = Vec::new();
    let mut start = 0;
    if separator.is_empty() {
        for (at, &unit) in source.iter().enumerate() {
            if at >= start && matches!(unit, LF | CR) {
                lines.push(&source[start..at]);
                let crlf = unit == CR && source.get(at + 1) == Some(&LF);
                start = at + 1 + usize::from(crlf);
            }
        }
    } else {
        for (at, window) in source.windows(separator.len()).enumerate() {
            if at >= start && window == separator {
                lines.push(&source[start..at]);
                start = at + separator.len();
            }
        }
    }
    lines.push(&source[start..]);
    Text::from_lines(&lines)
}
