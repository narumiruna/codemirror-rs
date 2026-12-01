use crate::{
    Text,
    language::lezer::{LrParseJob, NodeTypes, ParseError},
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
            lone_cr_breaks,
        ))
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
