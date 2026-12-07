use std::ops::Range;

use codemirror_syntax as runtime;

use super::{
    ContextTracker, GrammarError, GrammarSpec, ParseError, Specializer, SyntaxTree, Tables,
    Tokenizer,
};

/// A validated v14 parser for strict LR, bounded GLR, and bounded recovery.
#[derive(Debug)]
pub struct Parser(runtime::Parser);

/// A candidate unchanged range of an earlier incremental tree.
///
/// Both ranges use UTF-8 bytes. See [`Parser::parse_incremental_fragments`].
#[derive(Clone, Debug)]
pub struct TreeFragment<'a> {
    pub tree: &'a SyntaxTree,
    pub old_range: Range<usize>,
    pub new_range: Range<usize>,
}

impl<'a> From<TreeFragment<'a>> for runtime::TreeFragment<'a> {
    fn from(fragment: TreeFragment<'a>) -> Self {
        Self {
            tree: fragment.tree.raw(),
            old_range: fragment.old_range,
            new_range: fragment.new_range,
        }
    }
}

fn runtime_fragments<'a>(fragments: &[TreeFragment<'a>]) -> Vec<runtime::TreeFragment<'a>> {
    fragments.iter().cloned().map(Into::into).collect()
}

impl Parser {
    pub(crate) fn from_raw(parser: runtime::Parser) -> Self {
        Self(parser)
    }

    /// Decode a spec with numeric tokenizer groups and no specializers.
    pub fn deserialize(spec: GrammarSpec<'_>) -> Result<Self, GrammarError> {
        runtime::Parser::deserialize(spec).map(Self)
    }

    /// Decode a spec with shared, local, or external tokenizers and optional
    /// specialization handlers in generated order.
    pub fn deserialize_with_hooks(
        spec: GrammarSpec<'_, Tokenizer>,
        specializers: &[Specializer],
    ) -> Result<Self, GrammarError> {
        runtime::Parser::deserialize_with_hooks(spec, specializers).map(Self)
    }

