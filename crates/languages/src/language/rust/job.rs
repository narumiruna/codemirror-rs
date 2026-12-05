use crate::{
    Text,
    language::{
        editor_line_policy::EditorLinePolicy,
        lezer::{LrParseJob, LrUnitParseJob, NodeTypes, ParseError, session::RecoveringSession},
    },
    language_data::NativeLanguage,
};

use super::lr::{PARSER, stock_node_types};

pub use crate::language::lezer::{LrParseOutput as RustParseOutput, LrParseStep as RustParseStep};

/// A caller-driven Rust parser that uses logical editor lines. Output uses
/// original UTF-8 bytes. The job retains its GLR frontier between stages;
/// it does not use the local token fallback or retain edit checkpoints.
pub struct RustParseJob(pub(crate) LrParseJob);

impl RustParseJob {
    /// Start a permissive parse job with the stock grammar rows.
    pub fn new(text: Text) -> Self {
        Self::configured(text, stock_node_types().clone(), false, true)
    }

    pub(crate) fn configured(
        text: Text,
        rows: NodeTypes,
        strict: bool,
        lone_cr_breaks: bool,
    ) -> Self {
        Self(LrParseJob::new_projected_lezer(
            text,
            &PARSER,
            NativeLanguage::Rust,
            rows,
            strict,
            EditorLinePolicy::from_lone_cr_breaks(lone_cr_breaks),
        ))
    }

    /// Run at most `rounds` position rounds. The cutoff rounds up within a
    /// scalar or CRLF and clamps to the source length. A token can cross it.
    /// Staging consumes a separate work budget and keeps the live frontier.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<RustParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// A caller-driven Rust parser over owned, exact UTF-16 units. It retains
/// live work between steps, without line projection, editor repairs, or
/// saved edit checkpoints. It uses the direct UTF-16 parser's work limits.
pub struct RustUnitParseJob(LrUnitParseJob);

impl RustUnitParseJob {
    pub(crate) fn configured(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows,
            NativeLanguage::Rust,
            |source| RecoveringSession::new_lr_units(PARSER.raw(), source, strict),
        ))
    }

    /// Run at most `rounds` live position rounds and stage the requested
    /// cutoff when reached. Positions and errors count exact units, even
    /// inside a surrogate pair. A round can scan past the cutoff. Staging
    /// uses a separate work budget and does not move the live frontier.
    /// A live error ends the job. A stage error leaves the job live.
    ///
    /// # Panics
    /// Panics if the cutoff, clamped to EOF, is lower than a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<RustParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<RustParseStep, ParseError> {
        self.0.advance_viewport(upto, rounds)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<RustParseOutput>, ParseError> {
        self.0.advance_prefix(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut RustParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.0.stage_exhausted(step, covered)
    }

    pub(super) fn is_live(&self) -> bool {
        self.0.is_live()
    }

    /// Retain live work only if the matching prefix contains every observed
    /// unit and ends before EOF in both inputs. Reject if the old EOF was
    /// observed. A rejection leaves the input and frontier unchanged.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
