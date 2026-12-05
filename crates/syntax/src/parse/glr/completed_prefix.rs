use super::{
    Branch, Cow, Glr, GlrMode, LargeReductions, Parser, Position, Source, TokenCache, TreeBuilder,
};

const MAX_SOURCE_BYTES: usize = 8 * 1024;
const MAX_OUTPUT_RECORDS: usize = 16 * 1024;
const MAX_FRAMES: usize = 64;

/// One private prefix of an editor parse. No published tree owns this state.
/// The input buffer contains only the source observed by this checkpoint.
pub(super) struct CompletedPrefix {
    cutoff: usize,
    parser: &'static Parser,
    mode: GlrMode,
    cursor: Position,
    branch: Branch,
    tokens: TokenCache<'static>,
    tree: TreeBuilder,
    spent: usize,
    large_reductions: Option<LargeReductions>,
}

impl CompletedPrefix {
    pub(super) fn capture(parse: &Glr<'static, 'static>, cutoff: usize) -> Option<Self> {
        let reads = parse.tokens.reads.as_ref()?.get();
        let branch = parse.pending.front()?;
        let frontier = parse.cursor;
        if reads.eof
            || reads.end < frontier.byte
            || !frontier.at_boundary
            || branch.stack.pos != frontier.byte
            || branch.delete_tail
            || branch.stack.frames.len() > MAX_FRAMES
            || branch.stack.trial_frames.is_some()
            || cutoff >= frontier.byte
            || parse.pending.len() != 1
            || !parse.advanced.is_empty()
            || parse.split
            || parse.failure.is_some()
            || parse.recovery_distance != 0
        {
            return None;
        }
        let source = parse.tokens.input_source();
        let prefix = source.copy_prefix(reads.end, MAX_SOURCE_BYTES)?;
        let tree = parse.tree.copy_within_budget(MAX_OUTPUT_RECORDS)?;
        let budget = parse.mode.work_budget(parse.parser, source.len());
        Some(Self {
            cutoff,
            parser: parse.parser,
            mode: parse.mode,
            cursor: frontier,
            branch: branch.clone(),
            tokens: parse.tokens.copy_for_input(prefix),
            tree,
            spent: budget.remaining() - parse.work.remaining(),
            large_reductions: parse.large_reductions,
        })
    }

    pub(super) fn cutoff(&self) -> usize {
        self.cutoff
    }

    pub(super) fn resume(
        &self,
        source: Source<'static>,
        unchanged_through: usize,
    ) -> Option<Glr<'static, 'static>> {
        let prefix = self.tokens.input_source();
        if unchanged_through < prefix.len() || !source.shares_prefix(prefix, prefix.len()) {
            return None;
        }
        let mut parse = Glr::new(self.parser, Cow::Borrowed(""), self.mode);
        parse.work = self.mode.work_budget(self.parser, source.len());
        parse.work.spend(self.cursor.byte, self.spent).ok()?;
        parse.tokens = self.tokens.copy_for_input(source);
        parse.tokens.prepare_input();
        parse.cursor = self.cursor;
        parse.pending = [self.branch.clone()].into();
        parse.tree = self.tree.clone();
        parse.large_reductions = self.large_reductions;
        Some(parse)
    }
}
