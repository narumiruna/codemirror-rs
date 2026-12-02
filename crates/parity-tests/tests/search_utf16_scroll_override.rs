//! Replay headless Search 6.7.3 scroll overrides with exact UTF-16 coordinates.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};

use codemirror_rs::{
    ConfigurationError, EditError, Precedence, Transaction,
    utf16::{
        ChangePermission, Compartment, EditorSelection, EditorState, Extension, SelectionRange,
        StateConfig, StateEffect, StateEffectType, Text, TextInput, TransactionFilterResult,
        TransactionSpec,
        search::{
            ANNOUNCE, MATCH_REVEAL, MatchReveal, QueryCommand, QueryCommandResult, SearchOptions,
            SearchPanelInput, SearchQuery, extension, scroll_to_match, set_search_query,
        },
    },
    view::ScrollStrategy,
};
use serde_json::{Value, json};

static CUSTOM: LazyLock<StateEffectType<&'static str>> = LazyLock::new(StateEffectType::new);

fn range(range: SelectionRange) -> [usize; 2] {
    [range.anchor(), range.head()]
}

fn selection(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection.ranges().iter().copied().map(range).collect();
    json!([selection.main_index(), ranges])
}

fn scroll(target: MatchReveal) -> Value {
    fn strategy(strategy: ScrollStrategy) -> &'static str {
        match strategy {
            ScrollStrategy::Nearest => "nearest",
            ScrollStrategy::Start => "start",
            ScrollStrategy::Center => "center",
            ScrollStrategy::End => "end",
        }
    }
    // The fixture uses integral margins. Match JSON numbers from JS exactly.
    let margin = |value: f64| serde_json::from_str::<Value>(&value.to_string()).unwrap();
    json!([
        "scroll",
        range(target.range),
        strategy(target.x),
        strategy(target.y),
        margin(target.x_margin),
        margin(target.y_margin)
    ])
}

