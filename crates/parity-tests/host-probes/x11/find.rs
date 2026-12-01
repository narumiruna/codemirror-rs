use std::{ops::Range, time::Duration};

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, Text, Transaction,
    language::HighlightProperties,
    search::{
        SearchPanelInput, SearchQuery, get_search_query, highlight_search_matches,
        search_panel_open, search_panel_placement, set_search_query,
    },
    setup::{SetupEditor, basic_setup, minimal_setup},
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, SurfaceStyle, one_dark, panel_style, search_match_paint,
        text_field_style,
    },
    view::{
        MarkDecoration, Viewport,
        input::{ObservedInput, plan_observed_input},
        keymap::{KeyEvent, KeyPlatform},
        panels::PanelPlacement,
        selection_layers::{LayerRect, SelectionGeometry},
    },
};
use gpui::{
    Bounds, Div, FocusHandle, Role, TextAlign, Window, canvas, div, fill, point, prelude::*, px,
    rgba, size,
};

use crate::{
    highlights,
    layout::{Layout, TEXT_LEFT, pixel},
};

pub struct FindProbe {
    pub focus: FocusHandle,
    field: SetupEditor<()>,
}

impl FindProbe {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            field: minimal_setup(EditorState::new(""), KeyPlatform::Linux),
        }
    }

    pub fn select_query(&mut self, state: &EditorState) {
        let query = get_search_query(state);
        let text = query.search();
        let field = EditorState::create_from_text(
            Text::new(text),
            Some(EditorSelection::single(0, text.len())),
            Extension::default(),
        )
        .unwrap();
        self.field = minimal_setup(field, KeyPlatform::Linux);
    }

    pub fn reselect(&mut self) {
        let len = self.field.view().state().text().len();
        let transaction = Transaction::default().with_selection(EditorSelection::single(0, len));
        self.field
            .view_mut()
            .update(transaction, (), |_| (None, ()))
            .unwrap();
    }

    pub fn field_state(&self) -> &EditorState {
        self.field.view().state()
    }

    pub fn key(&mut self, setup: &mut SetupEditor<()>, event: KeyEvent<'_>, now: Duration) -> bool {
        let before = self.field_state().text().clone();
        let (key, _) = self.field.key_event(event, now, ()).unwrap();
        if key.handled {
            self.commit(setup, &before);
        }
        key.handled
    }

    pub fn insert(
        &mut self,
        setup: &mut SetupEditor<()>,
        range: Option<Range<usize>>,
        text: &str,
        now: Duration,
    ) -> bool {
        if text.contains(['\r', '\n']) {
            return false;
        }
        let before = self.field_state().text().clone();
        if let Some(range) = range {
            let caret = range.start + text.len();
            let Ok(Some(transaction)) = plan_observed_input(
                self.field_state(),
                ObservedInput {
                    range,
                    text,
                    selection: Some(EditorSelection::range(caret, caret, None, None, None)),
                    atoms: &[],
                },
            ) else {
                return false;
            };
            self.field
                .view_mut()
                .update(transaction, (), |_| (None, ()))
                .unwrap();
        } else if !self.field.insert_text(text, now, ()).unwrap() {
            return false;
        }
        self.commit(setup, &before);
        true
    }

    fn commit(&self, setup: &mut SetupEditor<()>, before: &Text) {
        let after = self.field_state().text();
        if after != before {
            let original = get_search_query(setup.view().state());
            let query = SearchQuery::from_input(after.as_str(), original.options())
                .with_replacement(original.replacement_text());
            let transaction = Transaction::default().with_effects([set_search_query(query)]);
            setup
                .view_mut()
                .update(transaction, (), |_| (None, ()))
                .unwrap();
        }
    }

    pub fn editor() -> SetupEditor<()> {
        Self::editor_with("aéb céd", 1..3, Extension::default())
    }

    pub fn editor_with(source: &str, selection: Range<usize>, extra: Extension) -> SetupEditor<()> {
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(selection.start, selection.end)),
            Extension::group([
                one_dark(),
                search_panel_placement(PanelPlacement::Top),
                extra,
            ]),
        )
        .unwrap();
        basic_setup(state, KeyPlatform::Linux).unwrap()
    }

    pub fn input(&self, state: &EditorState, window: &Window) -> SearchPanelInput {
        if !search_panel_open(state) {
            SearchPanelInput::Missing
        } else if self.focus.is_focused(window) {
            SearchPanelInput::Focused
        } else {
            SearchPanelInput::Unfocused
        }
    }

    pub fn status(&self, state: &EditorState, window: &Window, editor: &FocusHandle) -> String {
        let open = search_panel_open(state);
        let panel = if open { "open" } else { "closed" };
        let focus = if self.focus.is_focused(window) {
            "panel"
        } else if editor.is_focused(window) {
            "editor"
        } else {
            "other"
        };
        let query = get_search_query(state);
        let field = self.field.view().state().selection().main().range();
        let field = if open {
            format!("{}..{}", field.start, field.end)
        } else {
            "-".into()
        };
        let marks = marks(state);
        let marks = marks
            .iter(0)
            .map(|mark| {
                format!(
                    "{}..{}{}",
                    mark.from,
                    mark.to,
                    if selected(&mark.value) { "*" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            " panel={panel} focus={focus} query={} field={field} marks=[{marks}]",
            query.search()
        )
    }

    pub fn panel(&self, state: &EditorState, window: &Window) -> Option<Div> {
        if !search_panel_open(state) {
            return None;
        }
        let panel = panel_style(state, PanelPlacement::Top);
        let input = text_field_style(
            state,
            SurfaceStyle {
                foreground: panel.foreground,
                background: Color::from_rgba32(0),
            },
        );
        let field_border = input.border.expect("the stock field has a border");
        assert_eq!(field_border.width_px, 1);
        let field = div()
            .absolute()
            .top(px(8.))
            .left(px(8.))
            .w(px(80.))
            .h(px(21.))
            .bg(rgba(input.background.rgba32()))
            .border_1()
            .border_color(rgba(field_border.color.rgba32()))
            .overflow_hidden()
            .track_focus(&self.focus)
            .id("probe-find")
            .role(Role::TextInput)
            .aria_label("Find")
            .aria_placeholder("Find")
            .a11y_synthetic_children(crate::accessibility::text(self.field_state()))
            .child(self.field_contents(window, input.foreground));
        let mut element = div()
            .absolute()
            .left(px(12.))
            .top(px(92.))
            .w(px(180.))
            .h(px(38.))
            .bg(rgba(panel.background.rgba32()))
            .child(field);
        if let Some(border) = panel.border {
            element = element.child(
                div()
                    .absolute()
                    .bottom_0()
                    .w_full()
                    .h(px(f32::from(border.width_px)))
                    .bg(rgba(border.color.rgba32())),
            );
        }
        Some(element)
    }

    fn field_contents(&self, window: &Window, color: Color) -> impl IntoElement {
        let state = self.field.view().state();
        let text = state.text();
        let focused = self.focus.is_focused(window);
        let mut layout = (!text.is_empty()).then(|| {
            Layout::new(
                window,
                text,
                &[highlights::run(
                    text.len(),
                    color,
                    HighlightProperties::EMPTY,
                )],
                false,
            )
        });
        let selection = state.selection().main();
        let line = layout.as_ref().map(|layout| layout.line.clone());
        let range = if selection.is_empty() {
            let x = layout
                .as_mut()
                .and_then(|layout| layout.caret_rect(selection.head(), Assoc::After))
                .map_or(TEXT_LEFT, |rect| rect.left);
            x..x + 1.
        } else {
            let rect = layout.as_mut().unwrap().selection_rects(selection.range())[0];
            rect.left..rect.right
        };
        let selection_color = if selection.is_empty() {
            color
        } else {
            Color::from_rgba32(0x3e44_51ff)
        };
        canvas(
            |_, _, _| (),
            move |bounds, (), window, app| {
                let origin = bounds.origin + point(px(2.), px(0.));
                if focused {
                    window.paint_quad(fill(
                        Bounds::new(
                            origin + point(pixel(range.start - TEXT_LEFT), px(2.)),
                            size(pixel(range.end - range.start), px(17.)),
                        ),
                        rgba(selection_color.rgba32()),
                    ));
                }
                if let Some(line) = &line {
                    line.paint(origin, px(19.), TextAlign::Left, None, window, app)
                        .unwrap();
                }
            },
        )
        .size_full()
    }
}

fn marks(state: &EditorState) -> codemirror_rs::RangeSet<MarkDecoration> {
    highlight_search_matches(state, &Viewport::complete(state.text())).unwrap()
}

fn selected(mark: &MarkDecoration) -> bool {
    mark.class()
        .split_ascii_whitespace()
        .any(|class| class == "cm-searchMatch-selected")
}

pub fn match_rects(state: &EditorState, layout: &mut Layout) -> Vec<(LayerRect, MatchPaint)> {
    marks(state)
        .iter(0)
        .flat_map(|mark| {
            let paint = search_match_paint(state, selected(&mark.value));
            layout
                .selection_rects(mark.from..mark.to)
                .into_iter()
                .map(move |rect| (rect, paint))
        })
        .collect()
}

pub fn draw_matches(window: &mut Window, matches: Vec<(LayerRect, MatchPaint)>) {
    for (rect, paint) in matches {
        let mut quad = |left: f64, top: f64, width: f64, height: f64, color: Color| {
            window.paint_quad(fill(
                Bounds::new(
                    point(pixel(left), pixel(top)),
                    size(pixel(width), pixel(height)),
                ),
                rgba(color.rgba32()),
            ));
        };
        if let Some(color) = paint.background {
            quad(
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                color,
            );
        }
        if let Some(MatchOutline::Solid(stroke)) = paint.outline {
            let width = f64::from(stroke.width_px);
            quad(
                rect.left - width,
                rect.top - width,
                rect.right - rect.left + 2. * width,
                width,
                stroke.color,
            );
            quad(
                rect.left - width,
                rect.bottom,
                rect.right - rect.left + 2. * width,
                width,
                stroke.color,
            );
            quad(
                rect.left - width,
                rect.top,
                width,
                rect.bottom - rect.top,
                stroke.color,
            );
            quad(
                rect.right,
                rect.top,
                width,
                rect.bottom - rect.top,
                stroke.color,
            );
        }
    }
}
