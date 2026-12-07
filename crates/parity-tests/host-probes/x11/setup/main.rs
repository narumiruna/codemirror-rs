use std::{
    ops::Range,
    sync::{Arc, Mutex},
    time::SystemTime,
};

use codemirror_rs::{
    Precedence, Transaction,
    autocomplete::utf16::{
        Completion, CompletionSourceResult, PickedCompletion, ViewCompletions, completion_source,
        picked_completion,
    },
    commands::bindings::CommandId,
    language::{
        go::utf16::{completion_support, go_extension, local_completion_source},
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::go_language,
    theme_one_dark::Color,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
        command_keys::CommandKeyDispatcher,
        setup::{basic_setup, minimal_setup},
        theme_one_dark::{completion_selection_colors, gutter_style, tooltip_surface_colors},
        view::{
            EditorView,
            active_lines::active_line_decorations,
            events::HostEvent,
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
            line_numbers::line_number_projection,
            update_listener,
        },
    },
};
use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, FocusHandle, IntoElement,
    KeyDownEvent, MouseButton, Pixels, Point, Render, Task, TextAlign, TextRun, UTF16Selection,
    Window, WindowOptions, canvas, div, font, point, prelude::*, px, rgb, rgba,
};
use serde_json::json;

type Log = Arc<Mutex<Vec<String>>>;
fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}
fn string(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}
fn source(calls: Log) -> Extension {
    completion_source(Arc::new(move |state, pos, explicit| {
        calls.lock().unwrap().push(format!(
            "{pos}:{}",
            if explicit { "explicit" } else { "typed" }
        ));
        let word = pos > 0 && state.text().to_units()[pos - 1] == u16::from(b'a');
        Ok((explicit || word).then(|| CompletionSourceResult {
            from: pos - usize::from(word),
            to: None,
            filter: false,
            valid_for: None,
            commit_characters: vec![units(".")],
            options: ["alpha", "alpine"]
                .map(|s| Arc::new(PickedCompletion::from(&Completion::new(&units(s)))))
                .into(),
        }))
    }))
}
fn down(precedence: Precedence) -> Extension {
    keymap_input(vec![KeyBinding::new("ArrowDown", CommandId::SelectAll)])
        .with_precedence(precedence)
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> gpui::Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}
struct Scene {
    view: EditorView,
    keys: CommandKeyDispatcher,
    editor: FocusHandle,
    outside: FocusHandle,
    preset: Compartment,
    language: Compartment,
    binding: Compartment,
    source: Extension,
    calls: Log,
    edits: Log,
    routes: Vec<String>,
    timer: Option<Task<()>>,
    frame: u32,
}
impl Scene {
    fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let calls = Log::default();
        let edits = Log::default();
        let source = source(calls.clone());
        let (preset, language, binding) =
            (Compartment::new(), Compartment::new(), Compartment::new());
        let mode = std::env::args().nth(1);
        let mounted = mode.as_deref() == Some("--go-mounted");
        let go = mounted || mode.as_deref() == Some("--go");
        let trace = edits.clone();
        let listener = update_listener(move |update| {
            for step in update.transactions() {
                let tr = step.transaction();
                if tr.doc_changed() {
                    trace.lock().unwrap().push(format!(
                        "{}:{}:{}",
                        tr.annotation(Transaction::user_event_annotation()).unwrap(),
                        tr.annotation(picked_completion()).map_or_else(
                            || "-".into(),
                            |item| {
                                let mut label = string(&item.label);
                                if go {
                                    let state = step.start();
                                    let at = state.selection().main().head();
                                    let local = local_completion_source();
                                    let options = local(state, at, true).unwrap().unwrap().options;
                                    let same =
                                        options.iter().any(|o| std::ptr::eq(o.as_ref(), item));
                                    let nested = mounted
                                        && yaml_frontmatter_syntax_utf16(state)
                                            .unwrap()
                                            .is_some_and(|syntax| {
                                                syntax.body.as_ref().is_some_and(|body| {
                                                    body.range.contains(&at)
                                                        && body.tree.root().name() == "SourceFile"
                                                })
                                            });
                                    label.push_str(if !same {
                                        "=copy"
                                    } else if nested {
                                        "=mounted-source"
                                    } else {
                                        "=source"
                                    });
                                }
                                label
                            }
                        ),
                        string(&tr.state.text().to_units())
                    ));
                }
            }
            Ok(())
        });
        let (doc, setup, support) = if go {
            (
                "var v=z; var zzA,zzB=1,2",
                basic_setup(),
                if mounted {
                    Extension::group([
                        YamlUnitFrontmatterLanguage::with_go(go_language().clone()).extension(),
                        completion_support(),
                    ])
                } else {
                    go_extension()
                },
            )
        } else {
            ("🦀 ", minimal_setup(), source.clone())
        };
        let ext = Extension::group([
            binding.of(if go {
                Extension::default()
            } else {
                down(Precedence::High)
            }),
            preset.of(setup),
            language.of(support),
            listener,
        ]);
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units(doc)),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let outside = cx.focus_handle();
        outside.focus(win, cx);
        let editor = cx.focus_handle();
        cx.on_blur(&editor, win, |scene, win, cx| {
            scene
                .view
                .run_host_event(&mut HostEvent::new("blur", &(), false, false), |_| false);
            scene.changed(win, cx);
        })
        .detach();
        let view = EditorView::new(state);
        assert_eq!(ViewCompletions::get(&view).is_some(), go);
        Self {
            view,
            keys: CommandKeyDispatcher::new(KeyPlatform::Linux),
            editor,
            outside,
            preset,
            language,
            binding,
            source,
            calls,
            edits,
            routes: Vec::new(),
            timer: None,
            frame: 0,
        }
    }
    // A changed deadline replaces the outstanding task. A timer only addresses
    // the plugin currently installed in this view, never a detached source.
    fn changed(&mut self, win: &Window, cx: &mut Context<Self>) {
        self.timer = ViewCompletions::get(&self.view)
            .and_then(|d| d.next_wake())
            .map(|delay| {
                cx.spawn_in(win, async move |entity, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = entity.update_in(cx, |scene, win, cx| {
                        ViewCompletions::poll(&mut scene.view).unwrap();
                        scene.changed(win, cx);
                    });
                })
            });
        cx.notify();
    }
    fn numbers(&self) -> Vec<(String, bool)> {
        line_number_projection(self.view.state(), 1..=1)
            .unwrap()
            .into_iter()
            .flat_map(|p| p.rows)
            .map(|r| {
                (
                    string(r.markers.iter().find_map(|m| m.content.as_deref()).unwrap()),
                    r.markers
                        .iter()
                        .any(|m| m.element_class == "cm-activeLineGutter"),
                )
            })
            .collect()
    }
    fn snapshot(&mut self, win: &Window) {
        let state = self.view.state();
        let sel = state.selection().main();
        let mut rows = Vec::new();
        if let Some(d) = ViewCompletions::get(&self.view) {
            for (i, row) in d.session.displayed_rows().iter().enumerate() {
                let selected = d.session.ready().and_then(|r| r.selected_index()) == Some(i);
                rows.push(string(&row.item.label) + if selected { "*" } else { "" });
            }
        }
        println!(
            "state {}",
            json!([
                self.editor.is_focused(win),
                string(&state.text().to_units()),
                sel.anchor(),
                sel.head(),
                self.numbers().into_iter().map(|n| n.0).collect::<Vec<_>>(),
                rows,
                std::mem::take(&mut *self.calls.lock().unwrap()),
                std::mem::take(&mut *self.edits.lock().unwrap()),
                std::mem::take(&mut self.routes)
            ])
        );
        self.frame += 1;
    }
    fn key(&mut self, ev: &KeyDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        match k.key.as_str() {
            "f12" => {
                cx.quit();
                return;
            }
            "f4" => {
                self.snapshot(win);
                cx.notify();
                return;
            }
            "f2" | "f3" | "f5" | "f6" => {
                let effects = match k.key.as_str() {
                    "f2" => vec![
                        self.preset
                            .reconfigure(Extension::group([basic_setup(), basic_setup()])),
                        self.language.reconfigure(Extension::default()),
                    ],
                    "f3" => vec![self.language.reconfigure(self.source.clone())],
                    "f5" => vec![self.binding.reconfigure(down(Precedence::Highest))],
                    _ => vec![self.preset.reconfigure(minimal_setup())],
                };
                self.view
                    .dispatch(&[TransactionSpec {
                        effects: &effects,
                        ..Default::default()
                    }])
                    .unwrap();
                assert_eq!(ViewCompletions::get(&self.view).is_some(), k.key != "f6");
            }
            name if self.editor.is_focused(win) => {
                let name = match name {
                    "down" => "ArrowDown",
                    "enter" => "Enter",
                    "space" => " ",
                    k => k,
                };
                let m = k.modifiers;
                // apply_input stamps transactions with epoch milliseconds. Use
                // that same clock for history grouping on the key dispatch path.
                let out = self
                    .keys
                    .dispatch(
                        &mut self.view,
                        "editor",
                        KeyEvent::new(
                            name,
                            KeyModifiers {
                                shift: m.shift,
                                control: m.control,
                                alt: m.alt,
                                meta: m.platform,
                            },
                        ),
                        SystemTime::UNIX_EPOCH.elapsed().unwrap(),
                        Default::default(),
                    )
                    .unwrap();
                let route = match name {
                    " " if m.control => Some("start"),
                    "ArrowDown" | "." => Some(name),
                    _ => None,
                };
                if let Some(route) = route {
                    self.routes.push(format!("{route}:{}", out.key.handled));
                }
                if out.key.handled {
                    cx.stop_propagation();
                }
            }
            _ => return,
        }
        self.changed(win, cx);
    }
}
impl Render for Scene {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.view.state();
        let doc = string(&state.text().to_units());
        let numbers = self.numbers();
        let left = if numbers.is_empty() { 0. } else { 42. };
        let active = active_line_decorations(state, |pos| {
            state.text().line_at(pos).map(|l| l.range.start)
        })
        .unwrap()
        .iter(0)
        .next()
        .is_some();
        let line = win.text_system().shape_line(
            doc.clone().into(),
            px(20.),
            &[TextRun {
                len: doc.len(),
                font: font("DejaVu Sans Mono"),
                color: rgb(0).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let x = |units| {
            left + 4. + f32::from(line.x_for_index(string(&state.text().to_units()[..units]).len()))
        };
        let sel = state.selection().main();
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .track_focus(&self.outside)
            .on_key_down(cx.listener(Self::key));
        for (label, active) in numbers {
            let g = gutter_style(state, Default::default());
            let style = if active { g.active_line } else { g.surface };
            root = root.child(
                rect(0., 32., left, 32.)
                    .bg(rgba(style.background.rgba32()))
                    .text_color(rgba(style.foreground.rgba32()))
                    .child(label),
            );
        }
        let line_hit = line.clone();
        let painted = line.clone();
        let hit_doc = doc.clone();
        let entity = cx.entity();
        let focus = self.editor.clone();
        let mut body = rect(left, 32., 460. - left, 32.).track_focus(&self.editor);
        if active {
            body = body.bg(rgba(0xcceeff44));
        } // stock light .cm-activeLine
        if self.editor.is_focused(win) {
            body = body.child(
                rect(
                    x(sel.from()) - left,
                    0.,
                    (x(sel.to()) - x(sel.from())).max(1.),
                    32.,
                )
                .bg(rgb(if sel.is_empty() { 0 } else { 0xd7d4f0 })),
            );
        }
        body = body
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), win, cx| {
                        if focus.is_focused(win) {
                            win.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                        }
                        painted
                            .paint(
                                point(bounds.origin.x + px(4.), bounds.origin.y),
                                px(32.),
                                TextAlign::Left,
                                None,
                                win,
                                cx,
                            )
                            .unwrap();
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |scene, event: &gpui::MouseDownEvent, win, cx| {
                    let byte = line_hit.closest_index_for_x(event.position.x - px(left + 4.));
                    let pos = hit_doc[..byte].encode_utf16().count();
                    scene.editor.focus(win, cx);
                    scene
                        .view
                        .dispatch(&[TransactionSpec {
                            selection: Some(&EditorSelection::single(pos, pos)),
                            user_event: Some("select.pointer"),
                            ..Default::default()
                        }])
                        .unwrap();
                    scene.changed(win, cx);
                }),
            );
        root = root.child(body).child(
            rect(8., 165., 82., 30.)
                .bg(rgb(0xeeeeee))
                .child("Outside")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|scene, _, win, cx| scene.outside.focus(win, cx)),
                ),
        );
        if let Some(d) = ViewCompletions::get(&self.view) {
            for (i, row) in d.session.displayed_rows().iter().enumerate() {
                let selected = d.session.ready().and_then(|s| s.selected_index()) == Some(i);
                let style = if selected {
                    completion_selection_colors(state, false)
                } else {
                    tooltip_surface_colors(state, Color::from_rgba32(255))
                };
                let at = x(row.range.start);
                let row = row.clone();
                root = root.child(
                    rect(at, 64. + 32. * i as f32, 220., 32.)
                        .bg(rgba(style.background.rgba32()))
                        .text_color(rgba(style.foreground.rgba32()))
                        .child(string(&row.item.label))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |scene, _, win, cx| {
                                win.prevent_default();
                                scene.editor.focus(win, cx);
                                cx.stop_propagation();
                                let state = scene.view.state().clone();
                                if let Some(pick) = ViewCompletions::get(&scene.view)
                                    .and_then(|d| d.session.accept_pointer(&state, &row).unwrap())
                                {
                                    scene.view.dispatch_prepared(pick).unwrap();
                                    scene.changed(win, cx);
                                }
                            }),
                        ),
                );
            }
        }
        root.child(rect(0., 0., 12., 12.).bg(rgb(0xc83400 + self.frame)))
    }
}

impl EntityInputHandler for Scene {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        String::from_utf16(self.view.state().text().to_units().get(r)?).ok()
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = self.view.state().selection().main();
        Some(UTF16Selection {
            range: s.from()..s.to(),
            reversed: s.head() < s.anchor(),
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        assert!(self.editor.is_focused(win));
        let s = self.view.state().selection().main();
        let text = self.view.state().to_text(&units(text)).unwrap();
        self.view
            .apply_input(range.unwrap_or(s.from()..s.to()), &text, None)
            .unwrap();
        self.changed(win, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        unreachable!("US keyboard without IME")
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        None
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
fn main() {
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs setup probe");
                cx.new(|cx| Scene::new(win, cx))
            })
            .unwrap();
        },
    );
}
