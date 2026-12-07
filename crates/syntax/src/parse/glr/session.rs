use std::{cell::Cell, ops::Range, sync::Mutex};

use crate::{Tokenizer, TreeFragment, tokenize::ReadExtent, tree::json_recovery::Projection};

mod staged_json;

use super::{Cow, Glr, GlrMode, ParseError, Parser, Recovery, Source, SyntaxTree, TokenCache};

use super::completed_prefix::CompletedPrefix;
use super::go::bodies::Bodies;
pub use crate::tree::cold::wast::PhysicalFragments;
pub use crate::tree::go::GoBodyFragments;

pub struct RecoveringSession {
    live: Option<Glr<'static, 'static>>,
    prefix: Option<Box<CompletedPrefix>>,
    keep_prefix: bool,
    retain_template_layout: bool,
    start_json_tape: bool,
    go_bodies: Option<Box<Bodies>>,
}

/// An immutable parser frontier. The mutex protects the token cache's internal
/// cells while an independent parser copies its state.
#[doc(hidden)]
pub struct UnitPrefix(Mutex<CompletedPrefix>);

/// Ordered unchanged ranges from a single staged tree to the accepted input.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct JsonFragmentSet<'a> {
    pub tree: &'a SyntaxTree,
    pub gaps: &'a [(Range<usize>, Range<usize>)],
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

    /// Start a raw unit job with the stock WAST tables. An ordinary branch
    /// can publish packed output at a cutoff without consuming its live tape.
    #[doc(hidden)]
    pub fn new_wast_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        let mode = parser.wast_unit_mode(strict);
        let mut session =
            Self::with_source(parser, Source::Units(Cow::Owned(source)), mode).track_reads();
        session.live.as_mut().unwrap().enable_cold_strict_units();
        session
    }

    /// Retain supported physical Tree objects for subsequent edits to this attachment.
    #[doc(hidden)]
    pub fn track_fragment_objects(&mut self) {
        if let Some(parse) = &mut self.live
            && let Some(tape) = &mut parse.cold_tape
        {
            tape.wast_capture = parse.parser.supports_physical_fragments()
                && matches!(
                    parse.tokens.input_source(),
                    Source::Units(_) | Source::Ranged(_)
                );
            if tape.wast_capture {
                parse.track_physical_history();
            }
        }
    }

    #[doc(hidden)]
    pub fn use_object_fragments(
        &mut self,
        old: &SyntaxTree,
        gaps: impl Iterator<Item = (Range<usize>, Range<usize>)>,
    ) -> bool {
        self.live.as_mut().is_some_and(|p| {
            p.cursor.byte == 0 && p.select_physical(gaps.map(|(a, b)| (old, a, b)))
        })
    }

    /// Select inner fragments after mapping and clipping the outer mount.
    /// The supplied open flags describe the outer cut, not the child origin.
    #[doc(hidden)]
    pub fn use_mounted_fragments<'a>(
        &mut self,
        gaps: impl Iterator<Item = (TreeFragment<'a>, [bool; 2])>,
    ) -> bool {
        let Some(parse) = self.live.as_mut() else {
            return false;
        };
        if parse.cursor.byte != 0 || !parse.parser.supports_physical_fragments() {
            return false;
        }
        let Some(input) = crate::tree::cold::wast::UnitView::new(parse.tokens.input_source())
        else {
            return false;
        };
        let cursor = crate::tree::cold::wast::Cursor::mounted(parse.parser, &input, gaps);
        parse.install_physical(cursor)
    }

    /// Select independently verified placements in Lezer fragment order.
    #[doc(hidden)]
    pub fn use_physical_fragments(&mut self, fragments: &PhysicalFragments) -> bool {
        let Some(p) = self.live.as_mut() else {
            return false;
        };
        if p.cursor.byte != 0 || !p.parser.supports_physical_fragments() {
            return false;
        }
        let Some(input) = crate::tree::cold::wast::UnitView::new(p.tokens.input_source()) else {
            return false;
        };
        let cursor = crate::tree::cold::wast::Cursor::composed(p.parser, &input, fragments);
        p.install_physical(cursor)
    }

    pub fn new_json(parser: &'static Parser, source: String) -> Self {
        Self::with_read_tracking(parser, source, GlrMode::JsonRecovering)
    }

    /// Start an exact UTF-16 job with built-in tokenizers and immutable
    /// specialization. Use the same grammar checks as the direct unit parser.
    /// Strict output can use the cold tape at EOF. A parser configured for
    /// packed unit output can also use it at a private cutoff.
    #[doc(hidden)]
    pub fn new_dfa_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        let mode = parser.dfa_unit_mode(strict);
        let mut session =
            Self::with_source(parser, Source::Units(Cow::Owned(source)), mode).track_reads();
        session.live.as_mut().unwrap().enable_cold_strict_units();
        session
    }

    /// Use the stock Go hooks on owned UTF-16 without saving completed prefixes.
    /// An ordinary packed-output job can publish the packed tree at a cutoff
    /// and resume the original frontier to EOF.
    #[doc(hidden)]
    pub fn new_go_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        let mode = parser.go_unit_mode(strict);
        let mut session =
            Self::with_source(parser, Source::Units(Cow::Owned(source)), mode).track_reads();
        session.live.as_mut().unwrap().enable_cold_strict_units();
        session
    }

    /// Save or consume the physical fragment publications of an attached Go editor.
    #[doc(hidden)]
    pub fn track_go_bodies(
        &mut self,
        previous: Option<&GoBodyFragments>,
        gaps: impl Iterator<Item = (Range<usize>, Range<usize>)>,
    ) {
        let len = self
            .live
            .as_ref()
            .expect("fresh Go session")
            .tokens
            .input_source()
            .len();
        let mapped = previous.map_or_else(GoBodyFragments::default, |p| p.apply_changes(len, gaps));
        self.track_go_fragments(&mapped);
    }

    /// Install already mapped fragments, including any new staged publication.
    #[doc(hidden)]
    pub fn track_go_fragments(&mut self, previous: &GoBodyFragments) {
        let live = self.live.as_mut().expect("fresh Go session");
        assert!(
            live.parser.stock_go_context() && live.cursor.byte == 0 && live.tokens.reads.is_some()
        );
        self.go_bodies = Bodies::new(live, previous);
    }

    #[doc(hidden)]
    pub fn go_body_fragments(&self) -> GoBodyFragments {
        self.go_bodies
            .as_ref()
            .map_or_else(GoBodyFragments::default, |b| b.published())
    }

    /// Start an exact UTF-16 job for stock parsers with unit-aware hooks.
    /// Use the same mode as the direct LR unit parser. Panic if the hooks do
    /// not meet the read-tracking requirements or use byte specializers.
    #[doc(hidden)]
    pub fn new_lr_units(parser: &'static Parser, source: Vec<u16>, strict: bool) -> Self {
        Self::lr_session(parser, Source::Units(Cow::Owned(source)), strict)
    }

    /// Keep the physical anchor layout for stock template language-data routing.
    /// Call on a fresh HTML, Angular or Vue unit job, before its first round.
    #[doc(hidden)]
    pub fn retain_template_layout(&mut self) {
        let parse = self.live.as_mut().expect("fresh template job");
        assert_eq!(parse.cursor.byte, 0);
        parse.enable_retained_layout();
        self.retain_template_layout = true;
    }

    /// Run a partial LR parse over selected UTF-16 ranges. The origin for
    /// `advance`, `position`, runtime errors, and output nodes is the start of
    /// the first range. Gaps count in offsets but not in the token stream.
    /// Invalid range errors use absolute offsets. Physical fragment mappings
    /// for WAST and XML use range-relative coordinates.
    #[doc(hidden)]
    pub fn new_lr_unit_ranges(
        parser: &'static Parser,
        source: Vec<u16>,
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<Self, ParseError> {
        let input = Parser::lr_ranged_source(Cow::Owned(source), ranges)?;
        let mut session = Self::lr_session(parser, input, strict);
        session.live.as_mut().unwrap().tokens.reads = None;
        Ok(session)
    }

    fn lr_session(parser: &'static Parser, source: Source<'static>, strict: bool) -> Self {
        let mode = if parser.is_wast_physical() {
            parser.wast_unit_mode(strict)
        } else {
            parser.lr_unit_mode(strict)
        };
        let mut session = Self::with_source(parser, source, mode).track_reads();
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

    /// Start an independent byte parse from this completed job's verified prefix.
    /// The old job stays closed and can seed more than one edited snapshot.
    /// Return `None` if the job is live or any observed input changed.
    #[doc(hidden)]
    pub fn fork_completed_prefix(&self, source: String, unchanged_through: usize) -> Option<Self> {
        if self.live.is_some() {
            return None;
        }
        let live = self
            .prefix
            .as_ref()?
            .resume(Source::Bytes(Cow::Owned(source)), unchanged_through)?;
        Some(Self {
            live: Some(live),
            keep_prefix: self.keep_prefix,
            ..Self::closed()
        })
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
        // Every possible graft, including its checked lookahead, must stay
        // inside the unchanged source. Never reuse a cursor at a new EOF.
        if parse.wast_cursor.as_ref().is_some_and(|c| {
            c.verified_end >= prefix
                || source.len() <= parse.parser.buffer_length().saturating_mul(4)
        }) {
            return false;
        }
        let old_input = parse.tokens.input_source();
        if observed.eof
            || observed.end > prefix
            || prefix >= source.len()
            // An append does not invalidate a frontier strictly before the
            // old end. Keep a possible end observation at that edge cold.
            || prefix > old_input.len()
            || (prefix == old_input.len() && observed.end == prefix)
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
        if let Some(bodies) = &mut self.go_bodies {
            bodies.rebind(source.len());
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
            retain_template_layout: false,
            start_json_tape: false,
            go_bodies: None,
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
        let mut parse = Glr::with_source(parser, source, mode);
        parse.tokens.prepare_input();
        parse.enable_byte_job_tape();
        Self {
            live: Some(parse),
            ..Self::closed()
        }
    }

    pub fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        self.live.as_ref()?.tokens.cutoff_after(start, units)
    }

    /// Save the live frontier, not the tree of a speculative close.
    #[doc(hidden)]
    pub fn unit_prefix(&self) -> Option<UnitPrefix> {
        let parse = self.live.as_ref()?;
        if !matches!(parse.tokens.input_source(), Source::Units(_)) || parse.json_capture.is_some()
        {
            return None;
        }
        CompletedPrefix::capture(parse, parse.cursor.byte.checked_sub(1)?)
            .map(|prefix| UnitPrefix(Mutex::new(prefix)))
    }

    /// Resume a fresh parser of the same grammar and mode only if the edit
    /// preserves every observed unit. A retained snapshot can seed many edits.
    #[doc(hidden)]
    pub fn use_unit_prefix(&mut self, prefix: &UnitPrefix, unchanged: usize) -> bool {
        let Some(job) = self.live.as_mut() else {
            return false;
        };
        job.cursor.byte == 0
            && !self.start_json_tape
            && prefix.0.lock().unwrap().restore(job, unchanged)
    }

    pub fn position(&self) -> Option<usize> {
        Some(self.live.as_ref()?.cursor.byte)
    }

    /// Close a copy at the current frontier without reading a token. A mixed
    /// parser needs this when its absolute stop precedes a child's first range.
    #[doc(hidden)]
    pub fn stage_current(&mut self) -> Result<Advance, ParseError> {
        let Some(parse) = &mut self.live else {
            return Ok(Advance::pending(0));
        };
        let (tree, output_work) = parse.stage_with_layout(self.retain_template_layout)?;
        Ok(Advance {
            rounds: 0,
            output_work,
            output: Some((tree, false)),
        })
    }

    pub fn advance(&mut self, stop_at: usize, rounds: usize) -> Result<Advance, ParseError> {
        self.advance_with_json_fragments(stop_at, rounds, None)
    }

    /// Stage through a validated ordinary JSON container at the cutoff.
    /// The caller must provide the open interior gap from the accepted edit.
    /// Unsupported paths use the ordinary job. Even on success, the
    /// transitions are private to staging; they do not seed a checkpoint.
    #[doc(hidden)]
    pub fn advance_with_staged_json(
        &mut self,
        stop_at: usize,
        rounds: usize,
        fragment: Option<&TreeFragment<'_>>,
    ) -> Result<Advance, ParseError> {
        match fragment {
            Some(f) => self.advance_with_json_fragments(
                stop_at,
                rounds,
                Some(JsonFragmentSet {
                    tree: f.tree,
                    gaps: &[(f.old_range.clone(), f.new_range.clone())],
                }),
            ),
            None => self.advance(stop_at, rounds),
        }
    }

    #[doc(hidden)]
    pub fn advance_with_json_fragments(
        &mut self,
        stop_at: usize,
        rounds: usize,
        fragments: Option<JsonFragmentSet<'_>>,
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
        let opening = fragments.and_then(|f| {
            let index = f.gaps.partition_point(|(_, new)| new.end <= stop_at);
            f.tree.staged_opening(f.gaps.get(index)?, stop_at)
        });
        for used in 0..=rounds {
            // Equality includes the token at the cutoff, unless it is real EOF.
            // The pinned cutoff can stop at the first UTF-16 deletion step
            // of an astral scalar. Its output range already spans that scalar.
            if parse.cursor.byte > stop_at
                && (parse.cursor.at_boundary || parse.mode != GlrMode::WastRecovering)
            {
                let (tree, output_work) = parse.stage_with_layout(self.retain_template_layout)?;
                if let Some(bodies) = &mut self.go_bodies {
                    bodies.publish(&tree);
                }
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
            if Some(parse.cursor.byte) == opening
                && let Some(fragments) = fragments
                && let Some((tree, output_work)) =
                    parse.try_json_fragments(parse.cursor.byte, fragments)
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
                    let (tree, output_work) = if self.retain_template_layout {
                        parse.finish_with_layout(roots, true)
                    } else {
                        parse.finish(roots)
                    }
                    .inspect_err(|_| self.prefix = None)?;
                    if let Some(bodies) = &mut self.go_bodies {
                        bodies.publish(&tree);
                    }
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
    #[cfg(test)]
    pub(super) fn stage(&mut self) -> Result<(SyntaxTree, usize), ParseError> {
        self.stage_with_layout(false)
    }

    pub(super) fn stage_with_layout(
        &mut self,
        retain: bool,
    ) -> Result<(SyntaxTree, usize), ParseError> {
        self.stage_layout(retain, false)
    }

    pub(super) fn stage_sql(&mut self) -> Result<(SyntaxTree, usize), ParseError> {
        self.stage_layout(true, true)
    }

    fn stage_layout(&mut self, retain: bool, sql: bool) -> Result<(SyntaxTree, usize), ParseError> {
        let strict = self.mode == GlrMode::EditorStrict;
        // An ordinary LR round discards stopped stacks while another stack
        // is ahead. During recovery the first stopped stack can finish early.
        let discard_stopped =
            strict || (self.mode == GlrMode::Recovering && self.recovery_distance == 0);
        let end = if discard_stopped {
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
            self.cold_tape.as_ref().and_then(|tape| {
                if self.parser.packed_unit_output {
                    tape.staged_lr(self.parser.tracks_shift_context())
                } else if retain {
                    tape.staged_template()
                } else {
                    tape.staged()
                }
            })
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
        let audit_tape = self
            .json_capture
            .as_ref()
            .filter(|c| c.is_staged())
            .and_then(|_| self.cold_tape.as_ref()?.audit_cutoff());
        let mut projections = Vec::new();
        if tape.is_some()
            && audit_tape.is_some()
            && !self.split
            && self.recovery_distance == 0
            && let Some(capture) = self.json_capture.as_ref().filter(|c| c.is_staged())
        {
            projections.extend(
                capture
                    .closures
                    .iter()
                    .map(|claim| Projection::new(claim, source)),
            );
        }
        let mut tokens = TokenCache::with_source(source.borrow(), self.parser, !strict);
        if self.pending.len() > 1 || self.parser.packed_unit_output {
            // Staged branches often close by the same reduction sequence.
            // Cache only grammar transitions, never the live token reads.
            tokens.reduction_gotos = Some(super::ReductionGotos::new(self.parser.go_glr_profile));
        }
        let pack_json_winner = self.tracks_json_objects();
        let claims = &mut projections;
        let parser = self.parser;
        let mut tree = self
            .tree
            .with_staged_output(parser, at, &work, claims, |tree, live| {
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
                    let mut close =
                        |branch: &mut super::Branch,
                         tape: &mut Option<super::cold_tape::Tape<'_>>| {
                            if strict {
                                recovery.force_close_at_cutoff(branch, tape)
                            } else {
                                recovery.close_at_cutoff(branch, tape)
                            }
                        };
                    let mut selected = branches.next().expect("branch at stage end");
                    let history = self.cold_tape.as_ref().filter(|t| t.has_history());
                    if self.pending.len() == 1
                        && let Some(history) = history
                    {
                        tape = history.stage_head(
                            selected.stack.tape_head,
                            at,
                            &work,
                            parser.tracks_shift_context(),
                        )?;
                    }
                    let mut best = selected.stage_copy(&work)?;
                    let mut accepting = close(&mut best, &mut tape)?;
                    // When every stack stops here, prefer the best accepting stack
                    // after forced reductions. Otherwise the pin finishes the first
                    // stopped recovery stack without comparing scores.
                    if discard_stopped || self.pending.iter().all(at_end) {
                        for branch in branches {
                            let mut candidate = branch.stage_copy(&work)?;
                            if close(&mut candidate, &mut tape)?
                                && (!accepting || candidate.score > best.score)
                            {
                                selected = branch;
                                best = candidate;
                                accepting = true;
                            }
                        }
                    }
                    if strict && !accepting {
                        return Err(best.stack.unexpected_token(None));
                    }
                    // Only materialize the selected path. Do not copy or replay
                    // losing tapes. Closing this private copy cannot move the
                    // live frontier or invoke a nondeterministic callback.
                    if self.pending.len() > 1
                        && let Some(history) = history
                    {
                        tape = history.stage_head(
                            selected.stack.tape_head,
                            at,
                            &work,
                            parser.tracks_shift_context(),
                        )?;
                        if tape.is_some() {
                            close(&mut selected.stage_copy(&work)?, &mut tape)?;
                        }
                    }
                    best
                } else {
                    // Preserve WAST's highest-score selection, first on a tie.
                    let mut best = branches
                        .rev()
                        .max_by_key(|branch| branch.score)
                        .expect("branch at cursor")
                        .stage_copy(&work)?;
                    recovery.close_at_cutoff(&mut best, &mut tape)?;
                    best
                };
                let projected = match &mut tape {
                    Some(tape) => {
                        tape.build_for_input(self.parser, at, &self.tokens, &work, retain)?
                    }
                    None if pack_json_winner
                        || self.mode == GlrMode::WastRecovering
                            && recovery.tree.physical_lookahead.is_some()
                        || self.mode == GlrMode::Recovering
                            && (sql
                                || self.parser.lezer_recovery_stages
                                || recovery.tree.physical_lookahead.is_some()) =>
                    {
                        branch.stack.close_fragment_markers(parser, recovery.tree);
                        super::cold_tape::Tape::staged_winner_sources(self.wast_cursor.as_ref())
                            .pack_staged_winner(
                                parser,
                                recovery.tree,
                                branch.stack.roots,
                                at,
                                live,
                                &self.tokens,
                                &work,
                                sql,
                            )?
                    }
                    None => None,
                };
                Ok((branch.stack.roots, projected))
            })?;
        if projections.iter().any(Option::is_some)
            && let Some(capture) = &self.json_capture
            && let Some(tape) = audit_tape
        {
            staged_json::audit(
                &mut tree,
                self.parser,
                at,
                projections,
                &capture.tape_objects,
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
