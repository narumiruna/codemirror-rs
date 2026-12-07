use codemirror_state::utf16::Text;
use std::sync::Arc;
use std::{collections::BTreeMap, ops::Range, rc::Rc};

use super::Widget;
use codemirror_state::Assoc;
use codemirror_state::{EditError, utf16::EditorState};
use codemirror_view::view::utf16::decorations::DecorationKind;
use codemirror_view::view::utf16::display::geometry::CellKind;
use codemirror_view::view::utf16::{
    decorations::{Decoration, DecorationSet},
    display::{
        DisplayBlock, DisplayBlockKind, DisplayRun,
        blocks::BlockInfo,
        geometry::{MeasuredContent, VisualCell, VisualRow},
        plan_display,
    },
};
#[cfg(test)]
mod height_tests;
mod paragraph;
#[cfg(test)]
mod tests;
use parley::{
    Alignment, AlignmentOptions, BaseDirection, FontContext, FontFamily, InlineBox, InlineBoxKind,
    Layout, LayoutContext, LineHeight, PositionedLayoutItem, StyleProperty, VerticalAlign,
};

#[derive(Clone)]
pub struct TextStyle {
    pub family: String,
    pub size: f32,
    pub line_height: f32,
}

struct Paragraph {
    text: String,
    boxes: Vec<InlineBox>,
    width: f32,
    layout: Rc<Layout<()>>,
}
pub(crate) struct Shaper {
    fonts: FontContext,
    context: LayoutContext<()>,
    cache: BTreeMap<usize, Paragraph>,
    measured: BTreeMap<usize, f32>,
    index: Option<BlockIndex>,
    width: f32,
    pub style: TextStyle,
    direction: codemirror_view::view::bidi::Direction,
}

struct BlockIndex {
    text: Text,
    sets: Arc<Vec<DecorationSet<Widget>>>,
    blocks: Rc<[DisplayBlock<Widget>]>,
}

type WidgetPlacement = (Range<usize>, Decoration<Widget>, [f32; 4]);

pub(crate) struct Frame {
    pub content: MeasuredContent,
    pub text: Text,
    gaps: Vec<Range<f64>>,
    pub lines: Vec<(f32, Rc<Layout<()>>)>,
    pub widgets: Vec<WidgetPlacement>,
}

impl Shaper {
    pub fn new(style: TextStyle) -> Self {
        Self {
            fonts: FontContext::new(),
            context: LayoutContext::new(),
            cache: BTreeMap::new(),
            measured: BTreeMap::new(),
            index: None,
            width: 0.,
            direction: codemirror_view::view::bidi::Direction::Ltr,
            style,
        }
    }
    #[cfg(test)]
    pub fn build(
        &mut self,
        state: &EditorState,
        sets: &[DecorationSet<Widget>],
        width: f32,
    ) -> Result<Frame, EditError> {
        self.build_window(
            state,
            Arc::new(sets.to_vec()),
            width,
            0.0..f64::INFINITY,
            &[],
        )
    }

