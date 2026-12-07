use std::ops::Range;

use codemirror_rs::{
    Assoc, EditorSelection, EditorState,
    view::{
        input::{
            CompositionInput, CompositionPhase, ObservedInput, plan_composition_input,
            plan_observed_input,
        },
        selection_layers::SelectionGeometry,
    },
};
use gpui::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, size,
};

use crate::{
    PaintProbe,
    layout::{ROW_HEIGHT, pixel},
};

impl PaintProbe {
    fn input_state(&self, window: &Window) -> Option<&EditorState> {
        if let Some(find) = self
            .find
            .as_ref()
            .filter(|find| find.focus.is_focused(window))
        {
            Some(find.field_state())
        } else if self.typing && self.focus.is_focused(window) {
            Some(self.setup.view().state())
        } else {
            None
        }
    }

    pub fn composition_status(&self) -> String {
        let mark = self.marked.as_ref().map_or_else(
            || "-".into(),
            |mark| format!("{}..{}", mark.start, mark.end),
        );
        format!(" mark={mark}")
    }

    fn apply_composition(
        &mut self,
        replacement: Option<Range<usize>>,
        text: &str,
        marked_selection: Option<Range<usize>>,
        mark: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let state = self.setup.view().state();
        let Some(range) = replacement_range(state, replacement, self.marked.clone()) else {
            return false;
        };
        let at = range.start;
        let end = at + text.len();
        let selection = if let Some(selection) = marked_selection {
            let Some(local) = byte_range(text, selection) else {
                return false;
            };
            EditorSelection::range(at + local.start, at + local.end, None, None, None)
        } else {
            EditorSelection::range(end, end, None, None, None)
        };
        let phase = if self.marked.is_some() {
            CompositionPhase::Continue
        } else {
            CompositionPhase::Start
        };
        let Ok(Some(transaction)) = plan_composition_input(
            state,
            CompositionInput {
                range,
                text,
                selection: Some(selection),
                node: None,
                phase,
            },
        ) else {
            return false;
        };
        let now = self.started.elapsed();
        if mark
            && self.marked.is_none()
            && let Some(probe) = &mut self.completion
        {
            probe.composition_start();
        }
        let millis = u64::try_from(now.as_millis()).unwrap();
        self.setup
            .view_mut()
            .update(transaction.with_time(millis), (), |_| (None, ()))
            .unwrap();
        self.marked = (mark && !text.is_empty()).then_some(at..end);
        if self.marked.is_none()
            && let Some(probe) = &mut self.completion
        {
            probe.composition_end(now);
        }
        self.completion_after_event(cx);
        self.visual_selection = None;
        self.report(
            if mark { "preedit" } else { "commit" },
            &self.composition_status(),
        );
        true
    }
}

pub(super) fn byte_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    if range.start > range.end {
        return None;
    }
    let byte_at = |wanted| {
        let mut units = 0;
        for (at, ch) in text.char_indices() {
            if units == wanted {
                return Some(at);
            }
            units += ch.len_utf16();
            if units > wanted {
                return None;
            }
        }
        (units == wanted).then_some(text.len())
    };
    Some(byte_at(range.start)?..byte_at(range.end)?)
}

pub(super) fn utf16_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let start = text.get(..range.start)?.encode_utf16().count();
    Some(start..start + text.get(range)?.encode_utf16().count())
}

fn replacement_range(
    state: &EditorState,
    range: Option<Range<usize>>,
    marked: Option<Range<usize>>,
) -> Option<Range<usize>> {
    match range {
        Some(range) => byte_range(state.text().as_str(), range),
        None => Some(marked.unwrap_or_else(|| state.selection().main().range())),
    }
}

