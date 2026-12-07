//! Resolve a virtual paragraph window, then publish one stable viewport.
use super::*;
use codemirror_view::view::utf16::{ScrollAnchorAdjustment, ScrollAnchorGeometry, ScrollBlock};

impl NativeEditor {
    pub(super) fn measure(&mut self, bounds: Bounds<Pixels>) -> Result<(), EditError> {
        let width = f32::from(bounds.size.width);
        let height = num(bounds.size.height);
        let state = self.view.state().clone();
        let reuse = self.bounds.size.width == bounds.size.width;
        let old_client = num(self.bounds.size.height);
        self.bounds = bounds;
        let previous = self.frame.take();
        let old_content = previous.as_ref().map(|f| f.content.clone());
        if let Some(f) = &previous
            && f.content.matches(&state)
        {
            // Wheel input may have moved the scroller since the last frame.
            sample(&mut self.view, f, self.scroll, old_client);
        }
        let request = self.view.take_scroll_request();
        let targets = match request {
            Some(ScrollRequest::Reveal(t)) => vec![t.range.from(), t.range.to()],
            _ => vec![],
        };
        let mut previous = previous;
        let mut rebuilt = false;
        loop {
            let y = self.scroll..self.scroll + height;
            let frame = if previous.as_ref().is_some_and(|f| {
                reuse && request.is_none() && f.content.matches(&state) && f.covers(y.clone())
            }) {
                previous.take().unwrap()
            } else {
                rebuilt = true;
                self.shaper
                    .build_window(&state, state.facet(&DECORATIONS)?, width, y, &targets)?
            };
            let idle_measurement = previous.take().is_some_and(|old| {
                reuse
                    && !old.content.matches(&state)
                    && old.text.same_node(state.text())
                    && !old.measured_lines_changed(&frame)
            });
            let max = (frame.content.height() - height).max(0.);
            self.view.place_content(&frame.content, self.origin())?;
            match request {
                Some(ScrollRequest::Reveal(target)) => {
                    let scroller = FixedScroller {
                        clip: ScrollRect {
                            left: num(bounds.left()),
                            top: num(bounds.top()),
                            right: num(bounds.right()),
                            bottom: num(bounds.bottom()),
                        },
                        offset_width: width.into(),
                        offset_height: height,
                        scale_x: 1.,
                        scale_y: 1.,
                        scroll_x: false,
                        scroll_y: max > 0.,
                        direction: *state.facet(&TEXT_DIRECTION)?,
                    };
                    if let Some(delta) = target.plan_reveal(state.text(), scroller, |at, side| {
                        self.view.coords_at_pos(at, side).map(|r| ScrollRect {
                            left: r.left,
                            right: r.right,
                            top: r.top,
                            bottom: r.bottom,
                        })
                    }) {
                        self.scroll += delta.y;
                    }
                }
                Some(ScrollRequest::Restore(snapshot)) => {
                    if let Some(p) = snapshot.plan_restore(state.text(), |at| {
                        self.view.line_block_at(at).map(|b| b.y.start)
                    }) {
                        self.scroll = p.y;
                    }
                }
                None => {
                    let lines = frame.content.lines();
                    match self.view.take_scroll_anchor_adjustment(
                        1.,
                        frame.content.height(),
                        |at| {
                            lines
                                .get(lines.partition_point(|l| l.range.end < at))
                                .map(|l| l.y.start)
                        },
                    ) {
                        Some(ScrollAnchorAdjustment::By(dy)) if !idle_measurement => {
                            self.scroll += dy
                        }
                        Some(ScrollAnchorAdjustment::ToBottom) => self.scroll = max,
                        _ => {}
                    }
                }
            }
            self.scroll = self.scroll.clamp(0., max);
            sample(&mut self.view, &frame, self.scroll, height);
            if !frame.covers(self.scroll..self.scroll + height) {
                // A distant reveal, a height correction, or clamping after an
                // edit can expose another gap. Measure it before hit testing.
                continue;
            }
            let viewport = visible(&frame, state.text(), self.scroll..self.scroll + height)?;
            self.view.set_measured_layout(
                viewport,
                ViewMeasurements {
                    scroller_size: [width.into(), height],
                    content_width: width.into(),
                    scale: [1., 1.],
                    vertical_padding: [0.; 2],
                    block_heights_changed: rebuilt
                        && old_content
                            .as_ref()
                            .is_some_and(|old| heights(old).ne(heights(&frame.content))),
                    text_metrics_changed: false,
                },
            )?;
            self.view.place_content(&frame.content, self.origin())?;
            self.search_marks.update(&self.view);
            self.frame = Some(frame);
            return Ok(());
        }
    }
}

fn heights(
    content: &codemirror_view::view::utf16::display::geometry::MeasuredContent,
) -> impl Iterator<Item = f64> + '_ {
    content
        .lines()
        .iter()
        .flat_map(|l| l.parts.iter().map(|b| b.y.end - b.y.start))
}

fn sample(view: &mut EditorView, frame: &Frame, scroll: f64, height: f64) {
    let lines = frame.content.lines();
    let block = |y| {
        let l = &lines[lines.partition_point(|l| l.y.end <= y).min(lines.len() - 1)];
        ScrollBlock {
            from: l.range.start,
            top: l.y.start,
        }
    };
    let first = block(scroll);
    view.capture_scroll_anchor(
        ScrollAnchorGeometry {
            scroll_top: scroll,
            scroll_height: frame.content.height(),
            client_height: height,
            scale_y: 1.,
            height_map_height: frame.content.height(),
            padding_top: 0.,
            viewport_from: first.from,
            first_viewport_block: first,
        },
        |y| Some(block(y)),
    );
}
