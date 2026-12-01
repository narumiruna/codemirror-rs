use std::ops::Range;

use codemirror_rs::{
    Assoc, EditorSelection, SelectionRange, Text,
    commands::visual::{
        TextDirection, VerticalDistance, VisualCursor, VisualDirection, VisualGeometry,
    },
    view::{
        bidi::{BidiSpan, Direction, bidi_spans, move_by_char},
        selection_layers::{LayerRect, SelectionGeometry},
    },
};

use crate::layout::{Layout, ROW_HEIGHT, TEXT_LEFT, TEXT_TOP};

pub const SOURCE: &str = "a אבג z";

struct Cell {
    bytes: Range<usize>,
    edges: Range<f64>,
    level: u8,
}

impl Cell {
    fn rtl(&self) -> bool {
        self.level % 2 == 1
    }

    fn edge(&self, start: bool) -> f64 {
        if start != self.rtl() {
            self.edges.start
        } else {
            self.edges.end
        }
    }
}

/// Measured glyph cells for the probe's one unwrapped mixed-direction row.
/// This browser comparison uses one glyph per scalar. It does not model ligatures.
pub struct BidiRow {
    text: Text,
    order: Vec<BidiSpan>,
    cells: Vec<Cell>,
}

impl BidiRow {
    pub fn new(text: &Text, layout: &Layout) -> Self {
        let source = text.as_str();
        let order = bidi_spans(source, Direction::Ltr, &[]).unwrap();
        let mut glyphs: Vec<_> = layout
            .line
            .runs()
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| {
                (
                    glyph.index,
                    TEXT_LEFT + f64::from(f32::from(glyph.position.x)),
                )
            })
            .collect();
        assert_eq!(glyphs.len(), source.chars().count());
        glyphs.sort_by(|a, b| a.1.total_cmp(&b.1));
        let width = TEXT_LEFT + f64::from(f32::from(layout.line.width()));
        let mut cells = Vec::new();
        for (i, &(start, left)) in glyphs.iter().enumerate() {
            let len = source[start..].chars().next().unwrap().len_utf8();
            let right = glyphs.get(i + 1).map_or(width, |(_, x)| *x);
            assert!(left < right);
            let span = order
                .iter()
                .find(|span| span.from <= start && start < span.to)
                .unwrap();
            cells.push(Cell {
                bytes: start..start + len,
                edges: left..right,
                level: u8::try_from(span.level).unwrap(),
            });
        }
        let selection = cells
            .iter()
            .map(|cell| &source[cell.bytes.clone()])
            .collect::<String>();
        assert_eq!(selection, "a גבא z", "real glyph order");
        Self {
            text: text.clone(),
            order,
            cells,
        }
    }

    fn cell(&self, from: usize) -> &Cell {
        self.cells
            .iter()
            .find(|cell| cell.bytes.start == from)
            .unwrap()
    }

    pub fn sample_coordinates(&self) -> [f64; 5] {
        let target = self.cell(4); // The middle glyph of the RTL span.
        let previous = self.cell(6);
        let center = |cell: &Cell| (cell.edges.start + cell.edges.end) / 2.;
        [
            target.edges.start + (target.edges.end - target.edges.start) / 4.,
            center(target),
            center(previous),
            center(self.cell(2)),
            center(self.cell(8)),
        ]
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<SelectionRange> {
        if !(TEXT_TOP..TEXT_TOP + ROW_HEIGHT).contains(&y) {
            return None;
        }
        let cell = self.cells.iter().find(|cell| cell.edges.contains(&x))?;
        let start = (x < (cell.edges.start + cell.edges.end) / 2.) != cell.rtl();
        Some(EditorSelection::cursor(
            if start {
                cell.bytes.start
            } else {
                cell.bytes.end
            },
            Some(if start { Assoc::After } else { Assoc::Before }),
            Some(cell.level),
            None,
        ))
    }

    pub fn matches(&self, text: &Text) -> bool {
        &self.text == text
    }
}

impl SelectionGeometry for BidiRow {
    fn caret_rect(&mut self, position: usize, assoc: Assoc) -> Option<LayerRect> {
        let start = || {
            self.cells
                .iter()
                .find(|cell| cell.bytes.start == position)
                .map(|cell| cell.edge(true))
        };
        let end = || {
            self.cells
                .iter()
                .find(|cell| cell.bytes.end == position)
                .map(|cell| cell.edge(false))
        };
        let x = if assoc == Assoc::Before {
            end().or_else(start)
        } else {
            start().or_else(end)
        }?;
        Some(LayerRect {
            left: x,
            right: x,
            top: TEXT_TOP,
            bottom: TEXT_TOP + ROW_HEIGHT,
        })
    }

    fn selection_rects(&mut self, range: Range<usize>) -> Vec<LayerRect> {
        let mut rects: Vec<LayerRect> = Vec::new();
        for cell in self
            .cells
            .iter()
            .filter(|cell| range.contains(&cell.bytes.start))
        {
            if let Some(last) = rects
                .last_mut()
                .filter(|last| last.right == cell.edges.start)
            {
                last.right = cell.edges.end;
            } else {
                rects.push(LayerRect {
                    left: cell.edges.start,
                    right: cell.edges.end,
                    top: TEXT_TOP,
                    bottom: TEXT_TOP + ROW_HEIGHT,
                });
            }
        }
        rects
    }
}

impl VisualGeometry for BidiRow {
    fn move_vertical(
        &self,
        start: VisualCursor,
        _: VisualDirection,
        _: VerticalDistance,
    ) -> VisualCursor {
        start
    }

    fn line_boundary(&self, _: VisualCursor, direction: VisualDirection) -> VisualCursor {
        VisualCursor::new(if direction == VisualDirection::Forward {
            self.text.len()
        } else {
            0
        })
    }

    fn text_direction_at(&self, _: usize) -> Option<TextDirection> {
        Some(TextDirection::LeftToRight)
    }

    fn move_by_char(
        &self,
        start: VisualCursor,
        direction: VisualDirection,
        accept: Option<&mut dyn FnMut(&str) -> bool>,
    ) -> Option<VisualCursor> {
        let result = move_by_char(
            &self.text,
            start.as_caret(),
            direction == VisualDirection::Forward,
            |_| Ok((Direction::Ltr, self.order.clone())),
            accept,
        )
        .unwrap();
        Some(VisualCursor::from_range(result))
    }
}
