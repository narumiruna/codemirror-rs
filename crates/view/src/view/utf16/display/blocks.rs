//! Logical display lines and their component blocks. Heights are measured
//! from the document top, independent of the scroll position.
use super::super::decorations::BlockPlacement;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct BlockInfo {
    pub range: Range<usize>,
    pub y: Range<f64>,
    /// `None` for a text block, which can contain multiple wrapped rows.
    pub widget: Option<BlockPlacement>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineBlock {
    pub range: Range<usize>,
    pub y: Range<f64>,
    pub parts: Vec<BlockInfo>,
}

/// Join text and widget blocks until the planner emits a stored line break.
pub(super) fn line_blocks(blocks: impl IntoIterator<Item = (BlockInfo, bool)>) -> Vec<LineBlock> {
    let mut lines = Vec::<LineBlock>::new();
    let mut new_line = true;
    for (block, break_after) in blocks {
        if new_line {
            lines.push(LineBlock {
                range: block.range.clone(),
                y: block.y.clone(),
                parts: vec![],
            });
        }
        let line = lines.last_mut().expect("opened a line");
        line.range.end = block.range.end;
        line.y.end = block.y.end;
        line.parts.push(block);
        new_line = break_after;
    }
    lines
}
