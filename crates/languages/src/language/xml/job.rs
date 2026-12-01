use crate::{
    Text,
    language::lezer::{LrParseJob, NodeTypes, ParseError},
    language_data::NativeLanguage,
};

use super::lr::{PARSER, stock_node_types};

pub use crate::language::lezer::{LrParseOutput as XmlParseOutput, LrParseStep as XmlParseStep};

/// An owned XML parse frontier. Stepping does not publish a tree or change the
/// source. Output ranges use original UTF-8 byte offsets.
pub struct XmlParseJob(pub(crate) LrParseJob);

impl XmlParseJob {
    /// Parse with the stock permissive grammar and normalized editor lines.
    pub fn new(text: Text) -> Self {
        Self::configured(text, stock_node_types().clone(), false, true)
    }

    /// Parse with the stock permissive grammar and the original line endings.
    pub fn new_raw(text: Text) -> Self {
        Self(LrParseJob::new_contextual(
            text,
            &PARSER,
            NativeLanguage::Xml,
            stock_node_types().clone(),
            None,
            false,
        ))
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
            NativeLanguage::Xml,
            rows,
            Some(lone_cr_breaks),
            strict,
        ))
    }

    /// Run at most `rounds` position rounds up to a requested byte offset.
    /// A token can run past the cutoff. The cutoff rounds up over a split
    /// scalar or normalized CRLF pair and clamps to the end of the source.
    /// Staging has a separate work cost and leaves the live frontier intact.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<XmlParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}
