use super::lezer::{
    LrParseStep, LrUnitParseJob, NodeTypes, ParseError, Parser, session::RecoveringSession,
};
use crate::language_data::NativeLanguage;

/// A bounded job for the outer Jinja, Liquid or PHP grammar. The job does
/// not publish a state field. For a mounted base, pass the selections from
/// [`super::TemplateBaseOverlay::ranges_for_prefix`] to the base parser with
/// the same document cutoff. Do not truncate tokens at selection edges.
pub struct TemplateUnitParseJob(LrUnitParseJob);

impl TemplateUnitParseJob {
    pub(super) fn new(
        source: Vec<u16>,
        parser: &'static Parser,
        rows: NodeTypes,
        language: NativeLanguage,
        strict: bool,
    ) -> Self {
        Self(LrUnitParseJob::new(source, rows, language, |source| {
            RecoveringSession::new_lr_units(parser.raw(), source, strict)
        }))
    }

    /// Run at most `rounds` position rounds. A staged close does not change
    /// the live parser. The outer tree can extend past `upto`.
    ///
    /// # Panics
    /// Panics if the requested cutoff, clamped to EOF, decreases.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<LrParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }

    /// Continue after an edit only when the parser has not read the changed
    /// tail and the supplied prefix is identical. Otherwise start a new job.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
