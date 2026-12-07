use std::{fmt, sync::Arc};

use super::{
    Action, ActionKind, ContextTracker, STATE_SIZE, SerializedTables, Specializer, TableError,
    Tables, Tokenizer, action, context::ErasedTracker, tokenize,
};

pub(crate) mod compact;
mod json;

pub use json::STOCK_JSON_GRAMMAR;

/// The supported fields of a v14 grammar spec. Select one entry from `topRules`.
/// Node properties do not affect this parser.
#[derive(Clone, Copy, Debug)]
pub struct GrammarSpec<'a, T = u8> {
    pub tables: SerializedTables<'a>,
    /// Space-separated names in term ID order, including the error node.
    pub node_names: &'a str,
    pub max_term: u16,
    pub repeat_node_count: u16,
    /// Tokenizer slots in priority order. State masks index this list.
    pub tokenizers: &'a [T],
    /// `[start state, root term]` from one entry in `topRules`.
    pub top_rule: [u16; 2],
    /// Offset of the token precedence list in `stateData`.
    pub token_prec: usize,
}

/// An invalid table or invalid metadata in a grammar spec.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrammarError {
    Tables(TableError),
    InvalidMetadata(&'static str),
    InvalidState { state: u16 },
    InvalidAction { offset: usize },
    InvalidGoto { offset: usize },
    InvalidTokenData { offset: usize },
    InvalidTokenPrecedence { offset: usize },
    InvalidLocalTokenData { offset: usize },
    InvalidLocalTokenPrecedence { offset: usize },
}

impl fmt::Display for GrammarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tables(error) => error.fmt(f),
            Self::InvalidMetadata(field) => write!(f, "invalid Lezer {field}"),
            Self::InvalidState { state } => write!(f, "invalid Lezer parser state {state}"),
            Self::InvalidAction { offset } => write!(f, "invalid Lezer action at word {offset}"),
            Self::InvalidGoto { offset } => write!(f, "invalid Lezer goto group at word {offset}"),
            Self::InvalidTokenData { offset } => write!(f, "invalid Lezer DFA at word {offset}"),
            Self::InvalidTokenPrecedence { offset } => {
                write!(f, "invalid Lezer token precedence at word {offset}")
            }
            Self::InvalidLocalTokenData { offset } => {
                write!(f, "invalid Lezer local DFA at word {offset}")
            }
            Self::InvalidLocalTokenPrecedence { offset } => {
                write!(
                    f,
                    "invalid Lezer local token precedence list at word {offset}"
                )
            }
        }
    }
}

