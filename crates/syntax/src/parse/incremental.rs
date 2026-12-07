use std::{borrow::Cow, fmt, ops::Range, sync::Arc};

use super::{
    super::{
        Tokenizer,
        external::Source,
        tokenize::{ReadExtent, TokenCache},
        tree::{OutputPrefix, Roots},
    },
    ParseError, Parser, Stack, SyntaxTree, TreeBuilder, Work,
    glr::GlrMode,
};

mod structural;
mod suffix;

pub(super) use structural::Step;
use structural::{MIN_SUBTREE_LEN, Profile, Proof, StructuralReuse};
use suffix::{Decision, SuffixReuse};

pub(super) struct LrReuse<'history, 'fragment> {
    pub(super) history: &'history mut CheckpointHistory,
    pub(super) suffix: Option<SuffixReuse<'fragment>>,
    pub(super) structural: Option<StructuralReuse<'fragment>>,
    pub(super) packed: Option<&'history mut Option<SyntaxTree>>,
    pub(super) sql_layout: bool,
}

const CHECKPOINT_INTERVAL: usize = 64;
const MAX_CHECKPOINT_DEPTH: usize = 64;

/// A candidate unchanged range of an earlier incremental tree.
///
/// Byte parsers take UTF-8 byte ranges. Pass a prefix starting at zero in
/// both documents or a shifted suffix ending at EOF in both documents.
/// The incremental JSON and WAST byte parsers also accept shifted ranges
/// between edits. Their unit parsers take shifted UTF-16 ranges for
/// structural reuse only. For JSON these ranges must be interior. The
/// parser verifies the exact slices before reusing state.
#[derive(Clone, Debug)]
pub struct TreeFragment<'a> {
    pub tree: &'a SyntaxTree,
    pub old_range: Range<usize>,
    pub new_range: Range<usize>,
}

/// Reuse from a prefix checkpoint, not including shifted-suffix decisions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReuseStats {
    /// Byte offset at which LR parsing resumed; zero if it started fresh.
    pub resumed_at: usize,
    /// Number of immutable strict LR node records shared with the earlier
    /// tree's output or private prefix seed.
    pub nodes_reused: usize,
}

struct Checkpoint {
    stack: Stack,
    output: OutputPrefix,
    reads: ReadExtent,
    work_spent: usize,
}

pub(in super::super) struct CheckpointHistory {
    // The structural-only path saves its input only after strict LR accepts a proof.
    source: Option<Source<'static>>,
    checkpoints: Vec<Arc<Checkpoint>>,
    decisions: Vec<Decision>,
    reused_suffix_actions: usize,
    proofs: Vec<Proof>,
    reused_subtrees: usize,
    initial_work: usize,
    stats: ReuseStats,
}

impl fmt::Debug for CheckpointHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CheckpointHistory")
            .field("source_len", &self.source.as_ref().map(Source::len))
            .field("checkpoints", &self.checkpoints.len())
            .field("suffix_decisions", &self.decisions.len())
            .field("reused_suffix_actions", &self.reused_suffix_actions)
            .field("subtree_proofs", &self.proofs.len())
            .field("reused_subtrees", &self.reused_subtrees)
            .field("stats", &self.stats)
            .finish()
    }
}

impl Parser {
    /// Parse with zero or one candidate fragment.
    ///
    /// Call with `None` to collect parse state for the first parse. See
    /// [`Self::parse_incremental_fragments`] for reuse rules.
    pub fn parse_incremental(
        &self,
        source: &str,
        fragment: Option<TreeFragment<'_>>,
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_incremental_fragments(source, fragment.as_slice())
    }

