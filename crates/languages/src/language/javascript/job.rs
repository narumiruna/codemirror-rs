use crate::{
    language::lezer::{LrUnitParseJob, NodeTypes, ParseError},
    language_data::NativeLanguage,
};

use super::JavascriptOptions;

pub use crate::language::lezer::{
    LrParseOutput as JavascriptParseOutput, LrParseStep as JavascriptParseStep,
};

/// A caller-driven `Script` parse job for one whole UTF-16 document.
/// The job does not publish trees or use edit checkpoints. Create a new job
/// after a document edit.
pub struct JavascriptUnitParseJob(LrUnitParseJob);

impl JavascriptUnitParseJob {
    pub(super) fn new(
        source: Vec<u16>,
        options: JavascriptOptions,
        rows: NodeTypes,
        strict: bool,
    ) -> Result<Self, ParseError> {
        let length = source.len();
        let session = codemirror_syntax::javascript::script_unit_session(
            options.typescript,
            options.jsx,
            source,
            strict,
        )?;
        Ok(Self(LrUnitParseJob::with_session(
            session,
            length,
            rows,
            NativeLanguage::Javascript(options),
        )))
    }

    /// Run up to `rounds` position rounds. A round can scan a whole token.
    /// Ranges and the requested cutoff count exact units, including lone
    /// surrogates. A staged tree can extend past the cutoff. Staging does not
    /// move the live frontier. A staged tree can contain error nodes even
    /// in strict mode. At an ambiguous cutoff, the staged tree can select
    /// a different branch than the tree at EOF. A live error ends the job.
    ///
    /// # Panics
    /// Panics if `upto`, clamped to document length, is below an earlier cutoff.
    pub fn advance(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<JavascriptParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}
