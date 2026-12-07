use super::{NativeEditor, num, rect};
use codemirror_state::{Assoc, EditError, MapMode, utf16::SelectionRange};
use codemirror_view::view::utf16::{
    CompositionInput, CompositionPhase, plan_composition_input, selection_layers::SelectionGeometry,
};
use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};
use std::ops::Range;

impl NativeEditor {
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        marked_selection: Option<Range<usize>>,
        marking: bool,
    ) -> Result<(), EditError> {
        let state = self.view.state().clone();
        if state.context().read_only()? {
            return Ok(());
        }
        let main = state.selection().main();
        let old_mark = self.marked_range();
        let r = range
            .or_else(|| old_mark.clone())
            .unwrap_or(main.from()..main.to());
        let text = state.to_text(&value.encode_utf16().collect::<Vec<_>>())?;
        let relative = marked_selection.unwrap_or(text.len()..text.len());
        if r.start > r.end
            || r.end > state.text().len()
            || relative.end > text.len()
            || relative.start > relative.end
        {
            return Err(EditError::InvalidRange);
        }
        let selection = Some(SelectionRange::new(
            r.start + relative.start,
            r.start + relative.end,
        ));
        if marking && old_mark.is_none() {
            self.host_signal("compositionstart");
        }
        let update = if marking || old_mark.is_some() {
            let Some(plan) = plan_composition_input(
                &state,
                CompositionInput {
                    range: r.clone(),
                    text: &text,
                    selection,
                    node: old_mark.clone(),
                    phase: if old_mark.is_some() {
                        CompositionPhase::Continue
                    } else {
                        CompositionPhase::Start
                    },
                },
            )?
            else {
                return Ok(());
            };
            Some(self.view.dispatch(&[plan.as_spec()])?)
        } else {
            self.view.apply_input(r.clone(), &text, selection)?
        };
        self.marked = None;
        if marking
            && let Some(update) = update
            && let (Some(start), Some(end)) = (
                update
                    .changes()
                    .map_pos(r.start, Assoc::Before, MapMode::Simple),
                update
                    .changes()
                    .map_pos(r.end, Assoc::After, MapMode::Simple),
            )
            && self.view.state().text().slice(start..end)? == text
        {
            self.marked = Some((self.view.state().snapshot_identity(), start..end));
        }
        if old_mark.is_some() && !marking {
            self.host_signal("compositionend");
        }
        Ok(())
    }
}
impl EntityInputHandler for NativeEditor {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let r = self.view.state().selection().main();
        Some(UTF16Selection {
            range: r.from()..r.to(),
            reversed: r.head() < r.anchor(),
        })
    }
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(String::from_utf16_lossy(
            &self.view.state().text().slice_units(r, &[10]).ok()?,
        ))
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range()
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            self.host_signal("compositionend");
        }
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.replace(r, s, None, false).is_ok() {
            cx.notify();
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.replace(r, s, sel, true).is_ok() {
            cx.notify();
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.view.document_top().is_none() || self.bounds != element {
            self.measure(element).ok()?;
        }
        let mut g = &self.view;
        let bounds = if r.is_empty() {
            g.coords_at_pos(r.start, Assoc::After)?
        } else {
            g.selection_rects(r).into_iter().next()?
        };
        Some(rect(bounds))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if self.view.document_top().is_none() {
            self.measure(self.bounds).ok()?;
        }
        self.view.pos_at_coords(num(p.x), num(p.y))
    }
}
