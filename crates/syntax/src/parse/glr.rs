use std::{borrow::Cow, cmp::Reverse, collections::VecDeque, ops::Range};

use super::{
    super::{
        Tokenizer,
        external::{RangedUnits, Source},
        tokenize::{ActionLimit, Candidate, LOOKAHEAD_MARGIN, Token, TokenCache},
    },
    Action, ActionKind, ParseError, Parser, ReductionGotos, Roots, Stack, State, SyntaxTree,
    TreeBuilder, Work, reduction_base,
};

#[cfg(test)]
use crate::SyntaxNode;

#[cfg(test)]
#[path = "../../tests/fixtures/cold_json.rs"]
mod cold_json_fixture;
mod cold_tape;
pub(super) use cold_tape::OrdinaryTape;
mod completed_prefix;
mod go;
mod json_capture;
pub(super) mod json_reuse;
mod recovery;
pub mod session;
pub mod sql;
#[cfg(test)]
mod tests;
mod wast;

use recovery::{LargeReductions, Recovery, Stopped};

const MAX_BRANCHES: usize = 32;
pub(super) const MAX_STACK_DEPTH: usize = 2800;
// Lezer counts pushed frames, not the start frame. Only an advancing shift
// can enter the extra frame. Default reductions and the cut run before the
// next token scan or fork.
const CUT_DEPTH: usize = MAX_STACK_DEPTH + 1;
// Lezer 1.4.13 retains at most 12 stacks after it advances a position.
const EDITOR_FRONTIER: usize = 12;
// Lezer's buffer-pressure rule uses 500 words, with four words per record.
const LONG_BRANCH_RECORDS: usize = 125;
// The pinned C++ corpus peaks at 36 live branches before pruning. Allow
// one more frontier of transient branches, but still bound every split.
// Go also needs more than 32 live branches within one position round.
const EDITOR_MAX_BRANCHES: usize = 4 * EDITOR_FRONTIER;
// Covers the pinned nested C++ templates and Go calls with type arguments.
// This is still one metered budget for all branches, including discarded ones.
const EDITOR_WORK_PER_BYTE: usize = 768;
const GLR_WORK_PER_BYTE: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GlrMode {
    PackedDeterministic,
    Strict,
    EditorStrict,
    Pruned,
    Recovering,
    WastRecovering,
    JsonRecovering,
}

impl GlrMode {
    fn uses_go_profile(self, parser: &Parser) -> bool {
        parser.go_glr_profile
            && matches!(self, Self::Strict | Self::EditorStrict | Self::Recovering)
    }

    fn uses_cpp_rounds(self, parser: &Parser) -> bool {
        parser.cpp_recovery_profile
            && matches!(self, Self::Pruned | Self::EditorStrict | Self::Recovering)
    }

    fn uses_editor_limits(self, parser: &Parser) -> bool {
        self == Self::Pruned || self.uses_go_profile(parser)
    }

    fn work_budget(self, parser: &Parser, len: usize) -> Work {
        let per_byte = if self == Self::PackedDeterministic {
            super::LR_WORK_PER_BYTE
        } else if self.uses_editor_limits(parser) {
            EDITOR_WORK_PER_BYTE
        } else {
            GLR_WORK_PER_BYTE
        };
        parser.work_budget_for_len(len, per_byte)
    }

    fn stock_json(strict: bool) -> Self {
        if strict {
            Self::EditorStrict
        } else {
            Self::JsonRecovering
        }
    }
}

impl Parser {
    /// Parse the complete input, splitting the stack on distinct LR actions.
    ///
    /// This uses the same tables, hooks, strict gotos, and byte ranges as
    /// [`Self::parse`]. A branch with no action is discarded unless it accepts
    /// at end of input. Equivalent stacks at the same offset are merged.
    /// With a tracker, the contexts and frame starts must also match.
    /// The highest dynamic precedence score wins. When equal scores merge,
    /// prefer more records in the local branch, then the later branch. At end
    /// of input, the first accepting branch with the highest score wins.
    /// This returns one tree, not a forest, and does not use Lezer's packed
    /// buffer sizes to break ties.
    ///
    /// There is no recovery. If no branch accepts, report the furthest token
    /// failure (the first on a tie). Invalid transitions and hook errors abort
    /// the parse. Exceeding the shared work limit, a branch's progress limit,
    /// or 32 active branches returns [`ParseError::LimitExceeded`].
    pub fn parse_glr(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.run_glr(source, GlrMode::Strict)
    }

    /// Build cold byte output on the deterministic LR path. The first
    /// conflicting action still reports ambiguity and uses no GLR frontier.
    /// The deterministic work and progress limits do not change.
    #[doc(hidden)]
    pub fn parse_packed_deterministic(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.run_glr(source, GlrMode::PackedDeterministic)
    }

    // The pinned strict LR parser applies the stack cut before scanning the
    // next token. A stalled parse does not try error recovery.
    #[doc(hidden)]
    pub fn parse_editor_strict(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.run_glr(source, GlrMode::EditorStrict)
    }

    /// Use the pinned editor's score-based frontier limit without recovery.
    /// Keep the native stack equality and tree selection rules.
    #[doc(hidden)]
    pub fn parse_glr_pruned(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.run_glr(source, GlrMode::Pruned)
    }

    pub(super) fn run_glr(&self, source: &str, mode: GlrMode) -> Result<SyntaxTree, ParseError> {
        let mut parse = Glr::new(self, Cow::Borrowed(source), mode);
        parse.enable_json_capture();
        parse.enable_byte_job_tape();
        parse.drive()
    }

    /// Parse exact UTF-16 input with the built-in DFA and context-free text
    /// specializers. This uses editor-strict GLR or ordinary bounded GLR
    /// recovery. Ordinary strict parses use the pinned packed layout when
    /// it preserves exact positions. Node ranges and error offsets count units.
    /// There is no reuse.
    ///
    /// Panics if the grammar uses a local or external tokenizer, a context
    /// tracker, or a byte-only specialization callback.
    #[doc(hidden)]
    pub fn parse_dfa_utf16(&self, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
        let mode = self.dfa_unit_mode(strict);
        let mut parse = Glr::with_source(self, Source::Units(Cow::Borrowed(source)), mode);
        parse.enable_cold_strict_units();
        parse.drive()
    }