    /// Parse with the same strict LR rules and limits as [`Self::parse`].
    ///
    /// Pass an empty slice to collect parse state for the first parse. After
    /// edits, pass candidate fragments in any order. One parse can combine:
    ///
    /// - The furthest valid prefix checkpoint, which restores the LR stack
    ///   and shares immutable output nodes. See [`SyntaxTree::reuse_stats`].
    /// - The longest valid shifted suffix with recorded decisions. The first
    ///   scan at a position can reuse a consuming token/action decision if the
    ///   LR state matches. The parser still runs LR transitions and builds
    ///   output nodes. The tree retains decisions only from the input it
    ///   traversed. See [`SyntaxTree::reused_suffix_actions`].
    ///
    /// The parser ignores invalid fragments, interior ranges, unshifted
    /// suffixes, and trees without incremental history or from another parser
    /// configuration. Separate parsers cannot share parse state, even if they
    /// use the same tables.
    /// Use [`ExternalTokenizer::new_deterministic`](super::super::ExternalTokenizer::new_deterministic)
    /// and [`Self::with_deterministic_context_tracker`] to opt in those hooks.
    /// Specialization callbacks disable reuse, but immutable text tables from
    /// [`Specializer::context_free`](super::super::Specializer::context_free)
    /// are eligible. Only built-in tokenizers with no context tracker are
    /// eligible for shifted suffix reuse. Prefix checkpoints are sparse and
    /// omit deep stacks. There is no reuse of GLR branches or recovered output.
    /// The tree owns a copy of the input when it retains parse state.
    pub fn parse_incremental_fragments(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_incremental_inner(source, fragments, None, None, None)
    }

    /// Try deterministic XML with checkpoints. Return a limit error before
    /// crossing the editor stack cut, so the caller can retry with recovery.
    #[doc(hidden)]
    pub fn parse_incremental_xml(
        &self,
        source: &str,
        fragment: Option<TreeFragment<'_>>,
    ) -> Result<SyntaxTree, ParseError> {
        self.incremental_or(
            source,
            fragment.as_slice(),
            None,
            true,
            false,
            None::<fn(_) -> _>,
        )
    }

