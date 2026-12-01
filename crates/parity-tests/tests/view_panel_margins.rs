use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    view::{
        CoveredMargins, FixedScroller, ScrollRect, ScrollView, Viewport,
        bidi::Direction,
        covered_margins,
        panels::{
            DialogConfig, Panel, PanelConfig, PanelContainerId, PanelId, PanelPlacement,
            SHOW_PANEL, panel_covered_margins, panels, show_dialog,
        },
    },
};
use serde_json::Value;

fn rect(left: f64, top: f64, right: f64, bottom: f64) -> ScrollRect {
    ScrollRect {
        left,
        top,
        right,
        bottom,
    }
}

fn bounds(value: &Value) -> Option<ScrollRect> {
    let fields = value.as_array()?;
    let coord = |index: usize| fields[index].as_f64().unwrap();
    Some(rect(coord(0), coord(1), coord(2), coord(3)))
}

#[test]
fn covered_edges_follow_builtin_panel_groups_and_removal() {
    let mut last = String::new();
    let config = Compartment::new();
    let mut state = EditorState::new("");
    let top = || {
        SHOW_PANEL.of(Some(Panel::Custom {
            id: PanelId::new(),
            placement: PanelPlacement::Top,
        }))
    };
    let bottom = SHOW_PANEL.of(Some(Panel::Custom {
        id: PanelId::new(),
        placement: PanelPlacement::Bottom,
    }));
    for line in include_str!("fixtures/view_panel_margins.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let step = row["step"].as_u64().unwrap();
        if name != last {
            last = name.to_owned();
            let external = |side| row["outside"].as_array().unwrap().iter().any(|v| v == side);
            state = EditorState::with_extensions(
                "first\nsecond\nthird",
                Extension::group([
                    config.of(Extension::default()),
                    panels(PanelConfig {
                        top_container: external("top").then_some(PanelContainerId(1)),
                        bottom_container: external("bottom").then_some(PanelContainerId(2)),
                    }),
                ]),
            )
            .unwrap();
        }
        let active = match (name, step) {
            ("built-in", 0) => vec![top(), top(), bottom.clone()],
            (_, 0 | 1) => vec![top(), bottom.clone()],
            ("built-in", 2) => vec![bottom.clone()],
            ("built-in", 3) => vec![],
            _ => panic!("unexpected step in {name}"),
        };
        state
            .update(
                Transaction::default().with_effects([config.reconfigure(Extension::group(active))]),
            )
            .unwrap();
        let expect = row["edges"].as_array().map(|edges| CoveredMargins {
            top: edges[0].as_f64(),
            bottom: edges[1].as_f64(),
            ..CoveredMargins::default()
        });
        assert_eq!(
            panel_covered_margins(&state, bounds(&row["top"]), bounds(&row["bottom"])),
            expect,
            "{name} step {step}"
        );
    }
}

#[test]
fn measured_dialog_group_can_clip_reveals_and_ignores_invalid_bounds() {
    let mut state = EditorState::with_extensions(
        "text",
        Extension::group([
            covered_margins(|view, _| {
                panel_covered_margins(
                    view.state,
                    Some(rect(0.0, 0.0, 200.0, 40.0)),
                    Some(rect(0.0, f64::NAN, 200.0, 100.0)),
                )
            }),
            covered_margins(|_, _| {
                Some(CoveredMargins {
                    left: Some(25.0),
                    top: Some(20.0),
                    ..CoveredMargins::default()
                })
            }),
        ]),
    )
    .unwrap();
    let scroller = FixedScroller {
        clip: rect(0.0, 0.0, 200.0, 100.0),
        offset_width: 200.0,
        offset_height: 100.0,
        scroll_x: false,
        scroll_y: true,
        scale_x: 1.0,
        scale_y: 1.0,
        direction: Direction::Ltr,
    };
    let clip = |state: &EditorState| {
        ScrollView {
            state,
            viewport: &Viewport::complete(state.text()),
            focused: true,
        }
        .clip_scroller(scroller)
        .unwrap()
        .clip
    };
    assert_eq!(clip(&state), rect(25.0, 20.0, 200.0, 100.0));
    let top = show_dialog(
        &state,
        DialogConfig {
            placement: PanelPlacement::Top,
            ..DialogConfig::default()
        },
    );
    state.update(top.transaction).unwrap();
    let bottom = show_dialog(&state, DialogConfig::default());
    state.update(bottom.transaction).unwrap();
    assert_eq!(clip(&state), rect(25.0, 40.0, 200.0, 100.0));
    state
        .update(Transaction::default().with_effects([top.id.close()]))
        .unwrap();
    assert_eq!(clip(&state), rect(25.0, 20.0, 200.0, 100.0));
}