    /// Parse selected UTF-16 ranges with the same DFA profile as the direct
    /// unit parse. Tree positions retain gaps from the first selected range.
    /// Errors use absolute source offsets. See [`Self::parse_lr_utf16_ranges`]
    /// for range requirements and [`Self::parse_dfa_utf16`] for grammar requirements.
    #[doc(hidden)]
    pub fn parse_dfa_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_unit_ranges(source, ranges, self.dfa_unit_mode(strict), false, |parse| {
            parse.enable_cold_strict_units();
        })
    }

    /// Parse exact UTF-16 units with the grammar's tokenizers and context
    /// tracker. Hooks must use unit coordinates and preserve the input units.
    /// Specializers must be context-free and match exact units, not use a
    /// byte-only callback. Ranges and error offsets count units.
    /// There is no reuse.
    #[doc(hidden)]
    pub fn parse_lr_utf16(&self, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
        let mode = self.lr_unit_mode(strict);
        let mut parse = Glr::with_source(self, Source::Units(Cow::Borrowed(source)), mode);
        parse.enable_cold_strict_lr();
        parse.drive()
    }

    /// Retain the physical layout when the ordinary cold builder supplies a
    /// tree. Optional layout work never consumes the recovering parser budget.
    #[doc(hidden)]
    pub fn parse_lr_utf16_retaining_cold_layout(
        &self,
        source: &[u16],
        strict: bool,
    ) -> Result<SyntaxTree, ParseError> {
        let mode = self.lr_unit_mode(strict);
        let mut parse = Glr::with_source(self, Source::Units(Cow::Borrowed(source)), mode);
        parse.enable_retained_layout();
        parse.drive_with_layout(true)
    }

    /// Parse ordered, nonoverlapping parts of exact UTF-16 input. A selection
    /// of multiple parts cannot include empty ranges. Tokenizers, context
    /// trackers, and context-free specializers must support exact units as
    /// in [`Self::parse_lr_utf16`]. Tokenizers and specializers see only the
    /// selected units. Tree positions count from the first range and retain
    /// gaps. Parse errors use absolute source offsets. This uses the direct
    /// UTF-16 parser's limits and does not reuse trees.
    #[doc(hidden)]
    pub fn parse_lr_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_unit_ranges(source, ranges, self.lr_unit_mode(strict), false, |parse| {
            parse.enable_cold_strict_lr();
        })
    }

    /// Retain the available physical layout of a ranged LR parse for mounted lookup.
    #[doc(hidden)]
    pub fn parse_lr_utf16_ranges_retaining_cold_layout(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_unit_ranges(source, ranges, self.lr_unit_mode(strict), true, |parse| {
            parse.enable_retained_layout();
        })
    }

    fn parse_unit_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        mode: GlrMode,
        retain: bool,
        configure: impl FnOnce(&mut Glr<'_, '_>),
    ) -> Result<SyntaxTree, ParseError> {
        let input = Self::lr_ranged_source(Cow::Borrowed(source), ranges)?;
        let origin = ranges.first().map_or(0, |range| range.start);
        let mut parse = Glr::with_source(self, input, mode);
        configure(&mut parse);
        parse
            .drive_with_layout(retain)
            .map_err(|error| match error {
                ParseError::InvalidTokenEnd { offset, end } => ParseError::InvalidTokenEnd {
                    offset: offset + origin,
                    end: end.saturating_add(origin),
                },
                _ => error.map_offset(|position| position + origin),
            })
    }

    fn lr_ranged_source<'a>(
        source: Cow<'a, [u16]>,
        ranges: &[Range<usize>],
    ) -> Result<Source<'a>, ParseError> {
        let input = RangedUnits::new(source, ranges)?;
        // Lezer can observe excluded units next to an empty interior range.
        // Do not pass such ranges to the ranged-hook API.
        if ranges.len() > 1
            && let Some(range) = ranges.iter().find(|range| range.is_empty())
        {
            return Err(ParseError::InvalidInputRange {
                offset: range.start,
                end: range.end,
            });
        }
        Ok(Source::Ranged(input))
    }

    fn lr_unit_mode(&self, strict: bool) -> GlrMode {
        assert!(
            self.specializers.iter().all(|s| s.is_context_free()),
            "UTF-16 LR parsing requires context-free specialization"
        );
        if strict {
            GlrMode::EditorStrict
        } else {
            GlrMode::Recovering
        }
    }

    fn dfa_unit_mode(&self, strict: bool) -> GlrMode {
        assert!(
            self.context_tracker.is_none()
                && self.specializers.iter().all(|s| s.is_context_free())
                && self
                    .tokenizers
                    .iter()
                    .all(|t| matches!(t, crate::Tokenizer::Internal(_))),
            "UTF-16 DFA parsing requires built-in tokenizers and context-free specialization"
        );
        if strict {
            GlrMode::EditorStrict
        } else {
            GlrMode::Recovering
        }
    }

    /// Parse exact UTF-16 units with the stock WAST tables and cut policy.
    /// An ordinary parse in either mode can use the pinned packed tree layout. Use
    /// the native tree if the stack cut or a fork interrupts the ordinary
    /// parse, or if packing cannot preserve exact positions. Recovery can
    /// reuse a failed block-comment suffix. Work limits do not change.
    /// Use the built-in DFA and immutable specialization.
    #[doc(hidden)]
    pub fn parse_wast_units(&self, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
        let mode = self.wast_unit_mode(strict);
        let mut parse = Glr::with_source(self, Source::Units(Cow::Borrowed(source)), mode);
        parse.enable_cold_strict_units();
        parse.drive()
    }

    /// Use the stock WAST recovery profile on selected UTF-16 ranges.
    /// Positions follow [`Self::parse_lr_utf16_ranges`]. Work limits and the
    /// stack cut are unchanged. The tokenizer does not read excluded units.
    /// Both modes can use the packed output described in [`Self::parse_wast_units`].
    #[doc(hidden)]
    pub fn parse_wast_unit_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_unit_ranges(
            source,
            ranges,
            self.wast_unit_mode(strict),
            false,
            |parse| {
                parse.enable_cold_strict_units();
            },
        )
    }

    fn wast_unit_mode(&self, strict: bool) -> GlrMode {
        match self.dfa_unit_mode(strict) {
            GlrMode::Recovering => GlrMode::WastRecovering,
            mode => mode,
        }
    }

    /// Use the JSON recovery profile with ranges in exact UTF-16 units.
    /// The caller must use the stock JSON tables, without specializers.
    /// On an unmodified [`Self::stock_json`] parser, an ordinary cold parse
    /// builds named output from the pinned packed layout if its words preserve
    /// exact UTF-16 positions and do not expose lookahead as syntax. Otherwise
    /// it keeps the native tree. Recovery uses native output and can retain
    /// bounded closure evidence. Neither path reuses earlier output.
    #[doc(hidden)]
    pub fn parse_json_units(&self, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
        self.parse_json_source(Source::Units(Cow::Borrowed(source)), strict, true)
    }

    /// Parse disjoint unit ranges with the stock JSON DFA. Output starts at
    /// the first range. Parse errors retain absolute source offsets.
    #[doc(hidden)]
    pub fn parse_json_unit_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<SyntaxTree, ParseError> {
        let source = self.json_ranged_source(Cow::Borrowed(source), ranges)?;
        let origin = ranges.first().map_or(0, |range| range.start);
        self.parse_json_source(source, strict, true)
            .map_err(|error| error.map_offset(|position| position + origin))
    }

    fn json_ranged_source<'a>(
        &self,
        source: Cow<'a, [u16]>,
        ranges: &[Range<usize>],
    ) -> Result<Source<'a>, ParseError> {
        assert!(self.context_tracker.is_none() && self.specializers.is_empty());
        assert!(
            self.tokenizers
                .iter()
                .all(|token| matches!(token, crate::Tokenizer::Internal(_)))
        );
        RangedUnits::new(source, ranges).map(Source::Ranged)
    }

    pub(super) fn parse_json_source(
        &self,
        source: Source<'_>,
        strict: bool,
        cold: bool,
    ) -> Result<SyntaxTree, ParseError> {
        assert!(
            self.specializers.is_empty(),
            "specializers require byte input"
        );
        let mut parse = Glr::with_source(self, source, GlrMode::stock_json(strict));
        parse.enable_json_capture();
        if cold {
            parse.enable_cold_json();
        }
        parse.drive()
    }
}

