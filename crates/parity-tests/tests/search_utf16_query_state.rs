use codemirror_rs::{
    ConfigurationError, EditError, Transaction as ByteTransaction,
    utf16::{
        EditorSelection, EditorState, Extension, SelectionRange, StateConfig, Text, TextInput,
        TransactionPlan, TransactionSpec,
        search::{
            ANNOUNCE, QueryCommand, QueryCommandResult, SearchConfig, SearchOptions,
            SearchPanelInput, SearchQuery, close_search_panel, extension, get_search_query,
            highlight_search_matches, open_search_panel, search_panel_open, set_search_query,
        },
    },
};
use serde_json::{Value, json};

fn options(input: &Value) -> SearchOptions {
    SearchOptions {
        case_sensitive: input["caseSensitive"] == true,
        whole_word: input["wholeWord"] == true,
        regexp: input["regexp"] == true,
        literal: input["literal"] == true,
    }
}

fn config(input: &Value) -> SearchConfig {
    SearchConfig {
        case_sensitive: input["caseSensitive"].as_bool(),
        whole_word: input["wholeWord"].as_bool(),
        regexp: input["regexp"].as_bool(),
        literal: input["literal"].as_bool(),
    }
}

fn spec(input: &Value) -> SearchQuery {
    let search: Vec<u16> = serde_json::from_value(input["search"].clone()).unwrap();
    let replace: Vec<u16> = serde_json::from_value(input["replace"].clone()).unwrap();
    let query = SearchQuery::from_input(&search, options(input)).with_replacement(&replace);
    if let Some(min_line) = input["test"].as_u64() {
        query.with_test(move |_, state, hit| {
            state.text().line_at(hit.start).unwrap().number >= min_line as usize
        })
    } else {
        query
    }
}

