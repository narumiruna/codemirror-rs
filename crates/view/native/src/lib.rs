//! A GPUI surface for a stock UTF-16 editor view. Shaping, widget layout,
//! pointer selection and platform input all use the same measured frame.
mod accessibility;
mod ink;
mod input;
mod keys;
mod layout;
mod measure;
mod search_marks;
mod widget;

use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, SnapshotIdentity, TransactionSpec},
};
use codemirror_view::view::{
    FixedScroller, ScrollRect,
    bidi::Direction,
    utf16::{
        EditorView, ScrollRequest, ViewMeasurements,
        selection_layers::{
            LayerRect, SelectionGeometry, SelectionPlatform, draw_selection_markers,
        },
    },
};
use gpui::{prelude::*, *};
pub use keys::NativeCommand;
pub use layout::TextStyle;
use layout::{Frame, Shaper, visible};
use std::ops::Range;
pub use widget::{DECORATIONS, MountedWidget, NativeWidget, Widget};

/// Base direction of the editor, independent of the bidi level at the caret.
/// The first configured direction wins. Without a binding the editor is LTR.
pub static TEXT_DIRECTION: std::sync::LazyLock<
    codemirror_state::utf16::Facet<Direction, Direction>,
> = std::sync::LazyLock::new(|| {
    codemirror_state::utf16::Facet::define(
        |inputs: &[&Direction]| inputs.first().map_or(Direction::Ltr, |d| **d),
        |options| {
            options.compare(PartialEq::eq);
        },
    )
});

