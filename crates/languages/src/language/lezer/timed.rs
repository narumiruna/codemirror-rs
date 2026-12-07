//! The mutable ParseContext is separate from the tree exposed by a state field.
//! A worker can suspend its LR job. Publishing a stopped tree ends that job;
//! the next parse starts with the context's physical fragment list.
use std::sync::{Arc, Mutex};

use crate::{
    ConfigurationError,
    language::{
        lezer::{LrParseOutput, LrParseStep, ParseError, PrefixBudget, session::PhysicalFragments},
        unit_language::viewport::{Publication, Revision, clock::Slice},
    },
    utf16::{ChangeDesc, StateEffectType, StateUpdate, Text, TransactionPlan},
};

/// Clock shared by repeated installations of a stock language handle.
pub(crate) fn stock_budget() -> PrefixBudget {
    use std::{sync::LazyLock, time::Instant};
    static BUDGET: LazyLock<PrefixBudget> = LazyLock::new(|| {
        let origin = Instant::now();
        PrefixBudget::Timed(crate::language::lezer::PrefixClock::new(move || {
            origin.elapsed().as_millis() as u64
        }))
    });
    BUDGET.clone()
}

/// Operations on one live partial parse. A grammar can project or repair its
/// output, but cannot charge that work as extra parser rounds.
pub(in crate::language) trait TimedJob {
    fn track(&mut self, fragments: &PhysicalFragments);
    fn position(&self) -> Option<usize>;
    // Mixed parses must pass the stop to the outer parser before mounting.
    fn stop_at(&mut self, _target: usize) {}
    fn is_live(&self) -> bool {
        self.position().is_some()
    }
    fn advance(&mut self, target: usize, rounds: usize) -> Result<LrParseStep, ParseError>;
}

pub(in crate::language) trait TimedLanguage: Clone {
    type Syntax;
    type Job: TimedJob;
    fn job(&self, units: Vec<u16>) -> Self::Job;
    fn snapshot(&self, text: &Text, output: LrParseOutput) -> Self::Syntax;
}

/// A mixed parser publishes its child results together with its outer tree.
/// Ordinary LR languages only need the outer output.
pub(in crate::language) trait TimedParser: Clone {
    type Syntax;
    type Job: TimedJob;
    fn start(&self, units: Vec<u16>, previous: Option<&Arc<Self::Syntax>>) -> Self::Job;
    fn finish(&self, job: Self::Job, text: &Text, out: LrParseOutput) -> Self::Syntax;
    fn changed_parser(&self, _previous: Option<&Arc<Self::Syntax>>, _changes: &ChangeDesc) -> Self {
        self.clone()
    }
}

impl<L: TimedLanguage> TimedParser for L {
    type Syntax = L::Syntax;
    type Job = L::Job;
    fn start(&self, units: Vec<u16>, _: Option<&Arc<Self::Syntax>>) -> Self::Job {
        self.job(units)
    }
    fn finish(&self, _: Self::Job, text: &Text, out: LrParseOutput) -> Self::Syntax {
        self.snapshot(text, out)
    }
}

type EnsureResult<S> = Result<(usize, Option<Arc<S>>), ParseError>;

pub(in crate::language) struct Timed<L: TimedParser> {
    language: L,
    text: Text,
    work: Mutex<Work<L>>,
}

pub(in crate::language) struct TimedUpdate<L: TimedParser> {
    pub context: Arc<Timed<L>>,
    pub syntax: Option<Arc<L::Syntax>>,
    pub revision: Arc<Revision>,
}

struct Work<L: TimedParser> {
    ready: Option<Arc<L::Syntax>>,
    coverage: (usize, bool),
    fragments: PhysicalFragments,
    job: Option<L::Job>,
    error: Option<(usize, ParseError)>,
    stop: usize,
    repeat_publication: bool,
}

impl<L: TimedParser> Work<L> {
    fn covers(&self, target: usize, len: usize) -> bool {
        self.ready.is_some() && self.coverage.0 >= target && (target < len || self.coverage.1)
    }

    // ParseContext.work applies stopAt once, before its advance loop. A job
    // restarted within that loop has no stop until the next work call.
    fn limit(&mut self, target: usize) {
        self.stop = self.stop.min(target);
    }

    fn start(&mut self, language: &L, text: &Text) -> &mut L::Job {
        self.job.get_or_insert_with(|| {
            let mut job = language.start(text.to_units(), self.ready.as_ref());
            job.track(&self.fragments);
            job
        })
    }

    fn record(&mut self, language: &L, text: &Text, mut out: LrParseOutput) {
        // takeTree can report EOF even when stopAt was lower: the token
        // crossed both positions before the clock expired. isDone then tests
        // the fragment extent, not the presence of a stop on the old parse.
        out.complete |= out.parsed_to == text.len() && out.tree.root().range().end >= text.len();
        self.coverage = (out.parsed_to, out.complete);
        self.fragments = self.fragments.add_tree(out.tree.raw());
        self.ready = Some(Arc::new(language.finish(
            self.job.take().expect("completed job"),
            text,
            out,
        )));
        self.stop = text.len();
    }

