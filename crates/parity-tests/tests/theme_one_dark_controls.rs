//! Computed paint for a Find button, grouped hover sections, and a special character.

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    search::{SearchPanelInput, open_search_panel, search_panel_open, search_panel_placement},
    theme_one_dark::{
        Color, Stroke, ViewColorProperty, ViewColorRole, button_style, dark_appearance,
        dark_appearance_enabled, one_dark, one_dark_highlighting, one_dark_theme,
        override_view_color, panel_style, special_char_foreground, tooltip_section_separator,
    },
    view::{
        Viewport,
        decorations::DecorationKind,
        matches::highlight_special_chars,
        panels::PanelPlacement,
        tooltips::{
            HoverOptions, HoverSession, HoverSide, HoverTarget, HoverTooltip, Tooltip, TooltipId,
            close_hover_tooltip, get_tooltip, hover_tooltip,
        },
    },
};
use serde_json::{Value, json};

const DOC: &str = "needle\u{200b}\nneedle";
const PLACEMENT: PanelPlacement = PanelPlacement::Top;

fn fixture() -> Vec<Value> {
    let rows: Vec<_> = include_str!("fixtures/one_dark_controls_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 9);
    rows
}

fn rgba(color: Color) -> String {
    format!("{:08x}", color.rgba32())
}

fn edge(stroke: Stroke) -> Value {
    json!([stroke.width_px, rgba(stroke.color), "solid"])
}

fn selection() -> EditorSelection {
    EditorSelection::single(0, 6)
}

fn reconfigure(state: &mut EditorState, slot: &Compartment, row: &Value) {
    let name = row["name"].as_str().unwrap();
    let theme = match name {
        "light" | "first-section-removed" | "all-restored" => Extension::default(),
        "highlight-only" => one_dark_highlighting(),
        "dark" | "theme-removed" => dark_appearance(),
        "one-dark" => one_dark_theme(),
        "combined" | "immediate-parent" => Extension::group([
            one_dark(),
            override_view_color(
                ViewColorRole::Panel,
                ViewColorProperty::Foreground,
                Color::from_rgba32(0x8e40_1cff),
            )
            .with_precedence(Precedence::High),
        ]),
        _ => panic!("unknown step: {name}"),
    };
    state
        .update(Transaction::default().with_effects([slot.reconfigure(theme)]))
        .unwrap();
    assert_eq!(dark_appearance_enabled(state), row["dark"], "{name}");
    assert_eq!(state.text().as_str(), DOC, "{name}");
    assert_eq!(state.selection(), &selection(), "{name}");
}

#[test]
fn find_button_inherits_text_and_switches_gradient_while_pressed() {
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        DOC,
        Extension::group([
            slot.of(Extension::default()),
            search_panel_placement(PLACEMENT),
        ]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection()))
        .unwrap();
    state
        .update(open_search_panel(&state, SearchPanelInput::Missing).unwrap())
        .unwrap();

    for row in fixture() {
        reconfigure(&mut state, &slot, &row);
        assert!(search_panel_open(&state));
        let name = row["name"].as_str().unwrap();
        let foreground = if name == "immediate-parent" {
            // An inner wrapper may change the text without changing the outer panel.
            Color::from_rgba32(0xab68_24ff)
        } else {
            panel_style(&state, PLACEMENT).foreground
        };
        assert_eq!(json!(rgba(foreground)), row["parent"], "{name}");
        let actual: Vec<_> = [false, true, false]
            .into_iter()
            .map(|pressed| {
                let paint = button_style(&state, foreground, pressed);
                let edges = [paint.border; 4].map(edge);
                let radii = [paint.border_radius_px; 4];
                json!({
                    "text": rgba(paint.foreground),
                    "gradient": paint.gradient.map(rgba),
                    "edges": edges,
                    "radii": radii,
                })
            })
            .collect();
        assert_eq!(json!(actual), row["button"], "{name}");
    }
}

#[test]
fn special_character_keeps_its_glyph_and_follows_appearance() {
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(DOC, slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(selection()))
        .unwrap();
    for row in fixture() {
        reconfigure(&mut state, &slot, &row);
        let text = state.text();
        let decorations = highlight_special_chars(text, &Viewport::complete(text)).unwrap();
        let mut ranges = decorations.iter(0);
        let range = ranges.next().unwrap();
        assert_eq!((range.from, range.to), (6, 9));
        assert!(ranges.next().is_none());
        let DecorationKind::Replace {
            widget: Some(glyph),
            ..
        } = range.value.kind()
        else {
            panic!("expected a special character glyph");
        };
        assert_eq!(
            json!([glyph.placeholder(), rgba(special_char_foreground(&state))]),
            row["special"],
            "{}",
            row["name"],
        );
    }
}

fn activate(
    session: &mut HoverSession,
    state: &mut EditorState,
    source: &HoverTooltip,
    tip: &Tooltip,
) {
    let [request] = session
        .activate_hover(
            state,
            HoverTarget {
                pos: 1,
                side: HoverSide::After,
            },
            Some(source),
            None,
        )
        .try_into()
        .expect("one request from this source");
    state
        .update(
            Transaction::default()
                .with_effects([session.complete(state, request, vec![tip.clone()]).unwrap()]),
        )
        .unwrap();
}

#[test]
fn hover_section_separator_follows_appearance_and_current_order() {
    let slot = Compartment::new();
    let sources = [0; 3].map(|_| hover_tooltip(HoverOptions::default()));
    let mut state = EditorState::with_extensions(
        DOC,
        Extension::group(
            sources
                .iter()
                .map(HoverTooltip::extension)
                .chain([slot.of(Extension::default())]),
        ),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection()))
        .unwrap();
    let labels = ["first", "second", "third"];
    let tips = [0; 3].map(|pos| {
        let mut tip = Tooltip::new(pos);
        tip.end = Some(6);
        tip.arrow = true;
        tip
    });
    let mut session = HoverSession::default();
    for (source, tip) in sources.iter().zip(&tips) {
        activate(&mut session, &mut state, source, tip);
    }

    for row in fixture() {
        reconfigure(&mut state, &slot, &row);
        let name = row["name"].as_str().unwrap();
        if name == "first-section-removed" {
            state
                .update(Transaction::default().with_effects([close_hover_tooltip(&sources[0])]))
                .unwrap();
        } else if name == "all-restored" {
            activate(&mut session, &mut state, &sources[0], &tips[0]);
        }
        let host = get_tooltip(&state, TooltipId::HOVER_HOST).unwrap();
        assert!(host.tooltip.arrow, "{name}");
        let sections = host.sections.unwrap();
        let actual: Vec<_> = sections
            .iter()
            .enumerate()
            .map(|(index, tip)| {
                let label = labels[tips
                    .iter()
                    .position(|known| known.id() == tip.id())
                    .unwrap()];
                json!([label, tooltip_section_separator(&state, index).map(edge)])
            })
            .collect();
        assert_eq!(json!(actual), row["sections"], "{name}");
    }
}
