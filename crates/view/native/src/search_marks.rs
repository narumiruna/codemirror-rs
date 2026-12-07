//! Paint installed Search decorations on measured text cells, not the span
//! between logical carets. A bidi match can have several pieces on one row.
use super::Frame;
use codemirror_search::utf16::{highlight_search_matches, selection_match_decorations};
use codemirror_state::utf16::EditorState;
use codemirror_theme_one_dark::{
    MatchOutline, MatchPaint,
    utf16::{search_match_paint, selection_match_paint},
};
use codemirror_view::view::{
    ViewException,
    utf16::{EditorView, Viewport, display::geometry::CellKind, log_exception},
};
use gpui::{BorderStyle, Bounds, Window, fill, point, px, quad, rgba, size};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Marks {
    snapshot: Option<(EditorState, Viewport)>,
    find: Vec<(Range<usize>, bool)>,
    selection: Vec<Range<usize>>,
    find_style: [MatchPaint; 2],
    selection_style: [MatchPaint; 2],
}

impl Marks {
    pub(super) fn update(&mut self, view: &EditorView) {
        let state = view.state();
        let viewport = view.viewport();
        if self
            .snapshot
            .as_ref()
            .is_some_and(|(s, v)| s.same_snapshot(state) && v == viewport)
        {
            return;
        }
        let visible = viewport.visible_ranges();
        self.find.clear();
        match highlight_search_matches(state, visible) {
            Ok(hits) => self.find.extend(
                hits.into_iter()
                    .filter(|h| !h.range.is_empty())
                    .map(|h| (h.range, h.selected)),
            ),
            Err(e) => {
                log_exception(
                    state,
                    &ViewException::new(e.to_string()).with_context("search highlights"),
                );
            }
        }
        self.find.sort_unstable_by_key(|(r, _)| (r.start, r.end));
        self.find.dedup();
        self.selection.clear();
        match selection_match_decorations(state, visible) {
            Ok(hits) => self.selection.extend(hits.into_iter().map(|h| h.range)),
            Err(e) => {
                log_exception(
                    state,
                    &ViewException::new(format!("{e:?}")).with_context("selection matches"),
                );
            }
        }
        if !self.find.is_empty() {
            self.find_style = [false, true].map(|s| search_match_paint(state, s));
        }
        if !self.selection.is_empty() {
            self.selection_style = [false, true].map(|s| selection_match_paint(state, s));
        }
        self.snapshot = Some((state.clone(), viewport.clone()));
    }

    pub(super) fn paint(&self, frame: &Frame, [x, y]: [f64; 2], window: &mut Window) {
        if self.find.is_empty() && self.selection.is_empty() {
            return;
        }
        for row in frame.content.rows() {
            let mut cells = row
                .cells
                .iter()
                .map(|c| {
                    let find = self
                        .find
                        .partition_point(|(r, _)| r.start < c.range.end)
                        .checked_sub(1)
                        .filter(|&i| self.find[i].0.end > c.range.start);
                    let selection = self
                        .selection
                        .partition_point(|r| r.start < c.range.end)
                        .checked_sub(1)
                        .filter(|&i| self.selection[i].end > c.range.start);
                    let key = if c.kind == CellKind::Text {
                        (find, selection)
                    } else {
                        (None, None)
                    };
                    (key, c.x.clone())
                })
                .peekable();
            while let Some(((find, selection), mut span)) = cells.next() {
                while let Some((_, next)) =
                    cells.next_if(|(key, next)| *key == (find, selection) && span.end >= next.start)
                {
                    span.end = span.end.max(next.end);
                }
                let bounds = Bounds::new(
                    point(
                        px((x + span.start) as f32),
                        px((y + row.content_y.start) as f32),
                    ),
                    size(
                        px((span.end - span.start) as f32),
                        px((row.content_y.end - row.content_y.start) as f32),
                    ),
                );
                for style in find
                    .map(|i| self.find_style[usize::from(self.find[i].1)])
                    .into_iter()
                    .chain(selection.map(|_| self.selection_style[usize::from(find.is_some())]))
                {
                    if let Some(c) = style.background {
                        window.paint_quad(fill(bounds, rgba(c.rgba32())));
                    }
                    if let Some(MatchOutline::Solid(stroke)) = style.outline {
                        let w = px(stroke.width_px as f32);
                        window.paint_quad(quad(
                            bounds.dilate(w),
                            px(0.),
                            rgba(0),
                            w,
                            rgba(stroke.color.rgba32()),
                            BorderStyle::Solid,
                        ));
                    }
                }
            }
        }
    }
}
