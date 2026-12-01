use crate::{
    Text,
    language::lezer::{LrParseJob, NodeTypes, ParseError},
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
            lone_cr_breaks,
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
