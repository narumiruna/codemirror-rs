//! Replay `fixtures/view_tooltip_arrow_lifetime.mjs` with the SHA-512-pinned
//! `@codemirror/view` artifacts and the Chromium fixture runner, with `curl` blocked.

use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    view::tooltips::{
        HoverOptions, HoverSession, HoverSide, HoverTarget, SHOW_TOOLTIP, Tooltip, TooltipGeometry,
        TooltipId, TooltipLayout, TooltipMeasurement, TooltipPoint, TooltipRect, active_tooltips,
        close_hover_tooltip, close_hover_tooltips, hover_tooltip,
    },
};
use serde_json::Value;

fn rect(value: &Value) -> TooltipRect {
    TooltipRect {
        left: value[0].as_f64().unwrap(),
        top: value[1].as_f64().unwrap(),
        right: value[2].as_f64().unwrap(),
        bottom: value[3].as_f64().unwrap(),
    }
}

#[test]
fn stock_arrow_geometry_follows_the_box_lifetime() {
    let slot = Compartment::new();
    let plain = hover_tooltip(HoverOptions::default());
    let arrow = hover_tooltip(HoverOptions::default());
    let direct = Tooltip::new(0);
    let mut state = EditorState::with_extensions(
        "abc",
        Extension::group([
            slot.of(SHOW_TOOLTIP.of(None)),
            plain.extension(),
            arrow.extension(),
        ]),
    )
    .unwrap();
    let mut hover = HoverSession::default();
    let mut layout = TooltipLayout::default();
    let mut differences = Vec::new();
    for line in include_str!("fixtures/view_tooltip_arrow_lifetime.jsonl").lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        let name = step["name"].as_str().unwrap();
        let action = step["action"].as_str().unwrap();
        let effect = match action {
            "direct-off" | "direct-on" => {
                let mut tip = direct.clone();
                tip.arrow = action == "direct-on";
                slot.reconfigure(SHOW_TOOLTIP.of(Some(tip)))
            }
            "direct-close" => slot.reconfigure(SHOW_TOOLTIP.of(None)),
            "hover-off" | "hover-on" => {
                let with_arrow = action == "hover-on";
                let target = HoverTarget {
                    pos: 0,
                    side: HoverSide::After,
                };
                let requests = hover.activate_hover(
                    &state,
                    target,
                    Some(if with_arrow { &arrow } else { &plain }),
                    None,
                );
                let [request] = requests.as_slice() else {
                    panic!("expected one hover request: {name}");
                };
                let mut tip = Tooltip::new(0);
                tip.arrow = with_arrow;
                hover.complete(&state, *request, vec![tip]).unwrap()
            }
            "hover-close-arrow" => close_hover_tooltip(&arrow),
            "hover-close-all" => close_hover_tooltips(),
            _ => panic!("unknown action: {action}"),
        };
        state
            .update(Transaction::default().with_effects([effect]))
            .unwrap();
        let active = active_tooltips(&state);
        if step["box"].is_null() {
            assert!(active.is_empty(), "{name}");
        } else {
            let id = if action.starts_with("direct-") {
                direct.id()
            } else {
                TooltipId::HOVER_HOST
            };
            assert_eq!(active.len(), 1, "{name}");
            assert_eq!(active[0].tooltip.id(), id, "{name}");
        }
        if !step["measure"].as_bool().unwrap() {
            continue;
        }
        let geometry = TooltipGeometry {
            viewport: rect(&step["space"]),
            visible: rect(&step["visible"]),
            parent_origin: TooltipPoint::default(),
            scale: TooltipPoint { x: 1.0, y: 1.0 },
            fixed_left: 0.0,
            line_height: step["lineHeight"].as_f64().unwrap(),
            right_to_left: false,
            in_view: true,
            force_absolute: false,
        };
        let measured = layout.position(&state, geometry, |_| {
            TooltipMeasurement::new(Some(rect(&step["anchor"])), 40.0, 20.0)
        });
        let actual = match measured.placements.as_slice() {
            [(_, Some(p))] => (p.origin.x, p.origin.y, p.arrow_left),
            placements => panic!("expected one visible tooltip: {name}: {placements:?}"),
        };
        let expected: (f64, f64, Option<f64>) =
            serde_json::from_value(step["placement"].clone()).unwrap();
        if actual != expected {
            differences.push((name.to_owned(), actual, expected));
        }
    }
    assert!(
        differences.is_empty(),
        "(step, actual, expected): {differences:?}"
    );
}
