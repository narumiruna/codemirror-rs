//! Caller-driven viewport parsing for configured LR languages.

use std::{ops::Range, sync::Arc};

use crate::{
    ChangeDesc, Text,
    language::{
        HighlightSpan,
        lezer::{LrParseJob, LrParseOutput, LrPublication, LrStateExt, ParseError},
    },
    language_data::{LrConfig, NativeLanguage},
    view::{
        EditorView, ParseIdleStep, ParseIdleWork, ParseViewportError, ViewportConfig, ViewportJob,
        ViewportOutput, ViewportWorker,
    },
};

pub use crate::view::{
    ParseIdleStep as JsonIdleStep, ParseIdleStep as LezerIdleStep, ParseIdleStep as XmlIdleStep,
    ParseIdleStep as YamlIdleStep, ParseIdleWork as JsonIdleWork, ParseIdleWork as LezerIdleWork,
    ParseIdleWork as XmlIdleWork, ParseIdleWork as YamlIdleWork,
};

pub type JsonViewportError = ParseViewportError<ParseError>;
pub type LezerViewportError = ParseViewportError<ParseError>;
pub type XmlViewportError = ParseViewportError<ParseError>;
pub type YamlViewportError = ParseViewportError<ParseError>;

impl ViewportConfig for LrConfig {
    type Job = LrParseJob;
    type Publication = LrPublication;

    fn viewport_job(&self, text: Text) -> Self::Job {
        let job = LrConfig::viewport_job(self, text);
        if matches!(
            self.language(),
            NativeLanguage::Json | NativeLanguage::LezerGrammar
        ) {
            job.with_completed_prefix()
        } else {
            job
        }
    }

    fn rebind_viewport_job(&self, job: &mut Self::Job, text: &Text, changes: &ChangeDesc) -> bool {
        LrConfig::rebind_viewport_job(self, job, text, changes)
    }

    fn publication_output(publication: &LrPublication) -> &Arc<LrParseOutput> {
        &publication.output
    }

    fn publication(output: Arc<LrParseOutput>) -> LrPublication {
        LrPublication::new(output)
    }
}

impl ViewportJob for LrParseJob {
    type Output = LrParseOutput;
    type Error = ParseError;

    fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        LrParseJob::cutoff_after(self, start, units)
    }

    fn in_flight_progress(&self) -> Option<usize> {
        LrParseJob::in_flight_progress(self)
    }

    fn can_rebind_complete(&self) -> bool {
        LrParseJob::can_rebind_complete(self)
    }

    fn completed_prefix(&self) -> Option<usize> {
        LrParseJob::completed_prefix(self)
    }

    fn advance(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Self::Output>), ParseError> {
        let step = self.advance_viewport(upto, rounds)?;
        Ok((step.rounds, step.output))
    }
}

impl ViewportOutput for LrParseOutput {
    fn parsed_to(&self) -> usize {
        self.parsed_to
    }

    fn complete(&self) -> bool {
        self.complete
    }
}