// Mutable LR state survives a round. A JSON job can retain it across
// an edit only when the observed input prefix is unchanged.
struct Glr<'parser, 'input> {
    parser: &'parser Parser,
    mode: GlrMode,
    recover: bool,
    max_branches: usize,
    work: Work,
    tokens: TokenCache<'input>,
    tree: TreeBuilder,
    actions: Vec<Candidate>,
    pending: VecDeque<Branch>,
    advanced: Vec<Branch>,
    split: bool,
    cursor: Position,
    failure: Option<(usize, ParseError)>,
    recovery_distance: usize,
    large_reductions: Option<LargeReductions>,
    json_capture: Option<Box<json_capture::Capture>>,
    json_reuse: Option<json_reuse::Reuse<'input>>,
    cold_tape: Option<cold_tape::Tape<'static>>,
    wast_cursor: Option<crate::tree::cold::wast::Cursor>,
}

impl<'parser, 'input> Glr<'parser, 'input> {
    fn new(parser: &'parser Parser, source: Cow<'input, str>, mode: GlrMode) -> Self {
        Self::with_source(parser, Source::Bytes(source), mode)
    }

    fn with_source(parser: &'parser Parser, source: Source<'input>, mode: GlrMode) -> Self {
        let recover = matches!(
            mode,
            GlrMode::Recovering | GlrMode::WastRecovering | GlrMode::JsonRecovering
        );
        let max_branches = if mode.uses_editor_limits(parser) {
            EDITOR_MAX_BRANCHES
        } else {
            MAX_BRANCHES
        };
        let work = mode.work_budget(parser, source.len());
        let pruned_dfa = parser.prune_recovery_frontier
            && matches!(mode, GlrMode::EditorStrict | GlrMode::Recovering)
            && parser.context_tracker.is_none()
            && parser
                .tokenizers
                .iter()
                .all(|t| matches!(t, Tokenizer::Internal(_)));
        // Even a strict scan can invalidate the flat buffer count. It still
        // must not add recovery records to the tree.
        let mut tokens = TokenCache::with_source(source, parser, recover || pruned_dfa);
        if mode == GlrMode::WastRecovering {
            tokens.memoize_wast_misses(parser);
        }
        let go_profile = mode.uses_go_profile(parser);
        if go_profile
            || mode == GlrMode::PackedDeterministic
            || (parser.prune_recovery_frontier
                && matches!(mode, GlrMode::EditorStrict | GlrMode::Recovering))
        {
            // Go and Java branches alternate among action lists. Keep exact
            // singleton matches across those scans without caching candidates.
            tokens.memoize_indexed_single_actions();
        }
        // Reuse exact gotos within this parse, including Go's recovering job.
        if go_profile
            || matches!(
                mode,
                GlrMode::PackedDeterministic
                    | GlrMode::Strict
                    | GlrMode::EditorStrict
                    | GlrMode::WastRecovering
            )
            || (mode == GlrMode::Recovering
                && (parser.prune_recovery_frontier || parser.forward_unit_fragments))
        {
            tokens.reduction_gotos = Some(ReductionGotos::new(
                go_profile || pruned_dfa || parser.forward_unit_fragments,
            ));
        }
        Self {
            parser,
            mode,
            recover,
            max_branches,
            work,
            tokens,
            tree: match mode {
                // WAST has one anonymous repeat term, just before EOF.
                GlrMode::WastRecovering => TreeBuilder::for_wast_recovery(parser.eof - 1),
                GlrMode::JsonRecovering | GlrMode::Recovering => {
                    TreeBuilder::for_glr(true, parser.names.len())
                }
                _ => TreeBuilder::for_glr(recover, 0),
            },
            actions: Vec::new(),
            pending: VecDeque::from([Branch {
                stack: {
                    let mut stack = Stack::new(parser);
                    if go_profile && parser.stock_go_context()
                        || mode == GlrMode::Recovering
                            && (parser.xml_recovery_profile && parser.context_tracker.is_some()
                                || parser.prune_recovery_frontier && parser.transitions.is_some())
                    {
                        stack.frames.share_blocks();
                    }
                    stack
                },
                idle: parser.progress_budget(1),
                score: 0,
                records: 0,
                skipped_records: 0,
                records_match_buffer: pruned_dfa,
                lookahead: 0,
                delete_tail: false,
                json_opening: None,
            }]),
            advanced: Vec::new(),
            split: false,
            cursor: Position {
                byte: 0,
                at_boundary: true,
            },
            failure: None,
            recovery_distance: 0,
            // The pinned parser can unwind a deeply nested tree even after
            // recovery has shrunk the LR stack below the stack-depth cut.
            large_reductions: (mode == GlrMode::JsonRecovering
                || mode.uses_cpp_rounds(parser)
                || pruned_dfa
                || mode == GlrMode::Recovering && parser.stock_go_context())
            .then(LargeReductions::default),
            json_capture: None,
            json_reuse: None,
            cold_tape: None,
            wast_cursor: None,
        }
    }

