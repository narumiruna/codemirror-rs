//! Replay the offline `@codemirror/lang-python` 6.2.1 completion oracle.

use std::sync::Arc;

use codemirror_autocomplete::autocomplete::{
    snippet::utf16::{active_snippet, next_snippet_field},
    utf16::{
        CompletionSource, CompletionSourceResult, PickedCompletion, completion_sources_at,
        picked_completion,
    },
};
use codemirror_languages::{
    language::{
        IndentStyle,
        json::json_syntax_utf16,
        lezer::LANGUAGE_DATA,
        python::{
            python_language, python_syntax_utf16,
            utf16::{
                apply_python_completion, global_completion_source, local_completion_source,
                python_completion_snippet, python_completion_support, python_extension,
            },
        },
        utf16::INDENT_UNIT,
    },
    language_data::json_language,
};
use codemirror_state::{
    LanguageData,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Precedence, StateConfig,
        Text, TextInput, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/python_completion_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(
    lines: &Value,
    at: usize,
    end: usize,
    separator: &[u16],
    extension: Extension,
) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(&text(lines)),
        EditorSelection::single(at, end),
        Extension::group([
            StateConfig::default().with_line_separator(separator).into(),
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
            extension,
        ]),
    )
    .unwrap()
}

fn lines(state: &EditorState) -> Value {
    json!(
        (1..=state.text().line_count())
            .map(|n| state.text().line(n).unwrap().text.to_units())
            .collect::<Vec<_>>()
    )
}

fn option(item: &PickedCompletion) -> Value {
    assert!(item.display_label.is_none() && item.sort_text.is_none() && item.info.is_none());
    assert!(item.insert.is_none() && item.boost.is_none() && item.section.is_none());
    json!([
        item.label,
        item.kind,
        item.detail,
        python_completion_snippet(item).is_some()
    ])
}

fn direct() -> [&'static CompletionSource; 2] {
    [local_completion_source(), global_completion_source()]
}

fn source_names(
    state: &EditorState,
    at: usize,
    custom: Option<&CompletionSource>,
) -> Vec<&'static str> {
    completion_sources_at(state, at)
        .unwrap()
        .iter()
        .map(|source| {
            if Arc::ptr_eq(source, local_completion_source()) {
                "local"
            } else if Arc::ptr_eq(source, global_completion_source()) {
                "global"
            } else if custom.is_some_and(|custom| Arc::ptr_eq(source, custom)) {
                "custom"
            } else {
                panic!("unexpected completion source")
            }
        })
        .collect()
}

struct Replay {
    catalog: Arc<[Arc<PickedCompletion>]>,
    sample_docs: Vec<Text>,
}

