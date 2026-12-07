use std::{ops::Index, sync::Arc};

use super::{Frame, ParseError, Work};

// The Go GLR frontier frequently forks below a long unchanged prefix. A fork
// copies the directory handle and the active tail, not the prefix frames.
const BLOCK: usize = 32;
type Block = Arc<Vec<Frame>>;

#[derive(Clone)]
pub(super) struct Frames {
    blocks: Option<Arc<Vec<Block>>>,
    tail: Vec<Frame>,
}

impl Frames {
    pub(super) fn new(start: Frame) -> Self {
        Self {
            blocks: None,
            tail: vec![start],
        }
    }

    pub(super) fn share_blocks(&mut self) {
        self.blocks = Some(Arc::default());
    }

    pub(super) fn shares_blocks(&self) -> bool {
        self.blocks.is_some()
    }

    fn block_count(&self) -> usize {
        self.blocks.as_ref().map_or(0, |blocks| blocks.len())
    }

    pub(super) fn len(&self) -> usize {
        self.block_count() * BLOCK + self.tail.len()
    }

    pub(super) fn fork_cost(&self) -> usize {
        usize::from(self.blocks.is_some()) + self.tail.len()
    }

    /// Compare only LR state numbers. The caller has checked length and top
    /// state. Identical immutable blocks need no per-frame comparison.
    pub(super) fn same_states(
        &self,
        other: &Self,
        work: &Work,
        at: usize,
    ) -> Result<bool, ParseError> {
        let states = |a: &[Frame], b: &[Frame]| a.iter().zip(b).all(|(l, r)| l.state == r.state);
        if let (Some(left), Some(right)) = (&self.blocks, &other.blocks) {
            if self.last().unwrap().prefix_hash != other.last().unwrap().prefix_hash {
                return Ok(false);
            }
            if !Arc::ptr_eq(left, right) {
                for (a, b) in left.iter().zip(right.iter()) {
                    work.spend(at, 1)?;
                    if !Arc::ptr_eq(a, b) {
                        work.spend(at, a.len())?;
                        if !states(a, b) {
                            return Ok(false);
                        }
                    }
                }
            }
        } else if self.blocks.is_some() || other.blocks.is_some() {
            work.spend(at, self.len())?;
            return Ok(self
                .iter()
                .zip(other.iter())
                .all(|(a, b)| a.state == b.state));
        }
        work.spend(at, self.tail.len())?;
        Ok(states(&self.tail, &other.tail))
    }

    pub(super) fn last(&self) -> Option<&Frame> {
        self.tail.last()
    }

    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = &Frame> + DoubleEndedIterator {
        (0..self.len()).map(|i| &self[i])
    }

    pub(super) fn prepare_push(&mut self, work: &Work, pos: usize) -> Result<(), ParseError> {
        if self.tail.len() == BLOCK
            && let Some(blocks) = &mut self.blocks
        {
            // A fork shares the directory until a write. Charge the handle
            // copies and any vector growth before changing the branch.
            if Arc::get_mut(blocks).is_none() {
                work.spend(pos, blocks.len())?;
            }
            work.push(
                pos,
                Arc::make_mut(blocks),
                Arc::new(std::mem::take(&mut self.tail)),
            )?;
        }
        Ok(())
    }

    pub(super) fn push(&mut self, frame: Frame) {
        debug_assert!(self.blocks.is_none() || self.tail.len() < BLOCK);
        self.tail.push(frame);
    }

    // Keep a nonempty writable tail, even when the new top was in a shared
    // block. Copy only its surviving frames. Roots and context are unchanged.
    pub(super) fn reduce_to(
        &mut self,
        base: usize,
        state: Option<u16>,
        work: &Work,
        pos: usize,
    ) -> Result<(), ParseError> {
        let prefix = self.block_count() * BLOCK;
        if base < prefix {
            let blocks = self.blocks.as_mut().unwrap();
            let block = base / BLOCK;
            let keep = base % BLOCK + 1;
            work.spend(pos, keep)?;
            self.tail.clear();
            self.tail.extend_from_slice(&blocks[block][..keep]);
            if let Some(unique) = Arc::get_mut(blocks) {
                work.spend(pos, unique.len() - block)?;
                unique.truncate(block);
            } else {
                work.spend(pos, block)?;
                *blocks = Arc::new(blocks[..block].to_vec());
            }
        } else {
            self.tail.truncate(base + 1 - prefix);
        }
        if let Some(state) = state {
            self.tail.last_mut().unwrap().state = state;
        }
        Ok(())
    }

    // Recovery restarts only a two-frame stack. The force-trial journal is
    // context-free and uses a flat stack.
    pub(super) fn pop(&mut self) {
        debug_assert_eq!(self.block_count(), 0);
        self.tail.pop();
    }
    pub(super) fn truncate(&mut self, len: usize) {
        debug_assert!(self.blocks.is_none());
        self.tail.truncate(len);
    }
    pub(super) fn extend(&mut self, frames: impl Iterator<Item = Frame>) {
        debug_assert!(self.blocks.is_none());
        self.tail.extend(frames);
    }

    #[cfg(test)]
    pub(super) fn last_mut(&mut self) -> Option<&mut Frame> {
        self.tail.last_mut()
    }
    #[cfg(test)]
    pub(super) fn resize(&mut self, len: usize, frame: Frame) {
        assert_eq!(self.block_count(), 0);
        self.tail.resize(len, frame);
    }
}

impl Index<usize> for Frames {
    type Output = Frame;
    fn index(&self, i: usize) -> &Frame {
        let prefix = self.block_count() * BLOCK;
        if i >= prefix {
            &self.tail[i - prefix]
        } else {
            &self.blocks.as_ref().unwrap()[i / BLOCK][i % BLOCK]
        }
    }
}

#[cfg(test)]
impl std::ops::IndexMut<usize> for Frames {
    fn index_mut(&mut self, i: usize) -> &mut Frame {
        assert_eq!(self.block_count(), 0);
        &mut self.tail[i]
    }
}
