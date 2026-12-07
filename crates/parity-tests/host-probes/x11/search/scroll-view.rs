use codemirror_rs::{EditorState, Extension, Transaction, search, utf16 as u, view};
use gpui::{App, Context, FocusHandle, KeyDownEvent, Role, Window, WindowOptions, div, prelude::*};
use serde_json::json;
use view::ScrollStrategy;

const DOC: &str = "one one";
use view::panels::PanelPlacement;

use std::sync::Arc;
struct SidePanel(bool, view::ViewHost);
impl SidePanel {
    fn side(&self) -> PanelPlacement {
        if self.0 {
            PanelPlacement::Top
        } else {
            PanelPlacement::Bottom
        }
    }
    fn label(&self) -> &'static str {
        if self.0 {
            "Focused panel"
        } else {
            "Sibling panel"
        }
    }
}
impl search::SearchPanel for SidePanel {
    fn placement(&self) -> Option<PanelPlacement> {
        Some(self.side())
    }
}
impl u::view::panels::Panel for SidePanel {
    fn placement(&self, _: &u::EditorState) -> Option<PanelPlacement> {
        Some(self.side())
    }
}

fn strategy(focused: bool) -> ScrollStrategy {
    if focused {
        ScrollStrategy::Center
    } else {
        ScrollStrategy::Nearest
    }
}

// Both siblings get the same query, callback and starting state. Neither
// callback captures a focus handle, editor index, or per-view configuration.
enum Models {
    Bytes(EditorState, Box<[view::EditorView<()>; 2]>),
    Units(u::EditorState, Box<[u::view::EditorView; 2]>),
}

impl Models {
    fn bytes(hosts: &[Arc<usize>; 2]) -> Self {
        let mut start = EditorState::with_extensions(
            DOC,
            Extension::group([
                search::search_panel_view_factory(|context| {
                    assert!(search::search_panel_open(context.state));
                    SidePanel(context.focused, context.host.clone())
                }),
                search::scroll_to_match(|range, request| {
                    view::SCROLL_INTO_VIEW.of(view::ScrollTarget {
                        y: strategy(request.view().unwrap().focused()),
                        ..view::ScrollTarget::new(range)
                    })
                }),
            ]),
        )
        .unwrap();
        let q = search::SearchQuery::from_input("one", Default::default());
        start
            .update(Transaction::default().with_effects([search::set_search_query(q)]))
            .unwrap();
        let views = hosts
            .each_ref()
            .map(|h| view::EditorView::new_with_host(start.clone(), view::ViewHost::bind(h)));
        Self::Bytes(start, Box::new(views))
    }

    fn units(hosts: &[Arc<usize>; 2]) -> Self {
        let state = u::EditorState::new_with_extensions(
            u::TextInput::Units(&DOC.encode_utf16().collect::<Vec<_>>()),
            u::EditorSelection::single(0, 0),
            u::Extension::group([
                u::search::search_panel_factory(u::view::panels::PanelFactory::with_context(
                    PanelPlacement::Bottom,
                    |context| {
                        assert!(u::search::search_panel_open(context.state));
                        SidePanel(context.focused, context.host.clone())
                    },
                )),
                u::search::scroll_to_match(|range, request| {
                    u::view::SCROLL_INTO_VIEW.of(u::view::ScrollTarget {
                        y: strategy(request.view().unwrap().focused()),
                        ..u::view::ScrollTarget::new(range)
                    })
                }),
            ]),
        )
        .unwrap();
        let q = u::search::SearchQuery::from_input(
            &"one".encode_utf16().collect::<Vec<_>>(),
            Default::default(),
        );
        let start = state
            .resolve_transaction(&[u::TransactionSpec {
                effects: &[u::search::set_search_query(q)],
                ..u::TransactionSpec::default()
            }])
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        let views = hosts
            .each_ref()
            .map(|h| u::view::EditorView::new_with_host(start.clone(), view::ViewHost::bind(h)));
        Self::Units(start, Box::new(views))
    }

    fn reset(&mut self) {
        match self {
            Self::Bytes(start, views) => views.iter_mut().for_each(|v| v.set_state(start.clone())),
            Self::Units(start, views) => views.iter_mut().for_each(|v| v.set_state(start.clone())),
        }
    }

    fn text(&self, i: usize) -> String {
        match self {
            Self::Bytes(_, views) => views[i].state().text().as_str().to_owned(),
            Self::Units(_, views) => {
                String::from_utf16(&views[i].state().text().to_units()).unwrap()
            }
        }
    }

    fn close(&mut self, i: usize) {
        match self {
            Self::Bytes(_, views) => {
                let v = &mut views[i];
                let tx = search::close_search_panel(v.state()).unwrap();
                v.update(tx, (), |_| (None, ())).unwrap();
            }
            Self::Units(_, views) => {
                let v = &mut views[i];
                let tx = u::search::close_search_panel(v.state()).unwrap().unwrap();
                v.dispatch(&[tx.as_spec()]).unwrap();
            }
        }
    }

