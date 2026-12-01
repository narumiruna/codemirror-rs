//! Tooltip manager lifetime from the SHA-512-pinned view 6.44.0 browser replay.
//! Capture with `fixtures/capture_browser_fixture.mjs <archives> <chrome>
//! @codemirror/view fixtures/view_tooltip_installation.mjs`, with `curl` blocked.

use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    view::tooltips::{
        SHOW_TOOLTIP, Tooltip, TooltipConfig, TooltipGeometry, TooltipLayout, TooltipMeasurement,
        TooltipPoint, TooltipPosition, TooltipRect, tooltips,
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

fn replay(skip_disabled_pass: bool) {
    let mut layout = TooltipLayout::default();
    let slot = Compartment::new();
    let mut tip = Tooltip::new(0);
    tip.above = true;
    let shown = SHOW_TOOLTIP.of(Some(tip.clone()));
    let mut state = EditorState::with_extensions(
        "abc",
        Extension::group([tooltips(TooltipConfig::default()), slot.of(shown.clone())]),
    )
    .unwrap();
    let mut current = String::from("shown");
    for line in include_str!("fixtures/view_tooltip_installation.jsonl").lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        let name = step["name"].as_str().unwrap();
        let registration = step["registration"].as_str().unwrap();
        if current != registration {
            let extension = match registration {
                "shown" => shown.clone(),
                "null" => SHOW_TOOLTIP.of(None),
                "empty" => SHOW_TOOLTIP.compute_many(|_| Ok(Vec::new())),
                "absent" => Extension::group([]),
                _ => panic!("unknown registration: {registration}"),
            };
            state
                .update(Transaction::default().with_effects([slot.reconfigure(extension)]))
                .unwrap();
            current = registration.into();
        }
        if skip_disabled_pass && registration == "absent" {
            continue;
        }
        let geometry = TooltipGeometry {
            viewport: rect(&step["space"]),
            visible: rect(&step["visible"]),
            parent_origin: TooltipPoint {
                x: number(&step["parentOrigin"][0]),
                y: number(&step["parentOrigin"][1]),
            },
            scale: TooltipPoint { x: 1.0, y: 1.0 },
            fixed_left: 0.0,
            line_height: number(&step["lineHeight"]),
            right_to_left: false,
            in_view: true,
            force_absolute: step["forceAbsolute"].as_bool().unwrap(),
        };
        let measured = layout.position(&state, geometry, |_| {
            assert_eq!(registration, "shown", "{name}");
            TooltipMeasurement::new(Some(rect(&step["anchor"])), 40.0, 20.0)
        });
        let expected = &step["placement"];
        if expected.is_null() {
            assert!(measured.placements.is_empty(), "{name}");
            continue;
        }
        let position = match expected["position"].as_str().unwrap() {
            "absolute" => TooltipPosition::Absolute,
            "fixed" => TooltipPosition::Fixed,
            other => panic!("unknown positioning mode: {other}"),
        };
        assert_eq!(measured.position, position, "{name}");
        let [(id, Some(placement))] = measured.placements.as_slice() else {
            panic!("expected exactly one visible tooltip: {name}");
        };
        assert_eq!(*id, tip.id(), "{name}");
        assert_eq!(
            placement.above,
            expected["above"].as_bool().unwrap(),
            "{name}"
        );
        assert_eq!(placement.origin.x, number(&expected["left"]), "{name}");
        assert_eq!(placement.origin.y, number(&expected["top"]), "{name}");
    }
}

#[test]
fn fallback_lasts_until_the_last_tooltip_registration_is_removed() {
    replay(false);
}

#[test]
fn reinstall_resets_layout_even_without_measuring_the_disabled_state() {
    replay(true);
}
