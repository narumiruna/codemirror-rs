//! Client coordinate queries for a shaped UTF-16 display. The renderer supplies
//! visual clusters, not estimated character widths. A widget is one cell.

use std::{ops::Range, sync::Arc};

use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, EditorState, SelectionRange, SnapshotIdentity},
};

use super::blocks::{BlockInfo, LineBlock, line_blocks};
use crate::view::utf16::{
    EditorView,
    selection_layers::{LayerRect, SelectionGeometry},
};

#[derive(Clone, Debug, PartialEq)]
pub enum CellKind {
    Text,
    Widget,
    /// A point widget binds one caret side to the widget's own client box.
    InlinePoint {
        side: Assoc,
        y: Range<f64>,
    },
}

#[derive(Clone, Debug)]
pub struct VisualCell {
    pub range: Range<usize>,
    pub x: Range<f64>,
    pub rtl: bool,
    pub kind: CellKind,
}

/// One visual text row or a standalone widget. Cells are in left-to-right
/// paint order, independent of source order. `start` also covers empty rows.
#[derive(Clone, Debug)]
pub struct VisualRow {
    pub start: usize,
    pub y: Range<f64>,
    /// Font or widget bounds used for caret and layer paint, excluding leading.
    pub content_y: Range<f64>,
    pub cells: Vec<VisualCell>,
}

/// Measured rows and grouped blocks for one immutable state snapshot.
#[derive(Clone, Debug)]
pub struct MeasuredContent {
    state: SnapshotIdentity,
    lines: Arc<[LineBlock]>,
    rows: Arc<[VisualRow]>,
}

impl MeasuredContent {
    pub fn new(
        state: &EditorState,
        rows: Vec<VisualRow>,
        parts: Vec<(BlockInfo, bool)>,
    ) -> Result<Self, EditError> {
        Self::from_rows(state, rows, parts, false)
    }

    /// Install a complete block height index with measured rows in the rendered
    /// regions only. Coordinate queries in a gap have no character geometry.
    pub fn windowed(
        state: &EditorState,
        rows: Vec<VisualRow>,
        parts: Vec<(BlockInfo, bool)>,
    ) -> Result<Self, EditError> {
        Self::from_rows(state, rows, parts, true)
    }