    pub fn build_window(
        &mut self,
        state: &EditorState,
        sets: Arc<Vec<DecorationSet<Widget>>>,
        width: f32,
        viewport: Range<f64>,
        targets: &[usize],
    ) -> Result<Frame, EditError> {
        if !width.is_finite()
            || width < 0.
            || ![self.style.size, self.style.line_height]
                .into_iter()
                .all(|s| s.is_finite() && s > 0.)
        {
            return Err(EditError::InvalidRange);
        }
        let direction = *state.facet(&super::TEXT_DIRECTION)?;
        if direction != self.direction {
            self.direction = direction;
            self.cache.clear();
            self.measured.clear();
        }
        let unchanged = self
            .index
            .as_ref()
            .is_some_and(|i| i.text.same_node(state.text()) && Arc::ptr_eq(&sets, &i.sets));
        if !unchanged {
            let blocks = plan_display(state.text(), &sets)?.into();
            self.index = Some(BlockIndex {
                text: state.text().clone(),
                sets,
                blocks,
            });
        }
        if !unchanged || self.width != width {
            self.measured.clear();
            self.width = width;
        }
        let blocks = self.index.as_ref().unwrap().blocks.clone();
        let mut previous = std::mem::take(&mut self.cache);
        let mut gaps: Vec<Range<f64>> = vec![];
        // Keep the nearby paragraphs ready for wheel input without allocating
        // glyph runs and visual cells for the rest of the document.
        let apron = 1000.;
        let render = viewport.start - apron..viewport.end + apron;
        let mut parts = vec![];
        let mut rows = vec![];
        let mut lines = vec![];
        let mut widgets = vec![];
        let mut top = 0.;
        for (index, block) in blocks.iter().enumerate() {
            let range = block.range.clone();
            let start = top;
            let placement = if let DisplayBlockKind::Widget(d) = &block.kind {
                d.block_placement()
            } else {
                None
            };
            let estimate = match &block.kind {
                DisplayBlockKind::Widget(d) => {
                    self.measured.get(&index).copied().unwrap_or_else(|| {
                        d.widget_value()
                            .map_or(0., |w| w.estimated_height(self.style.line_height))
                    })
                }
                DisplayBlockKind::Line(runs) => {
                    self.measured.get(&index).copied().unwrap_or_else(|| {
                        let units: usize = runs
                            .iter()
                            .map(|run| match run {
                                DisplayRun::Text(r) => r.len(),
                                DisplayRun::Widget { .. } => 1,
                            })
                            .sum();
                        let columns = (width / (self.style.size * 0.6)).floor().max(1.) as usize;
                        units.div_ceil(columns).max(1) as f32 * self.style.line_height
                    })
                }
            };
            if (f64::from(top + estimate) < render.start || f64::from(top) > render.end)
                && !targets
                    .iter()
                    .any(|pos| (range.start..=range.end).contains(pos))
            {
                top += estimate;
                if let Some(gap) = gaps.last_mut().filter(|g| g.end == f64::from(start)) {
                    gap.end = top.into();
                } else {
                    gaps.push(start.into()..top.into());
                }
            } else {
                match &block.kind {
                    DisplayBlockKind::Widget(d) => {
                        let [w, h] = widget_size(d, width)?;
                        self.measured.insert(index, h);
                        rows.push(VisualRow {
                            start: block.range.start,
                            y: f64::from(top)..f64::from(top + h),
                            content_y: f64::from(top)..f64::from(top + h),
                            cells: vec![VisualCell {
                                range: block.range.clone(),
                                x: 0.0..w.into(),
                                kind: CellKind::Widget,
                                rtl: false,
                            }],
                        });
                        widgets.push((range.clone(), d.clone(), [0., top, w, h]));
                        top += h;
                    }
                    DisplayBlockKind::Line(runs) => {
                        let shaped =
                            self.shape_line(state, runs, width, previous.remove(&index))?;
                        shaped.append_rows(range.start, top, &mut rows, &mut widgets);
                        let p = shaped.paragraph;
                        lines.push((top, p.layout.clone()));
                        top += p.layout.height();
                        self.measured.insert(index, p.layout.height());
                        self.cache.insert(index, p);
                    }
                }
            }
            parts.push((
                BlockInfo {
                    range,
                    y: start.into()..top.into(),
                    widget: placement,
                },
                block.break_after,
            ));
        }
        Ok(Frame {
            content: MeasuredContent::windowed(state, rows, parts)?,
            text: state.text().clone(),
            gaps,
            lines,
            widgets,
        })
    }
}
impl Frame {
    /// A decoration change can change only an offscreen estimate. The pinned
    /// measure loop does not apply anchor compensation in an otherwise idle
    /// measurement. Compare overlapping, actually rendered line groups.
    pub fn measured_lines_changed(&self, next: &Self) -> bool {
        let line_at = |f: &Self, at: usize| {
            let lines = f.content.lines();
            lines
                .get(lines.partition_point(|l| l.range.end < at))
                .map(|l| (l.range.clone(), l.y.clone()))
        };
        self.content.rows().iter().any(|row| {
            let (Some((before, y0)), Some((after, y1))) =
                (line_at(self, row.start), line_at(next, row.start))
            else {
                return true;
            };
            self.covers(y0.clone())
                && next.covers(y1.clone())
                && (before != after || y0.end - y0.start != y1.end - y1.start)
        })
    }

    pub(crate) fn covers(&self, y: Range<f64>) -> bool {
        !self
            .gaps
            .iter()
            .any(|gap| gap.end > y.start && gap.start < y.end)
    }
}

fn widget_size(d: &Decoration<Widget>, width: f32) -> Result<[f32; 2], EditError> {
    let size = d.widget_value().map_or([0.; 2], |w| w.measure(width));
    if size.iter().all(|s| s.is_finite() && *s >= 0.) {
        Ok(size)
    } else {
        Err(EditError::InvalidRange)
    }
}

pub(crate) fn visible(
    frame: &Frame,
    text: &codemirror_state::utf16::Text,
    y: Range<f64>,
) -> Result<codemirror_view::view::utf16::Viewport, EditError> {
    let rows = frame.content.rows();
    if rows.is_empty() || y.is_empty() {
        let lines = frame.content.lines();
        let pos = lines[lines
            .partition_point(|l| l.y.end <= y.start)
            .min(lines.len() - 1)]
        .range
        .start;
        return codemirror_view::view::utf16::Viewport::new(text, pos..pos, []);
    }
    let start = rows
        .partition_point(|r| r.y.end <= y.start)
        .min(rows.len() - 1);
    let end = rows
        .partition_point(|r| r.y.start < y.end)
        .max(start + 1)
        .min(rows.len());
    let mut span = rows[start].start..rows[start].start;
    let mut visible = vec![];
    for row in &rows[start..end] {
        span.start = span.start.min(row.start);
        span.end = span.end.max(row.start);
        for cell in &row.cells {
            span.end = span.end.max(cell.range.end);
            if cell.kind == CellKind::Text {
                visible.push(cell.range.clone());
            }
        }
    }
    let lines = frame.content.lines();
    for line in &lines[lines.partition_point(|l| l.range.end < span.start)
        ..lines.partition_point(|l| l.range.end < span.end)]
    {
        visible.push(line.range.end..line.range.end + 1);
    }
    visible.sort_unstable_by_key(|r| r.start);
    let mut merged = Vec::<Range<usize>>::new();
    for r in visible {
        if let Some(last) = merged.last_mut().filter(|last| last.end >= r.start) {
            last.end = last.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    codemirror_view::view::utf16::Viewport::new(text, span, merged)
}
