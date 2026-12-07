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

    pub(crate) fn viewport(
        text: Text,
        top: JavaTop,
        rows: NodeTypes,
        strict: bool,
        policy: EditorLinePolicy,
    ) -> LrParseJob {
        LrParseJob::new_physical(
            text,
            NativeLanguage::Java,
            top.parser(),
            rows,
            strict,
            policy,
        )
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
pub struct JavaUnitParseJob {
    pub(super) live: LrUnitParseJob,
    origin: usize,
    ranged: bool,
}

impl JavaUnitParseJob {
    pub(crate) fn configured(
        source: Vec<u16>,
        top: JavaTop,
        rows: NodeTypes,
        strict: bool,
    ) -> Self {
        Self {
            live: LrUnitParseJob::new(source, rows, NativeLanguage::Java, |source| {
                RecoveringSession::new_dfa_units(top.parser().raw(), source, strict)
            }),
            origin: 0,
            ranged: false,
        }
    }

    pub(crate) fn configured_ranges(
        source: Vec<u16>,
        ranges: &[std::ops::Range<usize>],
        top: JavaTop,
        rows: NodeTypes,
        strict: bool,
    ) -> Result<Self, ParseError> {
        let origin = ranges.first().map_or(0, |r| r.start);
        let end = ranges.last().map_or(0, |r| r.end);
        let session =
            RecoveringSession::new_lr_unit_ranges(top.parser().raw(), source, ranges, strict)?;
        Ok(Self {
            live: LrUnitParseJob::with_session(session, end - origin, rows, NativeLanguage::Java),
            origin,
            ranged: true,
        })
    }

    pub(crate) fn use_mounted_fragments<'a>(
        &mut self,
        gaps: impl Iterator<Item = (codemirror_syntax::TreeFragment<'a>, [bool; 2])>,
    ) {
        let session = self.live.session();
        session.track_fragment_objects();
        session.use_mounted_fragments(gaps);
    }

    /// Run up to `rounds` position rounds and stage the cutoff when reached.
    /// Ranges and strict error positions count units. A cutoff can split a
    /// surrogate pair. One scan can reach past the cutoff. Staging does not
    /// advance the live frontier. A live error ends the job.
    ///
    /// # Panics
    /// Panics if the cutoff, clamped to EOF, is lower than a previous one.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<JavaParseStep, ParseError> {
        self.live.advance(upto, rounds).map_err(|e| match e {
            ParseError::InvalidTokenEnd { offset, end } => ParseError::InvalidTokenEnd {
                offset: offset + self.origin,
                end: end.saturating_add(self.origin),
            },
            e => e.map_offset(|offset| offset + self.origin),
        })
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<JavaParseStep, ParseError> {
        self.live.advance_viewport(upto, rounds)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<JavaParseOutput>, ParseError> {
        self.live.advance_prefix(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut JavaParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.live.stage_exhausted(step, covered)
    }

    pub(super) fn is_live(&self) -> bool {
        self.live.is_live()
    }

    /// Retain live work only if the prefix matches and includes all observed
    /// units. The prefix must end before EOF in both inputs. A rejection
    /// preserves the current input and frontier.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        !self.ranged && self.live.rebind_unread_tail(source, unchanged_prefix)
    }
}
