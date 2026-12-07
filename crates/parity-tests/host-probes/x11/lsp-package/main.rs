//! Real GPUI consumer of the extracted package. No file or link dispatcher.
mod commands;
mod layout;
mod managed_probe;
use codemirror_native_lsp_docs::{paint_document, text_style};
use codemirror_rs::lsp::documentation::{DocNode, DocSurface, render_fragment};
use gpui::{
    App, Application, Context, FocusHandle, KeyDownEvent, Render, Window, WindowOptions, div,
    prelude::*, px, rgb,
};
use std::rc::Rc;

fn scene_marker() -> gpui::Div {
    div().absolute().left(px(6.)).top(px(6.)).size(px(4.))
}

struct Links {
    root: FocusHandle,
    doc: DocNode,
}
impl Render for Links {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0xffffff))
            .p(px(12.))
            .text_size(px(18.))
            .track_focus(&self.root)
            .on_key_down(cx.listener(
                |_, e: &KeyDownEvent, w, cx| match e.keystroke.key.as_str() {
                    "tab" if e.keystroke.modifiers.shift => w.focus_prev(cx),
                    "tab" => w.focus_next(cx),
                    "f12" => cx.quit(),
                    _ => (),
                },
            ))
            .child(paint_document(
                "contract",
                &self.doc,
                Some(DocSurface::Completion),
                &|run, _| vec![text_style(run)],
                Some(Rc::new(|href, _, _| println!("activated={href}"))),
            ))
    }
}
fn main() {
    let mode = std::env::args().nth(1);
    Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            if mode.as_deref() == Some("--managed") {
                cx.open_window(WindowOptions::default(), |w, cx| {
                    w.set_window_title("codemirror-rs managed LSP probe");
                    cx.new(|cx| managed_probe::ManagedProbe::new(w, cx))
                })
                .unwrap();
            } else if mode.as_deref() == Some("--commands") {
                cx.open_window(WindowOptions::default(), |w, cx| {
                    w.set_window_title("packaged commands");
                    cx.new(|cx| commands::Commands::new(w, cx, true))
                })
                .unwrap();
            } else {
                cx.open_window(WindowOptions::default(), |w, cx| {
                    w.set_window_title("packaged documentation");
                    cx.new(|cx| {
                        let root = cx.focus_handle();
                        root.focus(w, cx);
                        Links {
                            root,
                            doc: render_fragment(
                                &include_str!("links.html")
                                    .trim()
                                    .encode_utf16()
                                    .collect::<Vec<_>>(),
                            ),
                        }
                    })
                })
                .unwrap();
            }
        },
    );
}
