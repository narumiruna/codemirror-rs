use std::{
    mem,
    ops::{Index, Range},
    sync::Arc,
};

// Node and link IDs are stable across a checkpoint. A fresh parse uses only
// the tail; a checkpoint freezes it as an immutable block. Keeping the blocks
// flat avoids recursive drops and retains no records from the replaced suffix.
#[derive(Clone, Debug)]
pub(super) struct Arena<T> {
    blocks: Vec<Block<T>>,
    tail: Vec<T>,
}

#[derive(Clone, Debug)]
struct Block<T> {
    start: usize,
    records: Arc<Vec<T>>,
    slice: Range<usize>,
    shift: Shift,
}

// Translate fields inside a shared record, not the index within its block.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Shift {
    pub(super) ids: isize,
    pub(super) bytes: isize,
}

impl Shift {
    pub(super) fn range(self, range: &Range<usize>) -> Range<usize> {
        range.start.wrapping_add_signed(self.bytes)..range.end.wrapping_add_signed(self.bytes)
    }
}

impl<T> Block<T> {
    fn end(&self) -> usize {
        self.start + self.slice.len()
    }
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            tail: Vec::new(),
        }
    }
}

impl<T> Arena<T> {
    fn tail_start(&self) -> usize {
        self.blocks.last().map_or(0, Block::end)
    }

    pub(super) fn len(&self) -> usize {
        self.tail_start() + self.tail.len()
    }

    pub(super) fn push(&mut self, record: T) {
        self.tail.push(record);
    }

    pub(super) fn push_metered(
        &mut self,
        record: T,
        at: usize,
        work: &super::Work,
    ) -> Result<(), super::ParseError> {
        work.push(at, &mut self.tail, record)
    }

    pub(super) fn freeze(&mut self) -> usize {
        if !self.tail.is_empty() {
            self.blocks.push(Block {
                start: self.tail_start(),
                slice: 0..self.tail.len(),
                records: Arc::new(mem::take(&mut self.tail)),
                shift: Shift::default(),
            });
        }
        self.blocks.len()
    }

    // Move the live tail into a read-only block. Staging can then append
    // without growing (and possibly copying) the live allocation.
    pub(super) fn isolate_tail(&mut self) {
        assert!(self.blocks.is_empty(), "GLR does not use checkpoints");
        self.freeze();
    }

    pub(super) fn restore_tail(&mut self) {
        if let Some(block) = self.blocks.last_mut() {
            assert!(
                Arc::get_mut(&mut block.records).is_some(),
                "shared parse records are immutable"
            );
        }
        self.tail = self.blocks.pop().map_or_else(Vec::new, |block| {
            Arc::into_inner(block.records).expect("checked unique parse records")
        });
    }

    pub(super) fn prefix(&self, count: usize) -> Self {
        Self {
            blocks: self.blocks[..count]
                .iter()
                .map(|block| Block {
                    start: block.start,
                    records: Arc::clone(&block.records),
                    slice: block.slice.clone(),
                    shift: block.shift,
                })
                .collect(),
            tail: Vec::new(),
        }
    }

    pub(super) fn without_tail(self) -> Self {
        Self {
            blocks: self.blocks,
            tail: Vec::new(),
        }
    }

    pub(super) fn unshared(&mut self) -> &mut Vec<T> {
        assert!(self.blocks.is_empty(), "GLR does not use checkpoints");
        &mut self.tail
    }

    // Isolate reusable intervals in the as-yet-unfrozen tail. A later
    // snapshot can then drop the unrelated records between two intervals.
    pub(super) fn freeze_at(&mut self, mut boundaries: Vec<usize>) -> usize {
        let mut start = self.tail_start();
        boundaries.retain(|&end| start < end && end < self.len());
        boundaries.sort_unstable();
        boundaries.dedup();
        if !boundaries.is_empty() {
            let mut tail = mem::take(&mut self.tail).into_iter();
            for end in boundaries {
                self.tail = tail.by_ref().take(end - start).collect();
                self.freeze();
                start = end;
            }
            self.tail = tail.collect();
        }
        self.freeze()
    }

    // Isolate a closed range after GLR compaction, never in a live builder.
    pub(super) fn freeze_range(&mut self, range: Range<usize>) {
        let tail = self.unshared().split_off(range.end);
        let subtree = self.tail.split_off(range.start);
        self.freeze();
        self.tail = subtree;
        self.freeze();
        self.tail = tail;
    }

    pub(super) fn replace_range(
        &mut self,
        range: Range<usize>,
        old: &Self,
        records: Range<usize>,
        shift: isize,
    ) {
        debug_assert_eq!(range.len(), records.len());
        let tail = self.unshared().split_off(range.end);
        self.tail.truncate(range.start);
        self.share(old, records, shift);
        self.tail = tail;
    }

    // The subtree is a closed interval of frozen output records. Compose
    // translations when sharing it again, without retaining the old arena.
    pub(super) fn share(&mut self, old: &Self, range: Range<usize>, bytes: isize) {
        debug_assert!(!range.is_empty() && range.end <= old.tail_start());
        self.freeze();
        let start = self.len();
        let ids = start.wrapping_sub(range.start) as isize;
        let first = old
            .blocks
            .partition_point(|block| block.end() <= range.start);
        for block in &old.blocks[first..] {
            if block.start >= range.end {
                break;
            }
            let lo = range.start.max(block.start);
            let hi = range.end.min(block.end());
            self.blocks.push(Block {
                start: lo.wrapping_add_signed(ids),
                records: Arc::clone(&block.records),
                slice: block.slice.start + (lo - block.start)
                    ..block.slice.start + (hi - block.start),
                shift: Shift {
                    ids: block.shift.ids.wrapping_add(ids),
                    bytes: block.shift.bytes.wrapping_add(bytes),
                },
            });
        }
    }

    pub(super) fn view(&self, id: usize) -> (&T, Shift) {
        let tail_start = self.tail_start();
        if id >= tail_start {
            (&self.tail[id - tail_start], Shift::default())
        } else {
            let block = &self.blocks[self.blocks.partition_point(|block| block.start <= id) - 1];
            (
                &block.records[block.slice.start + (id - block.start)],
                block.shift,
            )
        }
    }
}

impl<T> Index<usize> for Arena<T> {
    type Output = T;

    fn index(&self, id: usize) -> &T {
        self.view(id).0
    }
}
