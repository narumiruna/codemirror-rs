use std::sync::Arc;

use codemirror_rs::{
    Assoc, Transaction,
    language::{
        lezer::{
            LrUnitBracketHandle, UNIT_BRACKET_MATCHING_HANDLE, cursor_lr_syntax_utf16,
            select_lr_syntax_utf16,
        },
        lezer_grammar::LezerUnitViewport,
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{go_language, json_language, lezer_language, wast_language, xml_language},
    utf16::{
        EditorSelection, EditorState, Extension, SelectionRange, StateConfig, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn observed(state: &EditorState, direction: Assoc, extend: bool) -> Value {
    let result = if extend {
        select_lr_syntax_utf16(state, direction)
    } else {
        cursor_lr_syntax_utf16(state, direction)
    };
    result.unwrap().map_or(Value::Null, |plan| {
        assert!(plan.changes.is_empty());
        let selection = plan.selection.as_ref().unwrap();
        let ranges: Vec<_> = selection
            .ranges()
            .iter()
            .map(|range| {
                let assoc = match range.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                };
                json!([range.anchor(), range.head(), assoc, range.undirectional()])
            })
            .collect();
        assert_eq!(
            plan.clone().apply(state).unwrap().state.text(),
            state.text()
        );
        json!([
            ranges,
            selection.main_index(),
            plan.annotation(Transaction::user_event_annotation()),
            plan.scroll_into_view
        ])
    })
}

fn check(state: &EditorState, queries: &Value, label: &str) {
    for (i, row) in queries.as_array().unwrap().iter().enumerate() {
        let ranges: Vec<(usize, usize, bool)> =
            serde_json::from_value(row["ranges"].clone()).unwrap();
        let main = row["main"].as_u64().unwrap() as usize;
        let selection = EditorSelection::new(
            ranges
                .into_iter()
                .map(|(anchor, head, undirectional)| {
                    if undirectional {
                        EditorSelection::undirectional_range(anchor, head)
                    } else {
                        SelectionRange::new(anchor, head)
                    }
                })
                .collect(),
            main,
        )
        .unwrap();
        let state = state.update_specs(&[], Some(selection)).unwrap().state;
        let rtl = row["rtl"].as_bool().unwrap();
        let left = if rtl { Assoc::After } else { Assoc::Before };
        let right = if rtl { Assoc::Before } else { Assoc::After };
        for (command, (direction, extend)) in
            [(left, false), (right, false), (left, true), (right, true)]
                .into_iter()
                .enumerate()
        {
            assert_eq!(
                observed(&state, direction, extend),
                row["results"][command],
                "{label} query {i} command {command}"
            );
        }
    }
}

#[test]
fn lr_motion_preserves_exact_units_and_uses_only_published_syntax() {
    for line in include_str!("fixtures/unit_lr_syntax_motion.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let name = row["name"].as_str().unwrap();
        let extension = match name {
            "go" => go_language().utf16_extension(),
            "json" => json_language().utf16_extension(),
            "lezer" => lezer_language().utf16_extension(),
            "wast" => wast_language().utf16_extension(),
            "plain" => Extension::default(),
            "viewport" => lezer_language().viewport_extension_utf16(),
            "frontmatter-json" => YamlUnitFrontmatterLanguage::new(|source| {
                json_language().parse_utf16(&Text::from_lines(&[source]).unwrap())
            })
            .extension(),
            "frontmatter-xml" | "frontmatter-empty" => {
                YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source))
                    .extension()
            }
            _ => unreachable!(),
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([extension, StateConfig::new(&[124, 124], true).into()]),
        )
        .unwrap();
        if let Some(split) = row["split"].as_u64() {
            let mut work = LezerUnitViewport::default();
            assert!(
                work.ensure(&state, split as usize, 1024)
                    .unwrap()
                    .1
                    .is_some()
            );
            check(&state, &row["queries"], "viewport before publication");
            let published = work
                .force(&state, split as usize, 0)
                .unwrap()
                .unwrap()
                .state;
            check(&published, &row["published"], "viewport after publication");
        } else {
            check(&state, &row["queries"], name);
        }
    }
}

#[test]
fn omitted_mate_handle_keeps_motion_on_the_starting_token() {
    let suppress: LrUnitBracketHandle = Arc::new(|_| None);
    let language = wast_language()
        .with_node_props(&[UNIT_BRACKET_MATCHING_HANDLE
            .add(move |row| row.is(")").then(|| Some(suppress.clone())))]);
    let units: Vec<_> = "(func)".encode_utf16().collect();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        language.utf16_extension(),
    )
    .unwrap();
    assert_eq!(
        observed(&state, Assoc::After, false),
        json!([[[1, 1, -1, false]], 0, "select", true])
    );
}
