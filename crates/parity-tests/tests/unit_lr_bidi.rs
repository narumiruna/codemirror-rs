use std::ops::Range;

use codemirror_rs::{
    EditError,
    language::{
        BidiIsolateOptions,
        lezer::{ISOLATE, Isolation, unit_bidi_isolate_marks},
        lezer_grammar::LezerUnitViewport,
        sql::SqlDialect,
    },
    language_data::{go_language, json_language, lezer_language, wast_language},
    utf16::{EditorSelection, EditorState, Extension, Text, TextInput},
    view::bidi::Direction,
};
use serde_json::{Value, json};

fn state(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

#[test]
fn unit_isolation_matches_pinned_plugin_for_stored_lines_and_fragments() {
    for line in include_str!("fixtures/unit_lr_bidi.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let props = row["props"].clone();
        let sources = [ISOLATE.add(move |node| {
            Some(match props.get(node.name())? {
                Value::Null => None,
                Value::String(s) if s == "ltr" => Some(Isolation::Ltr),
                Value::String(s) if s == "rtl" => Some(Isolation::Rtl),
                _ => unreachable!(),
            })
        })];
        let name = row["name"].as_str().unwrap();
        let extension = match name {
            "go" => go_language().with_node_props(&sources).utf16_extension(),
            "lezer" => lezer_language().with_node_props(&sources).utf16_extension(),
            "wast" => wast_language().with_node_props(&sources).utf16_extension(),
            "json" => json_language().with_node_props(&sources).utf16_extension(),
            name => SqlDialect::from_export(name)
                .unwrap()
                .language()
                .utf16_support(false, Default::default(), false),
        };
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = state(&doc, extension);
        for (index, probe) in row["probes"].as_array().unwrap().iter().enumerate() {
            let pairs: Vec<(usize, usize)> =
                serde_json::from_value(probe["visible"].clone()).unwrap();
            let visible: Vec<_> = pairs.into_iter().map(|(from, to)| from..to).collect();
            let options = BidiIsolateOptions {
                always_isolate: probe["always"] == true,
                text_direction: if probe["rtl"] == true {
                    Direction::Rtl
                } else {
                    Direction::Ltr
                },
                per_line_text_direction: probe["perLine"] == true,
            };
            let marks = unit_bidi_isolate_marks(&state, &visible, options).unwrap();
            let actual: Vec<_> = marks
                .iter(0)
                .map(|mark| {
                    assert_eq!(mark.value.class(), "cm-iso");
                    let direction = match mark.value.bidi_direction() {
                        None => "auto",
                        Some(Direction::Ltr) => "ltr",
                        Some(Direction::Rtl) => "rtl",
                    };
                    json!([mark.from, mark.to, direction])
                })
                .collect();
            assert_eq!(
                json!(actual),
                probe["marks"],
                "{} probe {index}",
                row["name"]
            );
        }
    }
}

#[test]
fn markers_use_published_tree_not_ready_work_and_reject_bad_unit_ranges() {
    let source: Vec<_> = "@top Test { \"😀\" }\nOther { \"x\" }"
        .encode_utf16()
        .collect();
    let lines: Vec<_> = source.split(|&unit| unit == 10).collect();
    let doc = Text::from_lines(&lines).unwrap();
    let lezer = lezer_language()
        .with_node_props(&[ISOLATE.add(|row| row.is("Literal").then_some(Some(Isolation::Auto)))]);
    let cold = state(&doc, lezer.viewport_extension_utf16());
    let mut worker = LezerUnitViewport::default();
    let split = source.iter().position(|&unit| unit == 0xde00).unwrap();
    let whole = 0..doc.len();
    let visible = std::slice::from_ref(&whole);
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    worker.ensure(&cold, split, 1000).unwrap();
    assert!(
        unit_bidi_isolate_marks(&cold, visible, options)
            .unwrap()
            .is_empty()
    );
    let published = worker.force(&cold, split, 0).unwrap().unwrap().state;
    let partial = unit_bidi_isolate_marks(&published, visible, options).unwrap();
    assert_eq!(partial.len(), 1);
    let mark = partial.iter(0).next().unwrap();
    assert!(mark.from < split && mark.to > split);
    let full = worker
        .force(&published, doc.len(), 1000)
        .unwrap()
        .unwrap()
        .state;
    assert_eq!(
        unit_bidi_isolate_marks(&full, visible, options)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        unit_bidi_isolate_marks(&published, visible, options)
            .unwrap()
            .len(),
        1
    );
    for ranges in [
        &[0..2, 1..4][..],
        std::slice::from_ref(&Range { start: 2, end: 1 }),
        std::slice::from_ref(&(0..doc.len() + 1)),
    ] {
        assert_eq!(
            unit_bidi_isolate_marks(&full, ranges, options).unwrap_err(),
            EditError::InvalidRange
        );
    }
}
