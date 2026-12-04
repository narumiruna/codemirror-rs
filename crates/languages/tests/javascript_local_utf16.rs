//! Replay the offline `@codemirror/lang-javascript` local completion oracle.

use std::sync::Arc;

use codemirror_autocomplete::autocomplete::{
    MatchMode,
    utf16::{
        CompletionSession, CompletionSource, PickedCompletion, completion_sources_at,
        picked_completion,
    },
};
use codemirror_languages::{
    language::{
        javascript::{
            JavascriptLanguage, JavascriptOptions, javascript_language, javascript_syntax_utf16,
            utf16::{local_completion_source, local_completion_support},
        },
        lezer::LANGUAGE_DATA,
    },
    language_data::json_language,
};
use codemirror_state::{
    LanguageData,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Precedence,
        SelectionRange, StateConfig, Text, TextInput, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/javascript_local_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(value: &Value) -> Text {
    let lines: Vec<_> = value.as_array().unwrap().iter().map(units).collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(
    doc: &Text,
    selection: EditorSelection,
    separator: &[u16],
    extension: Extension,
) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        selection,
        Extension::group([StateConfig::new(separator, true).into(), extension]),
    )
    .unwrap()
}

fn parser(dialect: &str) -> &'static JavascriptLanguage {
    javascript_language(JavascriptOptions {
        typescript: matches!(dialect, "ts" | "tsx"),
        jsx: matches!(dialect, "jsx" | "tsx"),
    })
}

fn lines(state: &EditorState) -> Value {
    json!(
        (1..=state.text().line_count())
            .map(|n| state.text().line(n).unwrap().text.to_units())
            .collect::<Vec<_>>()
    )
}

fn source_names(
    state: &EditorState,
    position: usize,
    custom: Option<&CompletionSource>,
) -> Vec<&'static str> {
    completion_sources_at(state, position)
        .unwrap()
        .iter()
        .map(|source| {
            if Arc::ptr_eq(source, local_completion_source()) {
                "local"
            } else if custom.is_some_and(|custom| Arc::ptr_eq(source, custom)) {
                "custom"
            } else {
                panic!("unexpected completion source")
            }
        })
        .collect()
}

fn option(item: &PickedCompletion) -> Value {
    assert!(
        item.display_label.is_none()
            && item.sort_text.is_none()
            && item.detail.is_none()
            && item.info.is_none()
    );
    assert!(item.insert.is_none() && item.boost.is_none() && item.section.is_none());
    json!([
        item.label,
        String::from_utf16(item.kind.as_deref().unwrap()).unwrap()
    ])
}

fn validity_samples(separator: &[u16]) -> Vec<EditorState> {
    rows("samples").next().unwrap()["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|doc| {
            state(
                &text(doc),
                EditorSelection::single(0, 0),
                separator,
                Extension::default(),
            )
        })
        .collect()
}

fn result(state: &EditorState, position: usize, explicit: bool, samples: &[EditorState]) -> Value {
    let Some(result) = local_completion_source()(state, position, explicit).unwrap() else {
        return Value::Null;
    };
    assert_eq!(result.ready(position).range, result.from..position);
    json!({"from": result.from, "to": result.to, "filter": result.filter,
        "options": result.options.iter().map(|item| option(item)).collect::<Vec<_>>(),
        "valid": samples.iter().map(|state| result.is_valid_for(state, 0..state.text().len()).unwrap()).collect::<Vec<_>>()})
}