fn describe(query: &SearchQuery) -> Value {
    let options = query.options();
    json!({"search": query.search(), "replace": query.replacement_text(), "caseSensitive": options.case_sensitive,
        "wholeWord": options.whole_word, "literal": options.literal, "regexp": options.regexp,
        "valid": query.is_valid(), "test": query.test().is_some()})
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_utf16_query_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn selection(value: &Value) -> EditorSelection {
    let [anchor, head] = serde_json::from_value(value.clone()).unwrap();
    EditorSelection::single(anchor, head)
}

#[test]
fn query_field_panel_commands_and_cursors_match_pinned_search() {
    let doc = Text::from_json(r#"["A\ud800 Cat cat","\tcat \\n"]"#).unwrap();
    let mut state = EditorState::new(doc, EditorSelection::single(1, 2)).unwrap();
    for row in rows().filter(|row| row["kind"] == "step") {
        let action = &row["action"];
        let input = match action["input"].as_str() {
            Some("focused") => SearchPanelInput::Focused,
            Some("unfocused") => SearchPanelInput::Unfocused,
            _ => SearchPanelInput::Missing,
        };
        let mut handled = None;
        let mut hits = None;
        let mut event = None;
        let plan: Option<TransactionPlan> = match action["op"].as_str().unwrap() {
            "select" => Some(
                state
                    .resolve_transaction(&[TransactionSpec {
                        selection: Some(&selection(&action["range"])),
                        ..TransactionSpec::default()
                    }])
                    .unwrap(),
            ),
            "set" => {
                let effects = action["queries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(spec)
                    .map(set_search_query)
                    .collect::<Vec<_>>();
                Some(
                    state
                        .resolve_transaction(&[TransactionSpec {
                            effects: &effects,
                            ..TransactionSpec::default()
                        }])
                        .unwrap(),
                )
            }
            "open" => {
                handled = Some(true);
                open_search_panel(&state, input).unwrap()
            }
            "close" => {
                let plan = close_search_panel(&state).unwrap();
                handled = Some(plan.is_some());
                plan
            }
            "command" => {
                let cmd = match action["cmd"].as_str().unwrap() {
                    "findNext" => QueryCommand::FindNext,
                    "findPrevious" => QueryCommand::FindPrevious,
                    "replaceNext" => QueryCommand::ReplaceNext,
                    "replaceAll" => QueryCommand::ReplaceAll,
                    "selectMatches" => QueryCommand::SelectMatches,
                    _ => unreachable!(),
                };
                let result = cmd.run(&state, input).unwrap();
                handled = Some(!matches!(result, QueryCommandResult::Unhandled));
                match result {
                    QueryCommandResult::OpenPanel(plan) => plan,
                    QueryCommandResult::Unhandled => None,
                    QueryCommandResult::Update(plan) => {
                        event = Some(plan.user_event);
                        Some(plan.transaction)
                    }
                }
            }
            "remove" => Some(
                state
                    .resolve_transaction(&[TransactionSpec {
                        effects: &[Extension::default().reconfigure()],
                        ..TransactionSpec::default()
                    }])
                    .unwrap(),
            ),
            "cursor" => {
                let query = get_search_query(&state);
                hits = Some(query.cursor(&state, 0..state.text().len()).unwrap().map(|hit| {
                    json!({"range": [hit.range.start, hit.range.end], "precise": hit.precise, "captures": hit.captures})
                }).collect::<Vec<_>>());
                None
            }
            "probe" => None,
            _ => unreachable!(),
        };
        let tx = plan.map(|plan| {
            let plan = state.resolve_transaction(&[TransactionSpec {user_event: event, ..plan.as_spec()}]).unwrap();
            let tx = plan.apply(&state).unwrap();
            let announced: Vec<_> = tx.effects.iter().filter_map(|effect| effect.get(&ANNOUNCE)).collect();
            let frame = json!({"event": tx.annotation(ByteTransaction::user_event_annotation()),
                "effects": tx.effects.len() + usize::from(tx.scroll_into_view), "announce": announced});
            state = tx.state;
            frame
        });
        let main = state.selection().main();
        assert_eq!(
            json!({"kind": "step", "action": action, "handled": handled, "hits": hits, "tx": tx,
            "panel": search_panel_open(&state), "query": describe(&get_search_query(&state)), "doc": state.text().to_lines(),
            "selection": [main.anchor(), main.head()]}),
            row
        );
    }
}

#[test]
fn query_derivation_uses_stored_units_and_start_selection() {
    for row in rows().filter(|row| row["kind"] == "derived") {
        let doc: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let text = Text::from_lines(&doc.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let text_config = Extension::from(StateConfig::new(&separator, false));
        let ext = if let Some(inputs) = row["configs"].as_array() {
            Extension::group(
                std::iter::once(text_config).chain(inputs.iter().map(config).map(extension)),
            )
        } else if let Some(input) = row.get("options") {
            Extension::group([text_config, extension(options(input))])
        } else {
            text_config
        };
        let mut state =
            EditorState::new_with_extensions(TextInput::Text(&text), selection(&row["range"]), ext)
                .unwrap();
        if let Some(after) = row.get("selectionAfter") {
            state = state
                .resolve_transaction(&[TransactionSpec {
                    effects: &[extension(SearchOptions::default()).append()],
                    selection: Some(&selection(after)),
                    ..TransactionSpec::default()
                }])
                .unwrap()
                .apply(&state)
                .unwrap()
                .state;
        }
        assert_eq!(
            describe(&get_search_query(&state)),
            row["query"],
            "{}",
            row["name"]
        );
    }
}

#[test]
fn merged_defaults_reject_conflicts_and_keep_existing_query_on_replacement() {
    let row = rows().find(|row| row["kind"] == "config").unwrap();
    let first = extension(config(&row["inputs"][0]));
    let second = extension(config(&row["inputs"][1]));
    let input = TextInput::Units(&[99, 97, 116]);
    let selection = EditorSelection::single(0, 3);
    assert!(matches!(
        EditorState::new_with_extensions(
            input,
            selection.clone(),
            Extension::group([first.clone(), second.clone()])
        ),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    let before = EditorState::new_with_extensions(input, selection, first).unwrap();
    let apply = |effect| {
        before
            .resolve_transaction(&[TransactionSpec {
                effects: &[effect],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(&before)
    };
    assert!(matches!(
        apply(second.clone().append()),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    assert_eq!(describe(&get_search_query(&before)), row["before"]);
    assert_eq!(
        describe(&get_search_query(
            &apply(second.reconfigure()).unwrap().state
        )),
        row["kept"]
    );
}

#[test]
fn viewport_marks_use_query_mode_margins_and_exact_selections() {
    for row in rows().filter(|row| row["kind"] == "marks") {
        let doc: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&doc.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let selected: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let selection = EditorSelection::new(
            selected
                .into_iter()
                .map(|[a, h]| SelectionRange::new(a, h))
                .collect(),
            0,
        )
        .unwrap();
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            selection,
            Extension::group([
                StateConfig::new(&[], true).into(),
                extension(SearchOptions::default()),
            ]),
        )
        .unwrap();
        if row["open"] == true {
            state = open_search_panel(&state, SearchPanelInput::Missing)
                .unwrap()
                .unwrap()
                .apply(&state)
                .unwrap()
                .state;
        }
        state = state
            .resolve_transaction(&[TransactionSpec {
                effects: &[set_search_query(spec(&row["input"]))],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        let visible: Vec<[usize; 2]> = serde_json::from_value(row["visible"].clone()).unwrap();
        let visible: Vec<_> = visible.into_iter().map(|[from, to]| from..to).collect();
        let marks: Vec<_> = highlight_search_matches(&state, &visible).unwrap().into_iter().map(|mark| {
            json!({"range": [mark.range.start, mark.range.end], "selected": mark.selected})
        }).collect();
        assert_eq!(json!(marks), row["marks"], "{}", row["name"]);
    }
}

#[test]
fn query_equality_ignores_literal_and_uses_test_identity() {
    let text: Vec<_> = "\\n".encode_utf16().collect();
    let plain = SearchQuery::from_input(&text, SearchOptions::default());
    let literal = SearchQuery::from_input(
        &text,
        SearchOptions {
            literal: true,
            ..Default::default()
        },
    );
    assert_eq!(plain, literal);
    let checked = plain.with_test(|_, _, _| true);
    assert_eq!(checked, checked.clone());
    assert_ne!(checked, literal.with_test(|_, _, _| true));
}
