use std::{ops::Range, rc::Rc};

use codemirror_rs::{
    Assoc, Text,
    commands::visual::{VerticalDistance, VisualCursor, VisualDirection, VisualGeometry},
    view::{
        ScrollRect,
        bidi::Direction,
        cursor::{
            LineBoundaryBlock, LineBoundaryBlockKind, LineBoundaryGeometry, VerticalGeometry,
            VerticalHit, VerticalLineBlock, move_to_line_boundary, move_vertically,
        },
        selection_layers::{LayerRect, SelectionGeometry},
    },
};
use gpui::{Pixels, TextRun, Window, WrappedLine, point, px};

pub const TEXT_LEFT: f64 = 12.;
pub const TEXT_TOP: f64 = 12.;
pub const ROW_HEIGHT: f64 = 28.;
const WRAP_WIDTH: f32 = 46.;

/// Host measurements for the probe's single LTR logical line.
#[derive(Clone)]
pub struct Layout {
    source: Text,
    pub line: Rc<WrappedLine>,
    starts: Vec<usize>,
}

impl Layout {
    pub fn new(window: &Window, source: &Text, runs: &[TextRun], wrap: bool) -> Self {
        let mut lines = window
            .text_system()
            .shape_text(
                source.as_str().to_owned().into(),
                px(18.),
                runs,
                wrap.then_some(px(WRAP_WIDTH)),
                None,
            )
            .unwrap();
        assert_eq!(lines.len(), 1, "one logical line in the probe");
        let line = Rc::new(lines.remove(0));
        let starts = std::iter::once(0)
            .chain(
                line.wrap_boundaries()
                    .iter()
                    .map(|wrap| line.runs()[wrap.run_ix].glyphs[wrap.glyph_ix].index),
            )
            .collect();
        Self {
            source: source.clone(),
            line,
            starts,
        }
    }

    pub fn matches(&self, text: &Text) -> bool {
        &self.source == text
    }

    pub fn rows(&self) -> usize {
        self.starts.len()
    }

    fn row_at(&self, at: usize, side: Assoc) -> usize {
        self.starts
            .partition_point(|&start| start < at || start == at && side == Assoc::After)
            .saturating_sub(1)
    }

    fn end(&self, row: usize) -> usize {
        self.starts
            .get(row + 1)
            .copied()
            .unwrap_or(self.source.len())
    }

    fn x(&self, row: usize, at: usize) -> f64 {
        let x_at = |index| f64::from(f32::from(self.line.unwrapped_layout.x_for_index(index)));
        TEXT_LEFT + x_at(at) - x_at(self.starts[row])
    }

    fn rect(&self, row: usize, range: Range<usize>) -> LayerRect {
        let top = TEXT_TOP + row as f64 * ROW_HEIGHT;
        LayerRect {
            left: self.x(row, range.start),
            right: self.x(row, range.end),
            top,
            bottom: top + ROW_HEIGHT,
        }
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<VerticalHit> {
        let row = (((y - TEXT_TOP) / ROW_HEIGHT).floor() as usize).min(self.rows() - 1);
        let offset = px(((row as f64 + 0.5) * ROW_HEIGHT) as f32);
        let position = match self.line.closest_index_for_position(
            point(px((x - TEXT_LEFT) as f32), offset),
            px(ROW_HEIGHT as f32),
        ) {
            Ok(at) | Err(at) => at,
        };
        let position = position.clamp(self.starts[row], self.end(row));
        self.source.is_char_boundary(position).then(|| VerticalHit {
            position,
            assoc: if row + 1 < self.rows() && position == self.end(row) {
                Assoc::Before
            } else {
                Assoc::After
            },
        })
    }
}

fn scroll_rect(rect: LayerRect) -> ScrollRect {
    ScrollRect {
        left: rect.left,
        right: rect.right,
        top: rect.top,
        bottom: rect.bottom,
    }
}

impl SelectionGeometry for Layout {
    fn caret_rect(&mut self, position: usize, assoc: Assoc) -> Option<LayerRect> {
        self.source
            .is_char_boundary(position)
            .then(|| self.rect(self.row_at(position, assoc), position..position))
    }

