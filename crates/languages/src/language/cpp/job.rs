use crate::{
    Text,
    language::{
        editor_line_policy::EditorLinePolicy,
        lezer::{LrParseJob, LrUnitParseJob, NodeTypes, ParseError, session::RecoveringSession},
    },
    language_data::NativeLanguage,
};

use super::parser::{PARSER, stock_node_types};

pub use crate::language::lezer::{LrParseOutput as CppParseOutput, LrParseStep as CppParseStep};

/// A caller-driven C and C++ parse frontier. It uses projected editor lines
/// and bounded GLR. It does not use the local fallback or edit checkpoints.
pub struct CppParseJob(pub(crate) LrParseJob);

impl CppParseJob {
    /// Start a permissive parse job with stock rows.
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
            NativeLanguage::Cpp,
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
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<CppParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// A caller-driven C and C++ parser over owned UTF-16 units. It uses the
/// direct unit parser's work limits, with no line projection or editor repairs.
pub struct CppUnitParseJob(LrUnitParseJob, Option<usize>);

impl CppUnitParseJob {
    pub(crate) fn configured(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self(
            LrUnitParseJob::new(source, rows, NativeLanguage::Cpp, |source| {
                RecoveringSession::new_lr_units(PARSER.raw(), source, strict)
            }),
            None,
        )
    }

    pub(crate) fn configured_ranges(
        source: Vec<u16>,
        ranges: &[std::ops::Range<usize>],
        rows: NodeTypes,
        strict: bool,
    ) -> Result<Self, ParseError> {
        let origin = ranges.first().map_or(0, |r| r.start);
        let session = RecoveringSession::new_lr_unit_ranges(PARSER.raw(), source, ranges, strict)?;
        let len = ranges.last().map_or(0, |r| r.end - origin);
        Ok(Self(
            LrUnitParseJob::with_session(session, len, rows, NativeLanguage::Cpp),
            Some(origin),
        ))
    }

    pub(crate) fn use_mounted_fragments<'a>(
        &mut self,
        gaps: impl Iterator<Item = (codemirror_syntax::TreeFragment<'a>, [bool; 2])>,
    ) {
        let session = self.0.session();
        session.track_fragment_objects();
        session.use_mounted_fragments(gaps);
    }

    /// Run at most `rounds` live position rounds. The cutoff counts exact
    /// units, including inside surrogate pairs. A round can scan past it.
    /// Building the staged output uses a separate budget and does not advance
    /// the live frontier. A stage error leaves it live; a live error ends it.
    ///
    /// # Panics
    /// Panics if the cutoff, clamped to EOF, is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<CppParseStep, ParseError> {
        self.0.advance(upto, rounds).map_err(|error| {
            let origin = self.1.unwrap_or(0);
            match error {
                ParseError::InvalidTokenEnd { offset, end } => ParseError::InvalidTokenEnd {
                    offset: offset + origin,
                    end: end.saturating_add(origin),
                },
                other => other.map_offset(|offset| offset + origin),
            }
        })
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<CppParseStep, ParseError> {
        self.0.advance_viewport(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut CppParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.0.stage_exhausted(step, covered)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<CppParseOutput>, ParseError> {
        self.0.advance_prefix(upto, rounds)
    }

    pub(super) fn is_live(&self) -> bool {
        self.0.is_live()
    }

    /// Keep live work only if all units read are in the verified unchanged
    /// prefix and the prefix ends before EOF in both inputs. Reject if the
    /// old EOF was read. A rejection leaves the input and frontier unchanged.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.1.is_none() && self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
