use crate::{
    ChangeDesc, Text,
    language::lezer::{LrParseJob, NodeTypes, ParseError},
    language_data::NativeLanguage,
};

use super::lr::{PARSER, check_size, stock_node_types};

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
        lone_cr_breaks: bool,
    ) -> bool {
        check_size(text.as_str()).is_ok()
            && job.rebind_unread_editor_tail(text, changes, lone_cr_breaks)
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
