use std::{collections::BTreeMap, num::NonZeroUsize, ops::Range, sync::Arc};

use crate::{EditError, field_value::Key};

use super::{
    CHANGE_FILTER, CandidateFilterResult, Change, ChangeFilter, ChangePermission, ChangeSet,
    EditorSelection, EditorState, Extension, FieldRegistration, PHRASES, PhraseMap,
    PreparedTransaction, READ_ONLY, StateEffect, TAB_SIZE, TRANSACTION_EXTENDER,
    TRANSACTION_FILTER, Text, Transaction, TransactionChanges, TransactionExtender,
    TransactionExtension, TransactionFilter, TransactionFilterResult, TransactionPlan,
    TransactionSpec,
    facets::{FacetGroup, Provider},
    hooks::{Callback, TransactionFilterKind},
    phrases::{fixed_map, same_phrase_settings},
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
#[derive(Clone, Debug, Default)]
pub struct StateConfig {
    line_separator: Option<Arc<[u16]>>,
    allow_multiple_selections: bool,
    pub(super) word_characters: Vec<Callback<WordCharacters>>,
    pub(super) fields: Vec<FieldRegistration>,
    pub(super) facets: BTreeMap<Key, FacetGroup>,
}

impl PartialEq for StateConfig {
    fn eq(&self, other: &Self) -> bool {
        self.line_separator == other.line_separator
            && self.allow_multiple_selections == other.allow_multiple_selections
            && self.word_characters == other.word_characters
            && self.fields == other.fields
            && self.facets.len() == other.facets.len()
            && self.facets.iter().all(|(key, group)| {
                other.facets.get(key).is_some_and(|other| {
                    if *key == PHRASES.key {
                        same_phrase_settings(group, other)
                    } else {
                        group == other
                    }
                })
            })
    }
}

impl Eq for StateConfig {}

impl StateConfig {
    /// Configure a nonempty separator as a literal sequence of UTF-16 units.
    /// An empty input leaves the separator unspecified. Use
    /// [`Self::with_line_separator`] to supply an explicit empty value.
    /// If `allow_multiple_selections` is false, keep only the main range.
    pub fn new(line_separator: &[u16], allow_multiple_selections: bool) -> Self {
        Self {
            line_separator: (!line_separator.is_empty()).then(|| line_separator.into()),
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

    /// Append settings and field registrations. The first supplied tab size,
    /// read-only policy, and line separator win. Any config can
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
        if self.line_separator.is_none() {
            self.line_separator.clone_from(&added.line_separator);
        }
        self.allow_multiple_selections |= added.allow_multiple_selections;
        append_unique(&mut self.word_characters, &added.word_characters);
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
        self.facets.remove(&READ_ONLY.key);
        self.add_provider(READ_ONLY.static_input(read_only));
        self
    }

    /// Set the tab stop width used by commands. The default is four columns.
    pub fn with_tab_size(mut self, tab_size: NonZeroUsize) -> Self {
        self.facets.remove(&TAB_SIZE.key);
        self.add_provider(TAB_SIZE.static_input(tab_size));
        self
    }

    /// Supply a literal line separator. An explicit empty value takes
    /// precedence over later separators, but uses default splitting and LF output.
    pub fn with_line_separator(mut self, separator: &[u16]) -> Self {
        self.line_separator = Some(separator.into());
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
    /// proposal. Registers a static input to [`CHANGE_FILTER`].
    pub fn with_change_filter(
        self,
        filter: impl Fn(&EditorState, &TransactionPlan) -> ChangePermission + Send + Sync + 'static,
    ) -> Self {
        self.with_candidate_change_filter(move |candidate| {
            Ok(filter(candidate.start(), candidate.plan()))
        })
    }

    /// Append a read-only change filter. All change filters see the same
    /// merged, unfiltered proposal in registration order. Reading
    /// [`PreparedTransaction::state`] evaluates the result without notifying
    /// fields. Returning an error stops transaction resolution.
    ///
    /// If all change filters return [`ChangePermission::Allow`], the first
    /// transaction filter receives the same candidate and cache. A
    /// [`ChangePermission::Protect`] result, even with no ranges, or a
    /// [`ChangePermission::Reject`] result creates a fresh candidate before
    /// transaction filters run. Rejection skips the remaining change filters
    /// only. Unfiltered specs skip change and transaction filters, but not
    /// extenders.
    pub fn with_candidate_change_filter(
        mut self,
        filter: impl Fn(&PreparedTransaction<'_>) -> Result<ChangePermission, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.add_provider(CHANGE_FILTER.static_input(ChangeFilter::new(filter)));
        self
    }

    /// Append a filter that receives a mutable draft. This discards any
    /// cached result, even when the filter returns the same draft. Registers
    /// a static input to [`TRANSACTION_FILTER`].
    pub fn with_transaction_filter(
        mut self,
        filter: impl Fn(&EditorState, TransactionPlan) -> Result<TransactionFilterResult, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.add_provider(TRANSACTION_FILTER.static_input(TransactionFilter(
            TransactionFilterKind::Draft(Callback(Arc::new(filter))),
        )));
        self
    }

    /// Append a read-only transaction filter. Return
    /// [`CandidateFilterResult::Keep`] to preserve the candidate and its
    /// result cache. Runs in the same order as other transaction filters.
    pub fn with_candidate_filter(
        mut self,
        filter: impl Fn(&PreparedTransaction<'_>) -> Result<CandidateFilterResult, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.add_provider(TRANSACTION_FILTER.static_input(TransactionFilter::new(filter)));
        self
    }

    /// Append a static input to [`TRANSACTION_EXTENDER`]. In each pass all
    /// extenders read the same candidate, without the other additions from
    /// that pass.
    pub fn with_transaction_extender(
        self,
        extend: impl Fn(&EditorState, &TransactionPlan) -> TransactionExtension + Send + Sync + 'static,
    ) -> Self {
        self.with_candidate_extender(move |candidate| {
            Ok(extend(candidate.start(), candidate.plan()))
        })
    }

    /// Append a metadata-only hook that can read the candidate's cached
    /// result state. Runs in the same order as other extenders and reads
    /// the same candidate for the entire pass. Any nonempty addition
    /// creates a fresh candidate after that pass.
    pub fn with_candidate_extender(
        self,
        extend: impl Fn(&PreparedTransaction<'_>) -> Result<TransactionExtension, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.with_optional_candidate_extender(move |candidate| {
            let extra = extend(candidate)?;
            Ok((!extra.is_empty()).then_some(extra))
        })
    }

    /// Append a read-only extender that can return an explicit empty addition.
    /// Return `None` to keep the candidate. Return `Some` to add metadata and
    /// create a new candidate after the pass, even if the addition is empty.
    /// This matches CodeMirror's distinction between an empty spec and an
    /// explicit empty effects or annotations list.
    pub fn with_optional_candidate_extender(
        mut self,
        extend: impl Fn(&PreparedTransaction<'_>) -> Result<Option<TransactionExtension>, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.add_provider(TRANSACTION_EXTENDER.static_input(TransactionExtender::new(extend)));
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

    /// Register a fixed input to [`PHRASES`]. For each phrase, the first map
    /// with a value wins. Calling this twice creates two registrations, even
    /// for the same map. Cloning the configuration keeps its registrations.
    pub fn with_phrases(mut self, phrases: Arc<PhraseMap>) -> Self {
        self.add_provider(PHRASES.static_input(phrases));
        self
    }

    /// Read the fixed phrase maps in resolution order, including maps used
    /// by multiple registrations. Each handle retains the map's identity.
    /// Use [`EditorState::facet`] with [`PHRASES`] to include computed maps.
    pub fn phrase_maps(&self) -> impl ExactSizeIterator<Item = &Arc<PhraseMap>> {
        self.facets
            .get(&PHRASES.key)
            .into_iter()
            .flat_map(|group| &group.providers)
            .filter_map(|provider| fixed_map(provider))
            .collect::<Vec<_>>()
            .into_iter()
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
        self.configured_line_separator().unwrap_or_default()
    }

    /// Distinguish an absent separator from an explicit empty value.
    pub fn configured_line_separator(&self) -> Option<&[u16]> {
        self.line_separator.as_deref()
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

impl ChangeSpec<'_> {
    pub(super) fn parse(&self, config: &StateConfig) -> Result<Change, EditError> {
        Ok(Change::new(self.range.clone(), self.insert.parse(config)?))
    }
}

impl EditorState {
    /// The read-only command policy. This does not prevent direct updates.
    pub fn read_only(&self) -> bool {
        *self.facet(&READ_ONLY).expect("resolved read-only policy")
    }

    /// The configured tab stop width in columns.
    pub fn tab_size(&self) -> NonZeroUsize {
        *self.facet(&TAB_SIZE).expect("resolved tab width")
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

    /// Copy a unit range using this state's output separator and CodeMirror's
    /// signed clipping rules. Clamp the start to the document, then clamp the
    /// end between that start and EOF. A reversed range yields no units.
    pub fn slice_doc_clipped(&self, range: Range<isize>) -> Result<Vec<u16>, EditError> {
        self.slice_doc(self.text().clip(range))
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
            .map(|spec| spec.parse(self.config()))
            .collect::<Result<Vec<_>, EditError>>()?;
        ChangeSet::of(length, changes)
    }

    /// Parse, resolve, and apply these changes as a single filtered transaction.
    /// Pass an explicit selection in the proposed document, or `None` to map
    /// the current selection through the accepted changes. To skip filters,
    /// use [`Self::prepare_transaction`] with an unfiltered spec. To skip
    /// filters and extenders, use the low-level [`Self::update`].
    pub fn update_specs(
        &self,
        specs: &[ChangeSpec<'_>],
        selection: Option<EditorSelection>,
    ) -> Result<Transaction, EditError> {
        self.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(specs)),
            selection: selection.as_ref(),
            ..TransactionSpec::default()
        }])?
        .apply()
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