    fn drive(self) -> Result<SyntaxTree, ParseError> {
        self.drive_with_layout(false)
    }

    fn drive_with_layout(mut self, retain: bool) -> Result<SyntaxTree, ParseError> {
        loop {
            if let Some(roots) = self.round()? {
                return self.finish_with_layout(roots, retain).map(|(tree, _)| tree);
            }
        }
    }

    // Consume one position round, including reductions, forks, recovery and
    // pruning. A round can scan a whole token or process the virtual second
    // UTF-16 deletion step at the same byte offset.
    fn round(&mut self) -> Result<Option<Roots>, ParseError> {
        self.round_with_sql(None)
    }

    fn round_with_sql(
        &mut self,
        mut sql: Option<&mut crate::tree::sql::Grafts>,
    ) -> Result<Option<Roots>, ParseError> {
        let (parser, mode, recover) = (self.parser, self.mode, self.recover);
        // Recovery::keep assumes the advanced frontier fits its 32-branch
        // cap. At the first stall it is empty; later repair rounds must
        // also fit that cap before they try new insertions or reductions.
        // Nested template reductions fork repeatedly at the same token. The
        // pinned score cap applies after those forks advance, not during the
        // reductions. Bound temporary stack copies by frame cost instead.
        let fork_budget = mode
            .uses_cpp_rounds(parser)
            .then(|| parser.progress_budget(1));
        let max_branches = if fork_budget.is_some() {
            usize::MAX
        } else if self.recovery_distance == 0 {
            self.max_branches
        } else {
            MAX_BRANCHES
        };
        let cut_depth = recover || mode == GlrMode::EditorStrict;
        let go_profile = mode.uses_go_profile(parser);
        // Go's non-editor GLR also has a hard stack bound, but cannot force
        // a reduction or insert an error marker to get below it.
        let check_depth = cut_depth || go_profile;
        let Self {
            work,
            tokens,
            tree,
            actions,
            pending,
            advanced,
            split,
            cursor,
            failure,
            recovery_distance,
            large_reductions,
            json_capture,
            json_reuse,
            cold_tape,
            ..
        } = self;
        let work = &*work;
        let mut recovery = Recovery {
            parser,
            work,
            tree,
            tokens,
            large_reductions: large_reductions.as_mut(),
        };
        let sole = pending.len() == 1;
        if sole
            && recovery.unwind_large_reductions(pending.front_mut().expect("one live branch"))?
        {
            *split = true;
            if json_capture
                .take()
                .is_some_and(|capture| !capture.is_staged())
            {
                recovery.tokens.reads = None;
            }
            *json_reuse = None;
            *cold_tape = None;
        }
        let position = cursor.byte;
        let mut stopped = Vec::new();
        let mut accepted: Option<(i64, Roots, bool, usize)> = None;
        'branches: while let Some(mut branch) = pending.pop_front() {
            if branch.position(branch.stack.pos) != *cursor {
                advanced.push(branch);
                continue;
            }
            if branch.delete_tail {
                stopped.push(Stopped {
                    branch,
                    token: None,
                });
                continue;
            }
            // Process all reductions (and zero-width shifts) at the earliest
            // position before moving on. Other branches may be further ahead.
            while branch.stack.pos == position {
                let work_before = json_capture.as_mut().map_or(0, |capture| {
                    capture.begin_step(position, recovery.tokens.reads.as_ref());
                    work.remaining() + capture.cold_tape_work
                });
                work.spend(position, 1)?;
                branch.idle.spend(position, 1)?;
                let state = parser
                    .tables
                    .state(branch.stack.state())
                    .expect("validated state");
                // A tracked WAST repair can shift a donor on a surviving
                // branch. JSON also uses branch roots after dropping the tape.
                // Only the winning branch publishes its reuse records.
                let tracked_winner = recovery.tree.physical_lookahead.is_some()
                    && (mode == GlrMode::WastRecovering
                        || mode == GlrMode::JsonRecovering && cold_tape.is_none());
                if let Some(cursor) = self.wast_cursor.as_mut()
                    && (tracked_winner
                        || parser.stock_go_context()
                        || parser.forward_unit_fragments
                        || (sole
                            && pending.is_empty()
                            && advanced.is_empty()
                            && stopped.is_empty()
                            && accepted.is_none()))
                    && (!*split
                        || parser.tracks_fragment_history()
                        || parser.stock_go_context()
                        || mode == GlrMode::WastRecovering)
                    && (*recovery_distance == 0
                        || parser.forward_unit_fragments
                        || parser.stock_go_context()
                        || mode == GlrMode::WastRecovering)
                    && branch.stack.frames.len() < MAX_STACK_DEPTH
                    && branch.stack.trial_frames.is_none()
                    && (cold_tape.is_some()
                        || recovery.tree.physical_lookahead.is_some() && recover)
                    && wast::step(cursor, &mut recovery, &mut branch, cold_tape.as_mut())?
                {
                    break;
                }
                // advanceStack also tries SQL fragments on surviving repair branches.
                if let Some(grafts) = sql.as_deref_mut()
                    && branch.stack.frames.len() < MAX_STACK_DEPTH
                    && branch.stack.trial_frames.is_none()
                    && sql::use_node(
                        parser,
                        grafts,
                        &mut recovery,
                        &mut branch,
                        work,
                        recover,
                        cold_tape,
                    )?
                {
                    break;
                }
                if let Some(action) = state.default_reduce {
                    if check_depth {
                        branch.stack.check_depth(action)?;
                    }
                    recovery.apply_cold_ordinary(
                        cold_tape.as_mut(),
                        json_capture.as_deref_mut(),
                        &mut branch,
                        state,
                        (
                            action,
                            Token {
                                term: parser.eof,
                                end: position,
                            },
                        ),
                        work_before,
                    )?;
                    continue;
                }
                if sole
                    && *recovery_distance == 0
                    && pending.is_empty()
                    && advanced.is_empty()
                    && stopped.is_empty()
                    && accepted.is_none()
                    && let (Some(reuse), Some(capture)) =
                        (json_reuse.as_ref(), json_capture.as_deref_mut())
                    && recovery.reuse_json(&mut branch, reuse, capture)
                {
                    break;
                }
                let state = if cut_depth && branch.stack.frames.len() > MAX_STACK_DEPTH {
                    *split = true;
                    *cold_tape = None;
                    if json_capture
                        .take()
                        .is_some_and(|capture| !capture.is_staged())
                    {
                        recovery.tokens.reads = None;
                    }
                    recovery.cut_stack(&mut branch)?
                } else {
                    state
                };
                let available = max_branches - pending.len() - advanced.len() - stopped.len();
                let scan = recovery.tokens.actions(
                    &branch.stack.view(parser, work),
                    state,
                    if mode == GlrMode::PackedDeterministic {
                        ActionLimit::Deterministic
                    } else {
                        ActionLimit::Split(available)
                    },
                    actions,
                )?;
                if scan.lookahead != 0
                    && let Some(tape) = cold_tape.as_mut()
                {
                    let before = work.remaining();
                    tape.record(work, |tape, work| {
                        tape.observe_head(
                            &mut branch.stack.tape_head,
                            scan.lookahead,
                            position,
                            work,
                        )
                    })?;
                    if let Some(capture) = json_capture {
                        capture.cold_tape_work += before - work.remaining();
                    }
                }
                if recover {
                    branch.observe_lookahead(scan.lookahead, work, recovery.tree)?;
                } else if scan.lookahead > 0 {
                    branch.records_match_buffer = false;
                }
                let Some((last, alternatives)) = actions.split_last() else {
                    if recovery.tokens.at_eof(position) && state.is_accepting() {
                        if let Some(tape) = cold_tape.as_mut() {
                            tape.record(work, |tape, work| {
                                tape.close_context_on_head(&mut branch, work)
                            })?;
                        }
                        if accepted.is_none_or(|(score, _, _, _)| branch.score > score) {
                            branch.stack.close_fragment_markers(parser, recovery.tree);
                            accepted = Some((
                                branch.score,
                                branch.stack.roots,
                                branch.lookahead == 0,
                                branch.stack.tape_head,
                            ));
                        }
                    } else if recover {
                        stopped.push(Stopped {
                            branch,
                            token: scan.main,
                        });
                        continue 'branches;
                    } else if failure.is_none_or(|(offset, _)| position > offset) {
                        *failure = Some((
                            position,
                            branch
                                .stack
                                .unexpected_token(scan.main.map(|token| token.term)),
                        ));
                    }
                    break;
                };
                // For supported grammars, freeze the ordinary tape on the
                // first fork and record each contender's subsequent actions.
                if !alternatives.is_empty() {
                    // After a split, sibling stacks revisit the same packed
                    // action lists and reduction transitions.
                    if !*split {
                        recovery.tokens.memoize_indexed_single_actions();
                        recovery
                            .tokens
                            .reduction_gotos
                            .get_or_insert_with(|| ReductionGotos::new(false));
                    }
                    if !parser.packed_unit_output
                        || !cold_tape.as_mut().is_some_and(|tape| {
                            (parser.tracks_fragment_history()
                                || parser.stock_go_context()
                                || tape.wast_old.is_none())
                                && tape.start_history()
                        })
                    {
                        *cold_tape = None;
                    }
                    if json_capture
                        .as_ref()
                        .is_some_and(|capture| capture.is_staged())
                    {
                        *json_capture = None;
                    }
                }
                // As in Lezer, run the last action on the original stack.
                for &candidate in alternatives {
                    *split = true;
                    if cut_depth {
                        branch.stack.check_action_depth(parser, candidate, work)?;
                    } else if check_depth {
                        branch.stack.check_depth(candidate.0)?;
                    }
                    let mut fork = branch.round_fork(work, fork_budget.as_ref())?;
                    if let Some(tape) = cold_tape.as_mut() {
                        tape.split_head(&mut fork, work)?;
                    }
                    recovery.apply_cold_ordinary(
                        cold_tape.as_mut(),
                        json_capture.as_deref_mut(),
                        &mut fork,
                        state,
                        candidate,
                        work_before,
                    )?;
                    if fork.stack.pos > position {
                        advanced.push(fork);
                    } else {
                        pending.push_back(fork);
                    }
                }
                if cut_depth {
                    branch.stack.check_action_depth(parser, *last, work)?;
                } else if check_depth {
                    branch.stack.check_depth(last.0)?;
                }
                recovery.apply_cold_ordinary(
                    cold_tape.as_mut(),
                    json_capture.as_deref_mut(),
                    &mut branch,
                    state,
                    *last,
                    work_before,
                )?;
            }
            if branch.stack.pos > position {
                advanced.push(branch);
            }
        }
        if let Some((_, _, _, head)) = accepted
            && let Some(tape) = cold_tape.as_mut()
            && !tape.finish_head(head, position, work)?
        {
            *cold_tape = None;
        }
        let mut finished = accepted.map(|(_, roots, no_lookahead, _)| {
            if let Some(capture) = json_capture {
                capture.pack_eligible = no_lookahead;
            }
            roots
        });
        if recover && finished.is_none() && !stopped.is_empty() {
            // A stalled loser cannot invalidate an ordinary winning history.
            if advanced.is_empty()
                || *recovery_distance != 0
                || cold_tape.as_ref().is_none_or(|tape| !tape.has_history())
            {
                *cold_tape = None;
            }
            if json_capture
                .as_ref()
                .is_some_and(|capture| capture.is_staged())
            {
                *json_capture = None;
            }
            if advanced.is_empty() && *recovery_distance == 0 {
                *recovery_distance = recovery::DISTANCE;
            }
            if *recovery_distance > 0 {
                *split = true;
                finished = recovery.run(
                    position,
                    stopped,
                    advanced,
                    fork_budget.as_ref(),
                    matches!(mode, GlrMode::JsonRecovering | GlrMode::WastRecovering),
                )?;
                if finished.is_some() {
                    // EOF repair can return partial output with a full root span.
                    *json_capture = None;
                }
            }
        }
        if finished.is_some() {
            return Ok(finished);
        }
        if advanced.is_empty() {
            return Err(failure.expect("at least one stopped branch").1);
        }
        if *recovery_distance == 0 {
            let prune_recovery_frontier = parser.prune_recovery_frontier
                && matches!(mode, GlrMode::EditorStrict | GlrMode::Recovering);
            let comparison = if go_profile {
                FrameComparison::TopFirst
            } else if prune_recovery_frontier {
                // Java's type and expression stacks differ near the base.
                FrameComparison::BaseFirst
            } else {
                FrameComparison::Precharged
            };
            if go_profile && parser.stock_go_context() {
                go::prune_frontier(advanced, position, work)?;
            } else {
                prune_branches(advanced, position, work, comparison)?;
            }
            // Strict and recovering editor parses use the same normal cap
            // for grammars that opt in. Only recovery can repair a stall.
            let prune = mode.uses_editor_limits(parser) || prune_recovery_frontier;
            if prune && advanced.len() > EDITOR_FRONTIER {
                work.spend(position, advanced.len())?;
                // Lezer sorts by score only. Stable sort keeps earlier branches on ties.
                advanced.sort_by_key(|branch| Reverse(branch.score));
                advanced.truncate(EDITOR_FRONTIER);
            }
        } else {
            work.spend(position, advanced.len())?;
            *recovery_distance = recovery::prune(advanced, *recovery_distance, *cursor);
        }
        if go_profile && let Some(tape) = cold_tape.as_mut() {
            tape.compact_go_frontier(advanced, position, work)?;
        }
        // Once only one stack survives, commit its path and resume ordinary
        // recording. A long unambiguous tail does not grow a speculative log.
        if let [branch] = advanced.as_mut_slice()
            && let Some(tape) = cold_tape.as_mut()
            && tape.has_history()
            && !tape.finish_head(std::mem::take(&mut branch.stack.tape_head), position, work)?
        {
            *cold_tape = None;
        }
        *cursor = advanced
            .iter()
            .map(|b| b.position(b.stack.pos))
            .min()
            .expect("live branch");
        pending.extend(advanced.drain(..));
        Ok(None)
    }

    fn finish(self, roots: Roots) -> Result<(SyntaxTree, usize), ParseError> {
        self.finish_with_layout(roots, false)
    }

    fn finish_with_layout(
        mut self,
        roots: Roots,
        retain: bool,
    ) -> Result<(SyntaxTree, usize), ParseError> {
        let end = self.cursor.byte;
        let before = self.work.remaining();
        if let Some(mut tape) = self.cold_tape.take() {
            debug_assert_eq!(end, self.tokens.input_source().len());
            if let Some(tree) =
                tape.build_for_input(self.parser, end, &self.tokens, &self.work, retain)?
            {
                return Ok((tree, before - self.work.remaining()));
            }
        } else if let Some(tree) = self.packed_recovery_winner(roots, end, retain) {
            // The action tape was discarded, not exhausted. Do not try the
            // same physical build again when its budget or projection failed.
            return Ok((tree, before - self.work.remaining()));
        }
        if self.recover {
            self.work.spend(end, roots.len)?;
        }
        let tree = if self.split || self.recover {
            let source = self.tokens.input_source();
            let packing = self.json_capture.as_ref().and_then(|capture| {
                if !capture.pack_eligible || end != source.len() || capture.closures.is_empty() {
                    return None;
                }
                // Compaction must not fail because of this optional projection.
                // Use a capped local allowance; charge shared work only if the
                // projection can be kept after mandatory output and read proof.
                let limit = self
                    .work
                    .remaining()
                    .min(crate::tree::json_recovery::PACK_WORK);
                let budget = Work::new(limit);
                let pack = self.tree.pack_json(
                    roots,
                    source,
                    &capture.closures,
                    capture.reused,
                    &budget,
                )?;
                Some((pack, limit - budget.remaining()))
            });
            let reused = self
                .json_capture
                .as_ref()
                .and_then(|capture| capture.reused);
            let closures = self
                .json_capture
                .as_mut()
                .map_or(&mut [][..], |capture| capture.closures.as_mut_slice());
            let mut tree = self
                .tree
                .finish_glr(self.parser, roots, end, &self.work, closures)?;
            if end == source.len() && !closures.is_empty() {
                let layout_claim = packing.as_ref().map(|((claim, _), _)| *claim).or(reused);
                tree.retain_json_recovery(self.parser, source, closures, layout_claim, &self.work);
                if let (Some(index), Some(reuse)) = (reused, &self.json_reuse) {
                    tree.share_winning_json_recovery(
                        &closures[index],
                        reuse.old,
                        &reuse.selection,
                        &self.work,
                    );
                }
                if let Some((pack, cost)) = packing {
                    tree.attach_json_pack(closures, source, pack, cost, &self.work);
                }
            }
            tree
        } else {
            self.tree.finish(self.parser, roots, end, None)
        };
        Ok((tree, before - self.work.remaining()))
    }
}