fn overrides(kinds: &[Value], calls: &Arc<Mutex<Vec<Value>>>) -> Vec<Extension> {
    let mut cache = HashMap::<&str, Extension>::new();
    kinds
        .iter()
        .map(|kind| {
            let (kind, high) = match kind.as_str().unwrap() {
                "custom" => ("custom", false),
                "center" => ("center", false),
                "high-center" => ("high-center", true),
                other => panic!("unknown callback {other}"),
            };
            cache
                .entry(kind)
                .or_insert_with(|| {
                    let calls = calls.clone();
                    let ext = scroll_to_match(move |target, start| {
                        calls.lock().unwrap().push(json!({
                            "kind": kind, "target": range(target),
                            "before": range(start.selection().main()), "lines": start.text().to_lines()
                        }));
                        if kind == "custom" {
                            CUSTOM.of(kind)
                        } else {
                            MATCH_REVEAL.of(MatchReveal {
                                range: SelectionRange::new(target.head(), target.anchor()),
                                x: ScrollStrategy::End,
                                y: ScrollStrategy::Center,
                                x_margin: 12.0,
                                y_margin: 24.0,
                            })
                        }
                    });
                    if high {
                        ext.with_precedence(Precedence::High)
                    } else {
                        ext
                    }
                })
                .clone()
        })
        .collect()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn apply_effect(state: &EditorState, effect: StateEffect) -> Result<EditorState, EditError> {
    Ok(state
        .resolve_transaction(&[TransactionSpec {
            effects: &[effect],
            ..TransactionSpec::default()
        }])?
        .apply(state)?
        .state)
}

#[test]
fn unit_scroll_overrides_match_pinned_search() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/search_utf16_scroll_override.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let overrides = overrides(row["callbacks"].as_array().unwrap(), &calls);
        let slot = Compartment::new();
        if !row["conflict"].is_null() {
            let result = if row["conflict"] == "reconfigure" {
                let state = EditorState::new_with_extensions(
                    TextInput::Units(&[]),
                    EditorSelection::single(0, 0),
                    slot.of(overrides[0].clone()),
                )
                .unwrap();
                apply_effect(&state, slot.reconfigure(Extension::group(overrides)))
            } else {
                EditorState::new_with_extensions(
                    TextInput::Units(&[]),
                    EditorSelection::single(0, 0),
                    slot.of(Extension::group(overrides)),
                )
            };
            if !matches!(
                result,
                Err(EditError::Configuration(
                    ConfigurationError::InvalidFieldData
                ))
            ) {
                failures.push(format!("{name}: expected a configuration error"));
            }
            assert!(calls.lock().unwrap().is_empty(), "{name}");
            continue;
        }

        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let [anchor, head] = serde_json::from_value(row["before"].clone()).unwrap();
        let options = SearchOptions {
            regexp: row["regexp"] == true,
            case_sensitive: true,
            literal: true,
            ..SearchOptions::default()
        };
        let mut config = StateConfig::new(&units(&row["separator"]), true)
            .with_read_only(row["readOnly"] == true);
        match row["filter"].as_str() {
            Some("reject") => {
                config = config.with_change_filter(|_, plan| {
                    if plan.changes.is_empty() {
                        ChangePermission::Allow
                    } else {
                        ChangePermission::Reject
                    }
                });
            }
            Some("drop") => {
                config = config.with_transaction_filter(|_, mut plan| {
                    if plan
                        .annotation(Transaction::user_event_annotation())
                        .map(String::as_str)
                        == Some("select.search")
                    {
                        plan.effects
                            .retain(|effect| effect.get(&ANNOUNCE).is_some());
                    }
                    Ok(TransactionFilterResult::Transaction(plan))
                });
            }
            _ => {}
        }
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(anchor, head),
            Extension::group([
                config.into(),
                extension(SearchOptions::default()),
                slot.of(Extension::group(overrides)),
            ]),
        )
        .unwrap();
        let query = SearchQuery::from_input(&units(&row["query"]), options)
            .with_replacement(&units(&row["replacement"]));
        let mut state = apply_effect(&state, set_search_query(query)).unwrap();
        if row["remove"] == true {
            state = apply_effect(&state, slot.reconfigure(Extension::default())).unwrap();
        }

        let cmd = match row["action"].as_str().unwrap() {
            "findNext" => QueryCommand::FindNext,
            "findPrevious" => QueryCommand::FindPrevious,
            "replaceNext" => QueryCommand::ReplaceNext,
            "replaceAll" => QueryCommand::ReplaceAll,
            "selectMatches" => QueryCommand::SelectMatches,
            other => panic!("unknown command {other}"),
        };
        let result = match cmd.run(&state, SearchPanelInput::Missing).unwrap() {
            QueryCommandResult::Update(command) => {
                let plan = state
                    .resolve_transaction(&[TransactionSpec {
                        user_event: Some(command.user_event),
                        ..command.transaction.as_spec()
                    }])
                    .unwrap();
                let selected = plan.selection.as_ref().map(selection);
                let tx = plan.apply(&state).unwrap();
                let mut effects = tx
                    .effects
                    .iter()
                    .map(|effect| {
                        if let Some(value) = effect.get(&ANNOUNCE) {
                            json!(["announce", value])
                        } else if let Some(value) = effect.get(&CUSTOM) {
                            json!(["custom", value])
                        } else {
                            scroll(*effect.get(&MATCH_REVEAL).expect("match reveal effect"))
                        }
                    })
                    .collect::<Vec<_>>();
                if tx.scroll_into_view {
                    // Without an override the native API uses the default selection flag.
                    effects.push(scroll(MatchReveal::new(tx.state.selection().main())));
                }
                json!({
                    "lines": tx.state.text().to_lines(), "selected": selected,
                    "selection": selection(tx.state.selection()),
                    "event": tx.annotation(Transaction::user_event_annotation()), "effects": effects
                })
            }
            QueryCommandResult::Unhandled => Value::Null,
            QueryCommandResult::OpenPanel(_) => panic!("{name}: unexpectedly opened the panel"),
        };
        let actual = json!({"handled": !result.is_null(), "calls": *calls.lock().unwrap(), "result": result});
        if actual != row["expected"] {
            failures.push(format!(
                "{name}: expected {}, got {actual}",
                row["expected"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
