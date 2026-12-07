//! Exercise the ordinary NativeEditor surface. The scene never supplies marks,
//! rectangles, colors, or glyphs. Its controls bind the mounted stock form.
use codemirror_native_view::{NativeEditor, TextStyle};
use codemirror_search::{
    SearchAction, search_keymap,
    utf16::search_panel_placement,
    utf16::{self as search, QueryCommand, QueryCommandResult, SearchConfig, SearchPanelInput},
};
use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_view::view::{
    keymap::{KeyEvent, KeyModifiers, KeyPlatform, KeySequence, Keymap},
    panels::PanelPlacement,
    utf16::{EditorView, panels::panel_groups},
};
use gpui::{prelude::*, *};

struct Scene {
    editor: Entity<NativeEditor>,
    field: FocusHandle,
    select: bool,
    notice: Option<(u64, String)>,
    keys: Keymap<SearchAction>,
    seq: KeySequence,
}
impl Scene {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let doc = "x אבג\nx אבג\nabcdefabcdef"
            .encode_utf16()
            .collect::<Vec<_>>();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                search::extension(SearchConfig {
                    regexp: Some(true),
                    ..Default::default()
                }),
                search::extension(SearchConfig {
                    case_sensitive: Some(true),
                    ..Default::default()
                }),
                search_panel_placement(PanelPlacement::Top),
                search::selection_match_extension(Default::default()),
            ]),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let query = search::SearchQuery::from_input(
            &"x א|cdefab".encode_utf16().collect::<Vec<_>>(),
            search::get_search_query(view.state()).options(),
        );
        view.dispatch(&[TransactionSpec {
            effects: &[search::set_search_query(query)],
            ..Default::default()
        }])
        .unwrap();
        let editor = cx.new(|cx| {
            NativeEditor::new(
                view,
                TextStyle {
                    family: "DejaVu Sans Mono, DejaVu Sans".into(),
                    size: 20.,
                    line_height: 32.,
                },
                w,
                cx,
            )
        });
        editor.read(cx).focus_handle(cx).focus(w, cx);
        Self {
            editor,
            field: cx.focus_handle(),
            select: false,
            notice: None,
            keys: Keymap::new(KeyPlatform::Linux, search_keymap()).unwrap(),
            seq: Default::default(),
        }
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let name = match k.key.as_str() {
            "f3" => "F3",
            "escape" => "Escape",
            "f12" => {
                cx.quit();
                return;
            }
            k => k,
        };
        let field = self.field.is_focused(w);
        let mut action = None;
        self.keys.dispatch(
            if field { "search-panel" } else { "editor" },
            KeyEvent::new(
                name,
                KeyModifiers {
                    control: k.modifiers.control,
                    shift: k.modifiers.shift,
                    ..Default::default()
                },
            ),
            std::time::Duration::ZERO,
            &mut self.seq,
            |a| {
                action = Some(*a);
                true
            },
        );
        self.editor.update(cx, |editor, cx| {
            let v = &mut editor.view;
            match action {
                Some(SearchAction::OpenSearchPanel) => {
                    let open = search::open_search_panel(v.state(), SearchPanelInput::Missing)
                        .unwrap()
                        .unwrap();
                    v.dispatch(&[open.as_spec()]).unwrap();
                    assert!(search::get_search_panel::<search::StockSearchPanel>(v).is_some());
                    assert_eq!(panel_groups(v).top, [search::search_panel_id()]);
                    self.select = true;
                    self.field.focus(w, cx);
                }
                Some(SearchAction::FindNext) if field => {
                    if let QueryCommandResult::Update(plan) = QueryCommand::FindNext
                        .run(v, SearchPanelInput::Focused)
                        .unwrap()
                    {
                        let update = v.dispatch(&[plan.transaction.as_spec()]).unwrap();
                        for message in update.announcements() {
                            self.notice = Some((
                                self.notice.as_ref().map_or(1, |(id, _)| id + 1),
                                String::from_utf16_lossy(message),
                            ));
                        }
                    }
                    self.select = true;
                }
                Some(SearchAction::CloseSearchPanel) => {
                    let close = search::close_search_panel(v.state()).unwrap().unwrap();
                    v.dispatch(&[close.as_spec()]).unwrap();
                    editor.focus_handle(cx).focus(w, cx);
                }
                None if field && name == "a" && k.modifiers.control => self.select = true,
                None if field && name.len() == 1 => {
                    let state = v.state().clone();
                    let form = search::stock_search_form_mut(v).unwrap();
                    let input = &mut form.fields_mut().search;
                    if self.select {
                        input.clear();
                        self.select = false;
                    }
                    input.extend(name.encode_utf16());
                    if let Some(plan) = form.commit(&state).unwrap() {
                        v.dispatch(&[plan.as_spec()]).unwrap();
                    }
                }
                _ => return,
            }
            w.prevent_default();
            cx.notify();
        });
        cx.notify();
    }
}
impl Render for Scene {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .absolute()
                    .left(px(12.))
                    .top(px(54.))
                    .w(px(77.))
                    .h(px(160.))
                    .child(self.editor.clone()),
            )
            .children(self.notice.clone().map(|(id, msg)| {
                div()
                    .id("live")
                    .role(Role::Group)
                    .a11y_synthetic_children(move |tree| {
                        let mut label = accesskit::Node::new(Role::Label);
                        label.set_value(msg);
                        label.set_live(accesskit::Live::Polite);
                        tree.push_child(tree.synthetic_node_id(id), label);
                    })
            }))
            .children(
                search::get_search_panel::<search::StockSearchPanel>(&self.editor.read(cx).view)
                    .map(|p| {
                        div()
                            .id("find")
                            .role(Role::TextInput)
                            .aria_label("Find")
                            .track_focus(&self.field)
                            .child(String::from_utf16_lossy(&p.form().fields().search))
                    }),
            )
    }
}
fn main() {
    gpui_platform::application().run(|cx| {
        cx.open_window(WindowOptions::default(), |w, cx| {
            w.set_window_title("codemirror-rs stock Search");
            cx.new(|cx| Scene::new(w, cx))
        })
        .unwrap();
    });
}