impl Stack {
    pub(super) fn check_depth(&self, action: Action) -> Result<(), ParseError> {
        if self.frames.len() >= MAX_STACK_DEPTH
            && matches!(
                action.kind(),
                ActionKind::Shift(_) | ActionKind::Goto(_) | ActionKind::Reduce { depth: 0, .. }
            )
        {
            return Err(ParseError::LimitExceeded { offset: self.pos });
        }
        Ok(())
    }

    pub(super) fn check_action_depth(
        &self,
        parser: &Parser,
        (action, token): Candidate,
        work: &Work,
    ) -> Result<(), ParseError> {
        if self.frames.len() == MAX_STACK_DEPTH
            && let ActionKind::Shift(target) = action.kind()
        {
            let state = parser.tables.state(target).expect("validated shift target");
            // Default reductions take priority over the forced slot. At positive
            // depth the goto source is already in the stack, before the new frame.
            if let Some(reduce) = state.default_reduce.or(state.forced_reduce)
                && let ActionKind::Reduce {
                    term, depth, stay, ..
                } = reduce.kind()
                && depth > 0
                // XML's missing close is a zero-width shift. Permit the one
                // transient frame only if its mandatory default reduction
                // immediately removes it. No token scan sees the extra depth.
                && (token.end > self.pos
                    || (parser.xml_recovery_profile && state.default_reduce.is_some() && !stay && depth >= 2))
                && let Some((_, from)) = reduction_base(CUT_DEPTH, depth, stay)
                && (stay
                    || parser
                        .strict_goto(self.frames[from].state, term, self.pos, work)?
                        .is_some())
            {
                return Ok(());
            }
        }
        self.check_depth(action)
    }
}

