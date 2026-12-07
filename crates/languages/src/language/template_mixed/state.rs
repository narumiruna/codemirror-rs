//! Bind mixed work to the accepted source and parser, not to text equality.
use std::sync::{Arc, Weak};

use super::{
    TemplateLayer, TemplateMixedError, TemplateMixedParser, TemplateMixedUnitJob,
    attachment::{Attachment, installed},
};
use crate::{ConfigurationError, language::unit_language::viewport::Revision, utf16::EditorState};

impl TemplateMixedParser {
    /// The UTF-16 cutoff adopted by the active template field. A root or overlay
    /// can extend beyond this cutoff. Private work does not change it.
    pub fn published_to_utf16(state: &EditorState) -> Result<Option<usize>, ConfigurationError> {
        Ok(installed(state)?.and_then(|a| a.published.as_ref().map(|p| p.coverage.0)))
    }

    /// Read the winning template configuration without forcing syntax to EOF.
    pub fn from_state_utf16(state: &EditorState) -> Result<Option<Self>, ConfigurationError> {
        Ok(installed(state)?.map(|a| a.config.parser()))
    }
}

/// Mixed work for an accepted lossless editor revision. Selection and syntax-only
/// updates retain the job. Edits, parser replacements and cutoff changes restart it.
#[derive(Default)]
pub struct TemplateMixedUnitWorker {
    live: Option<(Weak<Revision>, TemplateMixedUnitJob)>,
}
impl TemplateMixedUnitWorker {
    pub(super) fn job(
        &mut self,
        attachment: &Attachment,
        state: &EditorState,
        upto: usize,
    ) -> &mut TemplateMixedUnitJob {
        let revision = Arc::downgrade(&attachment.revision);
        let upto = upto.min(state.text().len());
        if self
            .live
            .as_ref()
            .is_none_or(|(old, job)| !old.ptr_eq(&revision) || job.cutoff != upto)
        {
            self.live = Some((
                revision,
                attachment
                    .config
                    .parser()
                    .start_utf16(state.text().to_units(), upto),
            ));
        }
        &mut self.live.as_mut().unwrap().1
    }
    /// Advance at most one grammar by `rounds` live rounds. Return all layers
    /// once, after all children reach the cutoff. This method does not publish.
    pub fn advance(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Vec<TemplateLayer>>, TemplateMixedError> {
        let Some(attachment) = installed(state).map_err(TemplateMixedError::State)? else {
            self.live = None;
            return Ok(None);
        };
        self.job(&attachment, state, upto).advance(rounds)
    }
}