    fn from_rows(
        state: &EditorState,
        rows: Vec<VisualRow>,
        parts: Vec<(BlockInfo, bool)>,
        windowed: bool,
    ) -> Result<Self, EditError> {
        let len = state.text().len();
        let mut bottom = 0.;
        for row in &rows {
            if !row.content_y.start.is_finite()
                || !row.content_y.end.is_finite()
                || row.content_y.end < row.content_y.start
                || row.start > len
                || !(row.y.start >= bottom && row.y.end >= row.y.start && row.y.end.is_finite())
            {
                return Err(EditError::InvalidRange);
            }
            bottom = row.y.end;
            let mut left = f64::NEG_INFINITY;
            for cell in &row.cells {
                if matches!(&cell.kind,CellKind::InlinePoint{y,..} if !cell.range.is_empty() || !y.start.is_finite() || !y.end.is_finite() || y.end<y.start)
                    || cell.range.start > cell.range.end
                    || cell.range.end > len
                    || !(cell.x.start.is_finite()
                        && cell.x.start >= left
                        && cell.x.end >= cell.x.start
                        && cell.x.end.is_finite())
                {
                    return Err(EditError::InvalidRange);
                }
                left = cell.x.start;
            }
        }
        let mut y = 0.;
        let mut from = 0;
        for (block, line_break) in &parts {
            if block.range.start != from
                || block.range.end < from
                || block.range.end > len
                || block.y.start != y
                || !(block.y.end >= y && block.y.end.is_finite())
            {
                return Err(EditError::InvalidRange);
            }
            from = block.range.end + usize::from(*line_break);
            y = block.y.end;
        }
        if (!windowed && (rows.is_empty() || y != bottom))
            || bottom > y
            || parts.is_empty()
            || from != len
        {
            return Err(EditError::InvalidRange);
        }
        Ok(Self {
            state: state.snapshot_identity(),
            lines: line_blocks(parts).into(),
            rows: rows.into(),
        })
    }
    pub fn matches(&self, state: &EditorState) -> bool {
        self.state.matches(state)
    }
    fn rows_at(&self, pos: usize) -> &[VisualRow] {
        let Some(line) = self
            .lines
            .get(self.lines.partition_point(|l| l.range.end < pos))
        else {
            return &[];
        };
        let from = self.rows.partition_point(|r| r.y.end <= line.y.start);
        let to = self.rows.partition_point(|r| r.y.start < line.y.end);
        &self.rows[from.min(to)..to]
    }
    pub fn rows(&self) -> &[VisualRow] {
        &self.rows
    }
    pub fn lines(&self) -> &[LineBlock] {
        &self.lines
    }
    pub fn height(&self) -> f64 {
        self.lines.last().map_or(0., |l| l.y.end)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Placement {
    content: MeasuredContent,
    origin: [f64; 2],
}

impl Placement {
    fn rect(&self, x: Range<f64>, row: &VisualRow) -> LayerRect {
        LayerRect {
            left: self.origin[0] + x.start,
            right: self.origin[0] + x.end,
            top: self.origin[1] + row.content_y.start,
            bottom: self.origin[1] + row.content_y.end,
        }
    }
    fn caret(&self, pos: usize, side: Assoc) -> Option<LayerRect> {
        let mut other = None;
        let mut widget = None;
        let mut matching = None;
        let mut point = None;
        for row in self.content.rows_at(pos) {
            if row.cells.is_empty() && row.start == pos {
                return Some(self.rect(0.0..0.0, row));
            }
            for c in &row.cells {
                if let CellKind::InlinePoint { side: placement, y } = &c.kind
                    && c.range.start == pos
                {
                    let x = if *placement == Assoc::Before {
                        c.x.end
                    } else {
                        c.x.start
                    };
                    let rect = LayerRect {
                        top: self.origin[1] + y.start,
                        bottom: self.origin[1] + y.end,
                        ..self.rect(x..x, row)
                    };
                    if *placement == side && (point.is_none() || side == Assoc::Before) {
                        point = Some(rect);
                    }
                    widget = Some(rect);
                    continue;
                }
                if c.kind != CellKind::Text && c.range.is_empty() {
                    if c.range.start == pos {
                        let x = if side == Assoc::Before {
                            c.x.start
                        } else {
                            c.x.end
                        };
                        widget = Some(self.rect(x..x, row));
                    }
                    continue;
                }
                if !(c.range.start..=c.range.end).contains(&pos) {
                    continue;
                }
                let start = pos == c.range.start || (pos < c.range.end && side == Assoc::After);
                let x = if start != c.rtl { c.x.start } else { c.x.end };
                let rect = self.rect(x..x, row);
                if start == (side == Assoc::After) {
                    matching = Some(rect);
                }
                other = Some(rect);
            }
        }
        point.or(matching).or(other).or(widget)
    }
}

impl EditorView {
    /// Install a measurement for this exact state. The origin is the client
    /// position of content coordinate (0, 0), including the scroll offset.
    /// Dispatch and state replacement invalidate the placement.
    pub fn place_content(
        &mut self,
        content: &MeasuredContent,
        origin: [f64; 2],
    ) -> Result<(), EditError> {
        if !content.state.matches(self.state()) {
            return Err(EditError::MismatchedSnapshot);
        }
        if !origin.into_iter().all(f64::is_finite) {
            return Err(EditError::InvalidRange);
        }
        self.placement = Some(Placement {
            content: content.clone(),
            origin,
        });
        Ok(())
    }
    pub fn clear_content(&mut self) {
        self.placement = None;
    }
    pub fn content_height(&self) -> Option<f64> {
        Some(self.placement.as_ref()?.content.height())
    }
    pub fn document_top(&self) -> Option<f64> {
        Some(self.placement.as_ref()?.origin[1])
    }
    pub fn line_block_at(&self, pos: usize) -> Option<&LineBlock> {
        let lines = &self.placement.as_ref()?.content.lines;
        lines.get(lines.partition_point(|l| l.range.end < pos))
    }
    pub fn line_block_at_height(&self, height: f64) -> Option<&LineBlock> {
        if !height.is_finite() {
            return None;
        }
        let lines = &self.placement.as_ref()?.content.lines;
        lines.get(
            lines
                .partition_point(|l| l.y.end <= height)
                .min(lines.len() - 1),
        )
    }
    pub fn coords_at_pos(&self, pos: usize, side: Assoc) -> Option<LayerRect> {
        self.placement.as_ref()?.caret(pos, side)
    }
    pub fn coords_for_char(&self, pos: usize) -> Option<LayerRect> {
        let p = self.placement.as_ref()?;
        p.content.rows_at(pos).iter().find_map(|row| {
            row.cells
                .iter()
                .find(|c| c.kind == CellKind::Text && c.range.contains(&pos))
                .map(|c| p.rect(c.x.clone(), row))
        })
    }
    /// Return the nearest caret on a measured row. No offscreen estimates.
    pub fn pos_at_coords(&self, x: f64, y: f64) -> Option<usize> {
        Some(self.pos_and_side_at_coords(x, y)?.head())
    }

    /// Like `pos_at_coords`, preserving affinity at a bidi or wrap boundary.
    pub fn pos_and_side_at_coords(&self, x: f64, y: f64) -> Option<SelectionRange> {
        let p = self.placement.as_ref()?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let x = x - p.origin[0];
        let y = y - p.origin[1];
        let rows = p.content.rows();
        let row = rows.get(rows.partition_point(|row| row.y.end <= y))?;
        if y < row.y.start {
            return None;
        }
        let Some(c) = row.cells.iter().find(|c| x < c.x.end).or(row.cells.last()) else {
            return Some(SelectionRange::new(row.start, row.start));
        };
        let start = (x < (c.x.start + c.x.end) / 2.) != c.rtl;
        Some(EditorSelection::cursor(
            if start { c.range.start } else { c.range.end },
            Some(if start { Assoc::After } else { Assoc::Before }),
            None,
            None,
        ))
    }
}

impl SelectionGeometry for &EditorView {
    fn caret_rect(&mut self, position: usize, assoc: Assoc) -> Option<LayerRect> {
        self.coords_at_pos(position, assoc)
    }
    fn selection_rects(&mut self, range: Range<usize>) -> Vec<LayerRect> {
        let mut rects = Vec::<LayerRect>::new();
        if let Some(p) = &self.placement {
            for row in p.content.rows() {
                for c in row
                    .cells
                    .iter()
                    .filter(|c| c.range.end > range.start && c.range.start < range.end)
                {
                    let r = p.rect(c.x.clone(), row);
                    if let Some(last) = rects
                        .last_mut()
                        .filter(|last| last.top == r.top && last.right == r.left)
                    {
                        last.right = r.right;
                    } else {
                        rects.push(r);
                    }
                }
            }
        }
        rects
    }
}