/// A pending surrogate deletion sorts before its scalar's end boundary.
/// Both positions carry the same valid byte offset.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    byte: usize,
    at_boundary: bool,
}

#[derive(Clone)]
struct Branch {
    stack: Stack,
    idle: Work,
    score: i64,
    records: usize,
    // With ordinary records, ends are nondecreasing: shifts append, and
    // reductions sink before the records that end later. This suffix is
    // local to the branch and contains only ends strictly past reduce_pos.
    skipped_records: usize,
    // Error merging and lookahead records need more than the suffix count.
    // When the count is not exact, use LR equality only.
    records_match_buffer: bool,
    lookahead: usize,
    delete_tail: bool,
    json_opening: Option<u8>,
}

impl Branch {
    fn position(&self, byte: usize) -> Position {
        Position {
            byte,
            at_boundary: !self.delete_tail,
        }
    }

    fn observe_lookahead(
        &mut self,
        end: usize,
        work: &Work,
        tree: &mut TreeBuilder,
    ) -> Result<(), ParseError> {
        // Like setLookAhead, emit a record only when this branch reaches
        // farther. It separates errors without affecting LR state or score.
        if end > self.lookahead {
            let pos = self.stack.pos;
            work.spend(pos, 1)?;
            tree.observe_lookahead(
                &mut self.stack.roots,
                pos,
                self.lookahead,
                end,
                &mut self.stack.marker_tail,
                work,
            )?;
            self.lookahead = end;
            self.records_match_buffer = false;
        }
        Ok(())
    }

