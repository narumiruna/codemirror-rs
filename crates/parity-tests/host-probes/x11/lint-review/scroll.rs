//! A measured lossless panel. The replay reads selection pixels and the AT-SPI tree.
use codemirror_rs::{
    lint::{
        DiagnosticMessageRenderer, LintPanelRowContent, LintPanelRowId, Severity,
        utf16::batch::{
            Diagnostic,
            panel::{PanelKeyAction, get_lint_panel, lint_panel_key_action, open_lint_panel},
            set_diagnostics,
        },
    },
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, PHRASES, TextInput,
        TransactionPlan, TransactionSpec,
        commands::delete_char_backward,
        view::{EditorView, panels::PanelId},
    },
    view::keymap::KeyEvent,
};
use gpui::{
    App, Context, FocusHandle, KeyDownEvent, Render, Role, ScrollHandle, Window, WindowOptions,
    div, prelude::*, px, rgb,
};
use std::{collections::HashMap, sync::Arc};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn phrases(list: &str, close: &str, empty: &str) -> codemirror_rs::utf16::Extension {
    PHRASES.of(Arc::new(
        [
            (units("Diagnostics"), units(list)),
            (units("close"), units(close)),
            (units("No diagnostics"), units(empty)),
        ]
        .into(),
    ))
}

struct Message {
    text: String,
    height: f32,
}
struct Scene {
    view: EditorView,
    language: Compartment,
    root: FocusHandle,
    editor: FocusHandle,
    list: FocusHandle,
    scroll: ScrollHandle,
    mounted: Option<PanelId>,
    active: Option<LintPanelRowId>,
    messages: HashMap<LintPanelRowId, Message>,
}

impl Scene {
    fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = Compartment::new();
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&[97; 32]),
                EditorSelection::single(0, 0),
                language.of(phrases("Erreurs", "Fermer", "Aucun diagnostic")),
            )
            .unwrap(),
        );
        let open = open_lint_panel(view.state()).unwrap().unwrap();
        view.dispatch(&[open.as_spec()]).unwrap();
        let list = cx.focus_handle();
        list.focus(win, cx);
        Self {
            view,
            language,
            root: cx.focus_handle(),
            editor: cx.focus_handle(),
            list,
            scroll: ScrollHandle::new(),
            mounted: None,
            active: None,
            messages: HashMap::new(),
        }
    }
    fn dispatch(&mut self, plan: TransactionPlan) {
        self.view.dispatch(&[plan.as_spec()]).unwrap();
    }
    fn key(&mut self, ev: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        match key {
            "f12" => cx.quit(),
            "f4" => {
                let sel = self.view.state().selection().main();
                let owner = if self.list.is_focused(win) {
                    "list"
                } else if self.editor.is_focused(win) {
                    "editor"
                } else {
                    "other"
                };
                assert_eq!(self.view.focused(), owner == "editor");
                println!(
                    "snapshot {} {} {} {owner}",
                    -f32::from(self.scroll.offset().y),
                    sel.anchor(),
                    sel.head()
                );
            }
            "f7" => {
                let rows = (0..12)
                    .map(|i| {
                        let mut d =
                            Diagnostic::new(2 * i..2 * i + 1, Severity::Info, units("fallback"));
                        d.render_message =
                            Some(DiagnosticMessageRenderer::new(move |v: &EditorView| {
                                Message {
                                    text: format!("D{i}/{}", v.state().text().len()),
                                    height: if i == 10 { 100. } else { 20. },
                                }
                            }));
                        Arc::new(d)
                    })
                    .collect();
                self.dispatch(set_diagnostics(self.view.state(), rows).unwrap());
            }
            "f2" => self.dispatch(TransactionPlan::new(
                ChangeSet::of(
                    self.view.state().text().len(),
                    [Change::new(
                        0..0,
                        self.view.state().to_text(&units("😀")).unwrap(),
                    )],
                )
                .unwrap(),
            )),
            "f6" => {
                self.view
                    .dispatch(&[TransactionSpec {
                        effects: &[self.language.reconfigure(phrases(
                            "Diagnóstico",
                            "Cerrar",
                            "Sin diagnósticos",
                        ))],
                        ..Default::default()
                    }])
                    .unwrap();
            }
            "f5" => self.dispatch(set_diagnostics(self.view.state(), vec![]).unwrap()),
            "backspace" if self.editor.is_focused(win) => {
                self.dispatch(delete_char_backward(self.view.state()).unwrap().unwrap())
            }
            k if k.eq_ignore_ascii_case("m")
                && ev.keystroke.modifiers.control
                && ev.keystroke.modifiers.shift =>
            {
                if let Some(open) = open_lint_panel(self.view.state()).unwrap() {
                    self.dispatch(open);
                }
                self.list.focus(win, cx);
                self.view.set_focus(false).unwrap();
            }
            _ if self.list.is_focused(win) => {
                let key = match key {
                    "home" => "Home",
                    "end" => "End",
                    "up" => "ArrowUp",
                    "down" => "ArrowDown",
                    "pagedown" => "PageDown",
                    "enter" => "Enter",
                    k => k,
                };
                match lint_panel_key_action(
                    self.view.state(),
                    KeyEvent::new(key, Default::default()),
                )
                .unwrap()
                {
                    Some(PanelKeyAction::Select(tr)) => self.dispatch(tr),
                    Some(PanelKeyAction::FocusEditor) => {
                        self.editor.focus(win, cx);
                        self.view.set_focus(true).unwrap();
                    }
                    _ => (),
                }
            }
            _ => (),
        }
        cx.notify();
    }
    fn reveal(&mut self, id: LintPanelRowId, cx: &mut Context<Self>) {
        let p = get_lint_panel(&self.view).unwrap().presentation();
        let Some(i) = p.rows.iter().position(|r| r.id == id) else {
            return;
        };
        let row = self.scroll.bounds_for_item(i).unwrap();
        let list = self.scroll.bounds();
        let mut offset = self.scroll.offset();
        let y = |p| f64::from(f32::from(p));
        let delta = p.scroll_delta(
            id,
            y(row.top() + offset.y)..y(row.bottom() + offset.y),
            y(list.top())..y(list.bottom()),
            1.,
        );
        if delta != 0. {
            offset.y -= px(delta as f32);
            self.scroll.set_offset(offset);
            cx.notify();
        }
    }
}

