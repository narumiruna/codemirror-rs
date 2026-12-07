//! Advance the wrapper and its mounted LR job at one document cutoff.

use std::{
    fmt,
    sync::{Arc, LazyLock, Mutex},
};

use super::{ContentParser, YamlFrontmatter, YamlFrontmatterDocument, tree};
use crate::language::yaml::{FrontmatterBounds, YamlDocument, YamlParseJob, lr};
use crate::{
    ChangeDesc, StateContext, StateEffect, StateEffectType, StatePublication, Text,
    language::{
        lezer::{NodeTypes, ParseError, SyntaxTree},
        lezer_grammar::{LezerDocument, LezerParseJob},
        wast::WastLinePolicy,
    },
    language_data::{LezerLanguage, NativeLanguage, SupportedDocument, lezer_language},
    view::{INITIAL_PARSE_UNITS, ViewportBinding, ViewportConfig, ViewportJob, ViewportOutput},
};

#[derive(Clone)]
pub(super) struct Pending {
    viewport: Arc<FrontmatterViewport>,
    pub(super) stage: Arc<MountStage>,
}

struct Revision {
    bounds: Option<FrontmatterBounds>,
    start: usize,
    language: LezerLanguage,
    rows: NodeTypes,
    policy: WastLinePolicy,
}

/// Byte view worker for a staged frontmatter body. Report geometry and use
/// `viewport_idle_work::<FrontmatterViewport>` and `run_viewport_idle`.
pub struct FrontmatterViewport {
    revision: Arc<Revision>,
    // A second view of the same immutable state must get an independent job.
    seed: Mutex<Option<MountJob>>,
}

fn byte_after(text: &Text, from: usize, units: usize, policy: WastLinePolicy) -> Option<usize> {
    let mut left = units;
    let mut byte = from;
    let mut chars = text.as_str().get(from..)?.chars();
    while left > 0 {
        let ch = chars.next()?;
        byte += ch.len_utf8();
        if ch == '\r'
            && text.splits_raw_crlf(byte)
            && (policy != WastLinePolicy::ExplicitLf || text.has_explicit_lines())
        {
            chars.next();
            byte += 1;
        }
        left = left.saturating_sub(ch.len_utf16());
    }
    Some(byte)
}

pub(super) fn initial_cutoff(text: &Text, policy: WastLinePolicy) -> usize {
    byte_after(text, 0, INITIAL_PARSE_UNITS, policy).unwrap_or(text.len())
}

pub(super) fn initial(
    content: &ContentParser,
    text: &Text,
    policy: WastLinePolicy,
    through: usize,
) -> Option<Pending> {
    if through >= text.len() {
        return None;
    }
    let language = match content {
        ContentParser::Lezer(language) => language,
        ContentParser::Native(NativeLanguage::LezerGrammar) => lezer_language(),
        _ => return None,
    };
    // Strict state fields must still reject errors in the unread tail.
    let bounds = YamlFrontmatter::bounds(text);
    let revision = Arc::new(Revision {
        start: bounds.as_ref().map_or(0, |b| b.body.start),
        bounds,
        rows: language.mount_rows()?,
        language: language.clone(),
        policy,
    });
    let mut job = MountJob::new(text.clone(), revision.clone());
    let stage = Arc::new(job.advance(through, INITIAL_PARSE_UNITS + 1).ok()?.1?);
    let viewport = Arc::new(FrontmatterViewport {
        revision,
        seed: Mutex::new(Some(job)),
    });
    Some(Pending { viewport, stage })
}

#[doc(hidden)]
pub struct MountJob {
    text: Text,
    revision: Arc<Revision>,
    target: Option<usize>,
    outer: Option<Arc<SyntaxTree>>,
    live: Option<(usize, LezerParseJob)>,
    complete_header: Option<Arc<YamlFrontmatter>>,
}

impl MountJob {
    fn new(text: Text, revision: Arc<Revision>) -> Self {
        Self {
            text,
            revision,
            target: None,
            outer: None,
            live: None,
            complete_header: None,
        }
    }

