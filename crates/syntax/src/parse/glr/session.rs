use std::{cell::Cell, ops::Range};

use crate::{Tokenizer, TreeFragment, tokenize::ReadExtent, tree::json_recovery::Projection};

mod staged_json;

use super::{Cow, Glr, GlrMode, ParseError, Parser, Recovery, Source, SyntaxTree, TokenCache};

use super::completed_prefix::CompletedPrefix;

pub struct RecoveringSession {
    live: Option<Glr<'static, 'static>>,
    prefix: Option<Box<CompletedPrefix>>,
    keep_prefix: bool,
    start_json_tape: bool,
}

pub struct Advance {
    pub rounds: usize,
    pub output_work: usize,
    pub output: Option<(SyntaxTree, bool)>,
}

impl RecoveringSession {
    pub fn new_wast(parser: &'static Parser, source: String) -> Self {
        Self::with_read_tracking(parser, source, GlrMode::WastRecovering)
    }

    #[doc(hidden)]
    pub fn new_wast_strict(parser: &'static Parser, source: String) -> Self {
        Self::with_read_tracking(parser, source, GlrMode::EditorStrict)
    }

    /// Start a raw unit job with the stock WAST tables. A strict job can use
    /// the ordinary LR tape at real EOF, but not to publish a cutoff tree.
    #[doc(hidden)]
    pub fn new_wast_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        let mode = parser.wast_unit_mode(strict);
        let mut session =
            Self::with_source(parser, Source::Units(Cow::Owned(source)), mode).track_reads();
        session.live.as_mut().unwrap().enable_cold_strict_units();
        session
    }

    pub fn new_json(parser: &'static Parser, source: String) -> Self {
        Self::with_read_tracking(parser, source, GlrMode::JsonRecovering)
    }

    /// Start an exact UTF-16 job with built-in tokenizers and immutable
    /// specialization. Use the same grammar checks as the direct unit parser.
    /// The strict tape can supply output at real EOF, not at a private cutoff.
    #[doc(hidden)]
    pub fn new_dfa_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        let mode = parser.dfa_unit_mode(strict);
        let mut session =
            Self::with_source(parser, Source::Units(Cow::Owned(source)), mode).track_reads();
        session.live.as_mut().unwrap().enable_cold_strict_units();
        session
    }

    /// Use the stock Go hooks on owned UTF-16 without saving completed prefixes.
    /// An ordinary strict job can publish the packed tree at real EOF.
    #[doc(hidden)]
    pub fn new_go_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        let mode = parser.go_unit_mode(strict);
        let mut session =
            Self::with_source(parser, Source::Units(Cow::Owned(source)), mode).track_reads();
        session.live.as_mut().unwrap().enable_cold_strict_units();
        session
    }

    /// Start an exact UTF-16 job for stock parsers with unit-aware hooks.
    /// Use the same mode as the direct LR unit parser. Panic if the hooks do
    /// not meet the read-tracking requirements or use byte specializers.
    #[doc(hidden)]
    pub fn new_lr_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        let mode = parser.lr_unit_mode(strict);
        let mut session =
            Self::with_source(parser, Source::Units(Cow::Owned(source)), mode).track_reads();
        let parse = session.live.as_mut().unwrap();
        assert!(
            parse.tokens.reads.is_some(),
            "LR unit jobs require deterministic hooks"
        );
        parse.enable_cold_strict_lr();
        session
    }

    /// Use the stock JSON grammar without byte-based specializers or hooks.
    /// A native prefix snapshot may retain an ordinary Object closure from
    /// live actions. A staged close, projected packed output, live recovery,
    /// or a rebound job does not provide that evidence. Ordinary advances do
    /// not consume it; the stock viewport can opt in for a mapped edit.
    #[doc(hidden)]
    pub fn new_json_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        assert!(parser.specializers.is_empty() && parser.context_tracker.is_none());
        let mut session = Self::with_source(
            parser,
            Source::Units(Cow::Owned(source)),
            GlrMode::stock_json(strict),
        )
        .track_reads();
        session.keep_prefix = true;
        session.start_json_tape = true;
        session
    }

    /// Start a range-relative JSON job without retaining source checkpoints.
    #[doc(hidden)]
    pub fn new_json_unit_ranges(
        parser: &'static Parser,
        source: Vec<u16>,
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<Self, ParseError> {
        let input = parser.json_ranged_source(Cow::Owned(source), ranges)?;
        Ok(Self {
            start_json_tape: true,
            ..Self::with_source(parser, input, GlrMode::stock_json(strict))
        })
    }

    pub fn new_lezer(parser: &'static Parser, source: String) -> Self {
        Self::new(parser, source, GlrMode::Recovering)
    }

    #[doc(hidden)]
    pub fn new_tracked_lezer(parser: &'static Parser, source: String, strict: bool) -> Self {
        let mode = if strict {
            GlrMode::EditorStrict
        } else {
            GlrMode::Recovering
        };
        Self::with_read_tracking(parser, source, mode)
    }

    #[doc(hidden)]
    pub fn enable_completed_prefix(&mut self) {
        self.keep_prefix = self.live.as_ref().is_some_and(|parse| {
            matches!(
                parse.mode,
                GlrMode::Recovering | GlrMode::JsonRecovering | GlrMode::EditorStrict
            )
        });
    }

    pub fn new_strict_lezer(parser: &'static Parser, source: String) -> Self {
        Self::new_strict(parser, source)
    }

    #[doc(hidden)]
    pub fn new_strict(parser: &'static Parser, source: String) -> Self {
        Self::new(parser, source, GlrMode::EditorStrict)
    }

    #[doc(hidden)]
    pub fn new_json_strict(parser: &'static Parser, source: String) -> Self {
        Self::with_read_tracking(parser, source, GlrMode::EditorStrict)
    }

    fn with_read_tracking(parser: &'static Parser, source: String, mode: GlrMode) -> Self {
        Self::new(parser, source, mode).track_reads()
    }

    fn track_reads(mut self) -> Self {
        let parse = self.live.as_mut().expect("track reads at startup");
        let parser = parse.parser;
        if parser
            .specializers
            .iter()
            .all(crate::Specializer::is_context_free)
            && parser
                .context_tracker
                .as_ref()
                .is_none_or(|tracker| tracker.deterministic)
            && parser.tokenizers.iter().all(
                |tokenizer| !matches!(tokenizer, Tokenizer::External(hook) if !hook.deterministic),
            )
        {
            parse.tokens.reads = Some(Cell::new(ReadExtent::default()));
        }
        self
    }

    /// Replace only the unread tail of a tracked live parse. The caller
    /// supplies the original and new unchanged prefix boundary. No scanner
    /// may have observed the old EOF. Always compare source bytes.
    #[doc(hidden)]
    pub fn rebind_unread_tail(&mut self, source: String, prefix: usize) -> bool {
        self.rebind_source(Source::Bytes(Cow::Owned(source)), prefix)
    }

    /// Retain live work or a completed job's prefix if its input is unchanged.
    #[doc(hidden)]
    pub fn rebind_unread_unit_tail(&mut self, source: Vec<u16>, prefix: usize) -> bool {
        self.rebind_source(Source::Units(Cow::Owned(source)), prefix)
    }

    fn rebind_source(&mut self, source: Source<'static>, prefix: usize) -> bool {
        let Some(parse) = &mut self.live else {
            self.live = self
                .prefix
                .as_ref()
                .and_then(|seed| seed.resume(source, prefix));
            return self.live.is_some();
        };
        let Some(observed) = parse.tokens.reads.as_ref().map(Cell::get) else {
            return false;
        };
        let old_input = parse.tokens.input_source();
        if observed.eof
            || observed.end > prefix
            || prefix >= source.len()
            || prefix >= old_input.len()
            || !parse.cursor.at_boundary
            || parse.cursor.byte > prefix
            || parse.pending.iter().any(|branch| branch.stack.pos > prefix)
            || !old_input.shares_prefix(&source, prefix)
        {
            return false;
        }
        let spent = parse
            .mode
            .work_budget(parse.parser, old_input.len())
            .remaining()
            - parse.work.remaining();
        let budget = parse.mode.work_budget(parse.parser, source.len());
        if budget.spend(parse.cursor.byte, spent).is_err() {
            return false;
        }
        parse.tokens.rebind_input(source);
        parse.work = budget;
        // The tape records only actions on the verified input prefix.
        // A closure proof can depend on an unopened gap in the old input.
        parse.json_capture = None;
        true
    }

    fn new(parser: &'static Parser, source: String, mode: GlrMode) -> Self {
        // Stage a fork without repeating any observable effects.
        assert!(parser.context_tracker.is_none());
        Self::with_mode(parser, source, mode)
    }

    #[doc(hidden)]
    pub fn closed() -> Self {
        Self {
            live: None,
            prefix: None,
            keep_prefix: false,
            start_json_tape: false,
        }
    }

    #[doc(hidden)]
    pub fn completed_prefix(&self) -> Option<usize> {
        if self.live.is_some() {
            return None;
        }
        self.prefix.as_deref().map(CompletedPrefix::cutoff)
    }

    #[doc(hidden)]
    pub fn new_contextual(
        parser: &'static Parser,
        source: String,
        strict: bool,
        track_reads: bool,
    ) -> Self {
        // A deterministic reduction hook can run on a staged fork without
        // changing the live context or producing other observable effects.
        assert!(
            parser
                .context_tracker
                .as_ref()
                .is_some_and(|tracker| tracker.deterministic)
        );
        assert!(parser.tokenizers.iter().all(|tokenizer| {
            !matches!(tokenizer, crate::Tokenizer::External(hook) if !hook.deterministic)
        }));
        let mode = if strict {
            GlrMode::EditorStrict
        } else {
            GlrMode::Recovering
        };
        let session = Self::with_mode(parser, source, mode);
        if track_reads {
            session.track_reads()
        } else {
            session
        }
    }

    fn with_mode(parser: &'static Parser, source: String, mode: GlrMode) -> Self {
        assert!(
            parser
                .specializers
                .iter()
                .all(|hook| hook.is_context_free())
        );
        Self::with_source(parser, Source::Bytes(Cow::Owned(source)), mode)
    }

    fn with_source(parser: &'static Parser, source: Source<'static>, mode: GlrMode) -> Self {
        let parse = Glr::with_source(parser, source, mode);
        parse.tokens.prepare_input();
        Self {
            live: Some(parse),
            ..Self::closed()
        }
    }

    pub fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        self.live.as_ref()?.tokens.cutoff_after(start, units)
    }

    pub fn position(&self) -> Option<usize> {
        Some(self.live.as_ref()?.cursor.byte)
    }

    pub fn advance(&mut self, stop_at: usize, rounds: usize) -> Result<Advance, ParseError> {
        self.advance_with_staged_json(stop_at, rounds, None)
    }

    /// Stage through a mapped ordinary Object when it starts at the cutoff.
    /// The caller must provide the open interior gap from the accepted edit.
    /// A wide Object can follow one verified 1023-unit Object in that gap.
    /// Unsupported paths use the ordinary job. Even on success, the
    /// transitions are private to staging; they do not seed a checkpoint.
    #[doc(hidden)]
    pub fn advance_with_staged_json(
        &mut self,
        stop_at: usize,
        rounds: usize,
        fragment: Option<&TreeFragment<'_>>,
    ) -> Result<Advance, ParseError> {
        let Some(parse) = &mut self.live else {
            return Ok(Advance::pending(0));
        };
        if rounds != 0 {
            let first = std::mem::take(&mut self.start_json_tape);
            if first {
                parse.enable_cold_json();
            }
            if stop_at >= parse.tokens.input_source().len() {
                parse.json_capture = None;
            } else if first && self.keep_prefix {
                parse.enable_staged_json_capture();
            }
        }
        for used in 0..=rounds {
            // Equality includes the token at the cutoff, unless it is real EOF.
            // The pinned cutoff can stop at the first UTF-16 deletion step
            // of an astral scalar. Its output range already spans that scalar.
            if parse.cursor.byte > stop_at
                && (parse.cursor.at_boundary || parse.mode != GlrMode::WastRecovering)
            {
                let (tree, output_work) = parse.stage()?;
                if self.keep_prefix && self.prefix.is_none() {
                    self.prefix = CompletedPrefix::capture(parse, stop_at).map(Box::new);
                }
                return Ok(Advance {
                    rounds: used,
                    output_work,
                    output: Some((tree, false)),
                });
            }
            if used == rounds {
                break;
            }
            if parse.cursor.byte == stop_at
                && let Some(fragment) = fragment
                && let Some((tree, output_work)) = parse.try_staged_json(stop_at, fragment)
            {
                return Ok(Advance {
                    rounds: used + 1,
                    output_work,
                    output: Some((tree, false)),
                });
            }
            match parse.round() {
                Ok(None) => {}
                Ok(Some(roots)) => {
                    let mut parse = self.live.take().expect("live frontier");
                    parse.json_capture = None;
                    let (tree, output_work) =
                        parse.finish(roots).inspect_err(|_| self.prefix = None)?;
                    return Ok(Advance {
                        rounds: used + 1,
                        output_work,
                        output: Some((tree, true)),
                    });
                }
                Err(error) => {
                    self.live = None;
                    self.prefix = None;
                    return Err(error);
                }
            }
        }
        Ok(Advance::pending(rounds))
    }

    #[doc(hidden)]
    pub fn frontier(&self) -> Option<(usize, bool, usize)> {
        self.live.as_ref().map(|parse| {
            (
                parse.cursor.byte,
                parse.cursor.at_boundary,
                parse.work.remaining(),
            )
        })
    }
}

