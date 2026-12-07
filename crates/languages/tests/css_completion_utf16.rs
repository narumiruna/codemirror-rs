use std::{collections::HashMap, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSourceResult, PickedCompletion, completion_sources_at,
};
use codemirror_languages::language::css::{
    CssTop, css_language, css_syntax_utf16,
    utf16::{CssPropertySnapshot, css_completion_source, css_extension},
};
use codemirror_state::{
    LanguageData,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/css_completion_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn units(value: &Value) -> Vec<Vec<u16>> {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&[u16::from(b'|')])
                .into(),
            extension,
        ]),
    )
    .unwrap()
}

fn options(result: &CompletionSourceResult) -> Value {
    Value::Array(
        result
            .options
            .iter()
            .map(|item| {
                json!([
                    item.label,
                    String::from_utf16(item.kind.as_ref().unwrap()).unwrap(),
                    item.insert,
                ])
            })
            .collect(),
    )
}

#[test]
fn css_support_attaches_the_stock_source_and_detaches() {
    let slot = Compartment::new();
    let pos = 2;
    let start = state(
        &text(&["article {}".encode_utf16().collect()]),
        slot.of(css_language().utf16_extension()),
    );
    let reconfigure = |state: &EditorState, ext| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(ext)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let attached = reconfigure(&start, css_extension());
    let repeated = reconfigure(
        &attached,
        Extension::group([css_extension(), css_extension()]),
    );
    let bare = reconfigure(&repeated, css_language().utf16_extension());
    let detached = reconfigure(&bare, Extension::default());
    let count = |state| {
        let sources = completion_sources_at(state, pos).unwrap();
        assert!(
            sources
                .iter()
                .all(|s| Arc::ptr_eq(s, css_completion_source()))
        );
        sources.len()
    };
    let expected = rows().last().unwrap();
    assert_eq!(
        json!([&start, &attached, &repeated, &bare, &detached, &attached].map(count)),
        expected["lifecycle"]
    );
    assert!(css_syntax_utf16(&bare).unwrap().is_some());
    assert!(css_syntax_utf16(&detached).unwrap().is_none());
    assert!(
        css_completion_source()(&detached, pos, true)
            .unwrap()
            .is_none()
    );
    assert!(css_completion_source()(&bare, pos, true).unwrap().is_some());
}

#[test]
fn stock_css_queries_match_pinned_utf16_results() {
    let mut rows = rows();
    let samples = units(&rows.next().unwrap()["samples"]);
    let mut fixed = HashMap::new();
    let mut shared_options: HashMap<String, Arc<[Arc<PickedCompletion>]>> = HashMap::new();
    let mut style = Extension::default();
    for row in rows {
        if let Some(key) = row["fixed"].as_str() {
            fixed.insert(key.to_owned(), row["options"].clone());
            continue;
        }
        if row["styleKeys"].is_array() {
            style = CssPropertySnapshot::from_style_keys(units(&row["styleKeys"])).extension();
            continue;
        }
        let Some(name) = row["name"].as_str() else {
            continue;
        };
        let mut lines = units(&row["lines"]);
        let padding = row["padding"].as_u64().unwrap() as usize;
        if padding != 0 {
            let prefix = "/*"
                .encode_utf16()
                .chain(std::iter::repeat_n(u16::from(b'x'), padding))
                .chain("*/".encode_utf16());
            lines[0].splice(..0, prefix);
        }
        let ext = if row["top"] == "Styles" {
            let css = css_language().configure(Some(CssTop::Styles), None);
            Extension::group([
                css.utf16_extension(),
                css.utf16_data(
                    LanguageData::default().with("autocomplete", css_completion_source().clone()),
                ),
            ])
        } else {
            css_extension()
        };
        let ext = if row["styled"] == true {
            Extension::group([ext, style.clone()])
        } else {
            ext
        };
        let state = state(&text(&lines), ext);
        // The generator uses forceParsing to publish EOF before querying.
        let state = codemirror_languages::language::css::CssUnitViewport::default()
            .force(&state, state.text().len(), usize::MAX)
            .unwrap()
            .map_or(state, |tr| tr.state);
        let pos = row["pos"].as_u64().unwrap() as usize;
        let sources = completion_sources_at(&state, pos).unwrap();
        let [source] = sources.as_slice() else {
            panic!("{name}: expected one source")
        };
        assert!(Arc::ptr_eq(source, css_completion_source()));
        assert!(
            source(&state, state.text().len() + 1, true)
                .unwrap()
                .is_none()
        );

        for (i, explicit) in [false, true].into_iter().enumerate() {
            let expected = &row["results"][i];
            let got = source(&state, pos, explicit).unwrap();
            let info = format!("{name} (oracle node {}, explicit={explicit})", row["node"]);
            if expected.is_null() {
                assert!(got.is_none(), "{info}: unexpected result");
                continue;
            }
            let got = got.unwrap_or_else(|| panic!("{info}: missing result"));
            assert_eq!(json!(got.from), expected["from"], "{info}");
            assert_eq!(got.to, None, "{info}");
            assert_eq!(got.ready(pos).range, got.from..pos, "{info}");
            assert!(got.filter, "{info}");
            let again = source(&state, pos, explicit).unwrap().unwrap();
            let shared = expected["shared"].as_bool().unwrap();
            assert_eq!(Arc::ptr_eq(&got.options, &again.options), shared, "{info}");
            for (a, b) in got.options.iter().zip(again.options.iter()) {
                assert_eq!(Arc::ptr_eq(a, b), shared, "{info}");
            }
            let option_data = if let Some(key) = expected["fixed"].as_str() {
                if shared {
                    let first = shared_options
                        .entry(key.to_owned())
                        .or_insert_with(|| got.options.clone());
                    assert!(Arc::ptr_eq(first, &got.options), "{info}");
                }
                &fixed[key]
            } else {
                &expected["options"]
            };
            assert_eq!(&options(&got), option_data, "{info}");
            let valid = got.valid_for.unwrap();
            let matches = samples
                .iter()
                .map(|s| valid(s, 0..s.len(), &state))
                .collect::<Vec<_>>();
            assert_eq!(json!(matches), expected["validity"], "{info}");
        }
    }
}