    fn header(&mut self, upto: usize) -> Result<Option<Arc<YamlFrontmatter>>, ParseError> {
        let rev = &self.revision;
        let Some(bounds) = &rev.bounds else {
            return Ok(None);
        };
        let lone_cr = rev.policy.lone_cr_breaks();
        if upto >= rev.start {
            return Ok(Some(
                self.complete_header
                    .get_or_insert_with(|| {
                        Arc::new(YamlFrontmatter {
                            opening: bounds.opening.clone(),
                            closing: bounds.closing.clone(),
                            body: bounds.body.clone(),
                            yaml: YamlDocument::parse_range(
                                self.text.clone(),
                                bounds.header.clone(),
                                None,
                                lone_cr,
                            ),
                        })
                    })
                    .clone(),
            ));
        }
        let Some(holder) = self
            .outer
            .as_ref()
            .and_then(|t| t.root().children().find(|n| n.name() == "Frontmatter"))
        else {
            return Ok(None);
        };
        let start = bounds.header.start;
        let end = holder
            .children()
            .find(|n| n.name() == "FrontmatterContent")
            .map_or(start, |n| n.range().end.clamp(start, bounds.header.end));
        let region = self
            .text
            .slice_owned(start..end)
            .expect("staged header bounds");
        let mut parser = YamlParseJob::configured(
            region.clone(),
            lr::stock_node_types().clone(),
            false,
            lone_cr,
        );
        let absolute = |e: ParseError| e.map_offset(|p| start + p);
        let output = parser
            .advance(upto.saturating_sub(start), usize::MAX)
            .map_err(absolute)?
            .output
            .expect("fresh header reached cutoff");
        let parsed = lr::project_published(&output.tree, region.as_str()).map_err(absolute)?;
        Ok(Some(Arc::new(YamlFrontmatter {
            opening: bounds.opening.clone(),
            closing: bounds
                .closing
                .clone()
                .filter(|r| r.end <= holder.range().end),
            body: rev.start..rev.start,
            yaml: YamlDocument::from_parsed(self.text.clone(), start, parsed, lone_cr),
        })))
    }

    fn select_input(&mut self, upto: usize) -> Result<(), ParseError> {
        if self.target == Some(upto) && self.live.is_some() {
            return Ok(());
        }
        let rev = &self.revision;
        self.outer = (upto < self.text.len())
            .then(|| {
                tree::parse(
                    &self.text,
                    rev.policy == WastLinePolicy::ExplicitLf,
                    Some(upto),
                )
                .map(Arc::new)
            })
            .transpose()?;
        // A token in the child can scan past the cutoff, but must never scan
        // past the Body that the wrapper actually published (e.g. a comment).
        let end = self.outer.as_ref().map_or(self.text.len(), |outer| {
            outer
                .root()
                .children()
                .find(|n| n.name() == "Body")
                .map_or(rev.start, |n| n.range().end.max(rev.start))
        });
        self.target = Some(upto);
        if self.live.as_ref().is_some_and(|(old, _)| *old == end) {
            return Ok(());
        }
        let body = self
            .text
            .slice_owned(rev.start..end)
            .expect("wrapper body bounds");
        if let Some((old, job)) = self.live.as_mut()
            && *old < end
        {
            let len = *old - rev.start;
            let append =
                ChangeDesc::new(len, vec![(len..len, end - *old)]).expect("body extension");
            if job.0.rebind_unread_editor_tail(&body, &append) {
                *old = end;
                return Ok(());
            }
        }
        self.live = Some((
            end,
            LezerParseJob::with_config(body, rev.rows.clone(), false, rev.policy),
        ));
        Ok(())
    }
}

#[doc(hidden)]
pub struct MountStage {
    revision: Arc<Revision>,
    pub(super) through: usize,
    pub(super) outer: Option<Arc<SyntaxTree>>,
    pub(super) body: Arc<SupportedDocument>,
    pub(super) header: Option<Arc<YamlFrontmatter>>,
}

impl MountStage {
    pub(super) fn body_start(&self) -> usize {
        self.revision.start
    }
}

