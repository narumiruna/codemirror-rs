//! A native single-line control. Platform ranges are UTF-16; its editor uses bytes.
use crate::{
    layout::{Layout, ROW_HEIGHT, TEXT_LEFT, TEXT_TOP, pixel},
    platform_text::{byte_range, utf16_range},
};
use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Transaction,
    setup::{SetupEditor, minimal_setup},
    view::{
        keymap::{KeyEvent, KeyPlatform},
        selection_layers::SelectionGeometry,
    },
};
use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, FocusHandle, IntoElement, Pixels,
    Point, Render, TextRun, UTF16Selection, Window, canvas, div, fill, point, prelude::*, px, rgb,
    size,
};
use std::{ops::Range, time::Instant};

pub struct LineField {
    pub focus: FocusHandle,
    setup: SetupEditor<()>,
    started: Instant,
    marked: Option<Range<usize>>,
    layout: Option<Layout>,
    bounds: Bounds<Pixels>,
}

impl LineField {
    pub fn new(value: &str, cx: &mut Context<Self>) -> Self {
        let mut field = Self {
            focus: cx.focus_handle(),
            setup: minimal_setup(EditorState::new(value), KeyPlatform::Linux),
            started: Instant::now(),
            marked: None,
            layout: None,
            bounds: Bounds::default(),
        };
        field.select_all(cx);
        field
    }
    fn state(&self) -> &EditorState {
        self.setup.view().state()
    }
    pub fn value(&self) -> &str {
        self.state().text().as_str()
    }
    pub fn selection(&self) -> Range<usize> {
        utf16_range(self.value(), self.state().selection().main().range()).unwrap()
    }
    fn dispatch(&mut self, tx: Transaction, cx: &mut Context<Self>) {
        self.setup
            .view_mut()
            .update(tx, (), |_| (None, ()))
            .unwrap();
        cx.notify();
    }
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.marked = None;
        self.dispatch(
            Transaction::default().with_selection(EditorSelection::single(0, self.value().len())),
            cx,
        );
    }
    pub fn key(&mut self, key: KeyEvent<'_>, cx: &mut Context<Self>) -> bool {
        let handled = self
            .setup
            .key_event(key, self.started.elapsed(), ())
            .unwrap()
            .0
            .handled;
        if handled {
            self.marked = None;
            cx.notify();
        }
        handled
    }
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        mark: bool,
        cx: &mut Context<Self>,
    ) {
        if text.contains(['\n', '\r']) {
            return;
        }
        let range = match range {
            Some(range) => {
                let Some(bytes) = byte_range(self.value(), range) else {
                    return;
                };
                bytes
            }
            None => self
                .marked
                .clone()
                .unwrap_or_else(|| self.state().selection().main().range()),
        };
        let selection = match selection {
            Some(sel) => {
                let Some(bytes) = byte_range(text, sel) else {
                    return;
                };
                bytes
            }
            None => text.len()..text.len(),
        };
        let at = range.start;
        self.marked = (mark && !text.is_empty()).then_some(at..at + text.len());
        self.dispatch(
            Transaction::new(ChangeSet::single(Change::new(range, text)).unwrap()).with_selection(
                EditorSelection::single(at + selection.start, at + selection.end),
            ),
            cx,
        );
    }
}
impl EntityInputHandler for LineField {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let sel = self.state().selection().main();
        Some(UTF16Selection {
            range: self.selection(),
            reversed: sel.anchor() > sel.head(),
        })
    }
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.value()
            .get(byte_range(self.value(), r)?)
            .map(str::to_owned)
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        utf16_range(self.value(), self.marked.clone()?)
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(r, s, None, false, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(r, s, sel, true, cx);
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        b: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = byte_range(self.value(), r)?;
        let l = self.layout.as_mut()?;
        let start = l.caret_rect(r.start, Assoc::After)?.left - TEXT_LEFT;
        let end = l.caret_rect(r.end, Assoc::After)?.left - TEXT_LEFT;
        Some(Bounds::new(
            point(b.left() + pixel(start), b.top()),
            size(pixel((end - start).max(1.)), pixel(ROW_HEIGHT)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let pos = self
            .layout
            .as_ref()?
            .hit(
                TEXT_LEFT + f64::from(f32::from(p.x - self.bounds.left())),
                TEXT_TOP,
            )?
            .position;
        Some(self.value().get(..pos)?.encode_utf16().count())
    }
}
impl Render for LineField {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.state().text().clone();
        let run = TextRun {
            len: text.len(),
            font: gpui::font("DejaVu Sans Mono"),
            color: rgb(0).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let mut layout = Layout::new(win, &text, &[run], false);
        let sel = self.state().selection().main().range();
        let left = pixel(layout.caret_rect(sel.start, Assoc::After).unwrap().left - TEXT_LEFT);
        let right = pixel(layout.caret_rect(sel.end, Assoc::After).unwrap().left - TEXT_LEFT);
        let line = layout.line.clone();
        self.layout = Some(layout);
        let entity = cx.entity();
        let focus = self.focus.clone();
        div().track_focus(&self.focus).bg(rgb(0xffffff)).child(
            canvas(
                |_, _, _| (),
                move |bounds, (), win, cx| {
                    entity.update(cx, |field, _| field.bounds = bounds);
                    win.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    win.paint_quad(fill(
                        Bounds::new(
                            point(bounds.left() + left, bounds.top()),
                            size((right - left).max(px(1.)), bounds.size.height),
                        ),
                        rgb(if left == right { 0 } else { 0x87bbff }),
                    ));
                    line.paint(
                        bounds.origin,
                        pixel(ROW_HEIGHT),
                        gpui::TextAlign::Left,
                        None,
                        win,
                        cx,
                    )
                    .unwrap();
                },
            )
            .w(px(160.))
            .h(pixel(ROW_HEIGHT)),
        )
    }
}