    fn take_tree(&mut self, language: &L, text: &Text) -> Result<(), ParseError> {
        if let Some((pos, err)) = self.error
            && pos >= self.coverage.0
        {
            return Err(err);
        }
        if let Some(job) = &mut self.job
            && let Some(pos) = job.position().filter(|pos| *pos >= self.coverage.0)
        {
            match job.advance(pos.min(self.stop), usize::MAX) {
                Ok(step) => {
                    if let Some(mut out) = step.output {
                        out.parsed_to = pos;
                        self.record(language, text, out);
                    }
                }
                Err(err) => {
                    if !job.is_live() {
                        self.error = Some((failure_position(pos, err), err));
                    }
                    return Err(err);
                }
            }
        }
        Ok(())
    }
}

// The strict parser loses its last stack on error. ParseContext can still
// inspect the failed round's position before changing the document.
fn failure_position(pos: usize, err: ParseError) -> usize {
    match err {
        ParseError::UnexpectedToken { offset, .. } => offset,
        _ => pos,
    }
}

impl<L: TimedParser> Timed<L> {
    fn create(
        language: L,
        text: &Text,
        work: Work<L>,
        target: usize,
        budget: &PrefixBudget,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let cx = Self {
            language,
            text: text.clone(),
            work: Mutex::new(work),
        };
        if !cx.work.lock().unwrap().covers(target, text.len()) {
            let PrefixBudget::Timed(clock) = budget else {
                unreachable!("round adapters do not install Timed")
            };
            let expired = clock.deadline();
            cx.work.lock().unwrap().limit(target);
            loop {
                let (used, done) = cx
                    .step(&mut cx.work.lock().unwrap(), target, 1)
                    .map_err(ConfigurationError::StrictSyntax)?;
                if done || used == 0 {
                    break;
                }
                if expired() {
                    cx.work
                        .lock()
                        .unwrap()
                        .take_tree(&cx.language, &cx.text)
                        .map_err(ConfigurationError::StrictSyntax)?;
                    break;
                }
            }
        }
        Ok(Arc::new(cx))
    }

    pub(in crate::language) fn initial(
        language: L,
        text: &Text,
        budget: &PrefixBudget,
    ) -> Result<Arc<Self>, ConfigurationError> {
        Self::create(
            language,
            text,
            Work {
                ready: None,
                coverage: (0, false),
                fragments: PhysicalFragments::default(),
                job: None,
                error: None,
                stop: text.len(),
                repeat_publication: false,
            },
            text.len().min(3000),
            budget,
        )
    }

    pub(in crate::language) fn changed(
        &self,
        revision: &Revision,
        changes: &ChangeDesc,
        text: &Text,
        budget: &PrefixBudget,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let mut old = self.work.lock().unwrap();
        // ParseContext.changes copies the fragment list and tree before takeTree;
        // LanguageState.apply reads the resulting treeLen when it sets the target.
        let empty = changes.is_empty();
        let work = Work {
            ready: if empty { old.ready.clone() } else { None },
            coverage: if empty { old.coverage } else { (0, false) },
            fragments: if empty {
                old.fragments.clone()
            } else {
                old.fragments
                    .apply_changes(changes.gaps(), changes.length(), changes.new_length())
            },
            job: None,
            error: None,
            stop: text.len(),
            repeat_publication: false,
        };
        let language = self.language.changed_parser(old.ready.as_ref(), changes);
        old.take_tree(&self.language, &self.text)
            .map_err(ConfigurationError::StrictSyntax)?;
        let target = revision.edit_target(changes, old.coverage.0);
        drop(old);
        Self::create(language, text, work, target, budget)
    }

    pub(in crate::language) fn ready(&self) -> Option<Arc<L::Syntax>> {
        self.work.lock().unwrap().ready.clone()
    }

    /// Apply the accepted transaction, not the original dispatch spec. A selected
    /// state can adopt a private tree without a publication effect.
    pub(in crate::language) fn update(
        self: &Arc<Self>,
        revision: &Arc<Revision>,
        published: Option<&Arc<L::Syntax>>,
        update: &StateUpdate<'_>,
        effect: &StateEffectType<Publication<L::Syntax>>,
        budget: &PrefixBudget,
        coverage: impl Fn(&L::Syntax) -> (usize, bool),
    ) -> Result<Option<TimedUpdate<L>>, ConfigurationError>
    where
        L::Syntax: Send + Sync + 'static,
    {
        if update.changes().is_empty() {
            if let Some(tree) = Publication::newest(effect, revision, None, update, coverage) {
                return Ok(Some(TimedUpdate {
                    context: self.clone(),
                    syntax: Some(tree.clone()),
                    revision: revision.clone(),
                }));
            }
            if published.map(Arc::as_ptr) == self.ready().as_ref().map(Arc::as_ptr) {
                return Ok(None);
            }
        }
        let next = self.changed(revision, update.changes(), update.state().text(), budget)?;
        Ok(Some(TimedUpdate {
            syntax: next.ready(),
            context: next,
            revision: revision.changed(update.changes()),
        }))
    }