    fn stage_copy(&self, work: &Work) -> Result<Self, ParseError> {
        let mut staged = self.fork(work)?;
        // A private close acts on the selected stack, not a Lezer split.
        staged.stack.marker_tail = self.stack.marker_tail;
        Ok(staged)
    }

    fn round_fork(&self, work: &Work, local: Option<&Work>) -> Result<Self, ParseError> {
        if let Some(budget) = local {
            budget.spend(self.stack.pos, 1 + self.stack.frames.fork_cost())?;
        }
        self.fork(work)
    }

    fn fork(&self, work: &Work) -> Result<Self, ParseError> {
        work.spend(self.stack.pos, self.stack.frames.fork_cost())?;
        let skipped_records = if self.records_match_buffer {
            self.skipped_records
        } else {
            0
        };
        let mut stack = self.stack.clone();
        stack.marker_tail.split(stack.reduce_pos);
        Ok(Self {
            stack,
            idle: self.idle.clone(),
            score: self.score,
            // Lezer copies the local suffix, not the parent's records.
            records: skipped_records,
            skipped_records,
            records_match_buffer: self.records_match_buffer,
            lookahead: self.lookahead,
            delete_tail: self.delete_tail,
            json_opening: self.json_opening,
        })
    }

    fn apply(
        &mut self,
        parser: &Parser,
        state: State,
        candidate: Candidate,
        work: &Work,
        tree: &mut TreeBuilder,
        tokens: &mut TokenCache<'_>,
    ) -> Result<(), ParseError> {
        let start = self.stack.pos;
        let (action, token) = candidate;
        let recorded = match action.kind() {
            ActionKind::Reduce {
                term,
                depth,
                repeat,
                ..
            } => {
                // Lezer may emit a lookahead record before a reduction
                // across a long skipped gap. Byte widths can overestimate units.
                if start.saturating_sub(self.stack.reduce_pos) > LOOKAHEAD_MARGIN {
                    self.records_match_buffer = false;
                    if (parser.forward_unit_fragments
                        || parser.is_wast_physical()
                        || parser.stock_go_context())
                        && tree.physical_lookahead.is_some()
                    {
                        // This recorder runs only on exact units. A long skipped
                        // token can move pos without moving reducePos. The pin
                        // emits the old lookahead before storing the reduction.
                        let new_marker = start > self.lookahead;
                        self.observe_lookahead(start, work, tree)?;
                        if new_marker && depth == 0 && usize::from(term) < parser.names.len() {
                            // The named leaf will be the next arena record. Lezer
                            // stores size 8, including the preceding lookahead.
                            let leaf = tree.node_count();
                            work.push(start, &mut tree.empty_after_lookahead, leaf)?;
                        }
                    } else {
                        tree.incomplete_records = true;
                    }
                }
                if depth == 0 && repeat {
                    self.records_match_buffer = false;
                    tree.incomplete_records = true;
                }
                let score = parser
                    .dynamic_precedence
                    .get(usize::from(term))
                    .copied()
                    .flatten()
                    .unwrap_or(0);
                self.score = self.score.saturating_add(i64::from(score));
                repeat || usize::from(term) < parser.names.len()
            }
            ActionKind::Shift(_) | ActionKind::Skip => {
                let named = usize::from(token.term) < parser.names.len();
                // The pin can record anonymous node terms as tokens too.
                if !named && token.term < parser.eof {
                    self.records_match_buffer = false;
                    tree.incomplete_records = true;
                }
                named
            }
            ActionKind::Goto(_) => false,
        };
        self.records += usize::from(recorded);
        self.stack
            .apply(parser, state, candidate, work, tree, tokens)?;
        if self.records_match_buffer {
            // An advancing reduce_pos catches up to pos and clears the suffix.
            // If the gap stays open, only a record ending at pos extends it.
            if self.stack.pos == self.stack.reduce_pos {
                self.skipped_records = 0;
            } else if recorded && (!action.is_reduce() || state.is_skipped()) {
                self.skipped_records += 1;
            }
        }
        if self.stack.pos > start {
            self.idle = parser.progress_budget(self.stack.frames.len());
        }
        Ok(())
    }