/// Access the active LR viewport worker on an [`EditorView`].
/// Positions are raw UTF-8 byte offsets. Only one grammar is active at a time.
pub trait LrViewportExt {
    /// Read the named language's published tree at a covered byte offset.
    fn lr_syntax_tree(&self, language: NativeLanguage, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Highlight a byte range included in the named publication.
    fn lr_viewport_highlights(
        &self,
        language: NativeLanguage,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>>;

    /// Check published or staged coverage without doing parse work.
    fn lr_syntax_tree_available(&self, language: NativeLanguage, upto: usize) -> bool;

    /// Stage coverage for the named language using at most `rounds` position rounds.
    fn ensure_lr_syntax_tree(
        &mut self,
        language: NativeLanguage,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError>;

    /// Ensure coverage and publish a ready stage. A zero quota can publish.
    fn force_lr_parsing(
        &mut self,
        language: NativeLanguage,
        upto: usize,
        rounds: usize,
    ) -> Result<bool, ParseViewportError<ParseError>>;

    /// Get a ticket for pending LR viewport or background work.
    fn lr_idle_work(&self, language: NativeLanguage) -> Option<ParseIdleWork>;

    /// Work on the active language. An obsolete or foreign ticket does nothing.
    fn run_lr_idle(
        &mut self,
        language: NativeLanguage,
        work: &ParseIdleWork,
        rounds: usize,
    ) -> Result<Option<ParseIdleStep>, ParseViewportError<ParseError>>;

    /// Read the error that stopped this language's live job, if any.
    fn lr_parse_error(&self, language: NativeLanguage) -> Option<ParseError>;

    /// Read the state's published JSON tree through `upto`.
    fn json_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Highlight the requested bytes if the published JSON prefix covers them.
    fn json_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>>;

    /// Check staged or published JSON coverage without parse work.
    fn json_syntax_tree_available(&self, upto: usize) -> bool;

    /// Stage JSON coverage through `upto` without publishing it.
    fn ensure_json_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError>;

    /// Ensure and publish JSON coverage. A zero quota can publish a ready stage.
    fn force_json_parsing(&mut self, upto: usize, rounds: usize)
    -> Result<bool, JsonViewportError>;

    /// Get an idle ticket for measured JSON viewport work.
    fn json_idle_work(&self) -> Option<JsonIdleWork>;

    /// Work toward the current JSON viewport. Return `None` for a stale ticket
    /// or when no work remains. The quota does not include staging work.
    fn run_json_idle(
        &mut self,
        work: &JsonIdleWork,
        rounds: usize,
    ) -> Result<Option<JsonIdleStep>, JsonViewportError>;

    /// Return the error that stopped the current JSON job.
    fn json_parse_error(&self) -> Option<ParseError>;

    /// Read the state's published Lezer grammar tree through `upto`.
    fn lezer_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Highlight the requested bytes if the published Lezer grammar prefix covers them.
    fn lezer_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>>;

    /// Check staged or published Lezer grammar coverage without parse work.
    fn lezer_syntax_tree_available(&self, upto: usize) -> bool;

    /// Stage Lezer grammar coverage through `upto` without publishing it.
    fn ensure_lezer_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError>;

    /// Ensure and publish Lezer grammar coverage. A zero quota can publish a ready stage.
    fn force_lezer_parsing(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<bool, LezerViewportError>;

    /// Get an idle ticket for measured Lezer grammar viewport work.
    fn lezer_idle_work(&self) -> Option<LezerIdleWork>;

    /// Work toward the current Lezer grammar viewport. Return `None` for a stale ticket
    /// or when no work remains. The quota does not include staging work.
    fn run_lezer_idle(
        &mut self,
        work: &LezerIdleWork,
        rounds: usize,
    ) -> Result<Option<LezerIdleStep>, LezerViewportError>;

    /// Return the error that stopped the current Lezer grammar job.
    fn lezer_parse_error(&self) -> Option<ParseError>;

    /// Read the state's published XML tree through `upto`.
    fn xml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Highlight the requested bytes if the published XML prefix covers them.
    fn xml_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>>;

    /// Check staged or published XML coverage without parse work.
    fn xml_syntax_tree_available(&self, upto: usize) -> bool;

    /// Stage XML coverage through `upto` without publishing it.
    fn ensure_xml_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError>;

    /// Ensure and publish XML coverage. A zero quota can publish a ready stage.
    fn force_xml_parsing(&mut self, upto: usize, rounds: usize) -> Result<bool, XmlViewportError>;

    /// Get an idle ticket for measured XML viewport work.
    fn xml_idle_work(&self) -> Option<XmlIdleWork>;

    /// Work toward the current XML viewport. Return `None` for a stale ticket
    /// or when no work remains. The quota does not include staging work.
    fn run_xml_idle(
        &mut self,
        work: &XmlIdleWork,
        rounds: usize,
    ) -> Result<Option<XmlIdleStep>, XmlViewportError>;

    /// Return the error that stopped the current XML job.
    fn xml_parse_error(&self) -> Option<ParseError>;

    /// Read the state's published YAML tree through `upto`.
    fn yaml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Highlight the requested bytes if the published YAML prefix covers them.
    fn yaml_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>>;

    /// Check staged or published YAML coverage without parse work.
    fn yaml_syntax_tree_available(&self, upto: usize) -> bool;

    /// Stage YAML coverage through `upto` without publishing it.
    fn ensure_yaml_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError>;

    /// Ensure and publish YAML coverage. A zero quota can publish a ready stage.
    fn force_yaml_parsing(&mut self, upto: usize, rounds: usize)
    -> Result<bool, YamlViewportError>;

    /// Get an idle ticket for measured YAML viewport work.
    fn yaml_idle_work(&self) -> Option<YamlIdleWork>;

    /// Work toward the current YAML viewport. Return `None` for a stale ticket
    /// or when no work remains. The quota does not include staging work.
    fn run_yaml_idle(
        &mut self,
        work: &YamlIdleWork,
        rounds: usize,
    ) -> Result<Option<YamlIdleStep>, YamlViewportError>;

    /// Return the error that stopped the current YAML job.
    fn yaml_parse_error(&self) -> Option<ParseError>;
}

impl<M: Clone> LrViewportExt for EditorView<M> {
    fn lr_syntax_tree(&self, language: NativeLanguage, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.state().lr_syntax_tree(language, upto)
    }

    fn lr_viewport_highlights(
        &self,
        language: NativeLanguage,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        highlights(self, language, range)
    }

    fn lr_syntax_tree_available(&self, language: NativeLanguage, upto: usize) -> bool {
        available(self, language, upto)
    }

    fn ensure_lr_syntax_tree(
        &mut self,
        language: NativeLanguage,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError> {
        ensure(self, language, upto, rounds)
    }

    fn force_lr_parsing(
        &mut self,
        language: NativeLanguage,
        upto: usize,
        rounds: usize,
    ) -> Result<bool, ParseViewportError<ParseError>> {
        if worker(self, language).is_none() {
            return Ok(false);
        }
        self.force_viewport::<LrConfig>(upto, rounds)
    }

    fn lr_idle_work(&self, language: NativeLanguage) -> Option<ParseIdleWork> {
        worker(self, language)?;
        self.viewport_idle_work::<LrConfig>()
    }

    fn run_lr_idle(
        &mut self,
        language: NativeLanguage,
        work: &ParseIdleWork,
        rounds: usize,
    ) -> Result<Option<ParseIdleStep>, ParseViewportError<ParseError>> {
        if worker(self, language).is_none() {
            return Ok(None);
        }
        self.run_viewport_idle::<LrConfig>(work, rounds)
    }

    fn lr_parse_error(&self, language: NativeLanguage) -> Option<ParseError> {
        worker(self, language)?.error()
    }

    fn json_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.state().json_syntax_tree(upto)
    }

    fn json_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        highlights(self, NativeLanguage::Json, range)
    }

    fn json_syntax_tree_available(&self, upto: usize) -> bool {
        available(self, NativeLanguage::Json, upto)
    }

    fn ensure_json_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError> {
        ensure(self, NativeLanguage::Json, upto, rounds)
    }

    fn force_json_parsing(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<bool, JsonViewportError> {
        if worker(self, NativeLanguage::Json).is_none() {
            return Ok(false);
        }
        self.force_viewport::<LrConfig>(upto, rounds)
    }

    fn json_idle_work(&self) -> Option<JsonIdleWork> {
        worker(self, NativeLanguage::Json)?;
        self.viewport_idle_work::<LrConfig>()
    }

    fn run_json_idle(
        &mut self,
        work: &JsonIdleWork,
        rounds: usize,
    ) -> Result<Option<JsonIdleStep>, JsonViewportError> {
        if worker(self, NativeLanguage::Json).is_none() {
            return Ok(None);
        }
        self.run_viewport_idle::<LrConfig>(work, rounds)
    }

    fn json_parse_error(&self) -> Option<ParseError> {
        worker(self, NativeLanguage::Json)?.error()
    }

    fn lezer_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.state().lezer_syntax_tree(upto)
    }

    fn lezer_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        highlights(self, NativeLanguage::LezerGrammar, range)
    }

    fn lezer_syntax_tree_available(&self, upto: usize) -> bool {
        available(self, NativeLanguage::LezerGrammar, upto)
    }

    fn ensure_lezer_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError> {
        ensure(self, NativeLanguage::LezerGrammar, upto, rounds)
    }

    fn force_lezer_parsing(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<bool, LezerViewportError> {
        if worker(self, NativeLanguage::LezerGrammar).is_none() {
            return Ok(false);
        }
        self.force_viewport::<LrConfig>(upto, rounds)
    }

    fn lezer_idle_work(&self) -> Option<LezerIdleWork> {
        worker(self, NativeLanguage::LezerGrammar)?;
        self.viewport_idle_work::<LrConfig>()
    }

    fn run_lezer_idle(
        &mut self,
        work: &LezerIdleWork,
        rounds: usize,
    ) -> Result<Option<LezerIdleStep>, LezerViewportError> {
        if worker(self, NativeLanguage::LezerGrammar).is_none() {
            return Ok(None);
        }
        self.run_viewport_idle::<LrConfig>(work, rounds)
    }

    fn lezer_parse_error(&self) -> Option<ParseError> {
        worker(self, NativeLanguage::LezerGrammar)?.error()
    }

    fn xml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.state().xml_syntax_tree(upto)
    }

    fn xml_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        highlights(self, NativeLanguage::Xml, range)
    }

    fn xml_syntax_tree_available(&self, upto: usize) -> bool {
        available(self, NativeLanguage::Xml, upto)
    }

    fn ensure_xml_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError> {
        ensure(self, NativeLanguage::Xml, upto, rounds)
    }

    fn force_xml_parsing(&mut self, upto: usize, rounds: usize) -> Result<bool, XmlViewportError> {
        if worker(self, NativeLanguage::Xml).is_none() {
            return Ok(false);
        }
        self.force_viewport::<LrConfig>(upto, rounds)
    }

    fn xml_idle_work(&self) -> Option<XmlIdleWork> {
        worker(self, NativeLanguage::Xml)?;
        self.viewport_idle_work::<LrConfig>()
    }

    fn run_xml_idle(
        &mut self,
        work: &XmlIdleWork,
        rounds: usize,
    ) -> Result<Option<XmlIdleStep>, XmlViewportError> {
        if worker(self, NativeLanguage::Xml).is_none() {
            return Ok(None);
        }
        self.run_viewport_idle::<LrConfig>(work, rounds)
    }

    fn xml_parse_error(&self) -> Option<ParseError> {
        worker(self, NativeLanguage::Xml)?.error()
    }

    fn yaml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.state().yaml_syntax_tree(upto)
    }

