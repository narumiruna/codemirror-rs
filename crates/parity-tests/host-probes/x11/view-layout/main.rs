use codemirror_native_view::{
    DECORATIONS, NativeCommand, NativeEditor, NativeWidget, TextStyle, Widget,
};
use codemirror_state::{
    Assoc,
    utf16::{
        EditorSelection, EditorState, Extension, StateField, TextInput, TransactionSpec, UnitRange,
    },
};
use codemirror_view::view::utf16::{
    EditorView, SCROLL_INTO_VIEW, ScrollStrategy, ScrollTarget,
    decorations::{Decoration, DecorationSet, WidgetSpec},
    keymap::{KeyBinding, keymap_input},
    selection_layers::draw_selection,
};
use gpui::{prelude::*, *};

mod windowed;

const DOC: &str = "ab אבג cd ef gh ij\nsecond\nthird\nfourth\nfifth\nlast";
#[derive(Clone, Copy, PartialEq)]
struct BoxWidget {
    block: bool,
}
impl NativeWidget for BoxWidget {
    fn measure(&self, width: f32) -> [f32; 2] {
        if self.block { [width, 20.] } else { [18., 10.] }
    }
    fn paint(&self, b: Bounds<Pixels>, win: &mut Window) {
        win.paint_quad(fill(b, rgb(if self.block { 0xbd5141 } else { 0x167d52 })));
    }
}
struct Scene {
    editor: Entity<NativeEditor>,
}
impl Scene {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let boxes = StateField::new(
            |s| {
                let mut ranges = vec![];
                for (block, at) in [(false, 2), (true, 19)] {
                    ranges.push(UnitRange::new(
                        at,
                        at,
                        Decoration::widget(
                            Widget::new(BoxWidget { block }),
                            WidgetSpec {
                                block,
                                side: -1,
                                ..Default::default()
                            },
                        ),
                    ));
                }
                Ok(DecorationSet::new(s.text(), ranges, true).unwrap())
            },
            |v, u| Ok(v.map_desc(u.changes()).unwrap()),
        );
        let state = EditorState::new_with_extensions(
            TextInput::Units(&DOC.encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(1, 1),
            Extension::group([
                Extension::from(&boxes),
                DECORATIONS.from_field_value(boxes.reader()),
                codemirror_view::view::utf16::events::host_event_handler("keydown", |_, e| {
                    Ok(e.data::<KeyDownEvent>()
                        .is_some_and(|k| k.keystroke.key == "q"))
                }),
                codemirror_history::utf16::installed_history(Default::default()),
                keymap_input(vec![KeyBinding::new(
                    "Mod-z",
                    NativeCommand::new(|view| {
                        let state = view.state().clone();
                        codemirror_history::utf16::undo(&state)
                            .ok()
                            .flatten()
                            .is_some_and(|tr| view.dispatch_prepared(tr).is_ok())
                    }),
                )]),
                draw_selection(Default::default()),
            ]),
        )
        .unwrap();
        let editor = cx.new(|cx| {
            NativeEditor::new(
                EditorView::new(state),
                TextStyle {
                    family: "DejaVu Sans Mono, DejaVu Sans".into(),
                    size: 16.,
                    line_height: 24.,
                },
                w,
                cx,
            )
        });
        editor.read(cx).focus_handle(cx).focus(w, cx);
        let mut last = DOC.to_string();
        cx.observe(&editor, move |_, editor, cx| {
            let e = editor.read(cx);
            let state = e.view.state();
            let doc = String::from_utf16_lossy(&state.text().to_units());
            if last != doc {
                let label = if e.marked_range().is_some() {
                    "preedit"
                } else if doc == DOC {
                    "undo"
                } else {
                    "commit"
                };
                println!(
                    "{label} first={} head={}",
                    doc.lines().next().unwrap(),
                    state.selection().main().head()
                );
                last = doc;
            }
        })
        .detach();
        Self { editor }
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let v = &editor.view;
        let pos = |i| v.coords_for_char(i).unwrap();
        let hit = |x, y| v.pos_at_coords(x, y).unwrap();
        match e.keystroke.key.as_str() {
            "f1" => {
                let group = v.line_block_at(19).unwrap();
                println!(
                    "blocks range={}..{} top={} height={} parts={} atHeight={} content={}",
                    group.range.start,
                    group.range.end,
                    group.y.start,
                    group.y.end - group.y.start,
                    group.parts.len(),
                    v.line_block_at_height(group.y.start + 1.)
                        .unwrap()
                        .range
                        .start,
                    v.content_height().unwrap()
                );
                let mut tops = vec![];
                let mut starts = vec![];
                for i in 0..18 {
                    let y = pos(i).top;
                    if !tops.contains(&y) {
                        tops.push(y);
                        starts.push(i.to_string());
                    }
                }
                println!(
                    "rows {} blockTop={}",
                    starts.join(","),
                    group.parts[0].y.start
                );
                let cells = (0..18)
                    .map(|i| {
                        let r = pos(i);
                        format!(
                            "{i}:{},{},{},{}",
                            r.left,
                            r.top.round(),
                            r.right,
                            r.bottom.round()
                        )
                    })
                    .collect::<Vec<_>>();
                println!("cells {}", cells.join(" "));
                let mut carets = vec![];
                for i in [2, 3, 6, 7, 16, 19] {
                    for (sign, side) in [(-1, Assoc::Before), (1, Assoc::After)] {
                        let r = v.coords_at_pos(i, side).unwrap();
                        carets.push(format!(
                            "{i}/{sign}:{},{},{}",
                            r.left.round(),
                            r.top.round(),
                            r.bottom.round()
                        ));
                    }
                }
                println!("carets {}", carets.join(" "));
                let a = pos(3);
                let b = pos(4);
                let c = pos(5);
                let tail = pos(16);
                let start = pos(0);
                let x = (b.left + 0.2 * (b.right - b.left)).round();
                let y = (b.top + b.bottom) / 2.;
                let byte = |r: codemirror_view::selection_layers::LayerRect| {
                    ((r.left + r.right) / 2.).round()
                };
                let inline_x = (pos(1).right + pos(2).left) / 2.;
                let block_y = v.coords_at_pos(19, Assoc::After).unwrap().top - 10.;
                println!(
                    "geometry rtl={} wrap={} hit={} inline={} block={}",
                    a.left > b.left && b.left > c.left,
                    tail.top > a.top,
                    hit(x, y),
                    hit(inline_x, y),
                    hit(6., block_y)
                );
                println!(
                    "points {} {} {} {} {} {} {}",
                    start.left.round() as i32 + 1,
                    y.round() as i32,
                    x as i32,
                    y.round() as i32,
                    byte(a) as i32,
                    byte(c) as i32,
                    a.top.round() as i32 + 3
                );
            }
            "f2" => {
                let s = v.state().selection().main();
                println!("drag anchor={} head={}", s.anchor(), s.head());
            }
            "f6" => println!(
                "blocked unchanged={}",
                String::from_utf16_lossy(&v.state().text().to_units()) == DOC
            ),
            "f3" => println!(
                "wheel moved={} translated={}",
                editor.scroll_top() > 0.,
                v.coords_at_pos(0, Assoc::After).unwrap().top < 0.
            ),
            "f4" => {
                self.editor.update(cx, |e, cx| {
                    let end = e.view.state().text().len();
                    let mut target = ScrollTarget::at(end);
                    target.y = ScrollStrategy::End;
                    target.y_margin = 0.;
                    e.view
                        .dispatch(&[TransactionSpec {
                            selection: Some(&EditorSelection::single(end, end)),
                            effects: &[SCROLL_INTO_VIEW.of(target)],
                            ..Default::default()
                        }])
                        .unwrap();
                    cx.notify();
                });
            }
            "f5" => {
                let end = v.state().text().len();
                let r = v.coords_at_pos(end, Assoc::Before).unwrap();
                println!(
                    "reveal visible={} hit={}",
                    r.bottom <= 93. && r.top >= 0.,
                    hit(r.left + 1., (r.top + r.bottom) / 2.) == end
                );
            }
            "f12" => cx.quit(),
            _ => return,
        }
        cx.stop_propagation();
    }
}
impl Render for Scene {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0xeeeeee))
            .on_key_down(cx.listener(Self::key))
            .child(div().w(px(96.)).h(px(92.)).child(self.editor.clone()))
    }
}
fn main() {
    if std::env::args().any(|arg| arg == "--windowed") {
        gpui_platform::application().run(|cx| {
            cx.open_window(WindowOptions::default(), |w, cx| {
                w.set_window_title("codemirror-rs virtual view");
                cx.new(|cx| windowed::Scene::new(w, cx))
            })
            .unwrap();
        });
        return;
    }
    Application::new_inaccessible(gpui_platform::current_platform(false)).run(|cx| {
        cx.open_window(WindowOptions::default(), |w, cx| {
            w.set_window_title("codemirror-rs shaped view");
            cx.new(|cx| Scene::new(w, cx))
        })
        .unwrap();
    });
}
