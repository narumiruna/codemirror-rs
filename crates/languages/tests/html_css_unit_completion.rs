use std::sync::{Arc, Mutex};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSourceResult, apply_completion, completion_sources_at,
};
use codemirror_languages::language::{
    css::utf16::{css_completion_source, css_completion_support, define_css_completion_source},
    html::{html_language, html_syntax_utf16},
};
use codemirror_state::utf16::{EditorSelection, EditorState, Extension, Text, TextInput};
use serde_json::{Value, json};

fn sample(result: Option<CompletionSourceResult>, state: &EditorState) -> Value {
    let Some(result) = result else {
        return Value::Null;
    };
    let len = result.options.len();
    let options: Vec<_> = result
        .options
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let label = String::from_utf16_lossy(&item.label);
            (i < 2
                || i + 1 == len
                || matches!(
                    label.as_str(),
                    "red" | "--theme" | "--local" | "color" | "article"
                ))
            .then(|| {
                json!([
                    i,
                    item.label,
                    String::from_utf16(item.kind.as_ref().unwrap()).unwrap()
                ])
            })
        })
        .collect();
    let validity = ["", "-", "--", "x", "x y"].map(|input| {
        let input: Vec<_> = input.encode_utf16().collect();
        result.valid_for.as_ref().unwrap()(&input, 0..input.len(), state)
    });
    json!([result.from, result.to, len, options, validity])
}

fn view_state(doc: &Text, pos: usize, install_source: bool) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(pos, pos),
        Extension::group([
            html_language().with_css_mounts().utf16_extension(),
            if install_source {
                css_completion_support()
            } else {
                Extension::default()
            },
        ]),
    )
    .unwrap()
}

#[test]
fn mounted_css_callbacks_match_fresh_pinned_queries() {
    let source = css_completion_source();
    for line in include_str!("fixtures/html_css_unit_completion.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let probes = row["probes"].as_array().unwrap();
        if row["warmStock"].is_array() {
            let state = view_state(&doc, 0, true);
            let warm: Vec<_> = probes[..2]
                .iter()
                .map(|probe| {
                    let pos = probe["pos"].as_u64().unwrap() as usize;
                    sample(source(&state, pos, true).unwrap(), &state)
                })
                .collect();
            assert_eq!(
                json!(warm),
                row["warmStock"],
                "ordered query within a quoted attribute"
            );
            let outside = doc.len();
            source(&state, outside, true).unwrap();
            let interior = probes[1]["pos"].as_u64().unwrap() as usize;
            assert_eq!(
                sample(source(&state, interior, true).unwrap(), &state),
                probes[1]["stock"][1]
            );
        }
        for probe in probes {
            // The pinned outer lookups use a saved cursor. Compare cold lookups here.
            let pos = probe["pos"].as_u64().unwrap() as usize;
            let state = view_state(&doc, pos, row["configured"].as_bool().unwrap());
            let key = &row["name"];
            let registered = completion_sources_at(&state, pos)
                .unwrap()
                .iter()
                .any(|item| Arc::ptr_eq(item, source));
            assert_eq!(json!(registered), probe["cssSource"], "{key} at {pos}");
            let results = [false, true]
                .map(|explicit| sample(source(&state, pos, explicit).unwrap(), &state));
            assert_eq!(json!(results), probe["stock"], "{key} at {pos}");
            let trace = Arc::new(Mutex::new(Vec::new()));
            let custom = define_css_completion_source({
                let trace = trace.clone();
                move |context| {
                    let name = context.node.name();
                    if matches!(name, "StyleSheet" | "Styles") {
                        let range = context.node.range();
                        trace.lock().unwrap().push(json!([
                            name,
                            context.parent.map(|p| p.name()),
                            range.start,
                            range.end
                        ]));
                    }
                    matches!(name, "PropertyName" | "VariableName")
                }
            });
            assert_eq!(
                sample(custom(&state, pos, true).unwrap(), &state),
                probe["altered"],
                "{key} custom at {pos}"
            );
            assert_eq!(
                json!(*trace.lock().unwrap()),
                probe["trace"],
                "{key} root at {pos}"
            );
        }
    }
}

#[test]
fn picked_value_replaces_only_the_mounted_css_prefix_and_retains_old_state() {
    let source: Vec<_> = "😀<p style=\"color:re\">".encode_utf16().collect();
    let doc = Text::from_lines(&[&source]).unwrap();
    let caret = source.len() - 2;
    let state = view_state(&doc, caret, true);
    let before = html_syntax_utf16(&state).unwrap().unwrap();
    let result = css_completion_source()(&state, caret, true)
        .unwrap()
        .unwrap();
    let label: Vec<_> = "red".encode_utf16().collect();
    let choice = result
        .options
        .iter()
        .find(|option| option.label.as_ref() == label)
        .unwrap();
    let applied = apply_completion(
        &state,
        result.from..result.to.unwrap_or(caret),
        &choice.as_completion(),
    )
    .unwrap()
    .unwrap()
    .apply()
    .unwrap()
    .state;
    let expected: Vec<_> = "😀<p style=\"color:red\">".encode_utf16().collect();
    assert_eq!(applied.text().to_units(), expected);
    assert_eq!(before.text(), state.text());
    assert_ne!(before.text(), applied.text());
}
