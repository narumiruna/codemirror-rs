use std::sync::Arc;

use codemirror_rs::{
    ConfigurationError, EditError,
    language::utf16::{
        BracketMatch, BracketMatchRender, BracketMatchingOptions, bracket_decorations,
        bracket_matching,
    },
    language_data::json_language,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, SelectionRange,
        StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
        view::{
            EditorView,
            decorations::{DecorationKind, MarkDecoration},
        },
    },
};
use serde_json::{Value, json};

fn options(value: &Value) -> Extension {
    if value.is_null() {
        return Extension::default();
    }
    let render_match: Option<BracketMatchRender> =
        (value["custom"].as_bool() == Some(true)).then(|| {
            Arc::new(|found: &BracketMatch, state: &EditorState| {
                vec![
                    MarkDecoration::new(format!("probe-{}", state.text().len()))
                        .range(found.start.clone())
                        .unwrap(),
                ]
            }) as BracketMatchRender
        });
    bracket_matching(BracketMatchingOptions {
        after_cursor: value["afterCursor"].as_bool(),
        brackets: serde_json::from_value::<Option<Vec<u16>>>(value["brackets"].clone())
            .unwrap()
            .map(Arc::from),
        max_scan_distance: value["maxScanDistance"]
            .as_u64()
            .map(|n| n.try_into().unwrap()),
        render_match,
    })
}

fn selection(ranges: &Value) -> EditorSelection {
    let ranges: Vec<[usize; 2]> = serde_json::from_value(ranges.clone()).unwrap();
    EditorSelection::new(
        ranges
            .into_iter()
            .map(|[a, h]| SelectionRange::new(a, h))
            .collect(),
        0,
    )
    .unwrap()
}

fn check(view: &EditorView, expected: &Value, name: &Value, step: usize) {
    let got = bracket_decorations(view).map(|set| {
        set.iter(0)
            .map(|range| {
                let DecorationKind::Mark(mark) = range.value.kind() else {
                    panic!("expected a mark")
                };
                json!([range.from, range.to, mark.class()])
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(&json!(got), expected, "{name} step {step}");
}

#[test]
fn lossless_marks_follow_the_stock_plugin_lifecycle() {
    for line in include_str!("fixtures/unit_bracket_marks.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let compartment = Compartment::new();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let extensions = Extension::group([
            StateConfig::new(&[], true).into(),
            compartment.of(options(&row["conf"])),
            if row["conf"]["json"].as_bool() == Some(true) {
                json_language().utf16_extension()
            } else {
                Extension::default()
            },
        ]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            selection(&row["ranges"]),
            extensions,
        )
        .unwrap();
        let mut view = EditorView::new(state);
        check(&view, &row["steps"][0], &row["name"], 0);
        for (i, action) in row["actions"].as_array().unwrap().iter().enumerate() {
            if let Some(config) = action.get("conf") {
                view.dispatch(&[TransactionSpec {
                    effects: &[compartment.reconfigure(options(config))],
                    ..Default::default()
                }])
                .unwrap();
            } else if let Some(ranges) = action.get("ranges") {
                view.dispatch(&[TransactionSpec {
                    selection: Some(&selection(ranges)),
                    ..Default::default()
                }])
                .unwrap();
            } else {
                let c = &action["changes"];
                let from: usize = serde_json::from_value(c[0].clone()).unwrap();
                let to: usize = serde_json::from_value(c[1].clone()).unwrap();
                let insert: Vec<u16> = serde_json::from_value(c[2].clone()).unwrap();
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: from..to,
                        insert: TextInput::Units(&insert),
                    }])),
                    ..Default::default()
                }])
                .unwrap();
            }
            check(&view, &row["steps"][i + 1], &row["name"], i + 1);
        }
    }
}

#[test]
fn conflicting_options_reject_reconfiguration_and_keep_marks() {
    let compartment = Compartment::new();
    let false_option = bracket_matching(BracketMatchingOptions {
        after_cursor: Some(false),
        ..Default::default()
    });
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[40, 41]),
        EditorSelection::single(1, 1),
        Extension::group([false_option.clone(), compartment.of(false_option)]),
    )
    .unwrap();
    let mut view = EditorView::new(state.clone());
    let conflicting = bracket_matching(BracketMatchingOptions {
        after_cursor: Some(true),
        ..Default::default()
    });
    let result = view.dispatch(&[TransactionSpec {
        effects: &[compartment.reconfigure(conflicting)],
        ..Default::default()
    }]);
    assert!(matches!(
        result,
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    assert!(view.state().same_snapshot(&state));
    assert_eq!(bracket_decorations(&view).unwrap().iter(0).count(), 2);
}
