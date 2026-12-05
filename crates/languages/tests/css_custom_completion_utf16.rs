use std::sync::{Arc, Mutex};

use codemirror_autocomplete::autocomplete::utf16::{CompletionSource, CompletionSourceResult};
use codemirror_languages::language::{
    css::{
        css_language,
        utf16::{css_completion_source, define_css_completion_source},
    },
    less::{less_language, utf16::less_completion_source},
    sass::{SassDialect, sass_language, utf16::sass_completion_source},
    yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
};
use codemirror_state::utf16::{EditorSelection, EditorState, Extension, Text, TextInput};
use serde_json::{Value, json};

fn encoded(result: &CompletionSourceResult, state: &EditorState) -> Value {
    let options: Vec<_> = result
        .options
        .iter()
        .map(|option| {
            json!([
                option.label,
                String::from_utf16(option.kind.as_ref().unwrap()).unwrap()
            ])
        })
        .collect();
    let validity = ["", "-", "--", "--v-2", "$v", "@x"].map(|input| {
        let units: Vec<_> = input.encode_utf16().collect();
        result.valid_for.as_ref().unwrap()(&units, 0..units.len(), state)
    });
    json!([result.from, result.to, options, validity])
}

fn config(mode: &str) -> (Extension, &'static CompletionSource) {
    match mode {
        "css" => (css_language().utf16_extension(), css_completion_source()),
        "less" => (less_language().utf16_extension(), less_completion_source()),
        "sass" | "scss" => {
            let dialect = if mode == "sass" {
                SassDialect::Indented
            } else {
                SassDialect::Scss
            };
            (
                sass_language(dialect).utf16_extension(),
                sass_completion_source(),
            )
        }
        "mounted" => (
            YamlUnitFrontmatterLanguage::new(|source| css_language().parse_utf16(source))
                .extension(),
            css_completion_source(),
        ),
        _ => unreachable!("unknown fixture dialect: {mode}"),
    }
}

#[test]
fn custom_predicate_receives_pinned_node_context_and_shares_large_results() {
    for line in include_str!("fixtures/css_custom_completion_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let pos = row["pos"].as_u64().unwrap() as usize;
        let (config, stock) = config(mode);
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let pad: Vec<u16> = serde_json::from_value(row["padding"].clone()).unwrap();
        let count = row["count"].as_u64().unwrap() as usize;
        if count > 0 {
            lines[0].splice(0..0, pad.repeat(count));
        }
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            config,
        )
        .unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let callback = define_css_completion_source({
            let calls = Arc::clone(&calls);
            let doc = doc.clone();
            move |context| {
                assert_eq!(context.text, &doc);
                let node = context.node;
                let range = node.range();
                calls.lock().unwrap().push(json!([
                    node.name(),
                    context.parent.map(|node| node.name()),
                    context.next_sibling.map(|node| node.name()),
                    range.start,
                    range.end,
                ]));
                matches!(
                    node.name(),
                    "PropertyName" | "VariableName" | "SassVariableName" | "AtKeyword"
                )
            }
        });
        let first = callback(&state, pos, true).unwrap().unwrap();
        let trace = std::mem::take(&mut *calls.lock().unwrap());
        if count == 0 {
            assert_eq!(
                json!(trace),
                row["trace"],
                "{}: predicate order",
                row["name"]
            );
        }
        let second = callback(&state, pos, true).unwrap().unwrap();
        let standard = stock(&state, pos, true).unwrap().unwrap();
        if count > 0 {
            assert_eq!(json!(calls.lock().unwrap().len()), row["subsequentCalls"]);
        }
        for (key, result) in [
            ("first", &first),
            ("second", &second),
            ("standard", &standard),
        ] {
            assert_eq!(encoded(result, &state), row[key], "{}: {key}", row["name"]);
        }
        assert_eq!(
            json!(Arc::ptr_eq(&first.options, &second.options)),
            row["repeatedIdentity"]
        );
        assert_eq!(
            json!(Arc::ptr_eq(&first.options, &standard.options)),
            row["stockIdentity"]
        );
    }
}
