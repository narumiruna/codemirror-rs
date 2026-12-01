//! Replay `fixtures/view_tooltip_box_lifetime.mjs` with the pinned browser fixture runner.

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, Transaction,
    view::tooltips::{
        SHOW_TOOLTIP, Tooltip, TooltipGeometry, TooltipLayout, TooltipMeasurement, TooltipPoint,
        TooltipRect, active_tooltips,
    },
};
use serde_json::{Value, json};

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

fn replay(measure_between_updates: bool) {
    let slot = Compartment::new();
    let mut a = Tooltip::new(0);
    let mut b = Tooltip::new(0);
    a.above = true;
    b.above = true;
    let ids = [a.id(), b.id()];
    let shown = SHOW_TOOLTIP.of(Some(a.clone()));
    let mut updated = a.clone();
    updated.pos = 1;
    let computed =
        SHOW_TOOLTIP.compute(move |state| Ok((state.text().as_str() != "hide").then(|| a.clone())));
    let mut state = EditorState::with_extensions(
        "show",
        Extension::group([slot.of(shown.clone()), SHOW_TOOLTIP.of(Some(b))]),
    )
    .unwrap();
    let mut layout = TooltipLayout::default();
    let mut differences = Vec::new();
    for line in include_str!("fixtures/view_tooltip_box_lifetime.jsonl").lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        let name = step["name"].as_str().unwrap();
        let input = step["input"].as_str();
        let doc = step["doc"].as_str();
        if input.is_some() || doc.is_some() {
            let mut transaction = Transaction::default();
            if let Some(input) = input {
                let extension = match input {
                    "null" => SHOW_TOOLTIP.of(None),
                    "shown" => shown.clone(),
                    "computed" => computed.clone(),
                    "updated" => SHOW_TOOLTIP.of(Some(updated.clone())),
                    _ => panic!("unknown input: {input}"),
                };
                transaction = transaction.with_effects([slot.reconfigure(extension)]);
            }
            if let Some(doc) = doc {
                let changes = ChangeSet::single(Change::new(0..state.text().len(), doc)).unwrap();
                transaction = transaction.with_changes(changes);
            }
            state.update(transaction).unwrap();
        }
        let measured = step["measure"].as_bool().unwrap();
        if !measured {
            // The browser already destroyed A, but its retained sibling gets no new layout.
            let active = active_tooltips(&state);
            assert_eq!(active.len(), 1, "{name}");
            assert_eq!(active[0].tooltip.id(), ids[1], "{name}");
            if !measure_between_updates {
                continue;
            }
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
        let result = layout.position(&state, geometry, |active| {
            let index = ids
                .iter()
                .position(|id| *id == active.tooltip.id())
                .unwrap();
            let anchor = &step["anchors"][index];
            TooltipMeasurement::new(
                (!anchor.is_null()).then(|| rect(anchor)),
                number(&step["size"][0]),
                number(&step["size"][1]),
            )
        });
        let placements = ids.map(|id| {
            result
                .placements
                .iter()
                .find_map(|(found, placement)| (*found == id).then_some(*placement).flatten())
                .map(|p| (p.origin.x, p.origin.y, p.above))
        });
        let expected: [Option<(f64, f64, bool)>; 2] =
            serde_json::from_value(step["placements"].clone()).unwrap();
        if placements != expected {
            differences.push((name.to_owned(), json!(placements), json!(expected)));
        }
    }
    assert!(
        differences.is_empty(),
        "(step, actual, expected): {differences:?}"
    );
}

#[test]
fn tooltip_box_geometry_survives_hiding_but_not_removal() {
    replay(true);
}

#[test]
fn tooltip_box_removal_resets_geometry_even_without_a_measure_pass() {
    replay(false);
}
