use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_rs::utf16::{
    Compartment, EditorSelection, EditorState, Extension, FacetDependencies, Text, TextInput,
    TransactionSpec,
    view::{
        EditorView,
        tooltips::{
            REPOSITION_TOOLTIPS, SHOW_TOOLTIP, Tooltip, TooltipConfig, TooltipGeometry,
            TooltipLayout, TooltipMeasurement, TooltipParentId, TooltipPoint, TooltipPosition,
            TooltipRect, active_tooltips, get_tooltip, reposition_tooltips, tooltip_config,
            tooltip_space, tooltips,
        },
    },
};
use serde_json::Value;

fn state(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(1, 1),
        extension,
    )
    .unwrap()
}

fn rect(value: &Value) -> TooltipRect {
    let [left, top, right, bottom]: [f64; 4] = serde_json::from_value(value.clone()).unwrap();
    TooltipRect {
        left,
        top,
        right,
        bottom,
    }
}

fn geometry(row: &Value) -> TooltipGeometry {
    let [x, y]: [f64; 2] = serde_json::from_value(row["parentOrigin"].clone()).unwrap();
    TooltipGeometry {
        viewport: rect(&row["space"]),
        visible: rect(&row["visible"]),
        parent_origin: TooltipPoint { x, y },
        scale: TooltipPoint { x: 1.0, y: 1.0 },
        fixed_left: 0.0,
        line_height: row["lineHeight"].as_f64().unwrap(),
        right_to_left: false,
        in_view: true,
        force_absolute: row["forceAbsolute"].as_bool().unwrap(),
    }
}

#[test]
fn pinned_tooltip_manager_and_box_lifetimes_hold_at_surrogate_interiors() {
    let slot = Compartment::new();
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 0xd800], &[0xdc00]]).unwrap();
    let mut tip = Tooltip::new(1);
    tip.above = true;
    tip.end = Some(3);
    let shown = SHOW_TOOLTIP.of(Some(tip.clone()));
    let mut current = state(&doc, slot.of(shown.clone()));
    let mut layout = TooltipLayout::default();
    let mut registration = String::from("shown");
    for line in include_str!("fixtures/view_tooltip_installation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["registration"].as_str().unwrap();
        if registration != mode {
            let next = match mode {
                "shown" => shown.clone(),
                "null" => SHOW_TOOLTIP.of(None),
                "empty" => SHOW_TOOLTIP.compute_many(|_| {}, |_| Ok(Vec::new())),
                "absent" => Extension::default(),
                other => panic!("unknown registration {other}"),
            };
            current = current
                .prepare_transaction(&[TransactionSpec {
                    effects: &[slot.reconfigure(next)],
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
            registration = mode.into();
        }
        assert_eq!(current.text(), &doc);
        if mode == "absent" {
            // A host can miss a measure pass. The accepted state still ends the installation.
            continue;
        }
        let measured = layout.position(&current, geometry(&row), |active| {
            assert_eq!(mode, "shown");
            assert_eq!(active.tooltip, tip);
            assert!(active.sections.is_none());
            TooltipMeasurement::new(Some(rect(&row["anchor"])), 40.0, 20.0)
        });
        let expected = &row["placement"];
        if expected.is_null() {
            assert!(get_tooltip(&current, tip.id()).is_none());
            assert!(measured.placements.is_empty());
            continue;
        }
        let active = get_tooltip(&current, tip.id()).unwrap();
        assert_eq!(active.tooltip.pos, 1);
        let [(id, Some(found))] = measured.placements.as_slice() else {
            panic!("expected one placed tooltip")
        };
        assert_eq!(*id, tip.id());
        let position = if expected["position"] == "absolute" {
            TooltipPosition::Absolute
        } else {
            TooltipPosition::Fixed
        };
        assert_eq!(measured.position, position, "{}", row["name"]);
        assert_eq!(
            found.above,
            expected["above"].as_bool().unwrap(),
            "{}",
            row["name"]
        );
        assert_eq!(
            found.origin.x,
            expected["left"].as_f64().unwrap(),
            "{}",
            row["name"]
        );
        assert_eq!(
            found.origin.y,
            expected["top"].as_f64().unwrap(),
            "{}",
            row["name"]
        );
    }
}

#[test]
fn computed_anchors_and_reposition_requests_preserve_utf16_coordinates() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 0xd800, 0x0d]]).unwrap();
    let tip = Tooltip::new(0);
    let computed = SHOW_TOOLTIP.compute(FacetDependencies::selection, {
        let tip = tip.clone();
        move |state| {
            let mut tip = tip.clone();
            tip.pos = state.selection().main().head();
            Ok(Some(tip))
        }
    });
    let geometry_row: Value = serde_json::from_str(
        include_str!("fixtures/view_tooltip_installation.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let mut geometry = geometry(&geometry_row);
    let count = Arc::new(AtomicUsize::new(0));
    let space = rect(&geometry_row["space"]);
    let mut fallback = space;
    fallback.right += 25.0;
    let state = state(
        &doc,
        Extension::group([
            tooltip_space({
                let count = count.clone();
                move |state, _| {
                    assert_eq!(state.text().to_units(), [0xd83d, 0xde00, 0xd800, 0x0d]);
                    count.fetch_add(1, Relaxed);
                    space
                }
            }),
            tooltips(TooltipConfig {
                parent: Some(TooltipParentId(4)),
                position: None,
                tooltip_space: Some(fallback),
            }),
            computed,
            SHOW_TOOLTIP.of(Some(tip.clone())),
        ]),
    );
    assert_eq!(active_tooltips(&state).len(), 1);
    assert_eq!(get_tooltip(&state, tip.id()).unwrap().tooltip.pos, 1);
    assert_eq!(tooltip_config(&state).tooltip_space, None);
    let mut view = EditorView::new(state.clone());
    let selection = EditorSelection::single(3, 3);
    let update = view
        .dispatch(&[TransactionSpec {
            selection: Some(&selection),
            effects: &[reposition_tooltips()],
            ..Default::default()
        }])
        .unwrap();
    assert!(
        update.transactions()[0].transaction().effects[0]
            .get(&REPOSITION_TOOLTIPS)
            .is_some()
    );
    let mut layout = TooltipLayout::default();
    geometry.in_view = false;
    let hidden = layout.position(view.state(), geometry, |_| panic!("outside viewport"));
    assert_eq!(hidden.placements, [(tip.id(), None)]);
    assert_eq!(count.load(Relaxed), 0);
    geometry.in_view = true;
    let shown = layout.position(view.state(), geometry, |active| {
        assert_eq!(active.tooltip.pos, 3);
        TooltipMeasurement::new(Some(rect(&geometry_row["anchor"])), 40.0, 20.0)
    });
    assert_eq!(shown.parent, Some(TooltipParentId(4)));
    assert_eq!(shown.space, space);
    assert_eq!(count.load(Relaxed), 1);
    assert_eq!(get_tooltip(&state, tip.id()).unwrap().tooltip.pos, 1);
}
