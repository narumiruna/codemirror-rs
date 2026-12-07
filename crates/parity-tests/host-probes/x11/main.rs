mod accessibility;
mod bidi_row;
mod clipboard;
mod collab_probe;
mod completion_probe;
mod deletion_probe;
mod drag_probe;
mod find;
mod goto_probe;
mod gutter_probe;
mod highlights;
mod layout;
mod line_field;
mod lint_probe;
mod lsp_hover_probe;
mod managed_probe;
mod merge_probe;
mod parent_probe;
mod platform_text;

use std::time::{Duration, Instant};

use clipboard::ClipboardProbe;
use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Text, Transaction,
    commands::visual::VisualSelection,
    language::HighlightProperties,
    search::{SearchPanelInput, search_panel_open},
    setup::{
        SetupEditor, SetupGeometry, SetupHostAction, SetupKeyContext, basic_setup, minimal_setup,
    },
    theme_one_dark::{
        Color, Stroke,
        ViewColorProperty::{BorderBottom, BorderTop},
        ViewColorRole::Tooltip,
        one_dark, override_view_color, selection_paint, tooltip_frame, tooltip_style, view_style,
    },
    view::{
        input::{ObservedSelection, SelectionOrigin, plan_observed_selection},
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        matches::{placeholder_extension, placeholder_projection},
        selection_layers::{
            RectangleMarker, SelectionGeometry, SelectionPlatform, draw_selection_markers,
        },
    },
};
use find::FindProbe;
use gpui::{
    AccessibleAction, App, Bounds, Context, ElementInputHandler, FocusHandle, IntoElement,
    KeyDownEvent, MouseButton, Render, Role, TextAlign, Window, WindowOptions, canvas, div, fill,
    point, prelude::*, px, rgb, size,
};
use highlights::HighlightProbe;
use layout::{Layout, ROW_HEIGHT, TEXT_LEFT, TEXT_TOP, pixel};

const WRAPPED_SOURCE: &str = "aéb céd";

struct PaintProbe {
    setup: SetupEditor<()>,
    appearance: Compartment,
    focus: FocusHandle,
    started: Instant,
    wrapped: bool,
    layout: Option<Layout>,
    visual_selection: Option<VisualSelection>,
    clipboard: Option<ClipboardProbe>,
    completion: Option<completion_probe::CompletionProbe>,
    lint: Option<lint_probe::LintProbe>,
    find: Option<FindProbe>,
    typing: bool,
    composing_scene: bool,
    bidi_scene: bool,
    bidi: Option<bidi_row::BidiRow>,
    marked: Option<std::ops::Range<usize>>,
    highlighting: Option<HighlightProbe>,
}

fn rgb24(color: Color) -> gpui::Rgba {
    rgb(color.rgba32() >> 8)
}