impl Render for Scene {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = get_lint_panel(&self.view).unwrap().presentation();
        if self
            .mounted
            .replace(data.instance)
            .is_some_and(|id| id != data.instance)
        {
            if self.list.is_focused(win) {
                self.root.focus(win, cx);
            }
            self.list = cx.focus_handle();
            self.scroll = ScrollHandle::new();
        }
        if self.active != data.active_descendant {
            self.active = data.active_descendant;
            if let Some(id) = self.active {
                cx.on_next_frame(win, move |s, _, cx| s.reveal(id, cx));
            }
        }
        let mut old = std::mem::take(&mut self.messages);
        let mut list = div()
            .absolute()
            .left_0()
            .top(px(40.))
            .w(px(240.))
            .h(px(60.))
            .bg(rgb(0xffffff))
            .id("diagnostics")
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .track_focus(&self.list)
            .role(Role::ListBox)
            .aria_label(String::from_utf16_lossy(&data.list_label));
        for row in &data.rows {
            let message = old.remove(&row.id).unwrap_or_else(|| match &row.content {
                LintPanelRowContent::Diagnostic(d) => d
                    .render_message
                    .as_ref()
                    .and_then(|r| r.render(&self.view))
                    .unwrap_or_else(|| Message {
                        text: String::from_utf16_lossy(&d.message),
                        height: 20.,
                    }),
                LintPanelRowContent::Empty(text) => Message {
                    text: String::from_utf16_lossy(text),
                    height: 20.,
                },
            });
            let active = Some(row.id) == data.active_descendant;
            list = list.child(
                div()
                    .w_full()
                    .h(px(message.height))
                    .id(row.id.to_string())
                    .role(Role::ListBoxOption)
                    .aria_label(message.text.clone())
                    .when(active, |e| e.aria_selected(true).bg(rgb(0x497ab2)))
                    .child(message.text.clone()),
            );
            self.messages.insert(row.id, message);
        }
        let active = data
            .rows
            .iter()
            .position(|r| Some(r.id) == data.active_descendant);
        list = list.a11y_synthetic_children(move |tree| {
            if let Some(option) = active.and_then(|i| tree.parent_node().children().get(i).copied())
            {
                tree.parent_node().set_active_descendant(option);
            }
        });
        div()
            .size_full()
            .relative()
            .bg(rgb(0xffffff))
            .track_focus(&self.root)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .id("editor")
                    .track_focus(&self.editor)
                    .role(Role::TextInput)
                    .aria_label("Editor")
                    .child(String::from_utf16_lossy(
                        &self.view.state().text().to_units(),
                    )),
            )
            .child(list)
            .child(
                div()
                    .absolute()
                    .left(px(246.))
                    .top(px(40.))
                    .id("close")
                    .role(Role::Button)
                    .aria_label(String::from_utf16_lossy(&data.close_label))
                    .child("×"),
            )
    }
}
fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.open_window(WindowOptions::default(), |win, cx| {
            win.set_window_title("codemirror-rs lint scrolling");
            cx.new(|cx| Scene::new(win, cx))
        })
        .unwrap();
    });
}