impl ViewportOutput for MountStage {
    fn parsed_to(&self) -> usize {
        self.through
    }
    fn complete(&self) -> bool {
        self.outer.is_none()
    }
}

impl ViewportJob for MountJob {
    type Output = MountStage;
    type Error = ParseError;
    fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        byte_after(&self.text, start, units, self.revision.policy)
    }
    fn advance(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<MountStage>), ParseError> {
        self.select_input(upto)?;
        let rev = &self.revision;
        let absolute = |error: ParseError| error.map_offset(|at| rev.start + at);
        let job = &mut self.live.as_mut().unwrap().1;
        let step = job
            .0
            .advance_viewport(upto.saturating_sub(rev.start), rounds)
            .map_err(absolute)?;
        let Some(output) = step.output else {
            return Ok((step.rounds, None));
        };
        if output.complete {
            self.live = None;
        }
        let body = self
            .text
            .slice_owned(rev.start..self.text.len())
            .expect("accepted mount");
        let document = if self.outer.is_none() {
            // The GLR stage carries no strict incremental proofs. Prepare the
            // edit cache only at real EOF, not while installing the prefix.
            rev.language
                .parse_for_editor_with_policy(body, Default::default(), rev.policy)
                .map_err(absolute)?
        } else {
            SupportedDocument::staged_lezer_body(LezerDocument::from_published_tree(
                body,
                &output.tree,
                rev.policy,
            ))
        };
        let revision = rev.clone();
        let header = self.header(upto)?;
        Ok((
            step.rounds,
            Some(MountStage {
                header,
                revision,
                outer: self.outer.clone(),
                through: upto,
                body: Arc::new(document),
            }),
        ))
    }
}

#[doc(hidden)]
pub struct MountPublication(Arc<MountStage>);
impl fmt::Debug for MountPublication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("MountPublication")
            .field(&self.0.through)
            .finish()
    }
}
static PUBLISH: LazyLock<StateEffectType<Arc<MountStage>>> = LazyLock::new(StateEffectType::new);
impl StatePublication for MountPublication {
    fn retain(&self, _: &StateContext<'_>, _: &StateContext<'_>) -> bool {
        false
    }
    fn field_effect(&self) -> Option<StateEffect> {
        Some(PUBLISH.of(self.0.clone()))
    }
}

impl ViewportConfig for FrontmatterViewport {
    type Publication = MountPublication;
    type Job = MountJob;
    fn viewport_job(&self, text: Text) -> MountJob {
        self.seed
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| MountJob::new(text, self.revision.clone()))
    }
    fn publication_output(publication: &MountPublication) -> &Arc<MountStage> {
        &publication.0
    }
    fn publication(output: Arc<MountStage>) -> MountPublication {
        MountPublication(output)
    }
}

pub(super) fn bind(binding: ViewportBinding<'_>) {
    let snapshot = YamlFrontmatterDocument::state_snapshot(binding.state());
    if let Some(p) = snapshot
        .as_deref()
        .and_then(Option::as_ref)
        .and_then(|doc| doc.pending.as_ref())
    {
        binding.bind_from_field(p.viewport.clone(), p.stage.clone());
    }
}

impl YamlFrontmatterDocument {
    pub(super) fn adopt(&self, effects: &[StateEffect]) -> Option<Self> {
        let pending = self.pending.as_ref()?;
        let stage = effects.iter().filter_map(|e| e.get(&PUBLISH)).find(|s| {
            Arc::ptr_eq(&s.revision, &pending.viewport.revision) && s.extends(&pending.stage)
        })?;
        Some(Self {
            body: stage.body.clone(),
            pending: (!stage.complete()).then(|| Pending {
                viewport: pending.viewport.clone(),
                stage: stage.clone(),
            }),
            text: self.text.clone(),
            body_start: self.body_start,
            frontmatter: stage.header.clone(),
            content: self.content.clone(),
            line_policy: self.line_policy,
            editor_offsets: Default::default(),
            isolate_ranges: Default::default(),
            wrapper: Default::default(),
        })
    }
}