impl PaintProbe {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.key == "f12" {
            cx.stop_propagation();
            cx.quit();
            return;
        }
        if self.marked.is_some() {
            // The input method owns this key. Its text callback commits the mark.
            return;
        }
        if key.key == "f9" && key.modifiers.control {
            let (setup, completion) =
                completion_probe::CompletionProbe::start(completion_probe::Scene::Composition);
            self.setup = setup;
            self.completion = Some(completion);
            self.find = None;
            self.layout = None;
            self.visual_selection = None;
            self.typing = true;
            self.focus.focus(window, cx);
        } else if key.key == "f1" {
            self.setup = editor("🦀 a", 6, Extension::default());
            self.layout = None;
            self.visual_selection = None;
            self.highlighting = None;
            self.typing = true;
            self.composing_scene = true;
            self.marked = None;
            self.focus.focus(window, cx);
        } else if key.key == "f2" && self.composing_scene {
            self.setup = minimal_setup(EditorState::new(bidi_row::SOURCE), KeyPlatform::Linux);
            self.layout = None;
            self.visual_selection = None;
            self.typing = false;
            self.composing_scene = false;
            self.bidi_scene = true;
        } else if key.key == "f3" && self.bidi_scene {
            let (setup, completion) =
                completion_probe::CompletionProbe::start(completion_probe::Scene::Keyboard);
            self.setup = setup;
            self.layout = None;
            self.visual_selection = None;
            self.bidi_scene = false;
            self.typing = true;
            self.completion = Some(completion);
        } else if key.key == "f4" && self.completion.is_some() {
            let (setup, completion) =
                completion_probe::CompletionProbe::start(completion_probe::Scene::Pointer);
            self.setup = setup;
            self.layout = None;
            self.visual_selection = None;
            self.completion = Some(completion);
        } else if key.key == "f10"
            && self
                .completion
                .as_ref()
                .is_some_and(|probe| probe.is_delayed())
        {
            self.completion
                .as_mut()
                .unwrap()
                .release(self.started.elapsed());
        } else if key.key == "f5" && self.completion.is_some() {
            self.setup = lint_probe::LintProbe::start(false);
            self.completion = None;
            self.lint = Some(lint_probe::LintProbe::new(cx.focus_handle()));
            self.typing = false;
            self.layout = None;
            self.visual_selection = None;
        } else if key.key == "f7" {
            let (setup, highlighting) = HighlightProbe::start();
            self.setup = setup;
            self.layout = None;
            self.visual_selection = None;
            self.typing = false;
            self.marked = None;
            self.highlighting = Some(highlighting);
        } else if self
            .highlighting
            .as_mut()
            .is_some_and(|highlighting| highlighting.update(&key.key, &mut self.setup))
        {
            // Reconfiguration keeps the current document and selection.
        } else if key.key == "f6" {
            self.setup = editor("aé ", 4, Extension::default());
            self.find = None;
            self.layout = None;
            self.visual_selection = None;
            self.typing = true;
            self.focus.focus(window, cx);
        } else if key.key == "f5" {
            self.setup = FindProbe::editor();
            self.find = Some(FindProbe::new(cx.focus_handle()));
            self.clipboard = None;
            self.layout = None;
            self.visual_selection = None;
            self.wrapped = false;
            self.focus.focus(window, cx);
        } else if key.key == "f4" {
            self.setup = ClipboardProbe::editor();
            self.clipboard = Some(ClipboardProbe::default());
            self.layout = None;
            self.visual_selection = None;
            self.wrapped = false;
        } else if key.key == "f3" {
            self.setup = editor(WRAPPED_SOURCE, 1, Extension::default());
            self.layout = None;
            self.visual_selection = None;
            self.wrapped = true;
        } else if key.key == "f2" {
            let next = Extension::group([
                override_view_color(Tooltip, BorderTop, Color::from_rgba32(0x8b54_2eff)),
                override_view_color(Tooltip, BorderBottom, Color::from_rgba32(0x1040_80ff)),
            ]);
            let setting = Transaction::default().with_effects([self.appearance.reconfigure(next)]);
            self.setup
                .view_mut()
                .update(setting, (), |_| (None, ()))
                .unwrap();
        } else if !(key.modifiers.control
            && self
                .clipboard
                .as_mut()
                .is_some_and(|clipboard| clipboard.handle(&key.key, &mut self.setup, cx)))
        {
            let m = &key.modifiers;
            let name = match key.key.as_str() {
                "backspace" => "Backspace",
                "left" => "ArrowLeft",
                "down" => "ArrowDown",
                "up" => "ArrowUp",
                "home" => "Home",
                "pagedown" => "PageDown",
                "pageup" => "PageUp",
                "escape" => "Escape",
                "enter" => "Enter",
                "right" => "ArrowRight",
                "end" => "End",
                "delete" => "Delete",
                "space" => " ",
                "f8" => "F8",
                other => other,
            };
            let modifiers = KeyModifiers {
                alt: m.alt,
                control: m.control,
                meta: m.platform,
                shift: m.shift,
            };
            let event = match name.as_bytes() {
                [letter @ b'a'..=b'z'] => {
                    // The private US keymap reports lowercase GPUI key names even with Shift.
                    let code = u16::from(letter.to_ascii_uppercase());
                    KeyEvent::from_legacy_key_code(None, code, modifiers, KeyPlatform::Linux)
                }
                _ => KeyEvent::new(name, modifiers),
            };
            if self.lint_key(event, &key.key, window, cx) {
                return;
            }
            let source = self.setup.view().state().text();
            let geometry: Option<&dyn codemirror_rs::commands::visual::VisualGeometry> =
                if self.bidi_scene {
                    self.bidi
                        .as_ref()
                        .filter(|bidi| bidi.matches(source))
                        .map(|bidi| bidi as _)
                } else {
                    self.layout
                        .as_ref()
                        .filter(|layout| self.wrapped && layout.matches(source))
                        .map(|layout| layout as _)
                };
            let geometry = geometry.map(|geometry| SetupGeometry {
                geometry,
                selection: self.visual_selection.as_ref(),
            });
            let input = self
                .find
                .as_ref()
                .map_or(SearchPanelInput::Missing, |find| {
                    find.input(self.setup.view().state(), window)
                });
            let scope = if input == SearchPanelInput::Focused {
                "search-panel"
            } else {
                "editor"
            };
            let result = self
                .setup
                .key_event_with(
                    event,
                    self.started.elapsed(),
                    (),
                    SetupKeyContext {
                        scope,
                        search_panel_input: input,
                        geometry,
                        completion: self.completion.as_mut().map(|probe| probe.context()),
                        ..Default::default()
                    },
                )
                .unwrap();
            let field_handled = !result.key.handled
                && input == SearchPanelInput::Focused
                && self
                    .find
                    .as_mut()
                    .is_some_and(|find| find.key(&mut self.setup, event, self.started.elapsed()));
            if !result.key.handled && !field_handled {
                return;
            }
            self.visual_selection = result.visual_selection;
            if let Some(SetupHostAction::ActivateLintHover { from, to }) = result.host_action {
                self.activate_lint_navigation(from, to);
            }
            if result.host_action == Some(SetupHostAction::FocusLintPanel)
                && let Some(lint) = &self.lint
            {
                lint.focus.focus(window, cx);
            }
            if let Some(find) = &mut self.find {
                if result.host_action == Some(SetupHostAction::FocusSearchPanel) {
                    if input != SearchPanelInput::Focused {
                        find.select_query(self.setup.view().state());
                    }
                    find.focus.focus(window, cx);
                } else if result.host_action == Some(SetupHostAction::SelectSearchInput) {
                    find.reselect();
                } else if input == SearchPanelInput::Focused
                    && !search_panel_open(self.setup.view().state())
                {
                    self.focus.focus(window, cx);
                }
            }
        }
        cx.stop_propagation();
        self.completion_after_event(cx);
        let status = if let Some(lint) = &self.lint {
            lint.status(self.setup.view().state(), &self.focus, window)
        } else if let Some(completion) = &self.completion {
            assert!(
                self.focus.is_focused(window),
                "completion must retain editor focus"
            );
            completion.status()
        } else if self.composing_scene {
            self.composition_status()
        } else {
            self.find.as_ref().map_or_else(String::new, |find| {
                find.status(self.setup.view().state(), window, &self.focus)
            })
        };
        self.report(if key.key == " " { "space" } else { &key.key }, &status);
        if self.highlighting.is_some() {
            let state = self.setup.view().state();
            HighlightProbe::report(state, &key.key, editor_foreground(state));
        }
        cx.notify();
    }

    fn hit(&mut self, x: f64, y: f64, focused: bool, cx: &mut Context<Self>) {
        let view = self.setup.view_mut();
        let caret = if self.bidi_scene {
            self.bidi
                .as_ref()
                .filter(|bidi| bidi.matches(view.state().text()))
                .and_then(|bidi| bidi.hit(x, y))
        } else {
            self.layout
                .as_ref()
                .filter(|layout| {
                    layout.matches(view.state().text())
                        && (TEXT_TOP..TEXT_TOP + ROW_HEIGHT * layout.rows() as f64).contains(&y)
                })
                .and_then(|layout| layout.hit(x, y))
                .map(|hit| EditorSelection::cursor(hit.position, Some(hit.assoc), None, None))
        };
        let Some(caret) = caret else {
            return;
        };
        let Some(plan) = plan_observed_selection(
            view.state(),
            ObservedSelection {
                range: caret,
                focused,
                editable: true,
                composing: false,
                last_origin: Some((SelectionOrigin::Pointer, Duration::ZERO)),
                atoms: &[],
            },
        )
        .unwrap() else {
            return;
        };
        view.update(plan, (), |_| (None, ())).unwrap();
        self.visual_selection = None;
        self.report("mouse", "");
        cx.notify();
    }

    fn report(&self, event: &str, status: &str) {
        let view = self.setup.view();
        let range = view.state().selection().main();
        let scene = if self.bidi_scene { " bidi" } else { "" };
        println!(
            "event={event} text={} anchor={} head={} undo={}{status}{scene}",
            view.state().text().as_str(),
            range.anchor(),
            range.head(),
            view.undo_depth()
        );
    }
}

