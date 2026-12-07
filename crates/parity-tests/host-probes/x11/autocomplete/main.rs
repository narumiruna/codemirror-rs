//! The scene only installs sources, a stock completion list, and a state observer.
use codemirror_native_autocomplete::{
    CompletionAppearance, CompletionInfo, InfoFactory, InfoResult, NativeCompletionList,
    OptionFragment,
};
use codemirror_native_view::{NativeCommand, NativeEditor, TextStyle};
use codemirror_rs::{
    Precedence,
    autocomplete::utf16::*,
    utf16::{
        EditorSelection, EditorState, Extension, READ_ONLY, TextInput,
        view::{
            EditorView,
            keymap::{KeyBinding, KeyPlatform, keymap_input},
            update_listener,
        },
    },
};
use futures_channel::oneshot;
use gpui::{prelude::*, *};
use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn provider(from: usize, labels: &[&str]) -> CompletionProvider {
    let options: Arc<[_]> = labels
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut item = PickedCompletion::from(&Completion::new(&units(s)));
            item.display_label = Some(units(&format!("Shown {s}")));
            item.kind = Some(units("function"));
            item.detail = Some(units("detail"));
            item.info = Some(units(&format!("About {s}")));
            item.section = Some((units(if i < 2 { "A" } else { "B" }), SectionRank::ByName));
            Arc::new(item)
        })
        .collect();
    CompletionProvider::Sync(Arc::new(move |_, _, explicit| {
        Ok(explicit.then(|| CompletionSourceResult {
            from,
            to: None,
            options: options.clone(),
            valid_for: Some(Arc::new(|_, _, _| true)),
            filter: false,
            commit_characters: [".", "e", "é"].map(units).into(),
        }))
    }))
}
type Events = Arc<Mutex<Vec<String>>>;
fn info_factory(events: Events, release: Arc<Mutex<Option<oneshot::Receiver<()>>>>) -> InfoFactory {
    Arc::new(move |item, _, _, cx| {
        let label = String::from_utf16_lossy(&item.label);
        events.lock().unwrap().push(format!("request:{label}"));
        let text = format!("About {label}");
        let drop_log = events.clone();
        let dropped = label.clone();
        let info = CompletionInfo {
            description: Some(text.clone()),
            draw: Box::new(move || div().child(text.clone()).into_any_element()),
            destroy: Some(Box::new(move || {
                drop_log.lock().unwrap().push(format!("destroy:{dropped}"))
            })),
        };
        if label == "two"
            && let Some(receiver) = release.lock().unwrap().take()
        {
            let completed = events.clone();
            InfoResult::Pending(cx.spawn(async move |_| {
                receiver
                    .await
                    .map_err(|_| "info sender dropped".to_owned())?;
                completed.lock().unwrap().push("resolved:two".into());
                Ok(Some(info))
            }))
        } else {
            InfoResult::Ready(info)
        }
    })
}
struct Scene {
    editor: Entity<NativeEditor>,
    picked: Arc<Mutex<String>>,
    override_slot: codemirror_rs::utf16::Compartment,
    policy: codemirror_rs::utf16::Compartment,
    outside: FocusHandle,
    release: Option<oneshot::Sender<()>>,
    info_events: Events,
}
impl Render for Scene {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        div()
            .relative()
            .size_full()
            .child(self.editor.clone())
            .child(
                div()
                    .absolute()
                    .left(px(12.))
                    .top(px(132.))
                    .bg(rgb(0xf49237))
                    .occlude()
                    .w(px(80.))
                    .h(px(32.))
                    .track_focus(&self.outside)
                    .child("Outside")
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        cx.stop_propagation();
                        outside.focus(w, cx)
                    }),
            )
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "f12" {
                    cx.quit();
                    return;
                }
                if e.keystroke.key == "f7" {
                    s.release.take().unwrap().send(()).unwrap();
                    return;
                }
                if e.keystroke.key == "f6" {
                    println!(
                        "info {}",
                        std::mem::take(&mut *s.info_events.lock().unwrap()).join(",")
                    );
                    return;
                }
                if e.keystroke.key == "f9" {
                    s.editor.update(cx, |ed, cx| {
                        let policy = s
                            .policy
                            .reconfigure(READ_ONLY.of(!ed.view.state().read_only()));
                        ed.view
                            .dispatch(&[codemirror_rs::utf16::TransactionSpec {
                                effects: &[policy],
                                ..Default::default()
                            }])
                            .unwrap();
                        cx.notify();
                    });
                    return;
                }
                if e.keystroke.key == "f8" {
                    let effect = s
                        .override_slot
                        .reconfigure(override_deferred_completion_source(
                            DeferredCompletionSource::new(false, |_| {}),
                        ));
                    s.editor.update(cx, |ed, cx| {
                        ed.view
                            .dispatch(&[codemirror_rs::utf16::TransactionSpec {
                                effects: &[effect],
                                ..Default::default()
                            }])
                            .unwrap();
                        cx.notify()
                    });
                    return;
                }
                if e.keystroke.key != "f4" {
                    return;
                }
                let editor = s.editor.read(cx);
                let state = editor.view.state();
                let rows = current_completions(state);
                println!(
                    "snapshot {}|{}|{}|{}|{}|{}",
                    String::from_utf16_lossy(&state.text().to_units()),
                    state.selection().main().head(),
                    rows.len(),
                    selected_completion_index(state).map_or(-1, |i| i as i32),
                    s.picked.lock().unwrap(),
                    editor.focus_handle(cx).is_focused(w)
                );
            }))
    }
}
fn main() {
    let placement = std::env::args().nth(1);
    gpui_platform::application().run(move |cx| {
        cx.open_window(WindowOptions::default(), move |w, cx| {
            w.set_window_title("codemirror completion list");
            cx.new(|cx| {
                let info_events = Events::default();
                let (sender, receiver) = oneshot::channel();
                let picked = Arc::new(Mutex::new(String::from("-")));
                let log = picked.clone();
                let override_slot = codemirror_rs::utf16::Compartment::new();
                let policy = codemirror_rs::utf16::Compartment::new();
                let first = std::sync::atomic::AtomicBool::new(true);
                let mode = placement.as_deref().unwrap_or("");
                let rtl = mode.starts_with("rtl");
                let centered = mode.ends_with("center");
                let prefix = if centered { 46 } else { 0 };
                let doc = if placement.is_some() {
                    format!("{}אבגדהו z", if rtl { "א" } else { "m" }.repeat(prefix))
                } else {
                    "🦀 z".into()
                };
                let state = EditorState::new_with_extensions(
                    TextInput::Units(&units(&doc)),
                    EditorSelection::single(prefix + 4, prefix + 4),
                    Extension::group([
                        CompletionAppearance {
                            info: Some(if placement.is_some() {
                                Arc::new(move |_, _, _, _| {
                                    InfoResult::Ready(CompletionInfo {
                                        description: None,
                                        destroy: None,
                                        draw: Box::new(move || {
                                            div()
                                                .w(px(if centered { 68. } else { 148. }))
                                                .h(px(10.))
                                                .bg(rgb(0xab34ef))
                                                .into_any_element()
                                        }),
                                    })
                                })
                            } else {
                                info_factory(
                                    info_events.clone(),
                                    Arc::new(Mutex::new(Some(receiver))),
                                )
                            }),
                            add_to_options: vec![(
                                90,
                                Arc::new(|_, _, ranges| {
                                    assert!(
                                        ranges.is_empty(),
                                        "unfiltered source has no match spans"
                                    );
                                    Some(OptionFragment {
                                        accessible_text: " verified".into(),
                                        element: div()
                                            .w(px(8.))
                                            .h(px(8.))
                                            .bg(rgb(0xff00ff))
                                            .into_any_element(),
                                    })
                                }),
                            )],
                            position_info: if placement.is_some() {
                                None
                            } else {
                                Some(Arc::new(|r| {
                                    point(r.list.right() + px(18.), r.option.top())
                                }))
                            },
                            ..Default::default()
                        }
                        .extension(),
                        codemirror_native_view::TEXT_DIRECTION.of(if rtl {
                            codemirror_rs::view::bidi::Direction::Rtl
                        } else {
                            codemirror_rs::view::bidi::Direction::Ltr
                        }),
                        policy.of(READ_ONLY.of(false)),
                        keymap_input(vec![KeyBinding::new(
                            "ArrowDown",
                            NativeCommand::new(move |_| {
                                first.swap(false, std::sync::atomic::Ordering::Relaxed)
                            }),
                        )])
                        .with_precedence(Precedence::Highest),
                        autocompletion(),
                        CompletionDisplay {
                            max_rendered_options: NonZeroUsize::new(2),
                            ..Default::default()
                        }
                        .extension(),
                        override_slot.of(override_completion_sources(Arc::from([
                            provider(prefix, &[]),
                            provider(prefix + 3, &["one", "two", "three", "four", "five"]),
                        ]))),
                        update_listener(move |u| {
                            for t in u.transactions() {
                                if let Some(p) = t.transaction().annotation(picked_completion()) {
                                    *log.lock().unwrap() = String::from_utf16_lossy(&p.label)
                                }
                            }
                            Ok(())
                        }),
                    ]),
                )
                .unwrap();
                let editor = cx.new(|cx| {
                    NativeEditor::new(
                        EditorView::new(state),
                        TextStyle {
                            family: "DejaVu Sans Mono".into(),
                            size: 16.,
                            line_height: 20.,
                        },
                        w,
                        cx,
                    )
                    .with_overlay(NativeCompletionList::new(KeyPlatform::Linux))
                });
                editor.read(cx).focus_handle(cx).focus(w, cx);
                Scene {
                    editor,
                    picked,
                    override_slot,
                    policy,
                    outside: cx.focus_handle(),
                    release: Some(sender),
                    info_events,
                }
            })
        })
        .unwrap();
    });
}