impl Advance {
    fn pending(rounds: usize) -> Self {
        Self {
            rounds,
            output_work: 0,
            output: None,
        }
    }
}

#[cfg(test)]
mod staged_json_proof_tests;
#[cfg(test)]
mod staged_json_tests;

impl Glr<'_, '_> {
    fn stage(&mut self) -> Result<(SyntaxTree, usize), ParseError> {
        let strict = self.mode == GlrMode::EditorStrict;
        // After all stacks pass the cutoff, the pinned strict parser discards
        // stopped stacks while any stack is still ahead. No tokens are read.
        let end = if strict {
            self.pending
                .iter()
                .map(|branch| branch.position(branch.stack.pos))
                .max()
                .expect("live frontier")
        } else {
            self.cursor
        };
        let at = end.byte;
        let work = self.work.clone();
        let before = work.remaining();
        work.spend(at, self.pending.len())?;
        let mut tape = if self.pending.len() == 1
            && !self
                .large_reductions
                .as_ref()
                .is_some_and(super::LargeReductions::needs_unwind)
        {
            // WAST keeps its tape live for EOF only. Unlike JSON, its
            // forced cutoff closure has no packed publication path.
            self.cold_tape
                .as_ref()
                .and_then(super::cold_tape::Tape::staged)
        } else {
            None
        };
        let record_cutoff_repeats = strict
            && tape.is_some()
            && self
                .cold_tape
                .as_ref()
                .and_then(super::cold_tape::Tape::audit_cutoff)
                .is_some();
        let source = self.tokens.input_source();
        let mut projections = [None, None];
        if tape.is_some()
            && !self.split
            && self.recovery_distance == 0
            && let Some(capture) = &self.json_capture
        {
            let [primary, narrow] = capture.staged_claims();
            projections[0] = primary.and_then(|claim| Projection::new(claim, source));
            if capture.tape_objects[1].is_some()
                && self
                    .cold_tape
                    .as_ref()
                    .and_then(super::cold_tape::Tape::audit_cutoff)
                    .is_some()
            {
                projections[1] = narrow.and_then(|claim| Projection::new(claim, source));
            }
        }
        let mut tokens = TokenCache::with_source(source.borrow(), self.parser, !strict);
        let claims = &mut projections;
        let mut tree = self
            .tree
            .with_staged_output(self.parser, at, &work, claims, |tree| {
                if record_cutoff_repeats {
                    // Retain anonymous repeats only in the bounded stock
                    // JSON close. A repeat separates cutoff errors that
                    // must not coalesce, then flattens out of the stage.
                    tree.record_cutoff_repeats();
                }
                let mut recovery = Recovery {
                    parser: self.parser,
                    work: &work,
                    tree,
                    tokens: &mut tokens,
                    // Closing a staged copy must not affect the live parse.
                    large_reductions: None,
                };
                let at_end = |branch: &super::Branch| branch.position(branch.stack.pos) == end;
                let mut branches = self.pending.iter().filter(|branch| at_end(branch));
                let branch = if self.mode != GlrMode::WastRecovering {
                    let mut close = |branch: &mut super::Branch| {
                        if strict {
                            recovery.force_close_at_cutoff(branch, &mut tape)
                        } else {
                            recovery.close_at_cutoff(branch, &mut tape)
                        }
                    };
                    let mut best = branches.next().expect("branch at stage end").fork(&work)?;
                    let mut accepting = close(&mut best)?;
                    // When every stack stops here, prefer the best accepting stack
                    // after forced reductions. Otherwise the pin finishes the first
                    // stopped recovery stack without comparing scores.
                    if strict || self.pending.iter().all(at_end) {
                        for branch in branches {
                            let mut candidate = branch.fork(&work)?;
                            if close(&mut candidate)?
                                && (!accepting || candidate.score > best.score)
                            {
                                best = candidate;
                                accepting = true;
                            }
                        }
                    }
                    if strict && !accepting {
                        return Err(best.stack.unexpected_token(None));
                    }
                    best
                } else {
                    // Preserve WAST's highest-score selection, first on a tie.
                    let mut best = branches
                        .rev()
                        .max_by_key(|branch| branch.score)
                        .expect("branch at cursor")
                        .fork(&work)?;
                    recovery.close_at_cutoff(&mut best, &mut None)?;
                    best
                };
                let projected = match &mut tape {
                    Some(tape) => tape.build(self.parser, at, &work)?,
                    None => None,
                };
                Ok((branch.stack.roots, projected))
            })?;
        let [primary, narrow] = projections;
        let primary = primary.and_then(|p| p.retain(&mut tree, self.parser, &work));
        if (primary.is_some() || narrow.is_some())
            && let Some(capture) = &self.json_capture
            && let Some(tape) = self
                .cold_tape
                .as_ref()
                .and_then(super::cold_tape::Tape::audit_cutoff)
        {
            staged_json::audit(
                &mut tree,
                at,
                primary,
                |tree, budget| narrow?.retain(tree, self.parser, budget),
                capture.tape_objects,
                &work,
                |budget| {
                    budget.spend(at, 8).ok()?; // Stage isolation and fresh token cache.
                    let branch = self.pending[0].fork(budget).ok()?;
                    self.tree.with_cutoff_trial(|arena| {
                        staged_json::close(self.parser, arena, source, strict, branch, tape, budget)
                    })
                },
            );
        }
        Ok((tree, before - work.remaining()))
    }
}