// Separate from the scene colors and text being tested.
fn scene_marker() -> gpui::Div {
    div()
        .absolute()
        .left(px(6.))
        .top(px(6.))
        .size(px(4.))
        .bg(rgb(0xc83400))
}

impl Render for PaintProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.setup.view().state();
        let palette = view_style(state).map(|style| style.editor);
        let frame = tooltip_frame(state);
        let foreground = editor_foreground(state);
        let runs = if self.highlighting.is_some() {
            HighlightProbe::runs(state, foreground)
        } else {
            vec![highlights::run(
                state.text().len(),
                foreground,
                HighlightProperties::EMPTY,
            )]
        };
        let mut layout = Layout::new(window, state.text(), &runs, self.wrapped);
        if state.text().as_str() == "aéb" {
            let rect = layout.selection_rects(1..3)[0];
            // Click just before the next glyph's start, not inside its final cell.
            let hit_x = rect.right.floor() - 1.;
            let selection_x = (rect.left + rect.right) / 2.;
            println!("shape {hit_x:.0} {selection_x:.0}");
        } else if self.wrapped {
            assert_eq!(layout.rows(), 2, "measured wrap");
        }
        let platform = SelectionPlatform::Default;
        let paint = selection_paint(state, self.focus.is_focused(window), platform);
        self.bidi = self.bidi_scene.then(|| {
            let bidi = bidi_row::BidiRow::new(state.text(), &layout);
            let [hit, selected, adjacent, gap, tail] = bidi.sample_coordinates();
            println!("shape-bidi {hit:.0} {selected:.0} {adjacent:.0} {gap:.0} {tail:.0}");
            bidi
        });
        let markers = match &mut self.bidi {
            Some(bidi) => draw_selection_markers(state, platform, bidi),
            None => draw_selection_markers(state, platform, &mut layout),
        }
        .unwrap_or_default();
        let matches = if self.find.is_some() {
            find::match_rects(state, &mut layout)
        } else {
            Vec::new()
        };
        let marked = self
            .marked
            .as_ref()
            .map_or_else(Vec::new, |mark| layout.selection_rects(mark.clone()));
        let lint_marks = if self.lint.is_some() {
            lint_probe::active_rects(state, &mut layout)
        } else {
            Vec::new()
        };
        let active_row = std::rc::Rc::new(std::cell::Cell::new(None));
        let completion = self.completion.as_mut().and_then(|probe| {
            probe.list(
                state,
                &mut layout,
                cx.entity().downgrade(),
                active_row.clone(),
            )
        });
        let lint_tip = self
            .lint
            .as_ref()
            .and_then(|lint| lint.tooltip(state, &mut layout, cx.entity().downgrade()));
        let line = layout.line.clone();
        self.layout = Some(layout);
        let input = self
            .find
            .as_ref()
            .filter(|find| find.focus.is_focused(window))
            .map(|find| find.focus.clone())
            .or_else(|| (self.typing && self.focus.is_focused(window)).then(|| self.focus.clone()));
        let entity = cx.entity();
        let text = canvas(
            |_, _, _| (),
            move |bounds, (), window, app| {
                if let Some(focus) = input {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, entity), app);
                }
                let mut rectangles = |items: Vec<RectangleMarker>, color: Option<Color>| {
                    if let Some(color) = color {
                        for item in items {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(pixel(item.left), pixel(item.top)),
                                    size(pixel(item.width.unwrap_or(1.)), pixel(item.height)),
                                ),
                                rgb24(color),
                            ));
                        }
                    }
                };
                rectangles(markers.selection, paint.drawn_selection);
                rectangles(markers.cursors, paint.drawn_cursor);
                find::draw_matches(window, matches);
                for rect in lint_marks {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(pixel(rect.left), pixel(rect.top)),
                            size(pixel(rect.right - rect.left), pixel(rect.bottom - rect.top)),
                        ),
                        gpui::rgba(0xffdd_9980),
                    ));
                }
                for mark in marked {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(pixel(mark.left), pixel(mark.bottom - 1.)),
                            size(pixel(mark.right - mark.left), px(1.)),
                        ),
                        rgb24(foreground),
                    ));
                }
                line.paint(
                    point(pixel(TEXT_LEFT), pixel(TEXT_TOP)),
                    pixel(ROW_HEIGHT),
                    TextAlign::Left,
                    None,
                    window,
                    app,
                )
                .unwrap();
            },
        )
        .size_full();
        let border = |stroke: Stroke| {
            div()
                .absolute()
                .w_full()
                .h(px(f32::from(stroke.width_px)))
                .bg(rgb24(stroke.color))
        };
        let mut tooltip = div()
            .absolute()
            .left(px(12.))
            .top(px(48.))
            .w(px(160.))
            .h(px(36.))
            .bg(rgb24(tooltip_style(state).background));
        if let Some(top) = frame.top {
            tooltip = tooltip.child(border(top).top_0());
        }
        if let Some(bottom) = frame.bottom {
            tooltip = tooltip.child(border(bottom).bottom_0());
        }
        let has_sources = self.completion.is_some();
        let completion_open = completion.is_some();
        let editable_text = accessibility::text(state);
        let mut editor = div()
            .size_full()
            .track_focus(&self.focus)
            .id("probe-editor")
            .role(Role::MultilineTextInput)
            .aria_label("Editor")
            .a11y_synthetic_children(move |tree| {
                if has_sources {
                    tree.parent_node()
                        .set_auto_complete(accesskit::AutoComplete::List);
                }
                // Before adding the text run the popup is the editor's only accessible child.
                if completion_open && let Some(&list) = tree.parent_node().children().last() {
                    tree.parent_node()
                        .set_has_popup(accesskit::HasPopup::Listbox);
                    tree.parent_node().push_controlled(list);
                    if let Some(option) = active_row.get() {
                        tree.parent_node().set_active_descendant(option);
                    }
                }
                editable_text(tree);
            })
            .on_a11y_action(
                AccessibleAction::SetTextSelection,
                accessibility::selection(cx.entity().downgrade()),
            )
            .child(text)
            .children(completion);
        if let Some(label) = placeholder_projection(state).unwrap().aria_placeholder {
            editor = editor.aria_placeholder(label.as_ref().to_owned());
        }
        div()
            .relative()
            .size_full()
            .bg(palette.map_or_else(|| rgb(0xffffff), |p| rgb24(p.background)))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    this.lint_motion(
                        f64::from(f32::from(event.position.x)),
                        f64::from(f32::from(event.position.y)),
                        window,
                        cx,
                    );
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.hit(
                        f64::from(f32::from(event.position.x)),
                        f64::from(f32::from(event.position.y)),
                        this.focus.is_focused(window),
                        cx,
                    );
                }),
            )
            .child(editor)
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .top(px(4.))
                    .w(px(8.))
                    .h(px(8.))
                    .bg(rgb(self
                        .highlighting
                        .as_ref()
                        .map_or(0xc83400, HighlightProbe::frame_marker))),
            )
            .children(
                (!self.wrapped
                    && self.find.is_none()
                    && self.highlighting.is_none()
                    && self.completion.is_none()
                    && self.lint.is_none())
                .then_some(tooltip),
            )
            .children(
                self.find
                    .as_ref()
                    .and_then(|find| find.panel(state, window)),
            )
            .children(lint_tip)
            .children(
                self.lint
                    .as_ref()
                    .and_then(|lint| lint.panel(&self.setup, cx.entity().downgrade())),
            )
    }
}

