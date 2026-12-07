use super::*;
use codemirror_native_view::MountedWidget;
use codemirror_state::utf16::{ChangeSpec, StateEffectType, TransactionChanges};
use std::{
    any::Any,
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};

static CHANGE: LazyLock<StateEffectType<Option<&'static str>>> =
    LazyLock::new(StateEffectType::new);
static MOUNTS: AtomicUsize = AtomicUsize::new(0);
static UPDATES: AtomicUsize = AtomicUsize::new(0);
static DROPS: AtomicUsize = AtomicUsize::new(0);
static CLICKS: AtomicUsize = AtomicUsize::new(0);
static HEIGHT: LazyLock<StateEffectType<bool>> = LazyLock::new(StateEffectType::new);
struct Spacer;
impl NativeWidget for Spacer {
    fn estimated_height(&self) -> Option<f32> {
        Some(61.)
    }
    fn measure(&self, _: f32) -> [f32; 2] {
        panic!("the spacer above this viewport must not be measured")
    }
}
struct Chip(&'static str);
struct Body(&'static str);
impl NativeWidget for Chip {
    fn equivalent(&self, other: &dyn NativeWidget) -> bool {
        (other as &dyn Any)
            .downcast_ref::<Self>()
            .is_some_and(|other| self.0 == other.0)
    }
    fn measure(&self, _: f32) -> [f32; 2] {
        [24., 14.]
    }
    fn mount(&self, _: &mut Window, _: &mut App) -> Option<Box<dyn MountedWidget>> {
        MOUNTS.fetch_add(1, SeqCst);
        Some(Box::new(Body(self.0)))
    }
}
impl MountedWidget for Body {
    fn update(&mut self, next: &dyn NativeWidget, _: &mut Window, _: &mut App) -> bool {
        let Some(next) = (next as &dyn Any).downcast_ref::<Chip>() else {
            return false;
        };
        self.0 = next.0;
        UPDATES.fetch_add(1, SeqCst);
        true
    }
    fn element(&mut self, _: &mut Window, _: &mut App) -> AnyElement {
        div()
            .id("inspect")
            .role(Role::Button)
            .aria_label(self.0)
            .bg(rgb(0x167d52))
            .size_full()
            .on_click(|_, _, _| {
                CLICKS.fetch_add(1, SeqCst);
            })
            .into_any_element()
    }
}
impl Drop for Body {
    fn drop(&mut self) {
        DROPS.fetch_add(1, SeqCst);
    }
}
fn chips(
    text: &codemirror_state::utf16::Text,
    at: usize,
    name: &'static str,
) -> DecorationSet<Widget> {
    DecorationSet::new(
        text,
        vec![UnitRange::new(
            at,
            at,
            Decoration::widget(
                Widget::new(Chip(name)),
                WidgetSpec {
                    side: -1,
                    ..Default::default()
                },
            ),
        )],
        false,
    )
    .unwrap()
}
pub struct Scene {
    editor: Entity<NativeEditor>,
    mapped: bool,
}
impl Scene {
    pub fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let doc = (0..480)
            .map(|i| format!("r{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let field = StateField::new(
            |s| {
                Ok(chips(
                    s.text(),
                    s.text().line(240).unwrap().range.start + 1,
                    "Inspect row",
                ))
            },
            |old, u| {
                let mut new = old.map_desc(u.changes()).unwrap();
                for e in &u.transaction().effects {
                    if let Some(tall) = e.get(&HEIGHT) {
                        let text = u.state().text();
                        let mut ranges = new
                            .iter(0)
                            .filter(|r| r.value.block_placement().is_none())
                            .cloned()
                            .collect::<Vec<_>>();
                        if *tall {
                            let at = text.line(140).unwrap().range.start;
                            ranges.push(UnitRange::new(
                                at,
                                at,
                                Decoration::widget(
                                    Widget::new(Spacer),
                                    WidgetSpec {
                                        block: true,
                                        side: -1,
                                        ..Default::default()
                                    },
                                ),
                            ));
                        }
                        new = DecorationSet::new(text, ranges, true).unwrap();
                    }
                    if let Some(name) = e.get(&CHANGE) {
                        new = match name {
                            Some(name) => {
                                chips(u.state().text(), new.iter(0).next().unwrap().from, name)
                            }
                            None => DecorationSet::empty(),
                        };
                    }
                }
                Ok(new)
            },
        );
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(0, 0),
            Extension::group([
                Extension::from(&field),
                DECORATIONS.from_field_value(field.reader()),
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
        Self {
            editor,
            mapped: false,
        }
    }
    fn key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key == "f12" {
            cx.quit();
            return;
        }
        self.editor.update(cx, |e, cx| {
            let v = &mut e.view;
            let doc = v.state().text();
            if ev.keystroke.key == "f7" {
                let text = codemirror_state::utf16::Text::from_units(&[
                    112, 0xd83d, 0xdc3e, 0x5d1, 10, 120, 0xd800, 122,
                ])
                .unwrap();
                v.set_state(EditorState::new(text, EditorSelection::single(1, 3)).unwrap());
                cx.notify();
                return;
            }
            if doc.line_count() == 2 {
                if ev.keystroke.key == "f8" {
                    let s = v.state().selection().main();
                    println!(
                        "ax-units {}..{} {}",
                        s.anchor(),
                        s.head(),
                        doc.to_units()[6]
                    );
                }
                return;
            }
            let at = doc
                .line(if self.mapped { 243 } else { 240 })
                .unwrap()
                .range
                .start;
            match ev.keystroke.key.as_str() {
                "f1" | "f4" => {
                    let end = ev.keystroke.key == "f4";
                    let mut t = ScrollTarget::at(if end { doc.len() } else { at });
                    t.y = if end {
                        ScrollStrategy::End
                    } else {
                        ScrollStrategy::Start
                    };
                    t.y_margin = 12.;
                    v.dispatch(&[TransactionSpec {
                        effects: &[SCROLL_INTO_VIEW.of(t)],
                        ..Default::default()
                    }])
                    .unwrap();
                }
                "f2" => {
                    v.dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: 0..0,
                            insert: TextInput::Units(
                                &"🐾\na\nb\n".encode_utf16().collect::<Vec<_>>(),
                            ),
                        }])),
                        ..Default::default()
                    }])
                    .unwrap();
                    self.mapped = true;
                }
                "f9" | "f10" => {
                    v.dispatch(&[TransactionSpec {
                        effects: &[HEIGHT.of(ev.keystroke.key == "f9")],
                        ..Default::default()
                    }])
                    .unwrap();
                }
                "f3" | "f5" => {
                    v.dispatch(&[TransactionSpec {
                        effects: &[
                            CHANGE.of((ev.keystroke.key == "f3").then_some("Inspect mapped row"))
                        ],
                        ..Default::default()
                    }])
                    .unwrap();
                }
                "f6" => {
                    let row = v.coords_for_char(at);
                    let gap = v
                        .coords_for_char(doc.line(100).unwrap().range.start)
                        .is_none();
                    let head = v.state().selection().main().head();
                    let scroll = e.scroll_top();
                    println!(
                        "frame {gap} {} {} {} {} {} {head} {scroll} {}",
                        row.is_some(),
                        MOUNTS.load(SeqCst),
                        UPDATES.load(SeqCst),
                        DROPS.load(SeqCst),
                        CLICKS.load(SeqCst),
                        row.map_or(-1., |r| r.top)
                    );
                    if let Some(r) = row {
                        println!(
                            "point {} {}",
                            (r.right + 12.).round(),
                            ((r.top + r.bottom) / 2.).round()
                        );
                    }
                    return;
                }
                _ => return,
            }
            cx.notify();
        });
    }
}
impl Render for Scene {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_key_down(cx.listener(Self::key))
            .child(div().w(px(128.)).h(px(104.)).child(self.editor.clone()))
    }
}
