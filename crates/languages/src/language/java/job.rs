use crate::{
    Text,
    language::{
        editor_line_policy::EditorLinePolicy,
        lezer::{LrParseJob, LrUnitParseJob, NodeTypes, ParseError, session::RecoveringSession},
    },
    language_data::NativeLanguage,
};

use super::{JavaTop, parser::stock_node_types};

pub use crate::language::lezer::{LrParseOutput as JavaParseOutput, LrParseStep as JavaParseStep};

/// A caller-driven Java parse frontier for one top rule. It uses editor-line
/// projection and bounded GLR, without local fallback or edit checkpoints.
pub struct JavaParseJob(pub(crate) LrParseJob);

impl JavaParseJob {
    /// Start a permissive job with the stock rows for the selected top rule.
    pub fn new(text: Text, top: JavaTop) -> Self {
        Self::configured(text, top, stock_node_types().clone(), false, true)
    }

    pub(crate) fn configured(
        text: Text,
        top: JavaTop,
        rows: NodeTypes,
        strict: bool,
        lone_cr_breaks: bool,
    ) -> Self {
        Self(LrParseJob::new_projected_lezer(
            text,
            top.parser(),
            NativeLanguage::Java,
            rows,
            strict,
            EditorLinePolicy::from_lone_cr_breaks(lone_cr_breaks),
        ))
    }

    /// Run up to `rounds` position rounds. The cutoff rounds up within a scalar
    /// or CRLF. Output uses original bytes. Staging preserves the live frontier.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<JavaParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// A caller-driven Java parse job over exact UTF-16 units. It retains live
/// parser work between steps but does not publish a tree or save checkpoints.
pub struct JavaUnitParseJob(LrUnitParseJob);

impl JavaUnitParseJob {
    pub(crate) fn configured(
        source: Vec<u16>,
        top: JavaTop,
        rows: NodeTypes,
        strict: bool,
    ) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows,
            NativeLanguage::Java,
            |source| RecoveringSession::new_dfa_units(top.parser().raw(), source, strict),
        ))
    }

    /// Run up to `rounds` position rounds and stage the cutoff when reached.
    /// Ranges and strict error positions count units. A cutoff can split a
    /// surrogate pair. One scan can reach past the cutoff. Staging does not
    /// advance the live frontier. A live error ends the job.
    ///
    /// # Panics
    /// Panics if the cutoff, clamped to EOF, is lower than a previous one.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<JavaParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<JavaParseStep, ParseError> {
        self.0.advance_viewport(upto, rounds)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<JavaParseOutput>, ParseError> {
        self.0.advance_prefix(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut JavaParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.0.stage_exhausted(step, covered)
    }

    pub(super) fn is_live(&self) -> bool {
        self.0.is_live()
    }

    /// Retain live work only if the prefix matches and includes all observed
    /// units. The prefix must end before EOF in both inputs. A rejection
    /// preserves the current input and frontier.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
