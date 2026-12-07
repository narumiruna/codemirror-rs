//! GPUI completion list for the installed UTF-16 source session.
mod appearance;
mod info;
mod mounted_info;
pub use appearance::*;
pub use mounted_info::{CompletionInfo, InfoFactory, InfoResult};
use std::{cell::Cell, rc::Rc, time::SystemTime};

use codemirror_native_view::{NativeEditor, NativeOverlay};
use codemirror_rs::{
    Assoc,
    autocomplete::utf16::{ViewCompletions, display_settings, set_selected_completion},
    theme_one_dark::Color,
    utf16::{
        TransactionSpec,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        theme_one_dark::{completion_selection_colors, tooltip_surface_colors},
        view::{
            EditorView,
            keymap::{KeyEvent, KeyPlatform, KeyResult},
        },
    },
};
use gpui::{prelude::*, *};

const ROW: f32 = 20.;
const MAX_HEIGHT: f32 = 160.;

/// Attach to `NativeEditor::with_overlay`. Install `autocompletion()` (or
/// Basic Setup) on the state. Dropping the layer cancels its pending wake.
pub struct NativeCompletionList {
    keys: CommandKeyDispatcher,
    timer: Option<Task<()>>,
    scroll: ScrollHandle,
    reveal: Option<usize>,
    list_id: Rc<Cell<Option<accesskit::NodeId>>>,
    selected_id: Rc<Cell<Option<accesskit::NodeId>>>,
    has_sources: bool,
    info: mounted_info::InfoSlot,
}
impl NativeCompletionList {
    pub fn new(platform: KeyPlatform) -> Self {
        Self {
            keys: CommandKeyDispatcher::new(platform),
            timer: None,
            scroll: ScrollHandle::new(),
            reveal: None,
            has_sources: false,
            info: Default::default(),
            list_id: Default::default(),
            selected_id: Default::default(),
        }
    }
}
impl NativeOverlay for NativeCompletionList {
    fn accessible(&self) -> Option<codemirror_native_view::OverlayAccessibility> {
        let list = self.list_id.clone();
        let selected = self.selected_id.clone();
        let sources = self.has_sources;
        Some(Box::new(move |tree| {
            if sources {
                tree.parent_node()
                    .set_auto_complete(accesskit::AutoComplete::List);
            }
            if let Some(id) = list.get() {
                tree.parent_node()
                    .set_has_popup(accesskit::HasPopup::Listbox);
                tree.parent_node().push_controlled(id);
                if let Some(id) = selected.get() {
                    tree.parent_node().set_active_descendant(id);
                }
            }
        }))
    }
    fn routes_native_keys(&self, view: &EditorView, composing: bool) -> bool {
        !composing && ViewCompletions::get(view).is_some()
    }
    fn blur(&mut self) {
        self.keys.clear_sequence();
    }
    fn key(&mut self, view: &mut EditorView, event: KeyEvent<'_>, composing: bool) -> KeyResult {
        if !self.routes_native_keys(view, composing) {
            return KeyResult::default();
        }
        let measured = self.scroll.bounds_for_item(0).and_then(|r| {
            (r.size.height > px(0.)).then(|| {
                (f32::from(self.scroll.bounds().size.height) / f32::from(r.size.height)).floor()
                    as usize
            })
        });
        self.keys
            .dispatch(
                view,
                "editor",
                event,
                SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default(),
                CommandGeometry {
                    completion_visible_rows: measured,
                    ..Default::default()
                },
            )
            .map(|r| r.key)
            .unwrap_or_default()
    }
    fn render(
        &mut self,
        view: &EditorView,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<NativeEditor>,
    ) -> Option<AnyElement> {
        let driver = ViewCompletions::get(view);
        self.list_id.set(None);
        self.selected_id.set(None);
        self.has_sources = driver.is_some_and(|d| d.session.has_sources());
        self.timer = driver.and_then(|d| d.next_wake()).map(|delay| {
            cx.spawn_in(window, async move |editor, cx| {
                cx.background_executor().timer(delay).await;
                let _ = editor.update(cx, |ed, cx| {
                    let _ = ViewCompletions::poll(&mut ed.view);
                    cx.notify();
                });
            })
        });
        let Some(session) = driver
            .map(|d| &d.session)
            .filter(|s| s.popup_anchor().is_some())
        else {
            self.reveal = None;
            self.info.close();
            return None;
        };
        let at = view.coords_at_pos(session.popup_anchor()?, Assoc::After)?;
        let above = at.top as f32 - f32::from(bounds.top());
        let below = f32::from(bounds.bottom()) - at.bottom as f32;
        if at.bottom <= f64::from(f32::from(bounds.top()))
            || at.top >= f64::from(f32::from(bounds.bottom()))
            || at.right < f64::from(f32::from(bounds.left())) - 0.1
            || at.left > f64::from(f32::from(bounds.right())) + 0.1
            || above.max(below) < (at.bottom - at.top) as f32
        {
            return None;
        }
        let state = view.state();
        let styles = appearance::appearance(view);
        let mut additions: Vec<_> = styles
            .iter()
            .flat_map(|s| s.add_to_options.iter())
            .collect();
        additions.sort_by_key(|p| p.0);
        let config = display_settings(state).ok()?;
        let normal = tooltip_surface_colors(state, Color::from_rgba32(0x000000ff));
        let active = completion_selection_colors(state, session.ready().is_none());
        let range = session.displayed_window();
        let rows = session.displayed_rows();
        let selected = session.displayed_selection();
        let factory = styles.iter().find_map(|s| s.info.as_ref());
        let (info, description) = if let Some(index) = selected.filter(|i| range.contains(i)) {
            let mounted = self.info.show(view, index, factory, window, cx);
            if factory.is_some() {
                (mounted, self.info.description.clone())
            } else {
                let desc = rows[index]
                    .item
                    .info
                    .as_ref()
                    .filter(|s| !s.is_empty())
                    .map(|s| String::from_utf16_lossy(s));
                (
                    desc.clone().map(|t| div().child(t).into_any_element()),
                    desc,
                )
            }
        } else {
            self.info.deselect();
            (None, None)
        };
        let mut list = div()
            .id("cm-completion-list")
            .role(Role::ListBox)
            .aria_expanded(true)
            .aria_label(String::from_utf16_lossy(
                &state
                    .context()
                    .phrase(&"Completions".encode_utf16().collect::<Vec<_>>(), &[]),
            ))
            .w_full()
            .max_h(px(MAX_HEIGHT.min(above.max(below))))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .bg(rgba(normal.background.rgba32()))
            .text_color(rgba(normal.foreground.rgba32()));
        let more = |index| {
            div().h(px(ROW)).text_center().child("···").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ed, _, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                    let _ = ed.view.dispatch(&[TransactionSpec {
                        effects: &[set_selected_completion(Some(index))],
                        ..Default::default()
                    }]);
                    cx.notify();
                }),
            )
        };
        let mut count = 0;
        if range.start > 0 {
            list = list.child(more(range.start - 1));
            count += 1;
        }
        let mut last_header = None;
        let mut selected_child = None;
        for i in range.clone() {
            let row = &rows[i];
            if let Some((name, _)) = &row.item.section
                && (i != range.start || i == 0)
                && last_header != Some(name)
            {
                let header = styles
                    .iter()
                    .filter_map(|s| s.section_header.as_ref())
                    .find_map(|header| header(name))
                    .unwrap_or_else(|| {
                        div()
                            .h(px(ROW))
                            .pl(px(8.))
                            .border_b_1()
                            .border_color(rgb(0xc0c0c0))
                            .child(String::from_utf16_lossy(name))
                            .into_any_element()
                    });
                list = list.child(header);
                last_header = Some(name);
                count += 1;
            }
            let label = row
                .item
                .display_label
                .as_ref()
                .filter(|v| !v.is_empty())
                .unwrap_or(&row.item.label);
            let chosen = selected == Some(i);
            let mut option = div()
                .w_full()
                .h(px(ROW))
                .flex()
                .items_center()
                .px(px(3.))
                .overflow_hidden();
            if chosen {
                selected_child = Some(count);
                option = option
                    .bg(rgba(active.background.rgba32()))
                    .text_color(rgba(active.foreground.rgba32()));
            }
            for style in styles.iter().filter_map(|s| s.option_style.as_ref()) {
                option = style(&row.item, option);
            }
            let mut added = additions.iter().peekable();
            let mut name = String::new();
            let mut append = |mut option: Div, limit: i32, name: &mut String| {
                while added.peek().is_some_and(|a| a.0 <= limit) {
                    if let Some(child) =
                        (added.next().unwrap().1)(&row.item, view, &row.match_ranges)
                    {
                        name.push_str(&child.accessible_text);
                        option = option.child(child.element);
                    }
                }
                option
            };
            option = append(option, 20, &mut name);
            if config.icons {
                option = option.child(
                    div()
                        .w(px(22.))
                        .opacity(0.6)
                        .child(glyph(row.item.kind.as_deref())),
                );
            }
            option = append(option, 50, &mut name);
            name.push_str(&String::from_utf16_lossy(label));
            let mut off = 0;
            for m in &row.match_ranges {
                if m.start > off {
                    option = option.child(String::from_utf16_lossy(&label[off..m.start]));
                }
                option = option.child(
                    div()
                        .underline()
                        .child(String::from_utf16_lossy(&label[m.clone()])),
                );
                off = m.end;
            }
            if off < label.len() {
                option = option.child(String::from_utf16_lossy(&label[off..]));
            }
            option = append(option, 80, &mut name);
            if let Some(detail) = &row.item.detail {
                name.push_str(&String::from_utf16_lossy(detail));
                option = option.child(
                    div()
                        .ml(px(8.))
                        .italic()
                        .child(String::from_utf16_lossy(detail)),
                );
            }
            let option = append(option, i32::MAX, &mut name)
                .id(("completion-option", i))
                .role(Role::ListBoxOption)
                .aria_selected(chosen)
                .aria_label(name);
            let option = if chosen {
                let option = if let Some(text) = description.as_ref() {
                    option.aria_description(text.clone())
                } else {
                    option
                };
                option.aria_active_descendant()
            } else {
                option
            };
            let row = row.clone();
            list = list.child(option.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ed, _, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                    let state = ed.view.state().clone();
                    if let Some(pick) = ViewCompletions::get(&ed.view)
                        .and_then(|d| d.session.accept_pointer(&state, &row).ok().flatten())
                    {
                        let _ = ed.view.dispatch_prepared(pick);
                    }
                    cx.notify();
                }),
            ));
            count += 1;
        }
        if range.end < rows.len() {
            list = list.child(more(range.end));
        }
        if let Some(child) = selected_child
            && self.reveal != Some(child)
        {
            self.scroll.scroll_to_item(child);
        }
        self.reveal = selected_child;
        let rtl = *state.facet(&codemirror_native_view::TEXT_DIRECTION).ok()?
            == codemirror_rs::view::bidi::Direction::Rtl;
        let active = self.selected_id.clone();
        let offset = selected.and_then(|i| i.checked_sub(range.start));
        let list = list.a11y_synthetic_children(move |tree| {
            active.set(offset.and_then(|i| tree.parent_node().children().get(i).copied()))
        });
        let mut popup = div()
            .relative()
            .min_w(px(250.))
            .max_w(px(
                (f32::from(window.viewport_size().width) * 0.95).clamp(250., 700.)
            ))
            .text_size(px(16.))
            .line_height(px(ROW))
            .font_family("monospace")
            .child(list);
        for style in styles.iter().filter_map(|s| s.tooltip_style.as_ref()) {
            popup = style(state, popup);
        }
        if let Some((child, content)) = selected_child.zip(info) {
            let pane = div()
                .px(px(9.))
                .py(px(3.))
                .max_w(px(400.))
                .bg(rgba(normal.background.rgba32()))
                .text_color(rgba(normal.foreground.rgba32()))
                .child(content)
                .into_any_element();
            popup = popup.child(info::pane(
                pane,
                self.scroll.clone(),
                child,
                bounds,
                rtl,
                styles.iter().find_map(|s| s.position_info.clone()),
            ));
        }
        let id = self.list_id.clone();
        let mut popup = popup
            .id("cm-completion-dialog")
            .role(Role::Group)
            .a11y_synthetic_children(move |tree| {
                id.set(tree.parent_node().children().first().copied())
            })
            .into_any_element();
        Some(
            canvas(
                move |_, w, cx| {
                    let measured = popup.layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                        w,
                        cx,
                    );
                    let span = bounds.size.width - measured.width;
                    let x = if span < px(0.) {
                        if rtl { span } else { px(0.) }
                    } else {
                        (px(at.left as f32)
                            - bounds.left()
                            - if rtl { measured.width } else { px(0.) })
                        .clamp(px(0.), span)
                    };
                    let h = f32::from(measured.height);
                    let place_above = if config.above_cursor {
                        above >= h || above >= below
                    } else {
                        below < h && above >= below
                    };
                    let y = if place_above {
                        px(at.top as f32) - measured.height
                    } else {
                        px(at.bottom as f32)
                    };
                    popup.prepaint_at(point(bounds.left() + x, y), w, cx);
                    popup
                },
                |_, mut popup, w, cx| popup.paint(w, cx),
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }
}
fn glyph(kind: Option<&[u16]>) -> &'static str {
    let classes = String::from_utf16_lossy(kind.unwrap_or_default());
    // Later stock CSS rules win when a completion has multiple types.
    [
        ("text", "abc"),
        ("namespace", "▢"),
        ("keyword", "🔑︎"),
        ("property", "□"),
        ("enum", "∪"),
        ("type", "𝑡"),
        ("constant", "𝐶"),
        ("variable", "𝑥"),
        ("interface", "◌"),
        ("class", "○"),
        ("method", "ƒ"),
        ("function", "ƒ"),
    ]
    .into_iter()
    .find_map(|(c, g)| classes.split_whitespace().any(|t| t == c).then_some(g))
    .unwrap_or("")
}
