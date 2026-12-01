use crate::{
    Text,
    language::lezer::{LrParseJob, NodeTypes, ParseError},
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
            lone_cr_breaks,
        ))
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
