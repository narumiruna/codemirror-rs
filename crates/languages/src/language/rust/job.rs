use std::ops::Range;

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

    pub(crate) fn viewport(
        text: Text,
        rows: NodeTypes,
        strict: bool,
        policy: EditorLinePolicy,
    ) -> LrParseJob {
        LrParseJob::new_physical(text, NativeLanguage::Rust, &PARSER, rows, strict, policy)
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
/// live work between steps, without line projection or edit checkpoints.
pub struct RustUnitParseJob {
    live: LrUnitParseJob,
    origin: Option<usize>,
}

impl crate::language::lezer::timed::TimedJob for RustUnitParseJob {
    fn track(&mut self, fragments: &codemirror_syntax::session::PhysicalFragments) {
        self.track_fragments(fragments);
    }

    fn position(&self) -> Option<usize> {
        crate::language::lezer::timed::TimedJob::position(&self.live)
    }

    fn advance(&mut self, target: usize, rounds: usize) -> Result<RustParseStep, ParseError> {
        self.advance_viewport(target, rounds)
    }
}

impl RustUnitParseJob {
    pub(crate) fn configured(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self {
            live: LrUnitParseJob::new(source, rows, NativeLanguage::Rust, |source| {
                RecoveringSession::new_lr_units(PARSER.raw(), source, strict)
            }),
            origin: None,
        }
    }

    pub(crate) fn configured_ranges(
        source: Vec<u16>,
        ranges: &[Range<usize>],
        rows: NodeTypes,
        strict: bool,
    ) -> Result<Self, ParseError> {
        let origin = ranges.first().map_or(0, |r| r.start);
        let end = ranges.last().map_or(0, |r| r.end);
        let session = RecoveringSession::new_lr_unit_ranges(PARSER.raw(), source, ranges, strict)?;
        Ok(Self {
            live: LrUnitParseJob::with_session(session, end - origin, rows, NativeLanguage::Rust),
            origin: Some(origin),
        })
    }

    /// Source position corresponding to zero in cutoffs and output trees.
    pub fn origin(&self) -> usize {
        self.origin.unwrap_or(0)
    }

    /// Run at most `rounds` live position rounds and stage the requested
    /// cutoff when reached. Positions and errors count exact units, even
    /// inside a surrogate pair. For a ranged job cutoffs and tree positions
    /// count from [`Self::origin`]; errors are absolute. A round can scan past
    /// the cutoff. Staging uses a separate budget and keeps the live frontier.
    /// A live error ends the job. A stage error leaves the job live.
    ///
    /// # Panics
    /// Panics if the cutoff, clamped to EOF, is lower than a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<RustParseStep, ParseError> {
        let origin = self.origin();
        self.live.advance(upto, rounds).map_err(|e| match e {
            ParseError::InvalidTokenEnd { offset, end } => ParseError::InvalidTokenEnd {
                offset: offset + origin,
                end: end.saturating_add(origin),
            },
            e => e.map_offset(|pos| pos + origin),
        })
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<RustParseStep, ParseError> {
        self.live.advance_viewport(upto, rounds)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<RustParseOutput>, ParseError> {
        self.live.advance_prefix(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut RustParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.live.stage_exhausted(step, covered)
    }

    pub(crate) fn use_mounted_fragments<'a>(
        &mut self,
        gaps: impl Iterator<Item = (codemirror_syntax::TreeFragment<'a>, [bool; 2])>,
    ) {
        let session = self.live.session();
        session.track_fragment_objects();
        session.use_mounted_fragments(gaps);
    }

    pub(super) fn track_fragments(
        &mut self,
        fragments: &codemirror_syntax::session::PhysicalFragments,
    ) -> bool {
        let session = self.live.session();
        session.track_fragment_objects();
        session.use_physical_fragments(fragments)
    }

    pub(super) fn is_live(&self) -> bool {
        self.live.is_live()
    }

    /// Retain live work only if the matching prefix contains every observed
    /// unit and ends before EOF in both inputs. Reject if the old EOF was
    /// observed or the job uses ranges. A rejection leaves the input and
    /// frontier unchanged.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.origin.is_none() && self.live.rebind_unread_tail(source, unchanged_prefix)
    }
}
