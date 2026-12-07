use crate::{
    Text,
    language::lezer::{
        LrParseJob, LrUnitParseJob, NodeTypes, ParseError, session::RecoveringSession,
    },
    language_data::NativeLanguage,
};

use super::lr::{PARSER, stock_node_types};

pub use crate::language::lezer::{LrParseOutput as XmlParseOutput, LrParseStep as XmlParseStep};

/// An owned XML parse frontier. Stepping does not publish a tree or change the
/// source. Output ranges use original UTF-8 byte offsets.
pub struct XmlParseJob(pub(crate) LrParseJob);

impl XmlParseJob {
    /// Parse with the stock permissive grammar and normalized editor lines.
    pub fn new(text: Text) -> Self {
        Self::configured(text, stock_node_types().clone(), false, true)
    }

    /// Parse with the stock permissive grammar and the original line endings.
    pub fn new_raw(text: Text) -> Self {
        Self(LrParseJob::new_contextual(
            text,
            &PARSER,
            NativeLanguage::Xml,
            stock_node_types().clone(),
            None,
            false,
        ))
    }

    pub(crate) fn viewport(
        text: Text,
        rows: NodeTypes,
        strict: bool,
        policy: crate::language::editor_line_policy::EditorLinePolicy,
    ) -> LrParseJob {
        LrParseJob::new_physical(text, NativeLanguage::Xml, &PARSER, rows, strict, policy)
    }

    pub(crate) fn configured(
        text: Text,
        rows: NodeTypes,
        strict: bool,
        lone_cr_breaks: bool,
    ) -> Self {
        Self(LrParseJob::new_contextual(
            text,
            &PARSER,
            NativeLanguage::Xml,
            rows,
            Some(lone_cr_breaks),
            strict,
        ))
    }

    /// Run at most `rounds` position rounds up to a requested byte offset.
    /// A token can run past the cutoff. The cutoff rounds up over a split
    /// scalar or normalized CRLF pair and clamps to the end of the source.
    /// Staging has a separate work cost and leaves the live frontier intact.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<XmlParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// An owned XML parse job over exact UTF-16 units. It keeps the live tag
/// context between steps. It does not publish trees or save edit checkpoints.
pub struct XmlUnitParseJob(pub(super) LrUnitParseJob);

#[cfg(test)]
mod fragment_tests;
#[cfg(test)]
mod timed_tests;

impl XmlUnitParseJob {
    pub(crate) fn configured(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows,
            NativeLanguage::Xml,
            |source| RecoveringSession::new_lr_units(PARSER.raw(), source, strict),
        ))
    }

    /// Run at most `rounds` live position rounds. A round can scan a whole token.
    /// `upto` counts exact units and clamps to EOF. A cutoff can split a
    /// surrogate pair or CRLF. A token can extend past the cutoff.
    ///
    /// A zero-round call can stage an already reached cutoff. Staging uses
    /// separate work and leaves the live frontier intact. A live parse error
    /// ends the job.
    ///
    /// # Panics
    /// Panics if the clamped cutoff is lower than an earlier request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<XmlParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }

    pub(super) fn track_fragments(&mut self) {
        self.0.session().track_fragment_objects();
    }

    #[cfg(test)]
    pub(super) fn use_fragments(
        &mut self,
        tree: &super::super::lezer::SyntaxTree,
        gaps: impl Iterator<Item = (std::ops::Range<usize>, std::ops::Range<usize>)>,
    ) -> bool {
        self.0.session().use_object_fragments(tree.raw(), gaps)
    }

    pub(super) fn use_physical(
        &mut self,
        fragments: &codemirror_syntax::session::PhysicalFragments,
    ) -> bool {
        self.0.session().use_physical_fragments(fragments)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<XmlParseOutput>, ParseError> {
        self.0.advance_prefix(upto, rounds)
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<XmlParseStep, ParseError> {
        self.0.advance_viewport(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut XmlParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.0.stage_exhausted(step, covered)
    }

    pub(super) fn is_live(&self) -> bool {
        self.0.is_live()
    }

    /// Replace unread input in a live job. `unchanged_prefix` is a unit offset
    /// before EOF in both inputs. All units before it must match. No scanner
    /// may have read past it or observed EOF. A failed check leaves the job
    /// unchanged.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