    /// Set the grammar's context tracker without opting in to checkpoints.
    pub fn with_context_tracker<C: Eq + Send + Sync + 'static>(
        self,
        tracker: ContextTracker<C>,
    ) -> Self {
        Self(self.0.with_context_tracker(tracker))
    }

    /// Set the grammar's context tracker and opt in to prefix checkpoints.
    /// See [`runtime::Parser::with_deterministic_context_tracker`] for the
    /// contract that context values and hooks must obey.
    pub fn with_deterministic_context_tracker<C: Eq + Send + Sync + 'static>(
        self,
        tracker: ContextTracker<C>,
    ) -> Self {
        Self(self.0.with_deterministic_context_tracker(tracker))
    }

    /// Set generated `dynamicPrecedences` for GLR and recovering parses.
    /// Terms must be distinct and in range, excluding the error and EOF terms.
    /// Scores must be in `-10..=10`.
    pub fn with_dynamic_precedence(self, entries: &[(u16, i8)]) -> Result<Self, GrammarError> {
        self.0.with_dynamic_precedence(entries).map(Self)
    }

    pub(in crate::language) fn with_compact_transitions(self) -> Self {
        Self(self.0.with_compact_transitions())
    }

    pub(in crate::language) fn with_lezer_recovery(self) -> Self {
        Self(self.0.with_lezer_recovery())
    }

    pub(in crate::language) fn with_cpp_recovery(self) -> Self {
        Self(self.0.with_cpp_recovery())
    }

    pub(in crate::language) fn with_xml_recovery(self) -> Self {
        Self(self.0.with_xml_recovery())
    }

    pub(in crate::language) fn with_pruned_recovery(self) -> Self {
        Self(self.0.with_pruned_recovery())
    }

    pub(in crate::language) fn with_packed_unit_output(self) -> Self {
        Self(self.0.with_packed_unit_output())
    }

    pub(in crate::language) fn with_forward_unit_fragments(self) -> Self {
        Self(self.0.with_forward_unit_fragments())
    }

    pub(in crate::language) fn with_predecessor_unit_fragments(self) -> Self {
        Self(self.0.with_predecessor_unit_fragments())
    }

    pub(in crate::language) fn with_indent_unit_fragments(self) -> Self {
        Self(self.0.with_indent_unit_fragments())
    }

    pub(in crate::language) fn with_go_glr_profile(self) -> Self {
        Self(self.0.with_go_glr_profile())
    }

    pub fn tables(&self) -> &Tables {
        self.0.tables()
    }

    pub(in crate::language) fn raw(&self) -> &runtime::Parser {
        &self.0
    }

    /// Parse the complete input with strict gotos, without stack splitting or
    /// recovery.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source).map(SyntaxTree::from_raw)
    }

    /// Parse the complete input, splitting the stack on distinct LR actions.
    /// See [`runtime::Parser::parse_glr`] for the branch selection rules.
    pub fn parse_glr(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse_glr(source).map(SyntaxTree::from_raw)
    }

    /// Parse with bounded recovery. Can return error nodes or partial output.
    pub fn parse_recovering(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse_recovering(source).map(SyntaxTree::from_raw)
    }

    /// Parse with zero or one candidate fragment. Pass `None` to collect
    /// parse state for the first parse.
    pub fn parse_incremental(
        &self,
        source: &str,
        fragment: Option<TreeFragment<'_>>,
    ) -> Result<SyntaxTree, ParseError> {
        self.0
            .parse_incremental(source, fragment.map(Into::into))
            .map(SyntaxTree::from_raw)
    }

    /// Parse with strict LR rules, reusing validated prefix checkpoints and
    /// shifted suffix decisions. See [`runtime::Parser::parse_incremental_fragments`]
    /// for the reuse rules.
    pub fn parse_incremental_fragments(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0
            .parse_incremental_fragments(source, &runtime_fragments(fragments))
            .map(SyntaxTree::from_raw)
    }

    /// Preserve strict prefix checkpoints when GLR or recovery supplies the tree.
    /// See [`runtime::Parser::parse_incremental_with_glr`] for error semantics.
    pub fn parse_incremental_with_glr(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<(SyntaxTree, Option<ParseError>), ParseError> {
        self.0
            .parse_incremental_with_glr(source, &runtime_fragments(fragments))
            .map(|(tree, error)| (SyntaxTree::from_raw(tree), error))
    }

    /// Try strict incremental parsing first. On failure, run bounded recovery
    /// from the start and keep only the completed strict prefix checkpoints.
    pub fn parse_incremental_recovering(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0
            .parse_incremental_recovering(source, &runtime_fragments(fragments))
            .map(SyntaxTree::from_raw)
    }

    pub(in crate::language) fn parse_editor_strict(
        &self,
        source: &str,
    ) -> Result<SyntaxTree, ParseError> {
        self.0.parse_editor_strict(source).map(SyntaxTree::from_raw)
    }

    pub(crate) fn parse_glr_pruned(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse_glr_pruned(source).map(SyntaxTree::from_raw)
    }

    pub(in crate::language) fn parse_incremental_wast_recovering(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0
            .parse_incremental_wast_recovering(source, &runtime_fragments(fragments))
            .map(SyntaxTree::from_raw)
    }

    pub(crate) fn parse_incremental_json_recovering(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0
            .parse_incremental_json_recovering(source, &runtime_fragments(fragments))
            .map(SyntaxTree::from_raw)
    }

    pub(crate) fn parse_json_attachment_revision(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
        (tree, before, changes): (&SyntaxTree, &str, &codemirror_state::ChangeDesc),
    ) -> Result<SyntaxTree, ParseError> {
        self.0
            .parse_json_attachment_revision(
                source,
                &runtime_fragments(fragments),
                (tree.raw(), before, changes),
            )
            .map(SyntaxTree::from_raw)
    }
}