impl EntityInputHandler for PaintProbe {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let state = self.input_state(window)?;
        let range = byte_range(state.text().as_str(), range)?;
        *adjusted = None;
        Some(state.text().slice(range)?.to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let state = self.input_state(window)?;
        let selection = state.selection().main();
        Some(UTF16Selection {
            range: utf16_range(state.text().as_str(), selection.range())?,
            reversed: selection.anchor() > selection.head(),
        })
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let state = self.input_state(window)?;
        self.focus.is_focused(window).then_some(())?;
        utf16_range(state.text().as_str(), self.marked.clone()?)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            if let Some(probe) = &mut self.completion {
                probe.composition_end(self.started.elapsed());
                self.completion_after_event(cx);
            }
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.contains(['\r', '\n']) || self.input_state(window).is_none() {
            return;
        }
        let now = self.started.elapsed();
        if let Some(find) = self
            .find
            .as_mut()
            .filter(|find| find.focus.is_focused(window))
        {
            let range = match range {
                Some(range) => {
                    let Some(range) = byte_range(find.field_state().text().as_str(), range) else {
                        return;
                    };
                    Some(range)
                }
                None => None,
            };
            if find.insert(&mut self.setup, range, text, now) {
                let status = find.status(self.setup.view().state(), window, &self.focus);
                self.report(text, &status);
                cx.notify();
            }
            return;
        }
        if self.marked.is_some() {
            if self.apply_composition(range, text, None, false, cx) {
                cx.notify();
            }
            return;
        }
        if let Some(range) = range {
            let state = self.setup.view().state();
            let Some(range) = byte_range(state.text().as_str(), range) else {
                return;
            };
            let end = range.start + text.len();
            let Ok(Some(transaction)) = plan_observed_input(
                state,
                ObservedInput {
                    range,
                    text,
                    selection: Some(EditorSelection::range(end, end, None, None, None)),
                    atoms: &[],
                },
            ) else {
                return;
            };
            self.setup
                .view_mut()
                .update(transaction, (), |_| (None, ()))
                .unwrap();
        } else if !self.setup.insert_text(text, now, ()).unwrap() {
            return;
        }
        self.visual_selection = None;
        self.completion_after_event(cx);
        let completion = self
            .completion
            .as_ref()
            .map_or_else(String::new, |probe| probe.status());
        self.report("type", &format!(" inserted={text}{completion}"));
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.typing
            && self.focus.is_focused(window)
            && !text.contains(['\r', '\n'])
            && self.apply_composition(range, text, selection, true, cx)
        {
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let state = self.input_state(window)?;
        let range = byte_range(state.text().as_str(), range)?;
        let text = state.text().clone();
        let layout = self.layout.as_mut()?;
        if self.focus.is_focused(window) && layout.matches(&text) {
            let left = layout.caret_rect(range.start, Assoc::After)?;
            let right = layout.caret_rect(range.end, Assoc::After)?;
            Some(Bounds::new(
                point(pixel(left.left), pixel(left.top)),
                size(pixel((right.left - left.left).max(1.)), pixel(ROW_HEIGHT)),
            ))
        } else {
            None
        }
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let state = self.input_state(window)?;
        let text = state.text();
        let layout = self
            .layout
            .as_ref()
            .filter(|layout| self.focus.is_focused(window) && layout.matches(text))?;
        let at = layout
            .hit(
                f64::from(f32::from(position.x)),
                f64::from(f32::from(position.y)),
            )?
            .position;
        Some(text.as_str()[..at].encode_utf16().count())
    }

    fn text_length_utf16(&mut self, window: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(
            self.input_state(window)?
                .text()
                .as_str()
                .encode_utf16()
                .count(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_ranges_reject_a_split_surrogate_pair() {
        let text = "🦀 aé";
        assert_eq!(byte_range(text, 4..5), Some(6..8));
        assert_eq!(utf16_range(text, 6..8), Some(4..5));
        assert!(byte_range(text, 1..2).is_none());
        assert!(byte_range(text, 5..6).is_none());
        assert!(utf16_range(text, 0..3).is_none());
    }
}
