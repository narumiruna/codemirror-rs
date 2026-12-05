use crate::{
    Text,
    language::lezer::{
        LrParseJob, LrUnitParseJob, NodeTypes, ParseError, session::RecoveringSession,
    },
    language_data::NativeLanguage,
};

use super::parser::{PARSER, stock_node_types};

pub use crate::language::lezer::{LrParseOutput as GoParseOutput, LrParseStep as GoParseStep};

/// A caller-driven Go parser. The job keeps the token context across stages,
/// including implicit semicolons. It does not use the synchronous parser's
/// prefix fallback or retain edit checkpoints.
pub struct GoParseJob(pub(crate) LrParseJob);

impl GoParseJob {
    /// Start a permissive job with stock grammar rows and projected editor lines.
    pub fn new(text: Text) -> Self {
        Self::configured(text, stock_node_types().clone(), false, true)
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
            NativeLanguage::Go,
            rows,
            Some(lone_cr_breaks),
            strict,
        ))
    }

    /// Run at most `rounds` position rounds. The requested cutoff is in
    /// original bytes and rounds up within a scalar or CRLF. Staging uses a
    /// separate work budget and does not consume the live parse.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<GoParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// An owned Go parse job over raw UTF-16 code units. It keeps the live
/// semicolon context across stages, but does not publish trees or save
/// completed checkpoints.
pub struct GoUnitParseJob(LrUnitParseJob);

impl GoUnitParseJob {
    pub(crate) fn configured(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows,
            NativeLanguage::Go,
            |source| RecoveringSession::new_go_units(PARSER.raw(), source, strict),
        ))
    }

    /// Run at most `rounds` live position rounds. One round can scan a whole
    /// token. Cutoffs, ranges, and errors use exact units. A cutoff can split
    /// a surrogate pair or CRLF. A token can extend past the cutoff.
    ///
    /// Clamp `upto` to EOF. A zero-round call can stage a reached cutoff.
    /// Staging uses a separate work budget. A live parse error ends the job;
    /// an error while staging does not change the live frontier.
    ///
    /// # Panics
    /// Panics if the clamped cutoff is lower than an earlier request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<GoParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<GoParseStep, ParseError> {
        self.0.advance_viewport(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut GoParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.0.stage_exhausted(step, covered)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<GoParseOutput>, ParseError> {
        self.0.advance_prefix(upto, rounds)
    }

    pub(super) fn is_live(&self) -> bool {
        self.0.is_live()
    }

    /// Replace the input of a live job. `unchanged_prefix` is a unit offset
    /// before EOF in both inputs. All units before it must match, and any
    /// edited units must be unread by the live parse, including lookahead.
    /// If the parser observed EOF or the check fails, keep the old job.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
