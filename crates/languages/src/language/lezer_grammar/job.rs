use crate::{Text, language_data::NativeLanguage};

use super::{
    super::{
        editor_line_policy::EditorLinePolicy,
        lezer::{LrParseJob, LrUnitParseJob, NodeTypes, ParseError, session::RecoveringSession},
    },
    lr::{PARSER, stock_node_types},
};

pub use super::super::lezer::{LrParseOutput as LezerParseOutput, LrParseStep as LezerParseStep};

/// An owned, bounded Lezer grammar parse. The host owns publication.
/// A viewport worker can retain the live parse when an edit changes only
/// verified unread input. The job does not fall back to another parser.
pub struct LezerParseJob(pub(crate) LrParseJob);

impl LezerParseJob {
    /// Project LF, CRLF, and CR to one logical line break. Setup can scan and
    /// copy the entire text. Output ranges use the original bytes.
    pub fn new(text: Text) -> Self {
        Self::with_config(
            text,
            stock_node_types().clone(),
            false,
            EditorLinePolicy::Default,
        )
    }

    /// Parse the original bytes without editor line normalization.
    pub fn new_raw(text: Text) -> Self {
        Self(LrParseJob::new(
            text,
            &PARSER,
            NativeLanguage::LezerGrammar,
            stock_node_types().clone(),
            true,
        ))
    }

    pub(crate) fn viewport(
        text: Text,
        rows: NodeTypes,
        strict: bool,
        policy: EditorLinePolicy,
    ) -> LrParseJob {
        LrParseJob::new_physical(
            text,
            NativeLanguage::LezerGrammar,
            &PARSER,
            rows,
            strict,
            policy,
        )
    }

    pub(crate) fn with_config(
        text: Text,
        node_types: NodeTypes,
        strict: bool,
        line_policy: EditorLinePolicy,
    ) -> Self {
        Self(LrParseJob::new_projected_lezer(
            text,
            &PARSER,
            NativeLanguage::LezerGrammar,
            node_types,
            strict,
            line_policy,
        ))
    }

    /// Run at most `rounds` live position rounds through `upto`, in original
    /// UTF-8 bytes. Clamp to EOF and round up inside a scalar or projected
    /// CRLF. One round can scan a whole token.
    ///
    /// A zero budget can still build output for a reached cutoff. Staging
    /// uses a separate budget and does not change the live frontier. A live
    /// error ends the job.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is lower than a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<LezerParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// An owned Lezer grammar parse over raw UTF-16 code units.
/// This job does not publish syntax. Standalone jobs retain no completed prefix.
pub struct LezerUnitParseJob(pub(super) LrUnitParseJob);

impl LezerUnitParseJob {
    pub(crate) fn ranged(
        source: &[u16],
        ranges: &[std::ops::Range<usize>],
        rows: NodeTypes,
        strict: bool,
    ) -> Result<Self, ParseError> {
        let origin = ranges[0].start;
        let end = ranges.last().unwrap().end;
        let local: Vec<_> = ranges
            .iter()
            .map(|r| r.start - origin..r.end - origin)
            .collect();
        let session = RecoveringSession::new_lr_unit_ranges(
            PARSER.raw(),
            source[origin..end].to_vec(),
            &local,
            strict,
        )?;
        Ok(Self(LrUnitParseJob::with_session(
            session,
            end - origin,
            rows,
            NativeLanguage::LezerGrammar,
        )))
    }

    pub(crate) fn use_mounted_fragments<'a>(
        &mut self,
        gaps: impl Iterator<Item = (codemirror_syntax::TreeFragment<'a>, [bool; 2])>,
    ) {
        let session = self.0.session();
        session.track_fragment_objects();
        session.use_mounted_fragments(gaps);
    }

    pub(super) fn track_fragments(
        &mut self,
        fragments: &codemirror_syntax::session::PhysicalFragments,
    ) -> bool {
        let session = self.0.session();
        session.track_fragment_objects();
        session.use_physical_fragments(fragments)
    }

    pub(crate) fn with_completed_prefix(self) -> Self {
        Self(self.0.with_completed_prefix())
    }

    pub(crate) fn with_config(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows,
            NativeLanguage::LezerGrammar,
            |source| RecoveringSession::new_dfa_units(PARSER.raw(), source, strict),
        ))
    }

    /// Run at most `rounds` live position rounds and stage the cutoff when
    /// reached. Range endpoints and errors count exact units. The cutoff can
    /// split a surrogate pair or CRLF. A token can extend past the cutoff.
    /// Staging uses a separate work budget and does not advance the live parse.
    /// A live error ends the job. `upto` is clamped to EOF.
    ///
    /// # Panics
    /// Panics if the clamped cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<LezerParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<LezerParseStep, ParseError> {
        self.0.advance_viewport(upto, rounds)
    }

    /// Close at parsedPos, including the token at that position. Closure
    /// happens after the clock budget is charged, outside the live quota.
    pub(super) fn close_clock_slice(
        &mut self,
        step: &mut LezerParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        if step.output.is_none()
            && step.rounds != 0
            && let Some(pos) = self.0.session().position().filter(|pos| *pos >= covered)
        {
            let closed = self.0.advance_viewport(pos, usize::MAX)?;
            step.output = closed.output;
            step.output_work = closed.output_work;
        }
        Ok(())
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        budget: &crate::language::lezer::PrefixBudget,
    ) -> Result<Option<LezerParseOutput>, ParseError> {
        self.0.advance_budget(upto, budget)
    }

    /// Keep the live frontier when the supplied prefix equals the old input
    /// in exact UTF-16 units and contains all units the job has read. The
    /// prefix length must be before EOF in both inputs. On rejection, the
    /// input and frontier are unchanged.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
