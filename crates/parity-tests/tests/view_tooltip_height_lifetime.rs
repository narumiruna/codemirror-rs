//! Replay `fixtures/view_tooltip_height_lifetime.mjs` with SHA-512-pinned
//! `@codemirror/view` and the Chromium fixture runner, with `curl` blocked.

use codemirror_rs::{
    Compartment, EditorState, Transaction,
    view::tooltips::{
        SHOW_TOOLTIP, Tooltip, TooltipGeometry, TooltipLayout, TooltipMeasurement, TooltipPoint,
        TooltipRect,
    },
};
use serde_json::Value;

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn rect(value: &Value) -> TooltipRect {
    TooltipRect {
        left: number(&value[0]),
        top: number(&value[1]),
        right: number(&value[2]),
        bottom: number(&value[3]),
    }
}

#[test]
fn constrained_tooltip_remembers_height_until_box_removal() {
    let slot = Compartment::new();
    let mut tip = Tooltip::new(0);
    tip.above = true;
    tip.strict_side = true;
    tip.clip = false;
    let shown = SHOW_TOOLTIP.of(Some(tip.clone()));
    let mut state = EditorState::with_extensions("abc", slot.of(shown.clone())).unwrap();
    let mut layout = TooltipLayout::default();
    let mut removed = false;
    let mut differences = Vec::new();
    for line in include_str!("fixtures/view_tooltip_height_lifetime.jsonl").lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        let name = step["name"].as_str().unwrap();
        if step["box"].is_null() {
            state
                .update(
                    Transaction::default().with_effects([slot.reconfigure(SHOW_TOOLTIP.of(None))]),
                )
                .unwrap();
            removed = true;
            continue;
        }
        if removed {
            state
                .update(Transaction::default().with_effects([slot.reconfigure(shown.clone())]))
                .unwrap();
            removed = false;
        }
        let geometry = TooltipGeometry {
            viewport: rect(&step["space"]),
            visible: rect(&step["visible"]),
            parent_origin: TooltipPoint::default(),
            scale: TooltipPoint { x: 1.0, y: 1.0 },
            fixed_left: 0.0,
            line_height: number(&step["lineHeight"]),
            right_to_left: false,
            in_view: true,
            force_absolute: false,
        };
        let measured = layout.position(&state, geometry, |_| {
            TooltipMeasurement::new(
                (!step["anchor"].is_null()).then(|| rect(&step["anchor"])),
                number(&step["size"][0]),
                number(&step["size"][1]),
            )
        });
        let [(id, placement)] = measured.placements.as_slice() else {
            panic!("expected one tooltip: {name}");
        };
        assert_eq!(*id, tip.id(), "{name}");
        let actual = placement.map(|p| (p.origin.y, p.height_limit));
        let expected: Option<(f64, Option<f64>)> =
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
