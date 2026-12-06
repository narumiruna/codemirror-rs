//! Bounded closure capture for stock JSON GLR.

use std::cell::Cell;

use super::{ActionKind, Branch, Candidate, Glr, State, reduction_base};
use crate::{
    ParseError,
    external::Source,
    tokenize::ReadExtent,
    tree::{
        Roots, TreeBuilder,
        json_recovery::{
            CLOSE, Closure, MAX_READ, MIN_WIDTH, MIN_WIDTH_WITHOUT_LAYOUT, OBJECT, OPEN, Progress,
            STAGED_BUFFER_WIDTH, STAGED_NARROW_WIDTH,
        },
    },
};

const MAX_OPENINGS: usize = 16;
const MAX_CLOSURES: usize = 8;

#[derive(Default)]
pub(super) struct Capture {
    openings: Vec<Opening>,
    pub(super) closures: Vec<Closure>,
    pub(super) pack_eligible: bool,
    pub(super) reused: Option<usize>,
    // Closure replay does not capture a cold tape. Keep its charged work out
    // of proof costs, even if recording stopped during this Object.
    pub(super) cold_tape_work: usize,
    // Primary and narrow claims keep distinct LR tape anchors.
    pub(super) tape_objects: [Option<usize>; 2],
    narrow: Option<Closure>,
    ordinary: Option<Ordinary>,
}

#[derive(Default)]
struct Ordinary {
    strict: bool,
    pos: Option<usize>,
    steps: usize,
    prior_reads: ReadExtent,
}

impl Capture {
    pub(super) fn is_staged(&self) -> bool {
        self.ordinary.is_some()
    }

    pub(super) fn staged_claims(&self) -> [Option<&Closure>; 2] {
        [self.closures.first(), self.narrow.as_ref()]
    }

    pub(super) fn begin_step(&mut self, pos: usize, reads: Option<&Cell<ReadExtent>>) {
        if let Some(ordinary) = &mut self.ordinary {
            ordinary.steps = if ordinary.pos == Some(pos) {
                ordinary.steps + 1
            } else {
                1
            };
            ordinary.pos = Some(pos);
            ordinary.prior_reads = reads.expect("tracked stock units").get();
        }
    }
}

#[derive(Clone, Copy)]
struct Opening {
    start: usize,
    prefix: Roots,
    open: usize,
    entry: u16,
    work_before: usize,
    depth: usize,
    peak: usize,
    steps: usize,
}

impl Glr<'_, '_> {
    pub(super) fn enable_json_capture(&mut self) {
        if self.mode == super::GlrMode::JsonRecovering
            && self.parser.json_recovery_id.is_some()
            && !matches!(self.tokens.input_source(), Source::Ranged(_))
            && self.tokens.input_source().len() > MIN_WIDTH_WITHOUT_LAYOUT
        {
            self.tokens.reads = Some(Cell::new(ReadExtent::default()));
            self.json_capture = Some(Box::default());
        }
    }

    pub(super) fn enable_staged_json_capture(&mut self) {
        if self.json_tape().is_some()
            && self.tokens.reads.is_some()
            && self.tokens.input_source().len() > MIN_WIDTH_WITHOUT_LAYOUT
        {
            self.json_capture = Some(Box::new(Capture {
                ordinary: Some(Ordinary {
                    strict: self.mode == super::GlrMode::EditorStrict,
                    ..Ordinary::default()
                }),
                ..Capture::default()
            }));
        }
    }
}

