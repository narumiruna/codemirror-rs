//! Public consumer test. Run under a private Xvfb (see view-layout/README.md).
use codemirror_native_view::{
    DECORATIONS, MountedWidget, NativeEditor, NativeWidget, TextStyle, Widget,
};
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
    UnitRange,
};
use codemirror_view::view::utf16::{
    EditorView,
    decorations::{Decoration, DecorationSet, ReplaceSpec},
    selection_layers::draw_selection,
};
use gpui::{
    AnyElement, App, Application, Context, Entity, EntityInputHandler, Focusable, Window,
    WindowOptions, div, prelude::*, px, rgb,
};
use std::{
    any::Any,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};

#[derive(Default)]
struct Counts {
    mounts: AtomicUsize,
    updates: AtomicUsize,
    drops: AtomicUsize,
}
struct Badge(Arc<Counts>, f32);
struct Body(Arc<Counts>);
impl NativeWidget for Badge {
    fn measure(&self, _: f32) -> [f32; 2] {
        [self.1, 12.]
    }
    fn mount(&self, _: &mut Window, _: &mut App) -> Option<Box<dyn MountedWidget>> {
        self.0.mounts.fetch_add(1, SeqCst);
        Some(Box::new(Body(self.0.clone())))
    }
}
impl MountedWidget for Body {
    fn element(&mut self, _: &mut Window, _: &mut App) -> AnyElement {
        div().size_full().bg(rgb(0x167d52)).into_any_element()
    }
    fn update(&mut self, next: &dyn NativeWidget, _: &mut Window, _: &mut App) -> bool {
        assert!((next as &dyn Any).is::<Badge>());
        self.0.updates.fetch_add(1, SeqCst);
        true
    }
}
impl Drop for Body {
    fn drop(&mut self) {
        self.0.drops.fetch_add(1, SeqCst);
    }
}
fn badge(text: &Text, c: &Arc<Counts>, width: f32) -> Extension {
    let replace = Decoration::replace(
        Some(Widget::new(Badge(c.clone(), width))),
        ReplaceSpec::default(),
    );
    DECORATIONS.of(DecorationSet::new(text, vec![UnitRange::new(0, 2, replace)], false).unwrap())
}
struct Consumer {
    editor: Entity<NativeEditor>,
    slot: Compartment,
    counts: Arc<Counts>,
    phase: u8,
}
impl Consumer {
    fn next(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).view.content_height().is_none() {
            return;
        }
        self.editor.update(cx, |e, cx| match self.phase {
            0 => {
                assert_eq!(self.counts.mounts.load(SeqCst), 1);
                assert!(e.view.coords_for_char(0).is_none());
                assert_eq!(e.view.coords_for_char(2).unwrap().left, 20.);
                // Call the public GPUI input interface as a platform adapter would.
                e.replace_and_mark_text_in_range(None, "´", Some(1..1), w, cx);
                assert_eq!(e.marked_text_range(w, cx), Some(2..3));
                e.replace_text_in_range(None, "猫", w, cx);
                assert!(e.marked_text_range(w, cx).is_none());
                assert_eq!(
                    e.text_for_range(0..3, &mut None, w, cx).as_deref(),
                    Some("🐾猫")
                );
                assert_eq!(e.selected_text_range(false, w, cx).unwrap().range, 3..3);
                let change = self
                    .slot
                    .reconfigure(badge(e.view.state().text(), &self.counts, 36.));
                e.view
                    .dispatch(&[TransactionSpec {
                        effects: &[change],
                        ..Default::default()
                    }])
                    .unwrap();
                cx.notify();
            }
            1 => {
                assert_eq!(self.counts.mounts.load(SeqCst), 1);
                assert_eq!(self.counts.updates.load(SeqCst), 1);
                assert_eq!(e.view.coords_for_char(2).unwrap().left, 36.);
                e.view
                    .dispatch(&[TransactionSpec {
                        effects: &[self.slot.reconfigure(Extension::default())],
                        selection: Some(&EditorSelection::single(1, 1)),
                        ..Default::default()
                    }])
                    .unwrap();
                cx.notify();
            }
            2 => {
                assert_eq!(self.counts.drops.load(SeqCst), 1);
                assert!(e.view.coords_for_char(0).is_some());
                assert_eq!(e.selected_text_range(false, w, cx).unwrap().range, 1..1);
                assert_eq!(
                    e.text_for_range(1..2, &mut None, w, cx).as_deref(),
                    Some("�")
                );
            }
            _ => unreachable!(),
        });
        self.phase += 1;
        if self.phase == 3 {
            cx.quit()
        }
    }
}
impl Render for Consumer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(200.)).h(px(100.)).child(self.editor.clone())
    }
}
#[test]
#[ignore = "requires a private GPUI X11 display"]
fn public_editor_reconfigures_replacement_during_platform_input() {
    Application::new_inaccessible(gpui_platform::current_platform(false)).run(|cx| {
        cx.open_window(WindowOptions::default(), |w, cx| {
            cx.new(|cx| {
                let counts = Arc::new(Counts::default());
                let slot = Compartment::new();
                let units = "🐾b\nאב".encode_utf16().collect::<Vec<_>>();
                let state = EditorState::new_with_extensions(
                    TextInput::Units(&units),
                    EditorSelection::single(2, 3),
                    Extension::group([
                        slot.of(badge(&Text::from_units(&units).unwrap(), &counts, 20.)),
                        draw_selection(Default::default()),
                    ]),
                )
                .unwrap();
                let editor = cx.new(|cx| {
                    NativeEditor::new(
                        EditorView::new(state),
                        TextStyle {
                            family: "DejaVu Sans Mono".into(),
                            size: 16.,
                            line_height: 24.,
                        },
                        w,
                        cx,
                    )
                });
                editor.read(cx).focus_handle(cx).focus(w, cx);
                cx.spawn_in(w, async |weak, cx| {
                    for _ in 0..100 {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(25))
                            .await;
                        if weak
                            .update_in(cx, |s: &mut Consumer, w, cx| {
                                s.next(w, cx);
                                s.phase == 3
                            })
                            .unwrap()
                        {
                            return;
                        }
                    }
                    panic!("mounted editor did not produce a measured frame")
                })
                .detach();
                Consumer {
                    editor,
                    slot,
                    counts,
                    phase: 0,
                }
            })
        })
        .unwrap();
    });
}
