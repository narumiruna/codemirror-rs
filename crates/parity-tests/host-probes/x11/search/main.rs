use accesskit::{Live, Node};
use codemirror_rs::{
    EditorState, Extension, Transaction,
    search::{
        self, SearchAction, SearchActionResult, SearchOptions, SearchPanelInput, SearchQuery,
    },
    theme_one_dark::{search_match_paint, selection_match_paint},
    view::{ANNOUNCE, EditorView, SCROLL_INTO_VIEW, ScrollStrategy, ScrollTarget, Viewport},
};
use gpui::{
    App, Context, FocusHandle, KeyDownEvent, Role, TextAlign, TextRun, Window, WindowOptions,
    canvas, div, font, prelude::*, px, rgb, rgba,
};

const SOURCE: &str = "x אבג\nx אבג\nabcdefabcdef";
const OPTIONS: SearchOptions = SearchOptions {
    regexp: true,
    case_sensitive: true,
    literal: true,
    whole_word: false,
};

struct Scene {
    view: EditorView<()>,
    editor: FocusHandle,
    field: FocusHandle,
    live: Option<(u64, String)>,
    serial: u64,
    select_field: bool,
}
impl Scene {
    fn query(&mut self, pattern: &str) {
        let query = SearchQuery::from_input(pattern, OPTIONS);
        self.view
            .update(
                Transaction::default().with_effects([search::set_search_query(query)]),
                (),
                |_| (None, ()),
            )
            .unwrap();
    }
    fn key(&mut self, ev: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        let key = &ev.keystroke;
        match key.key.as_str() {
            "f" if key.modifiers.control => {
                if let Some(tx) =
                    search::open_search_panel(self.view.state(), SearchPanelInput::Missing)
                {
                    self.view.update(tx, (), |_| (None, ())).unwrap();
                }
                self.select_field = true;
                self.field.focus(win, cx);
            }
            "escape" if self.field.is_focused(win) => {
                self.view
                    .update(
                        search::close_search_panel(self.view.state()).unwrap(),
                        (),
                        |_| (None, ()),
                    )
                    .unwrap();
                self.editor.focus(win, cx);
            }
            "f3" if self.field.is_focused(win) => {
                self.view
                    .set_focus(self.editor.is_focused(win), ())
                    .unwrap();
                if let SearchActionResult::Update(tx) =
                    SearchAction::FindNext.run(&self.view, SearchPanelInput::Focused)
                {
                    let message = tx
                        .effects()
                        .iter()
                        .find_map(|e| e.get(&ANNOUNCE))
                        .unwrap()
                        .clone();
                    self.view.update(tx, (), |_| (None, ())).unwrap();
                    assert_eq!(
                        self.view.take_scroll_target().unwrap().y,
                        ScrollStrategy::End
                    );
                    // A new live child delivers even two consecutive identical messages.
                    self.serial += 1;
                    self.live = Some((self.serial, message));
                }
            }
            "a" if key.modifiers.control && self.field.is_focused(win) => self.select_field = true,
            name if self.field.is_focused(win) && name.len() == 1 => {
                let mut query = String::new();
                if !self.select_field {
                    query.push_str(search::get_search_query(self.view.state()).search());
                }
                query.push_str(name);
                self.query(&query);
                self.select_field = false;
            }
            "f12" => cx.quit(),
            _ => return,
        }
        cx.notify();
    }
}
impl Render for Scene {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .on_key_down(cx.listener(Self::key));
        let mut editor = div()
            .absolute()
            .top(px(54.))
            .left(px(12.))
            .w(px(160.))
            .h(px(160.))
            .track_focus(&self.editor)
            .id("editor")
            .role(Role::MultilineTextInput)
            .aria_label("Editor");
        let state = self.view.state();
        let text = state.text();
        let viewport = Viewport::complete(text);
        let marks = search::highlight_search_matches(state, &viewport).unwrap();
        let selection = search::selection_match_decorations(state, &viewport).unwrap();
        for number in 1..=text.line_count() {
            let line = text.line(number).unwrap();
            let runs = line
                .text
                .char_indices()
                .map(|(at, ch)| {
                    let at = at + line.range.start;
                    let color = marks
                        .iter(0)
                        .find(|m| m.from <= at && at < m.to)
                        .and_then(|m| {
                            search_match_paint(state, m.value.class().contains("-selected"))
                                .background
                        })
                        .or_else(|| {
                            selection
                                .iter(0)
                                .any(|m| m.from <= at && at < m.to)
                                .then(|| selection_match_paint(state, false).background)
                                .flatten()
                        });
                    TextRun {
                        len: ch.len_utf8(),
                        font: font(if ('א'..='ג').contains(&ch) {
                            "DejaVu Sans"
                        } else {
                            "DejaVu Sans Mono"
                        }),
                        color: rgb(0).into(),
                        background_color: color.map(|c| rgba(c.rgba32()).into()),
                        underline: None,
                        strikethrough: None,
                    }
                })
                .collect::<Vec<_>>();
            let shaped = win
                .text_system()
                .shape_text(
                    line.text.to_owned().into(),
                    px(20.),
                    &runs,
                    Some(px(77.)),
                    None,
                )
                .unwrap()
                .remove(0);
            // Use actual glyph positions, not a logical interval between two carets.
            // Decoration runs in logical order alone cannot place a disjoint bidi mark.
            let mut glyphs = shaped
                .runs()
                .iter()
                .enumerate()
                .flat_map(|(r, run)| {
                    run.glyphs
                        .iter()
                        .enumerate()
                        .map(move |(g, glyph)| (r, g, glyph.index, glyph.position.x))
                })
                .collect::<Vec<_>>();
            glyphs.sort_by(|a, b| a.3.partial_cmp(&b.3).unwrap());
            let mut x0 = px(0.);
            let mut row = 0.;
            let mut rects = Vec::new();
            for (i, &(r, g, at, x)) in glyphs.iter().enumerate() {
                if shaped
                    .wrap_boundaries()
                    .iter()
                    .any(|w| w.run_ix == r && w.glyph_ix == g)
                {
                    x0 = x;
                    row += 32.;
                }
                if let Some(color) = runs[line.text[..at].chars().count()].background_color {
                    let end = glyphs
                        .get(i + 1)
                        .map_or(shaped.unwrapped_layout.width, |next| next.3);
                    rects.push((x - x0, px(row), end - x, color));
                }
            }
            editor = editor.child(
                canvas(
                    |_, _, _| (),
                    move |b, (), win, cx| {
                        for (x, y, width, color) in rects {
                            win.paint_quad(gpui::fill(
                                gpui::Bounds::new(
                                    b.origin + gpui::point(x, y),
                                    gpui::size(width, px(32.)),
                                ),
                                color,
                            ));
                        }
                        shaped
                            .paint(b.origin, px(32.), TextAlign::Left, None, win, cx)
                            .unwrap();
                    },
                )
                .absolute()
                .top(px((number - 1) as f32 * 32.))
                .w_full()
                .h(px(64.)),
            );
        }
        root = root.child(editor);
        if search::search_panel_open(state) {
            root = root.child(
                div()
                    .track_focus(&self.field)
                    .id("find")
                    .role(Role::TextInput)
                    .aria_label("Find")
                    .child(search::get_search_query(state).search().to_owned()),
            );
        }
        if let Some((serial, msg)) = self.live.clone() {
            root = root.child(div().id("live").role(Role::Group).a11y_synthetic_children(
                move |tree| {
                    let mut node = Node::new(Role::Label);
                    node.set_value(msg);
                    node.set_live(Live::Polite);
                    tree.push_child(tree.synthetic_node_id(serial), node);
                },
            ));
        }
        root
    }
}
fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.open_window(WindowOptions::default(), |win, cx| {
            win.set_window_title("codemirror-rs Search");
            cx.new(|cx| {
                let editor = cx.focus_handle();
                editor.focus(win, cx);
                let mut scene = Scene {
                    view: EditorView::new(
                        EditorState::with_extensions(
                            SOURCE,
                            Extension::group([
                                search::extension(OPTIONS),
                                search::selection_match_extension(Default::default()),
                                search::scroll_to_match(|range, target| {
                                    SCROLL_INTO_VIEW.of(ScrollTarget {
                                        y: if target.view().unwrap().focused() {
                                            ScrollStrategy::Center
                                        } else {
                                            ScrollStrategy::End
                                        },
                                        ..ScrollTarget::new(range)
                                    })
                                }),
                            ]),
                        )
                        .unwrap(),
                    ),
                    editor,
                    field: cx.focus_handle(),
                    live: None,
                    serial: 0,
                    select_field: false,
                };
                scene.query("x א|cdefab");
                scene
            })
        })
        .unwrap();
    });
}