    fn panel(&self, i: usize) -> Option<(&SidePanel, bool)> {
        match self {
            Self::Bytes(_, views) => Some((
                search::get_search_panel::<SidePanel, _>(&views[i])?,
                search::mounted_search_panel_placement(&views[i])? == PanelPlacement::Top,
            )),
            Self::Units(_, views) => Some((
                u::search::get_search_panel::<SidePanel>(&views[i])?,
                u::view::panels::panel_groups(&views[i])
                    .top
                    .contains(&u::search::search_panel_id()),
            )),
        }
    }

    fn find(&mut self, i: usize, focused: bool) {
        let (from, to, y) = match self {
            Self::Bytes(start, views) => {
                let v = &mut views[i];
                v.set_focus(focused, ()).unwrap();
                assert!(v.state().text().same_node(start.text()));
                assert_eq!(v.state().selection(), start.selection());
                let tx = search::open_search_panel(v.state(), search::SearchPanelInput::Missing)
                    .unwrap();
                v.update(tx, (), |_| (None, ())).unwrap();
                let tx = search::find_next(v).expect("match");
                v.update(tx, (), |_| (None, ())).unwrap();
                let scroll = v.take_scroll_target().expect("accepted callback effect");
                assert_eq!(scroll.range, v.state().selection().main());
                (scroll.range.anchor(), scroll.range.head(), scroll.y)
            }
            Self::Units(start, views) => {
                let v = &mut views[i];
                v.set_focus(focused).unwrap();
                assert!(v.state().same_snapshot(start));
                let open =
                    u::search::open_search_panel(v.state(), search::SearchPanelInput::Missing)
                        .unwrap()
                        .unwrap();
                v.dispatch(&[open.as_spec()]).unwrap();
                let u::search::QueryCommandResult::Update(plan) = u::search::QueryCommand::FindNext
                    .run(v, search::SearchPanelInput::Missing)
                    .unwrap()
                else {
                    panic!("expected match")
                };
                v.dispatch(&[u::TransactionSpec {
                    user_event: Some(plan.user_event),
                    ..plan.transaction.as_spec()
                }])
                .unwrap();
                let scroll = v.take_scroll_target().expect("accepted callback effect");
                assert_eq!(scroll.range, v.state().selection().main());
                (scroll.range.from(), scroll.range.to(), scroll.y)
            }
        };
        println!(
            "reveal={}",
            json!([from, to, focused, format!("{y:?}").to_lowercase()])
        );
    }
}

struct Pair {
    models: Models,
    _hosts: [Arc<usize>; 2],
    focus: [FocusHandle; 2],
}

impl Pair {
    fn key(&mut self, ev: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "f1" => self.focus[0].focus(win, cx),
            "f4" => {
                self.focus[1].focus(win, cx);
                self.models.reset();
            }
            "f3" => {
                for (i, handle) in self.focus.iter().enumerate() {
                    self.models.find(i, handle.is_focused(win));
                }
            }
            "f12" => cx.quit(),
            _ => return,
        }
        cx.notify();
    }
}

impl Render for Pair {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().size_full().on_key_down(cx.listener(Self::key));
        for (i, label) in ["First", "Second"].into_iter().enumerate() {
            let panel = self.models.panel(i).map(|(panel, top)| {
                let name = panel.label();
                let host = panel.1.clone();
                // Route the click using the constructor's host binding, not i or the focused editor.
                let button = div()
                    .id(name)
                    .role(Role::Button)
                    .aria_label(name)
                    .child(name)
                    .on_click(cx.listener(move |pair, _, _, cx| {
                        pair.models.close(*host.get::<usize>().unwrap());
                        cx.notify();
                    }));
                (button, top)
            });
            let editor = div()
                .id(label)
                .track_focus(&self.focus[i])
                .role(Role::MultilineTextInput)
                .aria_label(label)
                .child(self.models.text(i));
            root = match panel {
                Some((panel, true)) => root.child(panel).child(editor),
                Some((panel, false)) => root.child(editor).child(panel),
                None => root.child(editor),
            };
        }
        root
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.open_window(WindowOptions::default(), |win, cx| {
            win.set_window_title("codemirror-rs Search Views");
            cx.new(|cx| {
                let hosts = [Arc::new(0), Arc::new(1)];
                let models = match std::env::args().nth(1).as_deref() {
                    Some("bytes") => Models::bytes(&hosts),
                    Some("units") => Models::units(&hosts),
                    _ => panic!("supply bytes or units"),
                };
                let focus = [(); 2].map(|_| cx.focus_handle());
                focus[0].focus(win, cx);
                Pair {
                    models,
                    focus,
                    _hosts: hosts,
                }
            })
        })
        .unwrap();
    });
}
