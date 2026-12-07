use crate::line_field::LineField;
use codemirror_rs::{
    EditorState, Transaction,
    search::{GotoLineDialog, OpenGotoLine, open_goto_line},
    setup::{SetupEditor, SetupHostAction, basic_setup},
    view::{
        FixedScroller, ScrollRect,
        bidi::Direction,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        panels::{DialogContent, get_dialog},
    },
};
use gpui::{
    Bounds, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, MouseButton, Pixels, Render,
    ScrollHandle, Window, div, point, prelude::*, px, rgb,
};
use std::time::Instant;

pub struct GotoProbe {
    editor: SetupEditor<()>,
    focus: FocusHandle,
    scroller: ScrollHandle,
    started: Instant,
    dialog: Option<(GotoLineDialog, Entity<LineField>)>,
    initial: bool,
    event: &'static str,
}

fn rect(b: Bounds<Pixels>) -> ScrollRect {
    let f = |p: Pixels| f64::from(f32::from(p));
    ScrollRect {
        left: f(b.left()),
        top: f(b.top()),
        right: f(b.right()),
        bottom: f(b.bottom()),
    }
}
impl GotoProbe {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let source = (1..=50)
            .map(|n| format!("🦀row {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            editor: basic_setup(EditorState::new(source), KeyPlatform::Linux).unwrap(),
            focus,
            scroller: ScrollHandle::new(),
            started: Instant::now(),
            dialog: None,
            initial: true,
            event: "initial",
        }
    }
    fn dispatch(&mut self, tx: Transaction) {
        self.editor
            .view_mut()
            .update(tx, (), |_| (None, ()))
            .unwrap();
    }
    fn open(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        match open_goto_line(self.editor.view().state()) {
            OpenGotoLine::SelectInput(id) => {
                let Some((dialog, field)) = &self.dialog else {
                    return;
                };
                if dialog.id() == id {
                    field.update(cx, |f, cx| {
                        f.select_all(cx);
                        f.focus.focus(win, cx);
                    });
                }
            }
            OpenGotoLine::Open(model, tx) => {
                self.dispatch(tx);
                let Some(dialog) = get_dialog(self.editor.view().state(), "cm-goto-line") else {
                    return;
                };
                let DialogContent::Prompt {
                    input: Some(input), ..
                } = &dialog.config().content
                else {
                    return;
                };
                let field = cx.new(|cx| LineField::new(&input.value, cx));
                field.read(cx).focus.clone().focus(win, cx);
                self.dialog = Some((model, field));
            }
        }
        self.event = "open";
        cx.notify();
    }
    fn finish(&mut self, submit: bool, win: &mut Window, cx: &mut Context<Self>) {
        let Some((model, field)) = &self.dialog else {
            return;
        };
        let value = submit.then(|| field.read(cx).value());
        if let Some(tx) = model.finish(self.editor.view().state(), value) {
            self.dispatch(tx);
        }
        if get_dialog(self.editor.view().state(), "cm-goto-line").is_some() {
            return;
        }
        self.dialog = None;
        self.focus.focus(win, cx);
        if let Some(target) = self.editor.view_mut().take_scroll_target() {
            let text = self.editor.view().state().text();
            let clip = rect(self.scroller.bounds());
            let offset = self.scroller.offset();
            let scroller = FixedScroller {
                clip,
                offset_width: clip.right - clip.left,
                offset_height: clip.bottom - clip.top,
                scale_x: 1.,
                scale_y: 1.,
                scroll_x: false,
                scroll_y: true,
                direction: Direction::Ltr,
            };
            if let Some(delta) = target.plan_reveal(text, scroller, |at, _| {
                let line = text.line_at(at)?;
                let mut b = self.scroller.bounds_for_item(line.number - 1)?;
                b.origin += offset;
                Some(rect(b))
            }) {
                self.scroller.set_offset(point(
                    offset.x,
                    (offset.y - px(delta.y as f32)).clamp(-self.scroller.max_offset().y, px(0.)),
                ));
            }
        }
        self.event = if submit { "submit" } else { "cancel" };
        cx.notify();
    }
    fn report(&self, win: &Window, cx: &Context<Self>) {
        let state = self.editor.view().state();
        let at = state.selection().main().head();
        let row = state.text().line_at(at).unwrap();
        let col = state
            .text()
            .slice(row.range.start..at)
            .unwrap()
            .encode_utf16()
            .count();
        let (value, range, field) =
            self.dialog
                .as_ref()
                .map_or(("-", String::from("-"), false), |(_, field)| {
                    let field = field.read(cx);
                    (
                        field.value(),
                        format!("{:?}", field.selection()),
                        field.focus.is_focused(win),
                    )
                });
        let focus = if field {
            "field"
        } else if self.focus.is_focused(win) {
            "editor"
        } else {
            "other"
        };
        let clip = self.scroller.bounds();
        let offset = self.scroller.offset().y;
        let mut visible = (0..state.text().line_count())
            .filter(|&ix| {
                self.scroller.bounds_for_item(ix).is_some_and(|b| {
                    b.bottom() + offset > clip.top() + px(1.)
                        && b.top() + offset < clip.bottom() - px(1.)
                })
            })
            .map(|ix| ix + 1);
        let first = visible.next().expect("measured document rows");
        println!(
            "goto={} focus={focus} input={value} range={range} line={} col={col} visible={first}..{}",
            self.event,
            row.number,
            visible.last().unwrap_or(first)
        );
    }
    fn key(&mut self, e: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let name = match k.key.as_str() {
            "f12" => {
                cx.quit();
                return;
            }
            "f1" => {
                self.report(win, cx);
                return;
            }
            "enter" => "Enter",
            "escape" => "Escape",
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "backspace" => "Backspace",
            "delete" => "Delete",
            "home" => "Home",
            "end" => "End",
            v => v,
        };
        let event = KeyEvent::new(
            name,
            KeyModifiers {
                control: m.control,
                alt: m.alt,
                shift: m.shift,
                meta: m.platform,
            },
        );
        if let Some((_, field)) = &self.dialog {
            if name == "Enter" || name == "Escape" {
                self.finish(name == "Enter", win, cx);
            } else if !field.update(cx, |field, cx| field.key(event, cx)) {
                self.event = "input";
                return;
            }
        } else {
            let result = self
                .editor
                .key_event_with(event, self.started.elapsed(), (), Default::default())
                .unwrap();
            if result.host_action == Some(SetupHostAction::OpenGotoLine) {
                self.open(win, cx);
            } else if !result.key.handled {
                return;
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}
impl Render for GotoProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.initial) {
            println!("goto-ready");
        }
        let state = self.editor.view().state();
        let at = state.selection().main().head();
        let rows = (1..=state.text().line_count()).map(|n| {
            let line = state.text().line(n).unwrap();
            let mut row = div().flex().h(px(24.)).flex_shrink_0();
            if line.range.contains(&at) || line.range.end == at {
                let (before, after) = line.text.split_at(at - line.range.start);
                row = row
                    .child(before.to_owned())
                    .child(div().border_l_1().child(after.to_owned()));
            } else {
                row = row.child(line.text.to_owned());
            }
            row
        });
        let scroller = div()
            .id("goto-document")
            .track_focus(&self.focus)
            .w(px(400.))
            .h(px(120.))
            .overflow_y_scroll()
            .track_scroll(&self.scroller)
            .children(rows);
        let mut root = div()
            .relative()
            .size_full()
            .pt(px(24.))
            .bg(rgb(0xffffff))
            .on_key_down(cx.listener(Self::key))
            .child(scroller);
        if let Some((_, field)) = &self.dialog
            && let Some(d) = get_dialog(state, "cm-goto-line")
            && let DialogContent::Prompt {
                label,
                submit_label,
                ..
            } = &d.config().content
        {
            root = root.child(
                div()
                    .flex()
                    .gap(px(6.))
                    .bg(rgb(0xeaeaea))
                    .child(label.clone())
                    .child(field.clone())
                    .child(
                        div()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|v, _, w, cx| v.finish(true, w, cx)),
                            )
                            .child(submit_label.clone()),
                    ),
            );
        }
        root.child(super::scene_marker())
    }
}