/// Add relations from the accessible editor to this frame's overlay nodes.
pub type OverlayAccessibility = Box<dyn FnOnce(&mut A11ySubtreeBuilder<'_>)>;

/// A mounted editor overlay. Render positions use window coordinates; the
/// returned element is a child of the editor's relative positioning box.
/// Keep timers on the layer and stop them when the layer is dropped.
pub trait NativeOverlay {
    fn render(
        &mut self,
        view: &EditorView,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<NativeEditor>,
    ) -> Option<AnyElement>;
    fn key(
        &mut self,
        _view: &mut EditorView,
        _event: codemirror_view::keymap::KeyEvent<'_>,
        _composing: bool,
    ) -> codemirror_view::keymap::KeyResult {
        Default::default()
    }
    /// Number of whole rows visible in a mounted completion list.
    fn completion_visible_rows(&self) -> Option<usize> {
        None
    }
    /// Whether `key` dispatches the native command groups for this event.
    /// Do not invoke declined commands twice.
    fn routes_native_keys(&self, _: &EditorView, _: bool) -> bool {
        false
    }
    fn blur(&mut self) {}
    fn accessible(&self) -> Option<OverlayAccessibility> {
        None
    }
}

pub struct NativeEditor {
    pub view: EditorView,
    focus: FocusHandle,
    overlay: Option<Box<dyn NativeOverlay>>,
    shaper: Shaper,
    widget_tree: widget::WidgetTree,
    search_marks: search_marks::Marks,
    keys: keys::Keys,
    frame: Option<Frame>,
    bounds: Bounds<Pixels>,
    scroll: f64,
    drag_anchor: Option<usize>,
    marked: Option<(SnapshotIdentity, Range<usize>)>,
}
impl NativeEditor {
    pub fn new(
        view: EditorView,
        style: TextStyle,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, win, |this: &mut Self, _, cx| {
            let _ = this.view.set_focus(true);
            cx.notify();
        })
        .detach();
        cx.on_blur(&focus, win, |this: &mut Self, _, cx| {
            this.keys.clear_sequence();
            if let Some(layer) = &mut this.overlay {
                layer.blur();
            }
            this.host_signal("blur");
            this.marked = None;
            this.drag_anchor = None;
            let _ = this.view.set_focus(false);
            cx.notify();
        })
        .detach();
        Self {
            view,
            focus,
            overlay: None,
            shaper: Shaper::new(style),
            widget_tree: Default::default(),
            search_marks: Default::default(),
            keys: keys::Keys::new(),
            frame: None,
            bounds: Bounds::default(),
            scroll: 0.,
            drag_anchor: None,
            marked: None,
        }
    }
    pub fn with_overlay(mut self, overlay: impl NativeOverlay + 'static) -> Self {
        self.overlay = Some(Box::new(overlay));
        self
    }
    fn host_signal(&mut self, name: &'static str) {
        self.view.run_host_event(
            &mut codemirror_view::events::HostEvent::new(name, &(), false, false),
            |_| false,
        );
    }
    fn intercepted(
        &mut self,
        event: &mut codemirror_view::events::HostEvent<'_>,
        w: &mut Window,
    ) -> bool {
        let handled = self.view.run_host_event(event, |_| false);
        if handled || event.default_prevented() {
            w.prevent_default();
            true
        } else {
            false
        }
    }
    pub fn scroll_top(&self) -> f64 {
        self.scroll
    }
    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .filter(|(id, _)| id.matches(self.view.state()))
            .map(|(_, r)| r.clone())
    }
    fn origin(&self) -> [f64; 2] {
        [
            num(self.bounds.left()),
            num(self.bounds.top()) - self.scroll,
        ]
    }
    fn pointer(&mut self, p: Point<Pixels>, start: bool, extend: bool, cx: &mut Context<Self>) {
        // Input may arrive after a dispatch but before the next prepaint.
        if self.view.pos_at_coords(num(p.x), num(p.y)).is_none()
            && self.measure(self.bounds).is_err()
        {
            return;
        }
        let Some(hit) = self.view.pos_and_side_at_coords(num(p.x), num(p.y)) else {
            return;
        };
        if start {
            self.drag_anchor = Some(if extend {
                self.view.state().selection().main().anchor()
            } else {
                hit.head()
            });
        }
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        let range = EditorSelection::range(anchor, hit.head(), None, None, hit.assoc());
        if let Ok(selection) = EditorSelection::new(vec![range], 0) {
            let _ = self.view.dispatch(&[TransactionSpec {
                selection: Some(&selection),
                user_event: Some("select.pointer"),
                ..Default::default()
            }]);
        }
        cx.notify();
    }
    fn paint(&self, window: &mut Window) {
        let Some(frame) = &self.frame else { return };
        let mut geometry = &self.view;
        let state = self.view.state();
        let markers = draw_selection_markers(state, SelectionPlatform::Default, &mut geometry);
        let focused = self.focus.is_focused(window);
        let marker = |r: &codemirror_view::selection_layers::RectangleMarker| {
            Bounds::new(
                point(px(r.left as f32), px(r.top as f32)),
                size(px(r.width.unwrap_or(1.) as f32), px(r.height as f32)),
            )
        };
        if let Some(m) = &markers {
            for r in &m.selection {
                window.paint_quad(fill(marker(r), rgb(0xd7d4f0)));
            }
        } else if focused || !codemirror_search::utf16::search_panel_open(state) {
            for r in geometry
                .selection_rects(state.selection().main().from()..state.selection().main().to())
            {
                window.paint_quad(fill(rect(r), rgb(0xd7d4f0)));
            }
        }
        let [x, y] = self.origin();
        self.search_marks.paint(frame, [x, y], window);
        for (top, line) in &frame.lines {
            let top = y + f64::from(*top);
            if top < num(self.bounds.bottom())
                && top + f64::from(line.height()) > num(self.bounds.top())
            {
                ink::paint(line, point(px(x as f32), px(top as f32)), window);
            }
        }
        for (i, (widget, [left, top, w, h])) in frame
            .widgets
            .iter()
            .filter_map(|(_, d, b)| Some((d.widget_value()?, b)))
            .enumerate()
        {
            if !self.widget_tree.is_element(i) {
                widget.paint(
                    Bounds::new(
                        point(px(x as f32 + left), px(y as f32 + top)),
                        size(px(*w), px(*h)),
                    ),
                    window,
                );
            }
        }
        if focused {
            if let Some(m) = markers {
                for r in &m.cursors {
                    let mut bounds = marker(r);
                    // Stock .cm-cursor has a 1.2px left border and a -0.6px margin.
                    bounds.origin.x -= px(0.6);
                    window.paint_quad(fill(bounds, rgb(0)));
                }
            } else {
                let r = state.selection().main();
                if r.is_empty()
                    && let Some(c) = self
                        .view
                        .coords_at_pos(r.head(), r.assoc().unwrap_or(Assoc::After))
                {
                    window.paint_quad(fill(rect(c), rgb(0x202020)));
                }
            }
        }
    }
}
fn num(p: Pixels) -> f64 {
    f32::from(p).into()
}
fn rect(r: LayerRect) -> Bounds<Pixels> {
    Bounds::new(
        point(px(r.left as f32), px(r.top as f32)),
        size(
            px((r.right - r.left).max(1.) as f32),
            px((r.bottom - r.top) as f32),
        ),
    )
}
impl Focusable for NativeEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for NativeEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A key can dispatch a selection-only transaction and invalidate the
        // measured snapshot before the next prepaint. Place the overlay from
        // the new snapshot, not the old caret or an empty geometry cache.
        if self.overlay.is_some()
            && self.bounds.size.width > px(0.)
            && self.view.document_top().is_none()
        {
            let _ = self.measure(self.bounds);
        }
        let layer = self
            .overlay
            .as_mut()
            .and_then(|o| o.render(&self.view, self.bounds, window, cx));
        let entity = cx.entity();
        let measure = entity.clone();
        let focus = self.focus.clone();
        let accessible = accessibility::TextSurface::default();
        accessible
            .root(
                self.view.state().clone(),
                self.overlay.as_ref().and_then(|o| o.accessible()),
                cx,
            )
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .bg(rgb(0xffffff))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if this.intercepted(
                        &mut codemirror_view::events::HostEvent::new("mousedown", e, true, false),
                        w,
                    ) {
                        return;
                    }
                    this.focus.focus(w, cx);
                    this.pointer(e.position, true, e.modifiers.shift, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if this.intercepted(
                    &mut codemirror_view::events::HostEvent::new("mousemove", e, true, false),
                    w,
                ) {
                    return;
                }
                if this.drag_anchor.is_some() && e.pressed_button == Some(MouseButton::Left) {
                    this.pointer(e.position, false, false, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag_anchor = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag_anchor = None),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, w, cx| {
                if this.intercepted(
                    &mut codemirror_view::events::HostEvent::new("wheel", e, true, false),
                    w,
                ) {
                    return;
                }
                this.view.clear_content();
                this.scroll -= num(e.delta.pixel_delta(px(this.shaper.style.line_height)).y);
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, w, app| {
                        measure.update(app, |this, cx| {
                            // The overlay was built with the last measured box. Request one
                            // more frame when prepaint discovers a new position or size.
                            if this.overlay.is_some() && this.bounds != bounds {
                                cx.on_next_frame(w, |_, _, cx| cx.notify());
                            }
                            match this.measure(bounds) {
                                Ok(()) => {
                                    accessible.measured(&this.frame.as_ref().unwrap().content);
                                    let origin = this.origin();
                                    Some(this.widget_tree.prepaint(
                                        this.frame.as_ref().unwrap(),
                                        origin,
                                        bounds,
                                        w,
                                        cx,
                                    ))
                                }
                                Err(err) => {
                                    this.frame = None;
                                    this.view.clear_content();
                                    codemirror_view::view::utf16::log_exception(
                                        this.view.state(),
                                        &codemirror_view::ViewException::new(format!("{err:?}"))
                                            .with_context("native layout"),
                                    );
                                    this.widget_tree = Default::default();
                                    None
                                }
                            }
                        })
                    },
                    move |bounds, elements, w, app| {
                        if let Some(mut elements) = elements {
                            w.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                app,
                            );
                            w.with_content_mask(Some(ContentMask { bounds }), |w| {
                                entity.read(app).paint(w);
                                for e in &mut elements {
                                    e.paint(w, app);
                                }
                            });
                        }
                    },
                )
                .size_full(),
            )
            .children(layer)
    }
}
