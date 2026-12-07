use crate::{
    ChangeDesc, Text,
    language::lezer::{
        LrParseJob, LrParseOutput, LrUnitParseJob, NodeTypes, ParseError,
        session::RecoveringSession,
    },
    language_data::NativeLanguage,
};

use super::lr::{PARSER, check_size, check_unit_size, stock_node_types};

pub use crate::language::lezer::{LrParseOutput as YamlParseOutput, LrParseStep as YamlParseStep};

/// A bounded YAML parser that keeps its live indentation context across steps.
/// Output ranges use the original UTF-8 bytes. This parser does not publish
/// its results, use the local fallback, or retain edit checkpoints.
pub struct YamlParseJob(pub(crate) LrParseJob);

impl YamlParseJob {
    /// Start a permissive job with the stock rows and projected editor lines.
    pub fn new(text: Text) -> Self {
        Self::configured(text, stock_node_types().clone(), false, true)
    }

    pub(crate) fn configured(
        text: Text,
        rows: NodeTypes,
        strict: bool,
        lone_cr_breaks: bool,
    ) -> Self {
        let lang = NativeLanguage::Yaml;
        if let Err(error) = check_size(text.as_str()) {
            return Self(LrParseJob::rejected(text, lang, rows, error));
        }
        Self(LrParseJob::new_contextual(
            text,
            &PARSER,
            lang,
            rows,
            Some(lone_cr_breaks),
            strict,
        ))
    }

    pub(crate) fn rebind_viewport_tail(
        job: &mut LrParseJob,
        text: &Text,
        changes: &ChangeDesc,
    ) -> bool {
        check_size(text.as_str()).is_ok() && job.rebind_unread_editor_tail(text, changes)
    }

    /// Run at most `rounds` position rounds. The requested cutoff is in
    /// original bytes and rounds up within a scalar or CRLF. Staging uses a
    /// separate work budget and does not consume the live parse.
    /// An oversized input reports a limit error without starting the parser.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<YamlParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// An owned YAML parse job over exact UTF-16 units. It keeps the live
/// indentation context. It does not publish trees or save edit checkpoints.
pub struct YamlUnitParseJob {
    pub(super) job: LrUnitParseJob,
    startup_error: Option<ParseError>,
}

impl crate::language::lezer::timed::TimedJob for YamlUnitParseJob {
    fn track(&mut self, fragments: &codemirror_syntax::session::PhysicalFragments) {
        self.job.track(fragments);
    }
    fn position(&self) -> Option<usize> {
        self.job.position()
    }
    fn advance(&mut self, target: usize, rounds: usize) -> Result<YamlParseStep, ParseError> {
        self.advance_viewport(target, rounds)
    }
}

impl YamlUnitParseJob {
    pub(crate) fn configured(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self::with_parser(source, rows, strict, &PARSER)
    }

    pub(crate) fn physical(source: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        Self::with_parser(source, rows, strict, &super::lr::PHYSICAL)
    }

    pub(crate) fn ranged(
        source: Vec<u16>,
        ranges: &[std::ops::Range<usize>],
        rows: NodeTypes,
        strict: bool,
    ) -> Result<Self, ParseError> {
        let origin = ranges.first().map_or(0, |r| r.start);
        let len = ranges.last().map_or(0, |r| r.end.saturating_sub(origin));
        let session = RecoveringSession::new_lr_unit_ranges(
            super::lr::PHYSICAL.raw(),
            source,
            ranges,
            strict,
        )?;
        check_unit_size(len).map_err(|e| e.map_offset(|at| at + origin))?;
        Ok(Self {
            job: LrUnitParseJob::with_session(session, len, rows, NativeLanguage::Yaml),
            startup_error: None,
        })
    }

    pub(in crate::language::yaml) fn mount_fragments(
        &mut self,
        fragments: &[super::frontmatter_language::utf16::BodyFragment<'_>],
        origin: usize,
    ) {
        let session = self.job.session();
        session.track_fragment_objects();
        session.use_mounted_fragments(crate::language::body_fragments::physical_gaps(
            fragments, origin,
        ));
    }

    fn with_parser(
        source: Vec<u16>,
        rows: NodeTypes,
        strict: bool,
        parser: &'static crate::language::lezer::Parser,
    ) -> Self {
        let startup_error = check_unit_size(source.len()).err();
        let job = LrUnitParseJob::new(source, rows, NativeLanguage::Yaml, |source| {
            if startup_error.is_some() {
                RecoveringSession::closed()
            } else {
                RecoveringSession::new_lr_units(parser.raw(), source, strict)
            }
        });
        Self { job, startup_error }
    }

    /// Run at most `rounds` live position rounds. One round can scan a whole
    /// token. Offsets count exact units. A cutoff can split a surrogate pair or
    /// CRLF, and a token can extend past it.
    ///
    /// Clamp `upto` to EOF. A zero-round call can stage an already reached
    /// cutoff. Staging uses a separate work budget and does not change the live
    /// frontier. A live parse error ends the job. An oversized input reports
    /// [`ParseError::LimitExceeded`] at offset zero on the first call, without
    /// starting the parser.
    ///
    /// # Panics
    /// Panics if the clamped cutoff is lower than an earlier request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<YamlParseStep, ParseError> {
        let step = self.job.advance(upto, rounds)?;
        self.startup_error.take().map_or(Ok(step), Err)
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<YamlParseStep, ParseError> {
        let step = self.job.advance_viewport(upto, rounds)?;
        self.startup_error.take().map_or(Ok(step), Err)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut YamlParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.job.stage_exhausted(step, covered)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<LrParseOutput>, ParseError> {
        if self.startup_error.take().is_some() {
            return Ok(None);
        }
        self.job.advance_prefix(upto, rounds)
    }

    pub(super) fn is_live(&self) -> bool {
        self.job.is_live()
    }

    /// Replace unread input in a live job. All units before `unchanged_prefix`
    /// must match, and the new input must extend beyond it. An append at the
    /// old end is eligible only if the scanner has not reached that end. A
    /// scanner read past the prefix or an observed EOF prevents reuse. A
    /// failed check, including the input size limit, leaves the job unchanged.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        check_unit_size(source.len()).is_ok()
            && self.job.rebind_unread_tail(source, unchanged_prefix)
    }
}
