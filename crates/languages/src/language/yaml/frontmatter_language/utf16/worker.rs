//! Publish the outer and mounted trees in one revision-checked state update.
use super::{
    Attachment, BodyFragment, FrontmatterChildJob, FrontmatterMount, FrontmatterUnitJob, Parsers,
    YamlUnitFrontmatter, YamlUnitFrontmatterLanguage, body_fragments,
};
use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::{
            LrParseOutput, LrParseStep, ParseError, PrefixBudget, PrefixClock,
            session::PhysicalFragments,
            timed::{self, Timed, TimedJob, TimedParser},
        },
        unit_language::viewport::{Publication, Revision, clock::Slice, scheduler::Status},
        yaml::{YamlUnitClockScheduler, YamlUnitViewportError},
    },
    language_data::{NativeLanguage, YamlLanguage},
    utf16::{
        ChangeDesc, ChangeSet, EditorState, Extension, StateEffectType, StateUpdate, Text,
        TransactionPlan,
    },
};
use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

type BodyFactory = dyn Fn(
        &[u16],
        &[Range<usize>],
        &[BodyFragment<'_>],
    ) -> Result<Box<dyn FrontmatterChildJob>, ParseError>
    + Send
    + Sync;

/// A front matter wrapper with a bounded body parser. Use the same registered
/// YAML view worker for this language and for standalone YAML. Forward only
/// content support, not a second whole-document language attachment.
#[derive(Clone)]
pub struct FrontmatterWorkerLanguage {
    direct: YamlUnitFrontmatterLanguage,
    body: Arc<BodyFactory>,
    support: Extension,
}
impl FrontmatterWorkerLanguage {
    /// Supply a bounded body job. Factory errors use source coordinates;
    /// runtime errors and nodes use offsets relative to the selected range.
    pub fn new(
        factory: impl Fn(
            &[u16],
            &[Range<usize>],
            &[BodyFragment<'_>],
        ) -> Result<Box<dyn FrontmatterChildJob>, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let body: Arc<BodyFactory> = Arc::new(factory);
        let sync = body.clone();
        let direct = YamlUnitFrontmatterLanguage::new_with_fragments(move |s, r, f| {
            let mut job = sync(s, r, f)?;
            loop {
                if let Some(tree) = job
                    .advance(None)
                    .map_err(|e| e.map_offset(|at| at + r[0].start))?
                {
                    return Ok(Arc::new(tree));
                }
            }
        });
        Self {
            direct,
            body,
            support: Extension::default(),
        }
    }
    /// Mount a configured YAML body. Its strictness and grammar rows do not
    /// change the stock permissive header parser.
    pub fn with_yaml(language: YamlLanguage) -> Self {
        Self::new(move |s, r, f| {
            let mut job = language.parse_job_utf16_ranges(s.to_vec(), r)?;
            job.mount_fragments(f, r[0].start);
            Ok(Box::new(job))
        })
    }
    /// Install the content language's support beside the wrapper, as for a
    /// `LanguageSupport` argument to `yamlFrontmatter`.
    pub fn with_support(mut self, support: Extension) -> Self {
        self.support = support;
        self
    }
    /// Install the stock 20 ms initial and edit clock and the view worker.
    pub fn extension(&self) -> Extension {
        self.install(timed::stock_budget())
    }
    /// Install with a caller's millisecond clock for initial and edit work.
    pub fn timed_extension(&self, now: impl Fn() -> u64 + Send + Sync + 'static) -> Extension {
        self.install(PrefixBudget::Timed(PrefixClock::new(now)))
    }
    fn install(&self, budget: PrefixBudget) -> Extension {
        let ext = self.direct.install(Some(Config {
            body: self.body.clone(),
            budget,
        }));
        YamlUnitClockScheduler::view_worker()
            .with_syntax(Extension::group([ext, self.support.clone()]))
    }
    /// Advance private work on the winning wrapper without dispatching.
    pub fn ensure(
        state: &EditorState,
        target: usize,
        rounds: usize,
    ) -> Result<Option<Arc<YamlUnitFrontmatter>>, YamlUnitViewportError> {
        let Some(a) = installed(state)? else {
            return Ok(None);
        };
        let result = a
            .context
            .ensure(target, rounds)
            .map_err(YamlUnitViewportError::Parse)?;
        Ok(result.1.map(|s| s.syntax.clone()))
    }
    /// Test private coverage without advancing a job. EOF requires completion.
    pub fn available(state: &EditorState, target: usize) -> Result<bool, EditError> {
        let len = state.text().len();
        let target = target.min(len);
        Ok(installed(state)?
            .and_then(|a| a.context.ready())
            .is_some_and(|s| s.coverage.0 >= target && (target < len || s.coverage.1)))
    }
    /// Read private context coverage without publishing or advancing a job.
    pub fn ready_to(state: &EditorState) -> Result<Option<usize>, EditError> {
        Ok(installed(state)?.and_then(|a| a.context.ready().map(|s| s.coverage.0)))
    }
    /// Read published coverage without advancing the parser.
    pub fn published_to(state: &EditorState) -> Result<Option<usize>, EditError> {
        Ok(installed(state)?.map(|a| a.published.coverage.0))
    }
}

#[derive(Clone)]
pub(super) struct Config {
    body: Arc<BodyFactory>,
    budget: PrefixBudget,
}
#[derive(Clone)]
struct Parser {
    body: Arc<BodyFactory>,
    mapped: Option<(Arc<Stage>, ChangeDesc)>,
}
struct Stage {
    syntax: Arc<YamlUnitFrontmatter>,
    coverage: (usize, bool),
}
struct Job {
    job: FrontmatterUnitJob,
    len: usize,
    live: bool,
    header: Option<FrontmatterMount>,
    body: Option<FrontmatterMount>,
    extra: Vec<(bool, FrontmatterMount)>,
}
impl TimedParser for Parser {
    type Job = Job;
    type Syntax = Stage;
    fn start(&self, source: Vec<u16>, ready: Option<&Arc<Stage>>) -> Job {
        let len = source.len();
        let mapped = ready
            .map(|tree| {
                (
                    tree.clone(),
                    ChangeSet::of(len, [])
                        .expect("identity change")
                        .desc()
                        .clone(),
                )
            })
            .or_else(|| self.mapped.clone());
        let body = self.body.clone();
        let job = FrontmatterUnitJob::new(source, std::slice::from_ref(&(0..len)), move |s, r| {
            let fragments: Vec<_> = mapped
                .as_ref()
                .map(|(old, c)| {
                    old.syntax
                        .direct_mounts()
                        .filter(|(name, _)| *name == "Body")
                        .flat_map(|(_, m)| body_fragments(m, &r[0], c))
                        .collect()
                })
                .unwrap_or_default();
            body(s, r, &fragments)
        })
        .expect("whole document range");
        Job {
            job,
            len,
            live: true,
            header: None,
            body: None,
            extra: Vec::new(),
        }
    }
    fn changed_parser(&self, previous: Option<&Arc<Stage>>, changes: &ChangeDesc) -> Self {
        Self {
            body: self.body.clone(),
            mapped: previous.map(|old| (old.clone(), changes.clone())),
        }
    }
    fn finish(&self, job: Job, _: &Text, out: LrParseOutput) -> Stage {
        Stage {
            coverage: (out.parsed_to, out.complete),
            syntax: Arc::new(YamlUnitFrontmatter {
                wrapper: out.tree,
                header: job.header,
                body: job.body,
                extra: job.extra,
            }),
        }
    }
}
impl TimedJob for Job {
    fn track(&mut self, fragments: &PhysicalFragments) {
        self.job.track_outer(fragments);
    }
    fn position(&self) -> Option<usize> {
        self.live.then(|| self.job.parsed_pos())
    }
    fn stop_at(&mut self, target: usize) {
        if target < self.len {
            self.job.stop_at(target);
        }
    }
    fn advance(&mut self, target: usize, rounds: usize) -> Result<LrParseStep, ParseError> {
        self.stop_at(target);
        let mut output = None;
        let mut used = 0;
        while used < rounds && self.live {
            used += 1;
            if let Some(snapshot) = self.job.advance().inspect_err(|_| self.live = false)? {
                self.live = false;
                self.header = snapshot.header;
                self.body = snapshot.body;
                self.extra = snapshot.extra;
                let stop = self.job.stop.unwrap_or(self.len);
                output = Some(LrParseOutput {
                    tree: snapshot.wrapper,
                    language: NativeLanguage::Yaml,
                    fragment_tree_utf16: None,
                    parsed_to: stop,
                    complete: stop == self.len,
                });
            }
        }
        Ok(LrParseStep {
            rounds: used,
            output_work: 0,
            output,
        })
    }
}
static PUBLISH: LazyLock<StateEffectType<Publication<Stage>>> =
    LazyLock::new(Publication::effect_type);
#[derive(Clone)]
pub(in crate::language::yaml) struct Attached {
    config: Config,
    context: Arc<Timed<Parser>>,
    revision: Arc<Revision>,
    published: Arc<Stage>,
}
impl Config {
    pub(super) fn initial(
        self,
        parsers: Arc<Parsers>,
        text: &Text,
    ) -> Result<Arc<Attachment>, ConfigurationError> {
        let context = Timed::initial(
            Parser {
                body: self.body.clone(),
                mapped: None,
            },
            text,
            &self.budget,
        )?;
        let published = context.ready().expect("initial mixed tree");
        Ok(Attached {
            config: self,
            context,
            revision: Arc::new(Revision::new(true)),
            published,
        }
        .attach(parsers))
    }
}
impl Attached {
    fn attach(self, parsers: Arc<Parsers>) -> Arc<Attachment> {
        Arc::new(Attachment {
            syntax: self.published.syntax.clone(),
            parsers,
            worker: Some(self),
            css_variables: Default::default(),
        })
    }
    pub(super) fn same(&self, c: &Config) -> bool {
        self.config.budget == c.budget && Arc::ptr_eq(&self.config.body, &c.body)
    }
    pub(super) fn update(
        &self,
        old: &Arc<Attachment>,
        update: &StateUpdate<'_>,
    ) -> Result<Arc<Attachment>, ConfigurationError> {
        let Some(next) = self.context.update(
            &self.revision,
            Some(&self.published),
            update,
            &PUBLISH,
            &self.config.budget,
            |s| s.coverage,
        )?
        else {
            return Ok(old.clone());
        };
        Ok(Self {
            config: self.config.clone(),
            revision: next.revision,
            context: next.context,
            published: next.syntax.expect("mixed publication"),
        }
        .attach(old.parsers.clone()))
    }
    pub(in crate::language::yaml) fn status(&self) -> Status {
        Status {
            revision: self.revision.clone(),
            ready: self.context.ready().map(|s| s.coverage),
            published: Some(self.published.coverage),
        }
    }
    pub(in crate::language::yaml) fn ensure(
        &self,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), ParseError> {
        self.context.ensure_target(target, rounds)
    }
    pub(in crate::language::yaml) fn idle(
        &self,
        target: usize,
        rounds: usize,
        slice: Slice<'_, '_>,
    ) -> Result<(usize, bool), ParseError> {
        self.context.idle(target, rounds, slice)
    }
    pub(in crate::language::yaml) fn plan(&self) -> Result<Option<TransactionPlan>, EditError> {
        self.context
            .worker_plan(&PUBLISH, &self.revision, |s| s.coverage)
    }
}
pub(in crate::language::yaml) fn installed(
    state: &EditorState,
) -> Result<Option<Attached>, EditError> {
    Ok(super::attachment(state)?.and_then(|a| a.worker.clone()))
}
