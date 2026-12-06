use std::time::Instant;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Text, Transaction,
    language::fold::unfold_effect,
    language_data::json_extension,
    setup::{SetupEditor, basic_setup},
    theme_one_dark::{fold_placeholder_frame, gutter_style, one_dark, view_style},
    view::{
        gutters::{GutterConfig, GutterMarker, GutterSide, gutter},
        keymap::KeyPlatform,
    },
};
use gpui::{
    Context, FocusHandle, IntoElement, KeyDownEvent, MouseButton, Render, TextAlign, TextRun,
    Window, canvas, div, point, prelude::*, px, rgba,
};

const SOURCE: &str =
    "{\r\n  \"é\": \"alpha beta gamma delta epsilon zeta eta theta\",\r\n  \"猫\": true\r\n}";
const TOP: f32 = 10.;
const LINE: f32 = 24.;
const TEXT_LEFT: f32 = 58.;
const WIDTH: f32 = 320.;
const NUMBER_WIDTH: f32 = 24.;
const GUTTER_WIDTH: f32 = 50.;

pub struct GutterProbe {
    setup: SetupEditor<()>,
    focus: FocusHandle,
    started: Instant,
    event: Option<&'static str>,
}

impl GutterProbe {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let spacer = gutter(GutterConfig {
            class: "probe-initial".into(),
            side: GutterSide::After,
            spacer: Some(std::sync::Arc::new(|state| {
                GutterMarker::text(state.text().line_count().to_string())
            })),
            ..Default::default()
        });
        let state = EditorState::create_from_text(
            Text::new(SOURCE),
            None,
            Extension::group([json_extension(), one_dark(), spacer]),
        )
        .unwrap();
        let mut setup = basic_setup(state, KeyPlatform::Linux).unwrap();
        setup.view_mut().set_focus(true, ()).unwrap();
        Self {
            setup,
            focus,
            started: Instant::now(),
            event: Some("initial"),
        }
    }

    fn emit(&mut self, event: &'static str, cx: &mut Context<Self>) {
        self.event = Some(event);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "f12" => cx.quit(),
            "f2" => {
                let end = self.setup.view().state().text().len();
                self.apply(Transaction::new(
                    ChangeSet::single(Change::new(end..end, "\r\n")).unwrap(),
                ));
                self.emit("edit", cx);
            }
            _ => {}
        }
    }

    fn apply(&mut self, transaction: Transaction) {
        self.setup
            .view_mut()
            .update(transaction, (), |_| (None, ()))
            .unwrap();
    }
}

