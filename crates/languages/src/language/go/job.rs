use crate::{
    Text,
    language::lezer::{
        LrParseJob, LrUnitParseJob, NodeTypes, ParseError, session::RecoveringSession,
    },
    language_data::NativeLanguage,
};

#[cfg(test)]
mod body_controls;

use super::parser::{PARSER, stock_node_types};
pub(super) use codemirror_syntax::session::GoBodyFragments;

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
pub struct GoUnitParseJob(pub(super) LrUnitParseJob);

impl GoUnitParseJob {
    pub(crate) fn configured(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows,
            NativeLanguage::Go,
            |source| RecoveringSession::new_go_units(PARSER.raw(), source, strict),
        ))
    }

    pub(crate) fn mounted(
        source: &[u16],
        ranges: &[std::ops::Range<usize>],
        rows: NodeTypes,
        strict: bool,
        fragments: &[crate::language::BodyFragment<'_>],
    ) -> Result<LrUnitParseJob, ParseError> {
        let origin = ranges[0].start;
        let end = ranges.last().unwrap().end;
        let local: Vec<_> = ranges
            .iter()
            .map(|r| r.start - origin..r.end - origin)
            .collect();
        let mut session = RecoveringSession::new_lr_unit_ranges(
            PARSER.raw(),
            source[origin..end].to_vec(),
            &local,
            strict,
        )?;
        session.track_fragment_objects();
        session.use_mounted_fragments(crate::language::body_fragments::physical_gaps(
            fragments, origin,
        ));
        Ok(LrUnitParseJob::with_session(
            session,
            end - origin,
            rows,
            NativeLanguage::Go,
        ))
    }

    pub(super) fn track_bodies(&mut self, previous: &GoBodyFragments) {
        self.0.session().track_go_fragments(previous);
    }

    pub(super) fn body_fragments(&mut self) -> GoBodyFragments {
        self.0.session().go_body_fragments()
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

    pub(super) fn advance_budget(
        &mut self,
        upto: usize,
        budget: &crate::language::lezer::PrefixBudget,
    ) -> Result<Option<GoParseOutput>, ParseError> {
        self.0.advance_budget(upto, budget)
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