impl std::error::Error for GrammarError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Tables(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FragmentLookbehind {
    None,
    Unit,
    Line,
}

/// A validated v14 parser for strict LR, bounded GLR, and bounded recovery.
#[derive(Debug)]
pub struct Parser {
    pub(super) tables: Tables,
    pub(super) transitions: Option<compact::Transitions>,
    pub(super) names: Arc<[Box<str>]>,
    pub(super) top_rule: [u16; 2],
    pub(super) eof: u16,
    pub(super) max_term: u16,
    pub(super) tokenizers: Box<[Tokenizer]>,
    pub(super) precedence: Box<[u16]>,
    pub(super) specializers: Box<[Specializer]>,
    pub(super) dynamic_precedence: Box<[Option<i8>]>,
    pub(super) context_tracker: Option<ErasedTracker>,
    pub(super) prune_recovery_frontier: bool,
    pub(super) go_glr_profile: bool,
    pub(super) xml_recovery_profile: bool,
    pub(super) cpp_recovery_profile: bool,
    pub(super) packed_unit_output: bool,
    pub(super) forward_unit_fragments: bool,
    pub(super) fragment_lookbehind: FragmentLookbehind,
    pub(super) lezer_recovery_stages: bool,
    pub(super) buffer_length: usize,
    // Only the unmodified stock configuration can produce JSON GLR proofs.
    pub(super) json_recovery_id: Option<Arc<()>>,
}

impl Parser {
    /// Load the stock JSON grammar and enable synchronous recovery proof capture.
    #[doc(hidden)]
    pub fn stock_json() -> Self {
        let mut parser =
            Self::deserialize(STOCK_JSON_GRAMMAR).expect("verified @lezer/json tables");
        parser.json_recovery_id = Some(Arc::new(()));
        parser
    }

    /// Decode a spec with numeric tokenizer groups and no specializers.
    pub fn deserialize(spec: GrammarSpec<'_>) -> Result<Self, GrammarError> {
        Self::deserialize_spec(spec, &[])
    }

    /// Decode a spec with shared, local, or external tokenizers and optional
    /// specialization handlers in generated order. Check LR stack transitions
    /// and progress during parsing.
    pub fn deserialize_with_hooks(
        spec: GrammarSpec<'_, Tokenizer>,
        specializers: &[Specializer],
    ) -> Result<Self, GrammarError> {
        Self::deserialize_spec(spec, specializers)
    }

    fn deserialize_spec<T: Clone + Into<Tokenizer>>(
        spec: GrammarSpec<'_, T>,
        specializers: &[Specializer],
    ) -> Result<Self, GrammarError> {
        let tables = Tables::deserialize(spec.tables).map_err(GrammarError::Tables)?;
        let names: Arc<[Box<str>]> = spec.node_names.split(' ').map(Box::from).collect();
        let named = names.len();
        let eof = u16::try_from(named + usize::from(spec.repeat_node_count))
            .ok()
            .filter(|&eof| eof <= spec.max_term && spec.max_term < u16::MAX)
            .ok_or(GrammarError::InvalidMetadata("maxTerm or node count"))?;
        if names.iter().any(|name| name.is_empty()) {
            return Err(GrammarError::InvalidMetadata("nodeNames"));
        }
        let [start, root] = spec.top_rule;
        let in_states = |state| usize::from(state) < tables.state_count();
        if tables.state(start).is_none_or(|state| state.is_skipped())
            || root == 0
            || usize::from(root) >= named
        {
            return Err(GrammarError::InvalidMetadata("topRules entry"));
        }
        if spec.tokenizers.len() > u32::BITS as usize {
            return Err(GrammarError::InvalidMetadata("tokenizers"));
        }
        let tokenizers: Box<[Tokenizer]> =
            spec.tokenizers.iter().cloned().map(Into::into).collect();
        let valid_token = |term| is_token_term(term, named, eof, spec.max_term);
        for tokenizer in &tokenizers {
            match tokenizer {
                Tokenizer::Internal(id) if *id >= u16::BITS as u8 => {
                    return Err(GrammarError::InvalidMetadata("tokenizers"));
                }
                Tokenizer::Local(group) => group.validate(valid_token)?,
                _ => {}
            }
        }
        if specializers.iter().any(|specializer| {
            !valid_token(specializer.term) || !specializer.result_terms_valid(valid_token)
        }) {
            return Err(GrammarError::InvalidMetadata("specialized"));
        }
        let valid_action = |action: Action| {
            action.has_valid_flags()
                && match action.kind() {
                    ActionKind::Shift(state) | ActionKind::Goto(state) => in_states(state),
                    ActionKind::Skip => true,
                    ActionKind::Reduce {
                        term,
                        depth,
                        stay,
                        repeat,
                    } => {
                        term != 0
                            && term != eof
                            && term <= spec.max_term
                            && (!stay || depth > 0)
                            && (!repeat || (usize::from(term) >= named && term < eof))
                    }
                }
        };
        let rows = tables.states.as_chunks::<STATE_SIZE>().0.iter();
        for (state, row) in rows.clone().enumerate() {
            if row[0] & !3 != 0
                || u64::from(row[3]) >> spec.tokenizers.len() != 0
                || row[4..]
                    .iter()
                    .any(|&code| code != 0 && !valid_action(Action::from_raw(code)))
            {
                return Err(GrammarError::InvalidState {
                    state: state as u16,
                });
            }
        }
        action::validate(
            &tables.state_data,
            rows.flat_map(|row| [row[1], row[2]]),
            |term, action| {
                term.is_none_or(|term| term <= spec.max_term)
                    && (term.is_some_and(|term| term != eof) || action.is_reduce())
                    && valid_action(action)
            },
        )
        .map_err(|offset| GrammarError::InvalidAction { offset })?;
        if tables.goto[0] > spec.max_term + 1 {
            return Err(GrammarError::InvalidGoto { offset: 0 });
        }
        super::validate_goto(&tables.goto, |group| {
            in_states(group.target) && group.sources.iter().copied().all(in_states)
        })
        .map_err(|offset| GrammarError::InvalidGoto { offset })?;
        tokenize::validate(&tables.token_data, |term| {
            term != 0 && term != eof && term <= spec.max_term
        })
        .map_err(|offset| GrammarError::InvalidTokenData { offset })?;
        let precedence = tokenize::precedence(&tables.state_data, spec.token_prec, spec.max_term)
            .map_err(|offset| GrammarError::InvalidTokenPrecedence { offset })?;
        Ok(Self {
            tables,
            transitions: None,
            names,
            top_rule: spec.top_rule,
            eof,
            max_term: spec.max_term,
            tokenizers,
            precedence,
            specializers: specializers.into(),
            dynamic_precedence: Box::default(),
            context_tracker: None,
            prune_recovery_frontier: false,
            go_glr_profile: false,
            xml_recovery_profile: false,
            cpp_recovery_profile: false,
            packed_unit_output: false,
            forward_unit_fragments: false,
            fragment_lookbehind: FragmentLookbehind::None,
            lezer_recovery_stages: false,
            buffer_length: crate::tree::cold::BUFFER,
            json_recovery_id: None,
        })
    }

    /// Set the grammar's context tracker without opting in to checkpoints.
    pub fn with_context_tracker<C: Eq + Send + Sync + 'static>(
        self,
        tracker: ContextTracker<C>,
    ) -> Self {
        self.set_context_tracker(tracker.erase(false))
    }

    /// Set the context tracker and opt it in to strict LR prefix checkpoints.
    /// A resumed parse can omit prefix updates and restore their context value.
    /// Both hooks must be pure functions of the old context value, action term,
    /// stack values, cursor, and fixed, immutable configuration. Read document
    /// text only through [`TokenInput`](super::TokenInput) and propagate all input
    /// and stack errors. Do not use mutable state, object identity, or side effects.
    /// Context values must be immutable and their equality must be pure: equal
    /// values must have the same effect on hooks and tokenizers. Rust does not
    /// check this contract. This does not opt in the tokenizer or specializers.
    pub fn with_deterministic_context_tracker<C: Eq + Send + Sync + 'static>(
        self,
        tracker: ContextTracker<C>,
    ) -> Self {
        self.set_context_tracker(tracker.erase(true))
    }

    fn set_context_tracker(mut self, tracker: ErasedTracker) -> Self {
        // Trees use the names allocation as the strict parser identity. Make
        // a new allocation if old trees still refer to the previous tracker.
        Arc::make_mut(&mut self.names);
        self.context_tracker = Some(tracker);
        self.json_recovery_id = None;
        self
    }

    /// Set generated `dynamicPrecedences` for GLR and recovering parses.
    /// Terms must be distinct and in range, excluding the error and EOF terms.
    /// Scores must be in `-10..=10`, as required by the generator.
    pub fn with_dynamic_precedence(mut self, entries: &[(u16, i8)]) -> Result<Self, GrammarError> {
        let invalid = GrammarError::InvalidMetadata("dynamicPrecedences");
        let mut scores = vec![None; usize::from(self.max_term) + 1];
        for &(term, score) in entries {
            if term == 0 || term == self.eof || !(-10..=10).contains(&score) {
                return Err(invalid);
            }
            if scores
                .get_mut(usize::from(term))
                .ok_or(invalid)?
                .replace(score)
                .is_some()
            {
                return Err(invalid);
            }
        }
        self.dynamic_precedence = scores.into();
        self.json_recovery_id = None;
        Ok(self)
    }

    /// Index exact transitions for a compact grammar. Larger grammars and
    /// grammars with wildcard rows keep the packed table walk.
    #[doc(hidden)]
    pub fn with_compact_transitions(mut self) -> Self {
        if let Some(index) = compact::Transitions::build(&self) {
            // Saved checkpoints include work spent with the old lookup path.
            Arc::make_mut(&mut self.names);
            self.json_recovery_id = None;
            self.transitions = Some(index);
        }
        self
    }

    // Use the pinned normal-round score cap in bounded recovery only.
    #[doc(hidden)]
    pub fn with_pruned_recovery(mut self) -> Self {
        self.prune_recovery_frontier = true;
        self.json_recovery_id = None;
        self
    }

    /// Pack named records from the winning Lezer grammar recovery branch at
    /// an editor cutoff. This profile uses only built-in DFA tokenizers.
    #[doc(hidden)]
    pub fn with_lezer_recovery(mut self) -> Self {
        self.lezer_recovery_stages = true;
        self.with_pruned_recovery().with_packed_unit_output()
    }

    /// Keep stock C++ forks until the whole position advances. Count large
    /// reductions even when external tokenizers participate in the parse.
    #[doc(hidden)]
    pub fn with_cpp_recovery(mut self) -> Self {
        self.cpp_recovery_profile = true;
        self.with_pruned_recovery()
    }

    /// Use shared recovery stacks and memoized attribute text for stock XML.
    /// Keep the ordinary work and progress budgets.
    #[doc(hidden)]
    pub fn with_xml_recovery(mut self) -> Self {
        self.xml_recovery_profile = true;
        self.with_pruned_recovery().with_packed_unit_output()
    }

    /// Use the bounded GLR profile for the stock Go grammar. This does not
    /// change deterministic LR, its checkpoints, or the recovery rules.
    #[doc(hidden)]
    pub fn with_go_glr_profile(mut self) -> Self {
        self.go_glr_profile = true;
        self.json_recovery_id = None;
        self
    }

    /// Use the cold builder for ordinary permissive output and byte or unit
    /// job cutoffs. Eligible normal forks record bounded winner histories.
    /// This does not change parser work, progress, or frontier limits.
    #[doc(hidden)]
    pub fn with_packed_unit_output(mut self) -> Self {
        self.packed_unit_output = true;
        self.json_recovery_id = None;
        self
    }

    /// Permit physical Tree reuse for an immutable grammar with forward-only
    /// token reads. Its tokenizer decisions must be valid inside an accepted
    /// LR reduction, and specializers must be immutable. A state attachment
    /// must still opt in to capturing and mapping its own published records.
    #[doc(hidden)]
    pub fn with_forward_unit_fragments(mut self) -> Self {
        self.forward_unit_fragments = true;
        self.with_packed_unit_output()
    }

    /// Like `with_forward_unit_fragments`, but a tokenizer can inspect one
    /// preceding selected UTF-16 unit. The fragment cursor must prove that
    /// unit at the left cut, even when the host marks the cut closed.
    #[doc(hidden)]
    pub fn with_predecessor_unit_fragments(mut self) -> Self {
        self.fragment_lookbehind = FragmentLookbehind::Unit;
        self.with_forward_unit_fragments()
    }

    /// Physical output for a strict indentation tracker. Tokenizers
    /// may inspect preceding selected units through the previous LF. A reused
    /// Tree must have the current context hash and an identity reuse transition.
    #[doc(hidden)]
    pub fn with_indent_unit_fragments(mut self) -> Self {
        self.fragment_lookbehind = FragmentLookbehind::Line;
        self.with_forward_unit_fragments()
    }

    pub(super) fn tracks_fragment_history(&self) -> bool {
        self.xml_recovery_profile || self.forward_unit_fragments
    }

    pub(super) fn is_token_term(&self, term: u16) -> bool {
        is_token_term(term, self.names.len(), self.eof, self.max_term)
    }

    /// Maximum span, in UTF-16 units, of an ordinary packed TreeBuffer.
    /// The Lezer default is 1024; zero keeps nonempty spans out of buffers.
    pub fn buffer_length(&self) -> usize {
        self.buffer_length
    }

    /// Configure the physical layout without changing the grammar's tokens
    /// or reductions. Do not import checkpoints produced for another layout.
    pub fn with_buffer_length(mut self, length: usize) -> Self {
        if length != self.buffer_length {
            Arc::make_mut(&mut self.names);
            self.json_recovery_id = None;
            self.buffer_length = length;
            self.packed_unit_output = true;
        }
        self
    }

    pub fn tables(&self) -> &Tables {
        &self.tables
    }
}

fn is_token_term(term: u16, named: usize, eof: u16, max_term: u16) -> bool {
    term != 0 && term <= max_term && (usize::from(term) < named || term > eof)
}
