use super::{TemplateLayer, TemplateMixedError, TemplateMixedParser, TemplateMixedUnitJob};
use crate::language::{
    ParseJob, ParseRequest, ParseStep, editor_line_policy::EditorLinePolicy, lezer::UnitIndex,
    line_projection::NormalizedOffsets,
};

impl TemplateMixedParser {
    /// Adapt this configuration to the existing byte `ParseService`. Each step
    /// advances at most one live LR round. Use the byte state's line policy.
    /// All results use source bytes. A position between surrogate units maps
    /// to the start of its scalar. Forward accepted edits to the service;
    /// they discard live work. Recreate the service if the parser or line
    /// policy changes. This does not replace the state's syntax field.
    pub fn byte_job(
        &self,
        state: &crate::EditorState,
    ) -> Result<
        impl ParseJob<Tree = Vec<TemplateLayer>, Error = TemplateMixedError> + use<>,
        crate::ConfigurationError,
    > {
        let separator = state.context().facet(&codemirror_state::LINE_SEPARATOR)?;
        Ok(ByteJob {
            parser: self.clone(),
            policy: EditorLinePolicy::for_editor(separator.as_deref()),
            live: None,
        })
    }
}

struct ByteJob {
    parser: TemplateMixedParser,
    policy: EditorLinePolicy,
    live: Option<(usize, NormalizedOffsets, UnitIndex, TemplateMixedUnitJob)>,
}

impl ParseJob for ByteJob {
    type Tree = Vec<TemplateLayer>;
    type Error = TemplateMixedError;
    fn restart(&mut self) {
        self.live = None;
    }
    fn advance(
        &mut self,
        request: ParseRequest<'_, Self::Tree>,
    ) -> Result<ParseStep<Self::Tree>, Self::Error> {
        // An explicit LF policy on raw text keeps the CR as input, so a
        // cutoff between CR and LF is an exact parser boundary in that case.
        let projects_breaks =
            self.policy != EditorLinePolicy::ExplicitLf || request.text.has_explicit_lines();
        let upto = request.upto
            + usize::from(projects_breaks && request.text.splits_raw_crlf(request.upto));
        if self.live.as_ref().is_none_or(|l| l.0 != upto) {
            let input = self.policy.input(request.text);
            let (index, units) = UnitIndex::new(&input.text);
            let cut = index.unit_at_boundary(input.normalized_byte(upto));
            self.live = Some((
                upto,
                input.offsets,
                index,
                self.parser.start_utf16(units, cut),
            ));
        }
        let (_, offsets, index, job) = self.live.as_mut().unwrap();
        let byte = |u| offsets.original_byte(index.byte_at(u));
        let Some(mut layers) = job.advance(1).map_err(|e| match e {
            TemplateMixedError::Parse(e) => TemplateMixedError::Parse(e.map_offset(byte)),
            TemplateMixedError::State(_) => e,
            TemplateMixedError::SynchronousMount { at } => {
                TemplateMixedError::SynchronousMount { at: byte(at) }
            }
        })?
        else {
            return Ok(ParseStep::Pending);
        };
        for layer in &mut layers {
            let base = layer.included[0].start;
            layer
                .tree
                .project_glr_ranges(|u| byte(base + u) - byte(base));
            for r in std::iter::once(&mut layer.anchor)
                .chain(&mut layer.included)
                .chain(layer.overlay.iter_mut().flatten())
            {
                *r = byte(r.start)..byte(r.end);
            }
        }
        self.live = None;
        Ok(ParseStep::publish(layers, upto))
    }
}
