use codemirror_rs::{
    EditorState, Extension,
    view::{CoveredMargins, ScrollRect, ScrollView, Viewport, covered_margins, scroll_handler},
};
use serde_json::Value;

fn pair(value: &Value) -> [f64; 2] {
    [value[0].as_f64().unwrap(), value[1].as_f64().unwrap()]
}

#[test]
fn active_pointer_scroll_matches_the_pinned_browser() {
    let capture = include_str!("fixtures/view_pointer_auto_scroll.jsonl");
    assert_eq!(capture.lines().count(), 32);
    for line in capture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let rect = &row["bounds"];
        let bounds = ScrollRect {
            left: rect["left"].as_f64().unwrap(),
            top: rect["top"].as_f64().unwrap(),
            right: rect["right"].as_f64().unwrap(),
            bottom: rect["bottom"].as_f64().unwrap(),
        };
        let providers = row["cover"].as_array().unwrap().iter().map(|overlay| {
            let edges = CoveredMargins {
                left: overlay["left"].as_f64(),
                top: overlay["top"].as_f64(),
                right: overlay["right"].as_f64(),
                bottom: overlay["bottom"].as_f64(),
            };
            covered_margins(move |_, raw| {
                assert_eq!(raw, bounds);
                Some(edges)
            })
        });
        let state = EditorState::with_extensions(
            "text",
            Extension::group(providers.chain([scroll_handler(|_, _| {
                panic!("selection drag scroll is not a scroll reveal")
            })])),
        )
        .unwrap();
        let viewport = Viewport::complete(state.text());
        let view = ScrollView {
            state: &state,
            viewport: &viewport,
            focused: true,
        };
        let delta = view
            .plan_pointer_auto_scroll(bounds, pair(&row["point"]))
            .unwrap_or_else(|| panic!("{} at {}: no scroll plan", row["name"], row["point"]));
        let [x, y] = pair(&row["delta"]);
        assert!(
            (delta.x - x).abs() < 1e-10 && (delta.y - y).abs() < 1e-10,
            "{} at {}: expected ({x}, {y}), got {delta:?}",
            row["name"],
            row["point"],
        );
        assert_eq!(delta.x != 0.0 || delta.y != 0.0, row["armed"] == true);
    }
}

#[test]
fn pointer_scroll_rejects_invalid_geometry() {
    let bounds = ScrollRect {
        left: 10.0,
        top: 10.0,
        right: 100.0,
        bottom: 100.0,
    };
    let state = EditorState::with_extensions(
        "",
        covered_margins(|_, _| panic!("invalid input must not run providers")),
    )
    .unwrap();
    let view = ScrollView {
        state: &state,
        viewport: &Viewport::complete(state.text()),
        focused: false,
    };
    assert_eq!(view.plan_pointer_auto_scroll(bounds, [f64::NAN, 0.0]), None);
    assert_eq!(
        view.plan_pointer_auto_scroll(
            ScrollRect {
                right: 5.0,
                ..bounds
            },
            [0.0; 2]
        ),
        None
    );
    for left in [f64::INFINITY, f64::NAN] {
        let state = EditorState::with_extensions(
            "",
            covered_margins(move |_, _| {
                Some(CoveredMargins {
                    left: Some(left),
                    ..CoveredMargins::default()
                })
            }),
        )
        .unwrap();
        let view = ScrollView {
            state: &state,
            ..view
        };
        assert_eq!(view.plan_pointer_auto_scroll(bounds, [0.0; 2]), None);
    }
}