impl Replay {
    fn new() -> Self {
        let empty = state(&json!([[]]), 0, 0, &[10], python_extension());
        let global = global_completion_source()(&empty, 0, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            json!(
                global
                    .options
                    .iter()
                    .map(|item| option(item))
                    .collect::<Vec<_>>()
            ),
            rows("catalog").next().unwrap()["options"]
        );
        Self {
            catalog: global.options,
            sample_docs: rows("samples").next().unwrap()["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect(),
        }
    }

    fn samples(&self, separator: &[u16]) -> Vec<EditorState> {
        self.sample_docs
            .iter()
            .map(|doc| {
                EditorState::new_with_extensions(
                    TextInput::Text(doc),
                    EditorSelection::single(0, 0),
                    StateConfig::default().with_line_separator(separator).into(),
                )
                .unwrap()
            })
            .collect()
    }

    fn result(
        &self,
        source: &CompletionSource,
        state: &EditorState,
        at: usize,
        explicit: bool,
        samples: &[EditorState],
    ) -> Value {
        let Some(result) = source(state, at, explicit).unwrap() else {
            return Value::Null;
        };
        let options = if Arc::ptr_eq(source, global_completion_source()) {
            assert!(Arc::ptr_eq(&self.catalog, &result.options));
            json!("catalog")
        } else {
            json!(
                result
                    .options
                    .iter()
                    .map(|item| option(item))
                    .collect::<Vec<_>>()
            )
        };
        assert_eq!(result.ready(at).range, result.from..at);
        json!({"from": result.from, "to": result.to, "filter": result.filter, "options": options,
            "valid": samples.iter().map(|sample| result.is_valid_for(sample, 0..sample.text().len()).unwrap()).collect::<Vec<_>>()})
    }
}

#[test]
fn queries_match_the_pin_in_source_order() {
    let replay = Replay::new();
    let full = python_extension();
    for row in rows("query") {
        let at = offset(&row["at"]);
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let state = state(&row["lines"], at, at, &separator, full.clone());
        let samples = replay.samples(&separator);
        assert_eq!(source_names(&state, at, None), ["local", "global"]);
        for source in direct() {
            assert!(source(&state, usize::MAX, true).unwrap().is_none());
        }
        let got = [false, true].map(|explicit| {
            direct().map(|source| replay.result(source, &state, at, explicit, &samples))
        });
        assert_eq!(
            json!(got),
            row["results"],
            "{} at {at} in {}",
            row["name"],
            row["path"]
        );
    }
}

#[test]
fn parser_and_support_are_independent_and_obey_precedence() {
    let replay = Replay::new();
    let samples = replay.samples(&[10]);
    let python = python_language();
    let json = json_language().utf16_extension();
    let full = python_extension();
    let support = python_completion_support();
    let configured = python.configure(Some(true), Some("configured Python"));
    let without_data =
        configured.with_node_props(&[LANGUAGE_DATA.add(|row| row.is_top().then_some(None))]);
    let custom: CompletionSource = Arc::new(|_, _, _| Ok(None));
    let custom_data =
        python.utf16_data(LanguageData::default().with("autocomplete", custom.clone()));
    for row in rows("route") {
        let name = row["name"].as_str().unwrap();
        let extension = match name {
            "bare" => Extension::default(),
            "parser only" => python.utf16_extension(),
            "support only" => support.clone(),
            "full" => full.clone(),
            "repeated same bundle" => Extension::group([full.clone(), full.clone()]),
            "fresh bundles" => Extension::group([full.clone(), python_extension()]),
            "precedence" => Extension::group([
                python_completion_support().with_precedence(Precedence::Low),
                full.clone(),
                custom_data.clone().with_precedence(Precedence::High),
            ]),
            "JSON wins" => {
                Extension::group([full.clone(), json.clone().with_precedence(Precedence::High)])
            }
            "Python wins" => {
                Extension::group([full.clone().with_precedence(Precedence::High), json.clone()])
            }
            "configured parser" => {
                Extension::group([configured.utf16_extension(), support.clone()])
            }
            "no Python data facet" => {
                Extension::group([without_data.utf16_extension(), support.clone()])
            }
            _ => panic!("unknown route {name}"),
        };
        let state = state(&json!([[49, 50, 51]]), 3, 3, &[10], extension);
        assert_eq!(
            json!(source_names(&state, 3, Some(&custom))),
            row["sources"],
            "{name}"
        );
        assert!(completion_sources_at(&state, 4).unwrap().is_empty());
        let python = python_syntax_utf16(&state).unwrap();
        let json = json_syntax_utf16(&state).unwrap();
        let tree = python
            .as_ref()
            .map(|s| s.tree())
            .or_else(|| json.as_ref().map(|s| s.tree()));
        assert_eq!(
            json!(tree.map(|tree| tree.root().name())),
            row["root"],
            "{name}"
        );
        assert_eq!(
            json!(direct().map(|source| replay.result(source, &state, 3, true, &samples))),
            row["direct"],
            "{name}"
        );
    }
}

#[test]
fn source_and_scope_identity_stay_with_the_retained_snapshot() {
    let replay = Replay::new();
    let samples = replay.samples(&[10]);
    let row = rows("lifecycle").next().unwrap();
    let first = &row["lifecycle"][0];
    let at = offset(&first["at"]);
    let slot = Compartment::new();
    let parser = python_language().utf16_extension();
    let start = state(&first["lines"], at, at, &[10], slot.of(parser.clone()));
    let reconfigure = |state: &EditorState, extension| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let attach = reconfigure(&start, python_extension());
    let local = completion_sources_at(&attach, at).unwrap().remove(0);
    let old_items = local(&attach, at, false).unwrap().unwrap().options;
    let edit = &row["edit"];
    let insert: Vec<u16> = serde_json::from_value(edit[2].clone()).unwrap();
    let edited = attach
        .update_specs(
            &[ChangeSpec {
                range: offset(&edit[0])..offset(&edit[1]),
                insert: TextInput::Units(&insert),
            }],
            None,
        )
        .unwrap()
        .state;
    let remove = reconfigure(&edited, parser);
    let detach = reconfigure(&remove, Extension::default());
    let syntax = |state| python_syntax_utf16(state).unwrap().unwrap();
    assert!(Arc::ptr_eq(&syntax(&start), &syntax(&attach)));
    assert!(Arc::ptr_eq(&syntax(&edited), &syntax(&remove)));
    assert!(!Arc::ptr_eq(&syntax(&attach), &syntax(&edited)));
    assert!(python_syntax_utf16(&detach).unwrap().is_none());
    let fresh = local(&edited, edited.selection().main().head(), false)
        .unwrap()
        .unwrap();
    assert!(!Arc::ptr_eq(&old_items[0], &fresh.options[0]));
    let verify = |actual: CompletionSourceResult, old: &[Arc<PickedCompletion>]| {
        assert_eq!(actual.options.len(), old.len());
        for (current, previous) in actual.options.iter().zip(old) {
            assert!(Arc::ptr_eq(current, previous));
        }
    };
    verify(local(&start, at, false).unwrap().unwrap(), &old_items);
    verify(local(&attach, at, false).unwrap().unwrap(), &old_items);
    verify(
        local(&remove, remove.selection().main().head(), false)
            .unwrap()
            .unwrap(),
        &fresh.options,
    );
    for (i, state) in [&start, &attach, &edited, &remove, &detach, &attach, &start]
        .into_iter()
        .enumerate()
    {
        let at = state.selection().main().head();
        let expected = &row["lifecycle"][i];
        assert_eq!(json!(source_names(state, at, None)), expected["sources"]);
        assert_eq!(json!(at), expected["at"]);
        assert_eq!(lines(state), expected["lines"]);
        assert_eq!(
            json!(direct().map(|source| replay.result(source, state, at, false, &samples))),
            expected["results"]
        );
    }
}

#[test]
fn stock_string_and_snippet_picks_insert_exact_units() {
    let full = python_extension();
    for row in rows("apply") {
        let name = &row["name"];
        let at = offset(&row["at"]);
        let end = offset(&row["end"]);
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let state = state(&row["lines"], at, end, &separator, full.clone());
        let source = match row["source"].as_str().unwrap() {
            "local" => local_completion_source(),
            "global" => global_completion_source(),
            _ => unreachable!(),
        };
        let result = source(&state, at, false).unwrap().unwrap();
        let item = &result.options[offset(&row["index"])];
        assert_eq!(option(item), row["option"], "{name}");
        let range = result.ready(at).range;
        let candidate = apply_python_completion(&state, range, item)
            .unwrap()
            .unwrap();
        let applied = candidate.apply().unwrap();
        assert_eq!(
            json!([
                applied.annotation(picked_completion()) == Some(item.as_ref()),
                applied.is_user_event("input.complete"),
                applied.scroll_into_view
            ]),
            row["annotations"],
            "{name}"
        );
        let mut after = applied.state;
        assert_eq!(lines(&after), row["after"], "{name}");
        assert_eq!(lines(&state), row["lines"], "{name}");
        let mut selections = Vec::new();
        loop {
            selections.push(
                after
                    .selection()
                    .ranges()
                    .iter()
                    .map(|r| [r.anchor(), r.head()])
                    .collect::<Vec<_>>(),
            );
            let Some(next) = next_snippet_field(&after).unwrap() else {
                break;
            };
            after = next.apply(&after).unwrap().state;
        }
        assert!(active_snippet(&after).unwrap().is_none(), "{name}");
        assert_eq!(json!(selections), row["selections"], "{name}");
    }
}
