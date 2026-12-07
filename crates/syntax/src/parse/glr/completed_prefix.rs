use super::{
    Branch, Glr, GlrMode, LargeReductions, Parser, Position, Source, TokenCache, TreeBuilder,
    cold_tape::Tape,
};

const MAX_SOURCE_BYTES: usize = 8 * 1024;
const MAX_OUTPUT_RECORDS: usize = 16 * 1024;
const MAX_FRAMES: usize = 64;

/// A read-validated frontier of an editor parse, independent of staged output.
/// The input buffer contains only the source observed by this checkpoint.
pub(super) struct CompletedPrefix {
    cutoff: usize,
    split: bool,
    parser: &'static Parser,
    mode: GlrMode,
    cursor: Position,
    branch: Branch,
    tokens: TokenCache<'static>,
    tree: TreeBuilder,
    cold_tape: Option<Tape<'static>>,
    spent: usize,
    large_reductions: Option<LargeReductions>,
}

impl CompletedPrefix {
    pub(super) fn capture(parse: &Glr<'static, 'static>, cutoff: usize) -> Option<Self> {
        let reads = parse.tokens.reads.as_ref()?.get();
        let branch = parse.pending.front()?;
        let frontier = parse.cursor;
        let packed = parse.parser.packed_unit_output;
        if parse.wast_cursor.is_some()
            || reads.eof
            || reads.end < frontier.byte
            || !frontier.at_boundary
            || branch.stack.pos != frontier.byte
            || branch.delete_tail
            || branch.stack.frames.len() > MAX_FRAMES
            || branch.stack.trial_frames.is_some()
            || cutoff >= frontier.byte
            || parse.pending.len() != 1
            || !parse.advanced.is_empty()
            || (parse.split
                && ((!packed && parse.mode != GlrMode::Recovering)
                    || (packed != parse.cold_tape.is_some())
                    || branch.stack.tape_head != 0
                    || matches!(parse.tokens.input_source(), Source::Ranged(_))))
            || parse.failure.is_some()
            || parse.recovery_distance != 0
        {
            return None;
        }
        let source = parse.tokens.input_source();
        let prefix = source.copy_prefix(reads.end, MAX_SOURCE_BYTES)?;
        let (tree, remaining) = parse.tree.copy_within_budget(MAX_OUTPUT_RECORDS)?;
        let cold_tape = parse
            .cold_tape
            .as_ref()
            .and_then(|tape| tape.copy_within_budget(remaining, packed));
        // A sole survivor commits its history before capture. Never restore
        // an event pointer without its prefix or silently change a requested
        // packed publication because the tape exceeded the checkpoint limit.
        if packed
            && parse.cold_tape.is_some()
            && (branch.stack.tape_head != 0 || cold_tape.is_none())
        {
            return None;
        }
        let mut branch = branch.clone();
        branch.stack.tape_head = 0;
        let budget = parse.mode.work_budget(parse.parser, source.len());
        Some(Self {
            cutoff,
            split: parse.split,
            parser: parse.parser,
            mode: parse.mode,
            cursor: frontier,
            branch,
            tokens: parse.tokens.copy_for_input(prefix),
            tree,
            cold_tape,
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
        let mut parse = Glr::with_source(self.parser, source, self.mode);
        self.restore(&mut parse, unchanged_through).then_some(parse)
    }

    pub(super) fn restore(
        &self,
        parse: &mut Glr<'static, 'static>,
        unchanged_through: usize,
    ) -> bool {
        let prefix = self.tokens.input_source();
        let source = parse.tokens.input_source();
        if !std::ptr::eq(parse.parser, self.parser)
            || parse.mode != self.mode
            || unchanged_through < prefix.len()
            || !source.shares_prefix(prefix, prefix.len())
        {
            return false;
        }
        let work = self.mode.work_budget(self.parser, source.len());
        if work.spend(self.cursor.byte, self.spent).is_err() {
            return false;
        }
        parse.work = work;
        parse.tokens.restore_entries(&self.tokens);
        parse.tokens.prepare_input();
        parse.cursor = self.cursor;
        parse.split = self.split;
        parse.pending = [self.branch.clone()].into();
        parse.tree = self.tree.clone();
        parse.cold_tape = self.cold_tape.clone();
        parse.large_reductions = self.large_reductions;
        true
    }
}
