use crate::{
    Text,
    language::lezer::{LrParseJob, NodeTypes, ParseError},
    language_data::NativeLanguage,
};

use super::parser::{PARSER, stock_node_types};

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