fn editor_foreground(state: &EditorState) -> Color {
    view_style(state).map_or_else(
        || Color::from_rgba32(0x0000_00ff),
        |style| style.editor.foreground,
    )
}

fn editor(source: &str, at: usize, extension: Extension) -> SetupEditor<()> {
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        extension,
    )
    .unwrap();
    basic_setup(state, KeyPlatform::Linux).unwrap()
}

fn main() {
    let mode = std::env::args().nth(1);
    let overlap = mode.as_deref() == Some("--lint-overlap");
    let a11y = mode.as_deref() == Some("--accessibility");
    let merge = mode.as_deref() == Some("--merge");
    let lsp = mode.as_deref() == Some("--lsp-hover");
    let gutters = mode.as_deref() == Some("--gutter");
    let collab = mode.as_deref() == Some("--collab");
    let drag = mode.as_deref() == Some("--drag");
    let parent = mode.as_deref() == Some("--parent-syntax");
    let app = if a11y {
        gpui_platform::application()
    } else {
        gpui::Application::new_inaccessible(gpui_platform::current_platform(false))
    };
    app.run(move |cx: &mut App| {
        if mode.as_deref() == Some("--managed") {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs managed LSP probe");
                cx.new(|cx| managed_probe::ManagedProbe::new(win, cx))
            })
            .expect("open managed LSP window");
            return;
        }
        if mode.as_deref() == Some("--goto") {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs Go to Line probe");
                cx.new(|cx| goto_probe::GotoProbe::new(win, cx))
            })
            .expect("open native Go to Line window");
            return;
        }
        if parent {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs parent syntax probe");
                cx.new(|cx| parent_probe::ParentProbe::new(win, cx))
            })
            .expect("open native parent syntax window");
            return;
        }
        if drag {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs drag probe");
                cx.new(|cx| drag_probe::DragProbe::new(win, cx))
            })
            .expect("open native drag window");
            return;
        }
        if collab {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs collab probe");
                cx.new(|cx| collab_probe::CollabProbe::new(win, cx))
            })
            .expect("open native collaboration window");
            return;
        }
        if gutters {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs gutter probe");
                cx.new(|cx| gutter_probe::GutterProbe::new(win, cx))
            })
            .expect("open native gutter window");
            return;
        }
        if lsp {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs LSP hover probe");
                cx.new(|cx| lsp_hover_probe::LspHoverProbe::new(win, cx))
            })
            .expect("open native LSP hover window");
            return;
        }
        if mode.as_deref() == Some("--deletion") {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs deletion probe");
                cx.new(|cx| deletion_probe::DeletionProbe::new(win, cx))
            })
            .expect("open native deletion widget window");
            return;
        }
        if merge {
            cx.open_window(WindowOptions::default(), |win, cx| {
                win.set_window_title("codemirror-rs merge probe");
                cx.new(|cx| merge_probe::MergeProbe::new(win, cx))
            })
            .expect("open native Merge window");
            return;
        }
        cx.open_window(WindowOptions::default(), move |win, cx| {
            win.set_window_title("codemirror-rs native probe");
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(win, cx);
                let appearance = Compartment::new();
                let setup = if overlap {
                    lint_probe::LintProbe::start(true)
                } else if a11y {
                    FindProbe::editor_with("🦀éb céd", 4..6, placeholder_extension("Type code"))
                } else {
                    editor("aéb", 4, appearance.of(one_dark()))
                };
                PaintProbe {
                    setup,
                    appearance,
                    started: Instant::now(),
                    focus,
                    wrapped: false,
                    layout: None,
                    visual_selection: None,
                    clipboard: None,
                    completion: None,
                    lint: overlap.then(|| lint_probe::LintProbe::new(cx.focus_handle())),
                    find: a11y.then(|| FindProbe::new(cx.focus_handle())),
                    typing: false,
                    composing_scene: false,
                    bidi_scene: false,
                    bidi: None,
                    marked: None,
                    highlighting: None,
                }
            })
        })
        .expect("open native window");
        cx.spawn(async |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(65))
                .await;
            cx.update(|app| app.quit());
        })
        .detach();
    });
}