    fn yaml_viewport_highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        highlights(self, NativeLanguage::Yaml, range)
    }

    fn yaml_syntax_tree_available(&self, upto: usize) -> bool {
        available(self, NativeLanguage::Yaml, upto)
    }

    fn ensure_yaml_syntax_tree(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Arc<LrParseOutput>>, ParseError> {
        ensure(self, NativeLanguage::Yaml, upto, rounds)
    }

    fn force_yaml_parsing(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<bool, YamlViewportError> {
        if worker(self, NativeLanguage::Yaml).is_none() {
            return Ok(false);
        }
        self.force_viewport::<LrConfig>(upto, rounds)
    }

    fn yaml_idle_work(&self) -> Option<YamlIdleWork> {
        worker(self, NativeLanguage::Yaml)?;
        self.viewport_idle_work::<LrConfig>()
    }

    fn run_yaml_idle(
        &mut self,
        work: &YamlIdleWork,
        rounds: usize,
    ) -> Result<Option<YamlIdleStep>, YamlViewportError> {
        if worker(self, NativeLanguage::Yaml).is_none() {
            return Ok(None);
        }
        self.run_viewport_idle::<LrConfig>(work, rounds)
    }

    fn yaml_parse_error(&self) -> Option<ParseError> {
        worker(self, NativeLanguage::Yaml)?.error()
    }
}

fn worker<M: Clone>(
    view: &EditorView<M>,
    language: NativeLanguage,
) -> Option<&ViewportWorker<LrConfig>> {
    view.viewport_worker::<LrConfig>()
        .filter(|worker| worker.config().language() == language)
}

fn highlights<M: Clone>(
    view: &EditorView<M>,
    language: NativeLanguage,
    range: Range<usize>,
) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
    Some(
        view.state()
            .lr_publication_for_range(language, &range)?
            .highlights(range),
    )
}

fn available<M: Clone>(view: &EditorView<M>, language: NativeLanguage, upto: usize) -> bool {
    let Some(worker) = worker(view, language) else {
        return false;
    };
    view.state().text().is_char_boundary(upto)
        && (worker.ready(upto).is_some() || view.state().lr_syntax_tree(language, upto).is_some())
}

fn ensure<M: Clone>(
    view: &mut EditorView<M>,
    language: NativeLanguage,
    upto: usize,
    rounds: usize,
) -> Result<Option<Arc<LrParseOutput>>, ParseError> {
    if worker(view, language).is_none() {
        return Ok(None);
    }
    view.ensure_viewport::<LrConfig>(upto, rounds)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod yaml_tail_tests;