impl super::Recovery<'_, '_> {
    // Only the ordinary round can start and close a claim. A real '}' can
    // shift in a recovery trial. Its root then follows that trial's output.
    pub(super) fn apply_ordinary(
        &mut self,
        capture: Option<&mut Capture>,
        branch: &mut Branch,
        state: State,
        candidate: Candidate,
        work_before: usize,
    ) -> Result<(), ParseError> {
        let Some(capture) = capture.filter(|capture| capture.reused.is_none()) else {
            return self.apply(branch, state, candidate);
        };
        let (action, token) = candidate;
        let stack = &branch.stack;
        let pos = stack.pos;
        let depth = stack.frames.len();
        let opening = if branch.json_opening.is_none()
            && capture.openings.len() < MAX_OPENINGS
            && capture.ordinary.as_ref().is_none_or(|ordinary| {
                // Stock DFA reads only forward. No earlier scan or cache hit
                // may have set the high-water mark beyond the opening unit.
                // A buffer-width claim may not be standalone. Keep looking
                // for a wider claim so it cannot mask the existing path.
                capture
                    .closures
                    .first()
                    .is_none_or(|claim| claim.span.len() == STAGED_BUFFER_WIDTH)
                    && ordinary.steps == 1
                    && !ordinary.prior_reads.eof
                    && ordinary.prior_reads.end <= pos + 1
            })
            && token.term == OPEN
            && token.end == pos + 1
            && matches!(action.kind(), ActionKind::Shift(_))
        {
            Some((stack.roots, stack.state()))
        } else {
            None
        };
        if let Some(ordinary) = &capture.ordinary
            && let Some(id) = branch.json_opening
        {
            let open = &mut capture.openings[usize::from(id)];
            open.peak = open.peak.max(depth);
            open.steps = open.steps.max(ordinary.steps);
            if depth >= super::MAX_STACK_DEPTH
                || pos.saturating_sub(open.start) > MAX_READ
                || match action.kind() {
                    ActionKind::Reduce {
                        term,
                        depth: pop,
                        stay,
                        repeat,
                    } if pop > 0 => {
                        // Only the closing goto can consult the entry frame.
                        reduction_base(depth, pop, stay).is_none_or(|(base, _)| {
                            base < open.depth
                                || (base == open.depth
                                    && (term != OBJECT
                                        || stay
                                        || repeat
                                        || state.default_reduce != Some(action)
                                        || ordinary.steps != 1))
                        })
                    }
                    _ => false,
                }
            {
                branch.json_opening = None;
            }
        }
        let closure = if let Some(id) = branch.json_opening
            && let ActionKind::Reduce {
                term: OBJECT,
                depth,
                stay: false,
                repeat: false,
            } = action.kind()
            && depth > 0
            && let Some((base, _)) = reduction_base(stack.frames.len(), depth, false)
            && stack.frames[base].start == capture.openings[usize::from(id)].start
            && (!capture.is_staged() || base == capture.openings[usize::from(id)].depth)
        {
            branch.json_opening = None;
            capture.closure(self.tree, branch, base, id, self.tokens.reads.as_ref())
        } else {
            None
        };
        self.apply(branch, state, candidate)?;
        if let Some((prefix, entry)) = opening
            && (!capture.is_staged() || branch.stack.reduce_pos == branch.stack.pos)
            && let Some(open) = self.tree.single_root_above(branch.stack.roots, prefix)
        {
            branch.json_opening = u8::try_from(capture.openings.len()).ok();
            capture.openings.push(Opening {
                start: pos,
                prefix,
                open,
                entry,
                work_before,
                depth,
                peak: depth,
                steps: 1,
            });
        }
        if let Some((prefix, mut proof)) = closure
            && self.tree.single_root_above(branch.stack.roots, prefix) == proof.node
            && branch.stack.reduce_pos == pos
            && self
                .tree
                .is_record(proof.node.expect("new Object"), OBJECT, proof.span.clone())
        {
            proof.exit = branch.stack.state();
            if let Some(progress) = &mut proof.progress {
                progress.exit_idle = branch.idle.remaining();
                if progress.exit_idle + 1
                    != self
                        .parser
                        .progress_budget(progress.closing_depth)
                        .remaining()
                {
                    return Ok(());
                }
            }
            proof.work -= self.work.remaining() + capture.cold_tape_work;
            if capture.is_staged() && proof.span.len() == STAGED_NARROW_WIDTH {
                capture.narrow = Some(proof);
            } else if capture.is_staged()
                && let [short] = capture.closures.as_mut_slice()
            {
                *short = proof;
            } else {
                capture.closures.push(proof);
            }
        }
        Ok(())
    }
}

impl Capture {
    fn closure(
        &self,
        tree: &TreeBuilder,
        branch: &Branch,
        base: usize,
        id: u8,
        reads: Option<&Cell<ReadExtent>>,
    ) -> Option<(Roots, Closure)> {
        let stack = &branch.stack;
        let pos = stack.pos;
        let opening = self.openings[usize::from(id)];
        let read = reads?.get();
        // Never reset the shared read tracker at the opening: earlier or
        // cached lookahead can cross the start. It also includes reads from
        // discarded trials, even after their stack and roots roll back.
        let width = pos.saturating_sub(opening.start);
        let min_width = if self.is_staged() {
            STAGED_NARROW_WIDTH
        } else {
            MIN_WIDTH
        };
        if self.closures.len() == MAX_CLOSURES
            || width < min_width
            // This proof does not describe changes to the permissive
            // job's parse-wide large-reduction counter.
            || self.ordinary.as_ref().is_some_and(|ordinary| {
                branch.lookahead != 0
                    || (!ordinary.strict && width >= super::recovery::MIN_LARGE_REDUCTION)
                    || (width == STAGED_BUFFER_WIDTH && !self.closures.is_empty())
                    || (width == STAGED_NARROW_WIDTH && self.narrow.is_some())
            })
            || read.end.saturating_sub(opening.start) > MAX_READ
            || read.end < pos
            || read.eof
            || stack.reduce_pos != pos
            || stack.frames[base].output_base != opening.prefix
            || stack.frames[base - 1].state != opening.entry
            || stack.frames.last()?.start != pos - 1
        {
            return None;
        }
        let close = tree.last_root(stack.roots)?;
        // In the exact stock grammar only a real shift can leave this leaf
        // as a root. Insertions record an error, and deletions wrap the leaf.
        tree.is_record(close, CLOSE, pos - 1..pos).then_some((
            opening.prefix,
            Closure {
                node: Some(tree.node_count()),
                open: Some(opening.open),
                close: Some(close),
                span: opening.start..pos,
                read_end: read.end,
                entry: opening.entry,
                exit: 0, // Filled from the actual exact goto after reduction.
                work: opening.work_before,
                progress: self.ordinary.as_ref().map(|ordinary| Progress {
                    strict: ordinary.strict,
                    entry_depth: opening.depth,
                    peak_depth: opening.peak,
                    closing_depth: stack.frames.len(),
                    max_steps_at_position: opening.steps,
                    exit_idle: 0, // Filled after the ordinary reduction.
                }),
            },
        ))
    }
}