    fn same_recovery_state(&self, other: &Self, work: &Work) -> Result<bool, ParseError> {
        let (a, b) = (&self.stack, &other.stack);
        work.spend(a.pos, 1)?;
        if a.pos != b.pos
            || self.delete_tail != other.delete_tail
            || a.frames.len() != b.frames.len()
            || a.state() != b.state()
        {
            return Ok(false);
        }
        a.frames.same_states(&b.frames, work, a.pos)
    }

    fn equivalent(
        &self,
        other: &Self,
        position: usize,
        work: &Work,
        compare_starts: bool,
        comparison: FrameComparison,
    ) -> Result<bool, ParseError> {
        work.spend(position, 1)?;
        let (a, b) = (&self.stack, &other.stack);
        if a.pos != b.pos
            || self.delete_tail != other.delete_tail
            || a.reduce_pos != b.reduce_pos
            || a.frames.len() != b.frames.len()
            || a.state() != b.state()
        {
            return Ok(false);
        }
        // Reduce hooks can read input at a frame's start. Old tree nodes do
        // not affect future actions. Keep the winner's ranges and roots intact.
        let same_frame = |a: &super::Frame, b: &super::Frame| {
            a.state == b.state && (!compare_starts || a.start == b.start)
        };
        let mut frames = a.frames.iter().zip(b.frames.iter());
        let equal = match comparison {
            // Go branches often share base frames but differ near the top.
            FrameComparison::TopFirst => {
                a.frames.last().unwrap().prefix_hash == b.frames.last().unwrap().prefix_hash
                    && compare_frames(frames.rev(), work, position, same_frame)?
            }
            FrameComparison::BaseFirst if !compare_starts && a.frames.shares_blocks() => {
                a.frames.same_states(&b.frames, work, position)?
            }
            FrameComparison::BaseFirst => {
                a.frames.last().unwrap().prefix_hash == b.frames.last().unwrap().prefix_hash
                    && compare_frames(frames, work, position, same_frame)?
            }
            FrameComparison::Precharged => {
                work.spend(position, a.frames.len())?;
                frames.all(|(a, b)| same_frame(a, b))
            }
        };
        Ok(equal && a.context == b.context)
    }
}

#[derive(Clone, Copy)]
enum FrameComparison {
    Precharged,
    BaseFirst,
    TopFirst,
}

fn compare_frames<'a>(
    frames: impl Iterator<Item = (&'a super::Frame, &'a super::Frame)>,
    work: &Work,
    position: usize,
    same_frame: impl Fn(&super::Frame, &super::Frame) -> bool,
) -> Result<bool, ParseError> {
    for (a, b) in frames {
        work.spend(position, 1)?;
        if !same_frame(a, b) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn prune_branches(
    branches: &mut Vec<Branch>,
    position: usize,
    work: &Work,
    comparison: FrameComparison,
) -> Result<(), ParseError> {
    let mut i = 0;
    'next: while i + 1 < branches.len() {
        let mut j = i + 1;
        while j < branches.len() {
            let (a, b) = (&branches[i], &branches[j]);
            // Two long-lived Java alternatives do not need equal LR states
            // to compete. Lezer drops the lower score (then shorter buffer).
            let both_long = a.records_match_buffer
                && b.records_match_buffer
                && a.records > LONG_BRANCH_RECORDS
                && b.records > LONG_BRANCH_RECORDS;
            if both_long
                || a.equivalent(b, position, work, a.stack.context.is_some(), comparison)?
            {
                let loser = if (a.score, a.records) > (b.score, b.records) {
                    j
                } else {
                    i
                };
                work.spend(position, branches.len() - loser)?;
                branches.remove(loser);
                if loser == i {
                    continue 'next;
                }
            } else {
                j += 1;
            }
        }
        i += 1;
    }
    Ok(())
}