    fn selection_rects(&mut self, range: Range<usize>) -> Vec<LayerRect> {
        (0..self.rows())
            .filter_map(|row| {
                let from = range.start.max(self.starts[row]);
                let to = range.end.min(self.end(row));
                (from < to).then(|| self.rect(row, from..to))
            })
            .collect()
    }
}

impl VerticalGeometry for Layout {
    fn content_bounds(&self) -> ScrollRect {
        ScrollRect {
            left: TEXT_LEFT,
            top: TEXT_TOP,
            right: TEXT_LEFT + f64::from(f32::from(self.line.width())),
            bottom: TEXT_TOP + ROW_HEIGHT * self.rows() as f64,
        }
    }

    fn text_height(&self) -> f64 {
        ROW_HEIGHT
    }

    fn default_character_width(&self) -> f64 {
        self.x(0, 1) - TEXT_LEFT
    }

    fn coords_at(&self, position: usize, assoc: Assoc) -> Option<ScrollRect> {
        self.source
            .is_char_boundary(position)
            .then(|| scroll_rect(self.rect(self.row_at(position, assoc), position..position)))
    }

    fn line_block_at(&self, position: usize) -> Option<VerticalLineBlock> {
        self.source
            .is_char_boundary(position)
            .then(|| VerticalLineBlock {
                from: 0,
                top: TEXT_TOP,
                bottom: self.content_bounds().bottom,
            })
    }

    fn hit_test(&self, x: f64, y: f64, _: Assoc) -> Option<VerticalHit> {
        self.hit(x, y)
    }
}

impl LineBoundaryGeometry for Layout {
    fn line_block_at(&self, position: usize) -> Option<LineBoundaryBlock> {
        self.source
            .is_char_boundary(position)
            .then(|| LineBoundaryBlock {
                range: 0..self.source.len(),
                kind: LineBoundaryBlockKind::Text {
                    widget_line_breaks: false,
                },
            })
    }

    fn line_wrapping(&self) -> bool {
        self.rows() > 1
    }

    fn coords_at(&self, position: usize) -> Option<ScrollRect> {
        VerticalGeometry::coords_at(self, position, Assoc::After)
    }

    fn editor_bounds(&self) -> ScrollRect {
        let bounds = self.content_bounds();
        ScrollRect {
            left: bounds.left - 2.,
            right: bounds.right + 2.,
            ..bounds
        }
    }

    fn text_direction_at(&self, _: usize) -> Direction {
        Direction::Ltr
    }

    fn hit_test(&self, x: f64, y: f64) -> Option<(usize, Assoc)> {
        self.hit(x, y).map(|hit| (hit.position, hit.assoc))
    }
}

impl VisualGeometry for Layout {
    fn move_vertical(
        &self,
        start: VisualCursor,
        direction: VisualDirection,
        distance: VerticalDistance,
    ) -> VisualCursor {
        if distance != VerticalDistance::Line {
            return start;
        }
        move_vertically(
            &self.source,
            start.as_caret(),
            direction == VisualDirection::Forward,
            None,
            self,
        )
        .map_or(start, VisualCursor::from_range)
    }

    fn line_boundary(&self, start: VisualCursor, direction: VisualDirection) -> VisualCursor {
        move_to_line_boundary(
            &self.source,
            start.as_caret(),
            direction == VisualDirection::Forward,
            true,
            self,
        )
        .map_or(start, VisualCursor::from_range)
    }

    fn line_block(&self, head: usize) -> Option<Range<usize>> {
        self.source
            .is_char_boundary(head)
            .then(|| 0..self.source.len())
    }

    fn unwrapped_line_boundary(
        &self,
        start: VisualCursor,
        direction: VisualDirection,
    ) -> Option<VisualCursor> {
        move_to_line_boundary(
            &self.source,
            start.as_caret(),
            direction == VisualDirection::Forward,
            false,
            self,
        )
        .map(VisualCursor::from_range)
    }
}

pub fn pixel(value: f64) -> Pixels {
    px(value as f32)
}