    pub(in crate::language) fn plan(
        &self,
        effect: &StateEffectType<Publication<L::Syntax>>,
        revision: &Arc<Revision>,
        published: Option<&Arc<L::Syntax>>,
        coverage: impl Fn(&L::Syntax) -> (usize, bool),
    ) -> Result<Option<TransactionPlan>, crate::EditError>
    where
        L::Syntax: Send + Sync + 'static,
    {
        let Some(ready) = self.ready() else {
            return Ok(None);
        };
        if published.is_some_and(|s| Arc::ptr_eq(s, &ready)) {
            return Ok(None);
        }
        Publication::plan(
            effect,
            (revision, &ready),
            (Some(revision), None),
            self.text.len(),
            coverage,
        )
    }

    /// A host wake works toward its own target, even if another caller already
    /// staged a shorter tree. Only a completed target or an exhausted pool
    /// causes the worker to dispatch, including when tree identity did not change.
    pub(in crate::language) fn worker_plan(
        &self,
        effect: &StateEffectType<Publication<L::Syntax>>,
        revision: &Arc<Revision>,
        coverage: impl Fn(&L::Syntax) -> (usize, bool),
    ) -> Result<Option<TransactionPlan>, crate::EditError>
    where
        L::Syntax: Send + Sync + 'static,
    {
        if !std::mem::take(&mut self.work.lock().unwrap().repeat_publication) {
            return Ok(None);
        }
        self.plan(effect, revision, None, coverage)
    }

    pub(in crate::language) fn ensure_target(
        &self,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), ParseError> {
        let (used, ready) = self.ensure(target, rounds)?;
        let done = ready.is_some();
        self.work.lock().unwrap().repeat_publication = done;
        Ok((used, done))
    }

    pub(in crate::language) fn exhaust_target(
        &self,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), ParseError> {
        let (used, done) = self.ensure_target(target, rounds)?;
        if !done {
            let mut work = self.work.lock().unwrap();
            work.take_tree(&self.language, &self.text)?;
            work.repeat_publication = true;
        }
        Ok((used, done))
    }

    fn step(
        &self,
        work: &mut Work<L>,
        target: usize,
        quota: usize,
    ) -> Result<(usize, bool), ParseError> {
        let len = self.text.len();
        if work.covers(target, len) {
            return Ok((0, true));
        }
        if let Some((_, err)) = work.error {
            return Err(err);
        }
        let stop = work.stop;
        let job = work.start(&self.language, &self.text);
        job.stop_at(stop);
        // Sample the worker clock between consuming the crossing token and
        // closing the partial tree, just as PartialParse.advance does.
        let position = job.position();
        let closing = position.is_some_and(|pos| pos > stop);
        let step = match job.advance(if closing { stop } else { usize::MAX }, quota) {
            Ok(step) => step,
            Err(err) => {
                if !job.is_live() {
                    work.error = Some((failure_position(position.unwrap_or(0), err), err));
                }
                return Err(err);
            }
        };
        let closed = step.output.is_some();
        if let Some(out) = step.output {
            work.record(&self.language, &self.text, out);
        }
        Ok((
            if closing && closed { 1 } else { step.rounds },
            work.covers(target, len),
        ))
    }

    pub(in crate::language) fn ensure(
        &self,
        target: usize,
        rounds: usize,
    ) -> EnsureResult<L::Syntax> {
        let mut work = self.work.lock().unwrap();
        if target > self.text.len() {
            return Ok((0, None));
        }
        if rounds > 0 && !work.covers(target, self.text.len()) {
            work.limit(target);
        }
        let mut used = 0;
        while used < rounds && !work.covers(target, self.text.len()) {
            let (n, _) = self.step(&mut work, target, 1)?;
            used += n;
            if n == 0 {
                break;
            }
        }
        Ok((
            used,
            work.ready
                .clone()
                .filter(|_| work.covers(target, self.text.len())),
        ))
    }

    pub(in crate::language) fn idle(
        &self,
        target: usize,
        rounds: usize,
        slice: Slice<'_, '_>,
    ) -> Result<(usize, bool), ParseError> {
        // Host callbacks can query availability. Never hold the context lock
        // while reading the clock or checking for pending input.
        let mut limit = Some(target);
        let ((_, done), used, exhausted) = slice.run(
            rounds,
            |n| {
                let mut work = self.work.lock().unwrap();
                if n == 0 {
                    Ok((0, work.covers(target, self.text.len())))
                } else {
                    if let Some(target) = limit.take()
                        && !work.covers(target, self.text.len())
                    {
                        work.limit(target);
                    }
                    self.step(&mut work, target, n)
                }
            },
            |step| *step,
        )?;
        let mut work = self.work.lock().unwrap();
        if exhausted {
            work.take_tree(&self.language, &self.text)?;
        }
        work.repeat_publication = done || exhausted;
        Ok((used, done))
    }
}