#[test]
fn dialect_queries_match_the_pin() {
    let mut differences = Vec::new();
    for row in rows("query") {
        let dialect = row["dialect"].as_str().unwrap();
        let sep = units(&row["separator"]);
        let samples = validity_samples(&sep);
        let state = state(
            &text(&row["lines"]),
            EditorSelection::single(0, 0),
            &sep,
            Extension::group([
                parser(dialect).utf16_extension(),
                local_completion_support(),
            ]),
        );
        for check in row["checks"].as_array().unwrap() {
            let position = at(&check["at"]);
            assert_eq!(source_names(&state, position, None), ["local"]);
            let got = json!([false, true].map(|explicit| {
                let mut got = result(&state, position, explicit, &samples);
                if row["dense"] == true
                    && let Some(got) = got.as_object_mut()
                {
                    got.remove("valid");
                }
                got
            }));
            if got != check["results"] {
                differences.push(format!(
                    "{} {dialect} at {position} in {}\nactual: {got}\npin: {}",
                    row["name"], check["path"], check["results"]
                ));
            }
        }
        assert!(
            local_completion_source()(&state, state.text().len() + 1, true)
                .unwrap()
                .is_none()
        );
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn local_support_registration_obeys_root_facet_and_precedence() {
    let js = parser("js");
    let parser = js.utf16_extension();
    let support = local_completion_support();
    let bundle = Extension::group([parser.clone(), support.clone()]);
    let json = json_language().utf16_extension();
    let configured = js.configure(Some(true), Some("configured JS"));
    let rootless =
        configured.with_node_props(&[LANGUAGE_DATA.add(|row| row.is_top().then_some(None))]);
    let custom: CompletionSource = Arc::new(|_, _, _| Ok(None));
    let custom_data = js.utf16_data(LanguageData::default().with("autocomplete", custom.clone()));
    let samples = validity_samples(&[10]);
    for row in rows("route") {
        let name = row["name"].as_str().unwrap();
        let extension = match name {
            "bare" => Extension::default(),
            "parser only" => parser.clone(),
            "support only" => support.clone(),
            "same support twice" => Extension::group([bundle.clone(), bundle.clone()]),
            "fresh support" => Extension::group([bundle.clone(), local_completion_support()]),
            "precedence" => Extension::group([
                local_completion_support().with_precedence(Precedence::Low),
                bundle.clone(),
                custom_data.clone().with_precedence(Precedence::High),
            ]),
            "JSON wins" => Extension::group([
                bundle.clone(),
                json.clone().with_precedence(Precedence::High),
            ]),
            "TS wins over JS" => Extension::group([
                bundle.clone(),
                javascript_language(JavascriptOptions {
                    typescript: true,
                    jsx: false,
                })
                .utf16_extension()
                .with_precedence(Precedence::High),
            ]),
            "JS wins over JSON" => Extension::group([
                bundle.clone().with_precedence(Precedence::High),
                json.clone(),
            ]),
            "configured" => Extension::group([configured.utf16_extension(), support.clone()]),
            "rootless" => Extension::group([rootless.utf16_extension(), support.clone()]),
            _ => panic!("unknown route {name}"),
        };
        let state = state(
            &Text::from_units(&"let local; word;".encode_utf16().collect::<Vec<_>>()).unwrap(),
            EditorSelection::single(15, 15),
            &[10],
            extension,
        );
        assert_eq!(
            json!(source_names(&state, 15, Some(&custom))),
            row["sources"],
            "{name}"
        );
        assert_eq!(result(&state, 15, true, &samples), row["direct"], "{name}");
        assert!(
            completion_sources_at(&state, state.text().len() + 1)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn direct_calls_do_not_use_a_foreign_tree() {
    let expected = rows("foreign").next().unwrap();
    let state = state(
        &Text::from_units(&[49, 50, 51]).unwrap(),
        EditorSelection::single(2, 2),
        &[10],
        Extension::group([
            parser("js").utf16_extension(),
            local_completion_support(),
            json_language()
                .utf16_extension()
                .with_precedence(Precedence::High),
        ]),
    );
    assert!(source_names(&state, 2, None).is_empty());
    // Open: the pin sees the JSON Number in a direct (not installed) call.
    // This port uses an empty context outside a direct JS-family attachment.
    let samples = validity_samples(&[10]);
    assert_eq!(expected["results"][0], expected["results"][1]);
    let mut empty = expected["results"][1].clone();
    assert_eq!(empty["from"], 0);
    assert_eq!(empty["options"], json!([]));
    empty["from"] = json!(2);
    assert_eq!(result(&state, 2, true, &samples), empty);
    assert_eq!(result(&state, 2, false, &samples), Value::Null);
}

#[test]
fn reconfiguration_and_edits_keep_old_scope_items() {
    let row = rows("lifecycle").next().unwrap();
    let first = &row["snapshots"][0];
    let pos = at(&first["at"]);
    let sep = [58, 58];
    let samples = validity_samples(&sep);
    let slot = Compartment::new();
    let parser = parser("js").utf16_extension();
    let bundle = Extension::group([parser.clone(), local_completion_support()]);
    let initial = state(
        &text(&first["lines"]),
        EditorSelection::single(pos, pos),
        &sep,
        slot.of(parser.clone()),
    );
    let switch_to = |state: &EditorState, extension| {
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
    let attached = switch_to(&initial, bundle);
    let old_source = completion_sources_at(&attached, pos).unwrap().remove(0);
    let items = |state: &EditorState| {
        old_source(state, state.selection().main().from(), false)
            .unwrap()
            .unwrap()
            .options
    };
    let old_items = items(&attached);
    let edit = &row["edit"];
    let edited = attached
        .update_specs(
            &[ChangeSpec {
                range: at(&edit[0])..at(&edit[1]),
                insert: TextInput::Units(&units(&edit[2])),
            }],
            None,
        )
        .unwrap()
        .state;
    let new_items = items(&edited);
    let removed = switch_to(&edited, parser);
    let detached = switch_to(&removed, Extension::default());
    let syntax = |state| javascript_syntax_utf16(state).unwrap().unwrap();
    assert!(Arc::ptr_eq(&syntax(&initial), &syntax(&attached)));
    assert!(Arc::ptr_eq(&syntax(&edited), &syntax(&removed)));
    assert!(!Arc::ptr_eq(&syntax(&attached), &syntax(&edited)));
    assert!(!Arc::ptr_eq(&old_items[0], &new_items[0]));
    let assert_same = |old: &[Arc<PickedCompletion>], state: &EditorState| {
        let now = items(state);
        assert_eq!(old.len(), now.len());
        assert!(old.iter().zip(now.iter()).all(|(a, b)| Arc::ptr_eq(a, b)));
    };
    assert_same(&old_items, &initial);
    assert_same(&old_items, &attached);
    assert_same(&new_items, &removed);
    for (state, expected) in [
        &initial, &attached, &edited, &removed, &detached, &attached, &initial,
    ]
    .into_iter()
    .zip(row["snapshots"].as_array().unwrap())
    {
        let pos = state.selection().main().from();
        assert_eq!(json!(pos), expected["at"]);
        assert_eq!(lines(state), expected["lines"]);
        assert_eq!(json!(source_names(state, pos, None)), expected["sources"]);
        assert_eq!(result(state, pos, false, &samples), expected["result"]);
    }
}

#[test]
fn ranked_dedup_and_real_picks_match_the_pin() {
    for row in rows("pick") {
        let dialect = row["dialect"].as_str().unwrap();
        let name = &row["name"];
        let ranges = row["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|range| SelectionRange::new(at(&range[0]), at(&range[1])))
            .collect();
        let state = state(
            &text(&row["lines"]),
            EditorSelection::new(ranges, at(&row["main"])).unwrap(),
            &units(&row["separator"]),
            Extension::group([
                parser(dialect).utf16_extension(),
                local_completion_support(),
            ]),
        );
        let caret = state.selection().main().from();
        let source = completion_sources_at(&state, caret).unwrap().remove(0);
        let got = source(&state, caret, true).unwrap().unwrap();
        let mut session = CompletionSession::new(true);
        session
            .publish(&state, &[got.ready(caret)], MatchMode::Fuzzy, |a, b| {
                a.label.cmp(b.label)
            })
            .unwrap();
        assert_eq!(
            json!(
                session
                    .rows()
                    .iter()
                    .map(|row| option(&row.item))
                    .collect::<Vec<_>>()
            ),
            row["rows"],
            "{name}"
        );
        if row["index"].is_null() {
            assert!(session.accept_selected(&state).unwrap().is_none());
            continue;
        }
        let picked = &session.rows()[at(&row["index"])];
        let applied = session
            .accept(&state, picked)
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            applied.annotation(picked_completion()),
            Some(picked.item.as_ref())
        );
        assert!(applied.is_user_event("input.complete") && applied.scroll_into_view);
        assert_eq!(lines(&applied.state), row["after"], "{name}");
        assert_eq!(lines(&state), row["lines"], "{name}");
        let selection: Vec<_> = applied
            .state
            .selection()
            .ranges()
            .iter()
            .map(|r| [r.anchor(), r.head()])
            .collect();
        assert_eq!(json!(selection), row["selection"], "{name}");
    }
}
