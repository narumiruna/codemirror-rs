use std::collections::HashMap;

use codemirror_rs::{
    Compartment, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, ViewColorProperty, ViewColorRole, dark_appearance, one_dark, one_dark_highlighting,
        one_dark_theme, override_view_color, panel_style,
    },
    view::panels::{
        Panel, PanelConfig, PanelContainerId, PanelId, PanelPlacement, SHOW_PANEL, panel_config,
        panels,
    },
};
use serde_json::{Value, json};

fn override_group(declarations: &Value) -> Extension {
    Extension::group(
        declarations
            .as_object()
            .unwrap()
            .iter()
            .flat_map(|(role, properties)| {
                let role = match role.as_str() {
                    "editor" => ViewColorRole::Editor,
                    "panel" => ViewColorRole::Panel,
                    "top" => ViewColorRole::TopPanel,
                    "bottom" => ViewColorRole::BottomPanel,
                    _ => panic!("unknown role {role}"),
                };
                properties
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(move |(prop, value)| {
                        let prop = match prop.as_str() {
                            "color" => ViewColorProperty::Foreground,
                            "backgroundColor" => ViewColorProperty::Background,
                            "borderTopColor" => ViewColorProperty::BorderTop,
                            "borderBottomColor" => ViewColorProperty::BorderBottom,
                            _ => panic!("unknown property {prop}"),
                        };
                        let color = u32::from_str_radix(value.as_str().unwrap(), 16).unwrap();
                        override_view_color(role, prop, Color::from_rgba32(color))
                    })
            }),
    )
}

fn install(label: &str, layers: &HashMap<&str, Extension>) -> Extension {
    let (name, precedence) = label.split_once(':').unwrap_or((label, "default"));
    let precedence = match precedence {
        "default" => Precedence::Default,
        "high" => Precedence::High,
        "low" => Precedence::Low,
        _ => panic!("unknown precedence {precedence}"),
    };
    layers[name].clone().with_precedence(precedence)
}

fn paint(state: &EditorState, placement: PanelPlacement) -> Value {
    let style = panel_style(state, placement);
    let color = |color: Color| format!("{:08x}", color.rgba32());
    let stroke = style.border.map(|s| (s.width_px, color(s.color)));
    let (top, bottom) = match placement {
        PanelPlacement::Top => (None, stroke),
        PanelPlacement::Bottom => (stroke, None),
    };
    json!({"foreground": color(style.foreground), "background": color(style.background),
        "top": top, "bottom": bottom})
}

#[test]
fn panel_group_paint_matches_pinned_chromium() {
    let mut rows = include_str!("fixtures/one_dark_panels_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let mut layers: HashMap<_, _> = setup["declarations"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, declarations)| (name.as_str(), override_group(declarations)))
        .collect();
    layers.extend([
        ("theme", one_dark_theme()),
        ("preset", one_dark()),
        ("highlight", one_dark_highlighting()),
        ("dark", dark_appearance()),
    ]);

    let rows: Vec<_> = rows.collect();
    for external in [false, true] {
        let slot = Compartment::new();
        let panel = |placement| {
            SHOW_PANEL.of(Some(Panel::Custom {
                id: PanelId::new(),
                placement,
            }))
        };
        let config = PanelConfig {
            top_container: external.then_some(PanelContainerId(1)),
            bottom_container: external.then_some(PanelContainerId(2)),
        };
        let mut state = EditorState::with_extensions(
            "panel probe",
            Extension::group([
                panel(PanelPlacement::Top),
                panel(PanelPlacement::Bottom),
                panels(config),
                slot.of(Extension::default()),
            ]),
        )
        .unwrap();
        for row in rows.iter().filter(|row| row["external"] == external) {
            let applied = Extension::group(
                row["applied"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|label| install(label.as_str().unwrap(), &layers)),
            );
            state
                .update(Transaction::default().with_effects([slot.reconfigure(applied)]))
                .unwrap();
            assert_eq!(panel_config(&state), config);
            for (side, placement) in [
                ("top", PanelPlacement::Top),
                ("bottom", PanelPlacement::Bottom),
            ] {
                assert_eq!(
                    paint(&state, placement),
                    row[side],
                    "{} {side} external={external}",
                    row["step"]
                );
            }
        }
    }
}