    /// Try strict LR first. An ambiguity retries with GLR, without recovery.
    /// An unexpected token retries with the recovering grammar. The optional
    /// error is the strict diagnostic when recovery supplied the output. If
    /// recovery also fails, return that original diagnostic for local fallback.
    /// GLR output can carry validated strict prefix checkpoints for later edits;
    /// recovered nodes and fork decisions are never strict checkpoints.
    pub fn parse_incremental_with_glr(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<(SyntaxTree, Option<ParseError>), ParseError> {
        self.incremental_glr_layout(source, fragments, false)
    }

    pub(in crate::parse) fn incremental_glr_layout(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
        sql_layout: bool,
    ) -> Result<(SyntaxTree, Option<ParseError>), ParseError> {
        let mut recovered = None;
        let retry = |error| {
            let error = if matches!(error, ParseError::Ambiguous { .. }) {
                match if sql_layout {
                    self.sql_glr_layout(source, GlrMode::Strict)
                } else {
                    self.parse_glr(source)
                } {
                    Ok(tree) => return Ok(tree),
                    Err(error) => error,
                }
            } else {
                error
            };
            if !matches!(error, ParseError::UnexpectedToken { .. }) {
                return Err(error);
            }
            recovered = Some(error);
            (if sql_layout {
                self.sql_glr_layout(source, GlrMode::Recovering)
            } else {
                self.parse_recovering(source)
            })
            .map_err(|_| error)
        };
        let tree = self.incremental_or(source, fragments, None, false, sql_layout, Some(retry))?;
        Ok((tree, recovered))
    }

    /// Try strict incremental parsing, then run [`Self::parse_recovering`]
    /// from the start if strict parsing fails.
    ///
    /// Recovery uses its own limits and output. On success, the tree keeps
    /// only the completed strict prefix checkpoints as a private seed for
    /// later strict parses. The same fragment checks apply to this seed.
    /// The recovered tree reports no node or suffix reuse. Neither GLR
    /// branches nor recovered nodes can seed another parse.
    pub fn parse_incremental_recovering(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_incremental_inner(source, fragments, Some(GlrMode::Recovering), None, None)
    }

    /// Parse Lezer grammar with its editor stack cut. Strict LR can graft a
    /// verified body or parenthesized expression from a completed parse.
    /// Recovery restarts without any grafts.
    #[doc(hidden)]
    pub fn parse_incremental_lezer_recovering(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_incremental_inner(
            source,
            fragments,
            Some(GlrMode::Recovering),
            Some(Profile::Lezer),
            None,
        )
    }

    /// Share a proven WAST App of at least 4096 bytes when strict incremental
    /// LR can finish. Each disjoint fragment must match the old bytes and
    /// cover the App and its tokenizer reads. Smaller Apps must exceed 1024
    /// UTF-16 units and pass the fragment edge checks. The actual LR
    /// stack obeys the depth limit; the skipped App's old peak is not added
    /// to it. Recovery starts without grafts.
    #[doc(hidden)]
    pub fn parse_incremental_wast_recovering(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_incremental_inner(
            source,
            fragments,
            Some(GlrMode::WastRecovering),
            Some(Profile::Wast),
            None,
        )
    }

    /// Parse synchronous strict WAST with verified byte App proofs. This
    /// uses only structural reuse, not prefix checkpoints or suffix decisions.
    /// On LR failure, use the ordinary editor-strict parse without reuse or
    /// recovery, preserving its errors and limits.
    #[doc(hidden)]
    pub fn parse_incremental_wast_strict(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        if source.len() >= MIN_SUBTREE_LEN
            && let Some((tree, roots, end, history)) = self.try_parse_structural(
                Source::Bytes(Cow::Borrowed(source)),
                fragments,
                Profile::Wast,
                None,
            )
        {
            let history = history.retain_proofs(|| Source::Bytes(Cow::Owned(source.to_owned())));
            return Ok(tree.finish(self, roots, end, history));
        }
        self.parse_editor_strict(source)
    }

    /// Like strict-first incremental recovery, with structural reuse for the
    /// stock JSON grammar. Each verified disjoint shifted interior fragment
    /// can supply an Object or Array of at least 4096 bytes from a previous
    /// successful LR parse. A smaller subtree can also qualify if it spans
    /// more than 1024 UTF-16 units in a new input longer than 4096 units and
    /// has at least 25 unchanged units and an adjacent unchanged leaf
    /// strictly inside the fragment on both sides. The subtree and its
    /// tokenizer lookahead must be inside the byte-verified fragment. The
    /// current LR state and limits must permit skipping it.
    /// GLR recovery does not publish or seed structural reuse. On the
    /// unmodified stock parser, complete synchronous recovery can retain
    /// bounded read and closure evidence for a selected recovered Object.
    /// This entry point does not consume that evidence.
    #[doc(hidden)]
    pub fn parse_incremental_json_recovering(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_incremental_inner(
            source,
            fragments,
            Some(GlrMode::JsonRecovering),
            Some(Profile::Json),
            None,
        )
    }

    /// Synchronous JSON attachment update with an exact previous input and
    /// its byte change description. Only the independent GLR fallback can
    /// consume the recovered proof. Strict LR uses the same fragments as before.
    #[doc(hidden)]
    pub fn parse_json_attachment_revision(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
        (tree, before, changes): (&SyntaxTree, &str, &codemirror_state::ChangeDesc),
    ) -> Result<SyntaxTree, ParseError> {
        let revision = super::glr::json_reuse::Revision::new(
            tree,
            Source::Bytes(Cow::Borrowed(before)),
            source.len(),
            (changes.length(), changes.new_length()),
            changes.changed_range_groups(),
        );
        self.parse_incremental_inner(
            source,
            fragments,
            Some(GlrMode::JsonRecovering),
            Some(Profile::Json),
            revision,
        )
    }

    /// Parse exact UTF-16 units with structural reuse for the stock JSON
    /// grammar. Compare eligible disjoint shifted interior fragments. An Object or Array of at least 4096 units can be shared.
    /// A subtree from 1025 through 4095 units can also be shared if the new
    /// input is longer than 4096 units and the fragment has at least 25
    /// unchanged units and an adjacent unchanged leaf strictly inside the
    /// fragment on both sides. A strict LR proof, including tokenizer
    /// lookahead, must fit in the verified fragment. The current LR state and
    /// limits must permit skipping it. If strict LR cannot finish, use ordinary
    /// unit parsing without reuse.
    #[doc(hidden)]
    pub fn parse_incremental_json_units(
        &self,
        source: Vec<u16>,
        strict: bool,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_incremental_units(source.into(), fragments, Profile::Json, strict, None)
    }

    /// Synchronous JSON attachment update in exact UTF-16 coordinates.
    /// Strict mode and staged or ranged parses cannot consume recovered proofs.
    #[doc(hidden)]
    pub fn parse_json_unit_attachment_revision(
        &self,
        source: Vec<u16>,
        strict: bool,
        fragments: &[TreeFragment<'_>],
        (tree, before, changes): (&SyntaxTree, &[u16], &codemirror_state::utf16::ChangeDesc),
    ) -> Result<SyntaxTree, ParseError> {
        let revision = if strict || self.json_recovery_id.is_none() {
            None
        } else {
            super::glr::json_reuse::Revision::new(
                tree,
                Source::Units(Cow::Borrowed(before)),
                source.len(),
                (changes.length(), changes.new_length()),
                changes.changed_range_groups(),
            )
        };
        self.parse_incremental_units(source.into(), fragments, Profile::Json, strict, revision)
    }

    /// Parse exact UTF-16 units with the stock WAST tables. Try strict LR
    /// with verified disjoint App proofs and live opening shifts and gotos.
    /// If strict LR cannot finish, use the ordinary strict or recovering
    /// parser without reuse. Use this only for synchronous parsing.
    #[doc(hidden)]
    pub fn parse_incremental_wast_units(
        &self,
        source: Vec<u16>,
        strict: bool,
        fragments: &[TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        if let Some(parsed) = self.warm_wast_units(&source, strict, fragments) {
            return parsed;
        }
        self.parse_incremental_units(source.into(), fragments, Profile::Wast, strict, None)
    }

    fn parse_incremental_units(
        &self,
        source: Cow<'_, [u16]>,
        fragments: &[TreeFragment<'_>],
        profile: Profile,
        strict: bool,
        revision: Option<super::glr::json_reuse::Revision<'_>>,
    ) -> Result<SyntaxTree, ParseError> {
        let mut packed = None;
        let output = (matches!(profile, Profile::Wast | Profile::Lezer) && self.packed_unit_output)
            .then_some(&mut packed);
        if let Some((tree, roots, end, history)) = self.try_parse_structural(
            Source::Units(Cow::Borrowed(&source)),
            fragments,
            profile,
            output,
        ) {
            let history = history.retain_proofs(|| Source::Units(Cow::Owned(source.into_owned())));
            return Ok(match packed {
                Some(tree) => tree.with_structural_history(history),
                None => tree.finish(self, roots, end, history),
            });
        }
        match profile {
            Profile::Json => match revision {
                Some(revision) => {
                    self.run_json_revision(Source::Units(Cow::Borrowed(&source)), revision)
                }
                None => self.parse_json_source(
                    Source::Units(Cow::Borrowed(&source)),
                    strict,
                    fragments.is_empty(),
                ),
            },
            Profile::Wast => self.parse_wast_units(&source, strict),
            Profile::Lezer => self.parse_dfa_utf16(&source, strict),
        }
    }

    fn try_parse_structural(
        &self,
        input: Source<'_>,
        fragments: &[TreeFragment<'_>],
        profile: Profile,
        packed: Option<&mut Option<SyntaxTree>>,
    ) -> Option<(TreeBuilder, Roots, usize, CheckpointHistory)> {
        let structural = StructuralReuse::new(self, &input, fragments, profile)?;
        let work = self.work_budget_for_len(input.len(), 128);
        let mut history = CheckpointHistory::new(None, &work);
        let mut tree = TreeBuilder::default();
        let mut tokens = TokenCache::with_source(input, self, packed.is_some());
        if packed.is_none() && matches!(profile, Profile::Wast | Profile::Lezer) {
            tokens.use_precise_dfa_reads();
        }
        let reuse = Some(LrReuse {
            history: &mut history,
            suffix: None,
            structural: Some(structural),
            packed,
            sql_layout: false,
        });
        let (roots, end) = self
            .run_lr::<true>(tokens, Stack::new(self), &mut tree, work, reuse)
            .ok()?;
        Some((tree, roots, end, history))
    }

    fn parse_incremental_inner(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
        recovery: Option<GlrMode>,
        profile: Option<Profile>,
        revision: Option<super::glr::json_reuse::Revision<'_>>,
    ) -> Result<SyntaxTree, ParseError> {
        let wast = recovery == Some(GlrMode::WastRecovering);
        if wast && !self.supports_checkpoints() {
            return self.run_glr(source, GlrMode::WastRecovering);
        }
        let retry = recovery.map(|mode| {
            move |_| {
                if mode == GlrMode::JsonRecovering
                    && let Some(revision) = revision
                {
                    self.run_json_revision(Source::Bytes(Cow::Borrowed(source)), revision)
                } else {
                    self.run_glr(source, mode)
                }
            }
        });
        self.incremental_or(source, fragments, profile, profile.is_some(), false, retry)
    }

    fn supports_checkpoints(&self) -> bool {
        !(self
            .context_tracker
            .as_ref()
            .is_some_and(|t| !t.deterministic)
            || self.specializers.iter().any(|s| !s.is_context_free())
            || self
                .tokenizers
                .iter()
                .any(|t| matches!(t, Tokenizer::External(t) if !t.deterministic)))
    }

    fn incremental_or(
        &self,
        source: &str,
        fragments: &[TreeFragment<'_>],
        profile: Option<Profile>,
        check_editor_depth: bool,
        sql_layout: bool,
        retry: Option<impl FnOnce(ParseError) -> Result<SyntaxTree, ParseError>>,
    ) -> Result<SyntaxTree, ParseError> {
        if !self.supports_checkpoints() {
            return self.parse(source).or_else(|error| match retry {
                Some(retry) => retry(error),
                None => Err(error),
            });
        }
        let work = self.work_budget(source, 128);
        let mut history =
            CheckpointHistory::new(Some(Source::Bytes(Cow::Owned(source.to_owned()))), &work);
        let (stack, mut tree) = history
            .resume(self, source, fragments, &work)
            .unwrap_or_else(|| (Stack::new(self), TreeBuilder::default()));
        let cold_wast =
            profile == Some(Profile::Wast) && self.packed_unit_output && fragments.is_empty();
        let mut packed = None;
        let sql_layout = sql_layout && stack.pos == 0;
        let mut tokens = TokenCache::new(source, self, cold_wast || sql_layout);
        let structural = profile.and_then(|profile| {
            StructuralReuse::new(self, tokens.input_source(), fragments, profile)
        });
        if !cold_wast
            && matches!(profile, Some(Profile::Wast | Profile::Lezer))
            && structural.is_some()
        {
            tokens.use_precise_dfa_reads();
        }
        let reuse = Some(LrReuse {
            history: &mut history,
            suffix: SuffixReuse::new(self, source, fragments),
            structural,
            packed: (cold_wast || sql_layout).then_some(&mut packed),
            sql_layout,
        });
        let result = if check_editor_depth {
            self.run_lr::<true>(tokens, stack, &mut tree, work, reuse)
        } else {
            self.run_lr::<false>(tokens, stack, &mut tree, work, reuse)
        };
        match result {
            Ok((roots, end)) => Ok(match packed {
                // Checkpoints still reference the original LR arena. Subtree
                // proofs were mapped to the separate packed publication.
                Some(published) if sql_layout => {
                    // SQL freezes at physical group boundaries during capture.
                    published.with_prefix_seed(Some(tree.into_prefix_seed(history)))
                }
                Some(published) => {
                    published.with_packed_prefix_seed(tree.into_prefix_seed(history))
                }
                None => tree.finish(self, roots, end, Some(history)),
            }),
            Err(error) => {
                let Some(retry) = retry else {
                    return Err(error);
                };
                // The LR loop commits suffix decisions only on acceptance.
                // Independent recovery publishes none of this strict output.
                // Drop the unfrozen records before starting recovery.
                history.stats = ReuseStats::default();
                let seed =
                    (!history.checkpoints.is_empty()).then(|| tree.into_prefix_seed(history));
                retry(error).map(|tree| tree.with_prefix_seed(seed))
            }
        }
    }
}

impl SyntaxTree {
    /// Report prefix checkpoint reuse in the published tree. If strict
    /// parsing failed and recovery built this tree, both values are zero.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.checkpoint_history()
            .map_or_else(ReuseStats::default, |history| history.stats)
    }

    /// Number of token/action decisions reused from a shifted suffix.
    /// This does not count shared syntax nodes or skipped LR transitions.
    pub fn reused_suffix_actions(&self) -> usize {
        self.checkpoint_history()
            .map_or(0, |history| history.reused_suffix_actions)
    }

    /// Number of whole subtrees shared and skipped by the strict LR
    /// parser. This does not count checkpoint prefixes or suffix decisions.
    pub fn reused_subtrees(&self) -> usize {
        self.checkpoint_history()
            .map_or(0, |history| history.reused_subtrees)
    }
}

impl CheckpointHistory {
    fn new(source: Option<Source<'static>>, work: &Work) -> Self {
        Self {
            source,
            checkpoints: Vec::new(),
            decisions: Vec::new(),
            reused_suffix_actions: 0,
            proofs: Vec::new(),
            reused_subtrees: 0,
            initial_work: work.remaining(),
            stats: ReuseStats::default(),
        }
    }

    fn retain_proofs(mut self, source: impl FnOnce() -> Source<'static>) -> Option<Self> {
        (!self.proofs.is_empty()).then(|| {
            self.source = Some(source());
            self
        })
    }

    fn byte_source(&self) -> Option<&str> {
        match &self.source {
            Some(Source::Bytes(source)) => Some(source),
            _ => None,
        }
    }

    fn resume(
        &mut self,
        parser: &Parser,
        source: &str,
        fragments: &[TreeFragment<'_>],
        work: &Work,
    ) -> Option<(Stack, TreeBuilder)> {
        let (tree, checkpoints, checkpoint) = fragments
            .iter()
            .filter_map(|fragment| {
                let checkpoints = prefix_checkpoints(parser, source, fragment, self.initial_work)?;
                Some((fragment.tree, checkpoints, checkpoints.last()?))
            })
            .max_by_key(|(_, _, checkpoint)| checkpoint.stack.pos)?;
        // Charge the work of the old prefix to the new budget. This preserves
        // the position and timing of work-limit errors in the remaining parse.
        work.spend(checkpoint.stack.pos, checkpoint.work_spent)
            .expect("checkpoint work fits in the new budget");
        let prefix = TreeBuilder::resume(tree, checkpoint.output);
        self.checkpoints.extend_from_slice(checkpoints);
        self.stats = ReuseStats {
            resumed_at: checkpoint.stack.pos,
            nodes_reused: prefix.node_count(),
        };
        Some((checkpoint.stack.clone(), prefix))
    }

    pub(super) fn last_reads(&self) -> ReadExtent {
        self.checkpoints
            .last()
            .map_or_else(ReadExtent::default, |checkpoint| checkpoint.reads)
    }

    pub(super) fn record(
        &mut self,
        stack: &Stack,
        tree: &mut TreeBuilder,
        mut reads: ReadExtent,
        work: &Work,
    ) {
        if !matches!(self.source, Some(Source::Bytes(_)))
            || stack.frames.len() > MAX_CHECKPOINT_DEPTH
            || self
                .checkpoints
                .last()
                .is_some_and(|last| stack.pos - last.stack.pos < CHECKPOINT_INTERVAL)
        {
            return;
        }
        // The caller only records after consuming input. Even lookahead from a
        // failed scan or a cached token is in the cumulative read extent. All
        // cache keys start before this position, so no cache slot can hit on
        // resume. The idle budget has just reset and the stack holds the exact
        // LR frames, output roots and context value.
        reads.end = reads.end.max(stack.pos);
        self.checkpoints.push(Arc::new(Checkpoint {
            stack: stack.clone(),
            output: tree.checkpoint(),
            reads,
            work_spent: self.initial_work - work.remaining(),
        }));
    }
}

fn prefix_checkpoints<'a>(
    parser: &Parser,
    source: &str,
    fragment: &TreeFragment<'a>,
    work_budget: usize,
) -> Option<&'a [Arc<Checkpoint>]> {
    let TreeFragment {
        tree,
        old_range,
        new_range,
    } = fragment;
    if old_range.start != 0
        || new_range.start != 0
        || old_range.end != new_range.end
        || !tree.belongs_to(parser)
    {
        return None;
    }
    let previous = tree.checkpoint_history()?;
    let previous_source = previous.byte_source()?;
    let end = old_range.end;
    if previous_source.get(..end)? != source.get(..end)? {
        return None;
    }
    let same_eof = end == source.len() && end == previous_source.len();
    // Read extent, EOF dependency and work spent all grow monotonically.
    let count = previous.checkpoints.partition_point(|checkpoint| {
        checkpoint.reads.end <= end
            && (!checkpoint.reads.eof || same_eof)
            && checkpoint.work_spent <= work_budget
    });
    Some(&previous.checkpoints[..count])
}