impl Render for GutterProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.setup.view().state();
        let text = state.text();
        let appearance = view_style(state).unwrap().editor;
        let gutter = gutter_style(state, GutterSide::Before);
        let fold_frame = fold_placeholder_frame(state);
        let slots = self.setup.gutters(1..=text.line_count(), None).unwrap();
        let slot = |class| slots.iter().find(|slot| slot.class == class).unwrap();
        let numbers = slot("cm-lineNumbers");
        let folds = slot("cm-foldGutter");
        let spacer = slot("probe-initial")
            .spacer
            .as_ref()
            .unwrap()
            .content
            .as_deref()
            .unwrap();
        let placeholders = self.setup.configured_fold_placeholders().unwrap();
        let fold = placeholders
            .iter(0)
            .next()
            .map(|fold| (fold.from..fold.to, fold.value.widget_value().unwrap()));
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgba(appearance.background.rgba32()))
            .track_focus(&self.focus)
            .font_family("DejaVu Sans Mono")
            .text_size(px(16.))
            .line_height(px(LINE))
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(GUTTER_WIDTH))
                    .bg(rgba(gutter.surface.background.rgba32())),
            );
        let mut y = TOP;
        let mut visible = Vec::new();
        let mut fold_extra = None;
        for number in 1..=text.line_count() {
            let line = text.line(number).unwrap();
            if fold.as_ref().is_some_and(|(range, _)| {
                line.range.start > range.start && line.range.start <= range.end
            }) {
                continue;
            }
            let font = gpui::font("DejaVu Sans Mono");
            let run = |len, color| TextRun {
                len,
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let ink = rgba(appearance.foreground.rgba32()).into();
            let shape = |piece: &str, color| {
                let shaped = window
                    .text_system()
                    .shape_text(
                        piece.to_owned().into(),
                        px(16.),
                        &[run(piece.len(), color)],
                        Some(px(WIDTH)),
                        None,
                    )
                    .unwrap();
                assert_eq!(shaped.len(), 1);
                shaped.into_iter().next().unwrap()
            };
            let (pieces, hit, wraps) = if let Some((range, label)) = fold
                .as_ref()
                .filter(|(range, _)| line.range.end == range.start)
            {
                let suffix = text.line_at(range.end).unwrap().range.end;
                let tail = text.slice(range.end..suffix).unwrap();
                let prefix = text.slice(line.range.start..range.start).unwrap();
                let prefix = shape(prefix, ink);
                let label = shape(
                    &label.text,
                    rgba(fold_frame.surface.foreground.rgba32()).into(),
                );
                let tail = shape(tail, ink);
                assert!(fold_frame.edges.iter().all(Option::is_none));
                assert!(
                    [&prefix, &label, &tail]
                        .iter()
                        .all(|line| line.wrap_boundaries().is_empty())
                );
                let margin = px(f32::from(fold_frame.inline_margin_px));
                let padding = px(f32::from(fold_frame.inline_padding_px));
                let left = prefix.unwrapped_layout.width + margin;
                let width = label.unwrapped_layout.width + padding * 2.;
                let tail_start = left + width + margin;
                fold_extra = Some(f32::from((margin + padding) * 2.));
                (
                    vec![
                        (px(0.), prefix),
                        (left + padding, label),
                        (tail_start, tail),
                    ],
                    Some((left, width, range.clone())),
                    1,
                )
            } else {
                let shaped = shape(line.text, ink);
                let wraps = shaped.wrap_boundaries().len() + 1;
                (vec![(px(0.), shaped)], None, wraps)
            };
            let height = LINE * wraps as f32;
            let offset = y;
            root = root.child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, cx| {
                        for (x, shaped) in pieces {
                            shaped
                                .paint(
                                    point(px(TEXT_LEFT) + x, px(offset)),
                                    px(LINE),
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                )
                                .unwrap();
                        }
                    },
                )
                .absolute()
                .left_0()
                .top_0()
                .right_0()
                .bottom_0(),
            );
            let row = numbers
                .rows
                .iter()
                .find(|row| row.line_number == number)
                .unwrap();
            let active = row
                .markers
                .iter()
                .any(|marker| marker.element_class == "cm-activeLineGutter");
            let label = row
                .markers
                .iter()
                .find_map(|marker| marker.content.as_deref())
                .unwrap();
            let color = if active {
                gutter.active_line
            } else {
                gutter.surface
            };
            let cell = div()
                .absolute()
                .left_0()
                .top(px(y))
                .w(px(NUMBER_WIDTH))
                .h(px(height))
                .text_color(rgba(color.foreground.rgba32()))
                .bg(rgba(color.background.rgba32()))
                .child(label.to_string())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        window.blur(cx);
                        this.setup.view_mut().set_focus(false, ()).unwrap();
                        this.emit("number", cx);
                    }),
                );
            root = root.child(cell);
            let glyph = folds
                .rows
                .iter()
                .find(|row| row.line_number == number)
                .and_then(|row| {
                    row.markers
                        .iter()
                        .find_map(|marker| marker.content.as_deref())
                });
            if let Some(glyph) = glyph {
                root = root.child(
                    div()
                        .absolute()
                        .left(px(NUMBER_WIDTH))
                        .top(px(y))
                        .w(px(GUTTER_WIDTH - NUMBER_WIDTH))
                        .h(px(height))
                        .bg(rgba(color.background.rgba32()))
                        .text_color(rgba(color.foreground.rgba32()))
                        .child(glyph.to_string())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                window.prevent_default();
                                window.blur(cx);
                                this.setup.view_mut().set_focus(false, ()).unwrap();
                                assert!(
                                    this.setup
                                        .toggle_line_fold(number, None, this.started.elapsed(), ())
                                        .unwrap()
                                );
                                this.emit("fold", cx);
                            }),
                        ),
                );
            }
            if let Some((left, width, range)) = hit {
                root = root.child(
                    div()
                        .absolute()
                        .top(px(y))
                        .left(px(TEXT_LEFT) + left)
                        .w(width)
                        .h(px(height))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window, cx);
                                this.setup.view_mut().set_focus(true, ()).unwrap();
                                this.apply(
                                    Transaction::default()
                                        .with_effects([unfold_effect().of(range.clone())]),
                                );
                                this.emit("unfold", cx);
                            }),
                        ),
                );
            }
            visible.push(format!(
                "{label}x{wraps}{}{}",
                if active { "*" } else { "" },
                glyph.unwrap_or("")
            ));
            y += height;
        }
        if let Some(event) = self.event.take() {
            let placeholder = fold.map_or("-", |(_, label)| label.text.as_ref());
            let extra = fold_extra.map_or_else(|| "-".into(), |width| width.to_string());
            println!(
                "gutter={event} rows=[{}] placeholder={placeholder} extra={extra} spacer={spacer} head={} focused={}",
                visible.join(","),
                state.selection().main().head(),
                self.focus.is_focused(window)
            );
        }
        root.child(super::scene_marker())
    }
}
