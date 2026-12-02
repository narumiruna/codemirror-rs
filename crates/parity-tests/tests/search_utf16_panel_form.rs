use codemirror_rs::{
    Transaction as ByteTransaction,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionPlan, TransactionSpec,
        search::{
            QueryCommandResult, SearchConfig, SearchOptions, SearchPanelField, SearchPanelForm,
            SearchPanelInput, SearchQuery, close_search_panel, extension, get_search_query,
            open_search_panel, search_panel_open, set_search_query,
        },
    },
};
use serde_json::{Value, json};

fn query(input: &Value) -> SearchQuery {
    let search: Vec<u16> = serde_json::from_value(input["search"].clone()).unwrap();
    let replace = input.get("replace").map_or_else(Vec::<u16>::new, |units| {
        serde_json::from_value(units.clone()).unwrap()
    });
    let query = SearchQuery::from_input(
        &search,
        SearchOptions {
            case_sensitive: input["caseSensitive"] == true,
            regexp: input["regexp"] == true,
            whole_word: input["wholeWord"] == true,
            literal: input["literal"] == true,
        },
    )
    .with_replacement(&replace);
    if input["test"] == true {
        query.with_test(|_, state, range| state.text().line_at(range.start).unwrap().number >= 2)
    } else {
        query
    }
}

fn describe_query(query: &SearchQuery) -> Value {
    let options = query.options();
    json!({"search": query.search(), "replace": query.replacement_text(),
        "caseSensitive": options.case_sensitive, "regexp": options.regexp, "wholeWord": options.whole_word,
        "literal": options.literal, "test": query.test().is_some(), "valid": query.is_valid()})
}

fn describe_form(form: &SearchPanelForm) -> Value {
    let fields = form.fields();
    json!({"search": fields.search, "replace": form.shows_replacement().then_some(&fields.replacement),
        "caseSensitive": fields.case_sensitive, "regexp": fields.regexp, "wholeWord": fields.whole_word})
}

#[test]
fn stock_form_commits_syncs_and_routes_enter_like_pinned_search() {
    let mut rows = include_str!("fixtures/search_utf16_panel_form.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let input = rows.next().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(input["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let [anchor, head] = serde_json::from_value(input["selection"].clone()).unwrap();
    let read_only = Compartment::new();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(anchor, head),
        Extension::group([
            extension(SearchConfig {
                case_sensitive: input["config"]["caseSensitive"].as_bool(),
                literal: input["config"]["literal"].as_bool(),
                ..SearchConfig::default()
            }),
            read_only.of(StateConfig::default().with_read_only(false)),
        ]),
    )
    .unwrap();
    let mut form = SearchPanelForm::mount(&state);
    assert!(form.is_none());

    for (step, row) in rows.enumerate() {
        let action = &row["action"];
        let mut event = None;
        let mut prevented = None;
        let plan: Option<TransactionPlan> = match action["op"].as_str().unwrap() {
            "open" => open_search_panel(&state, SearchPanelInput::Missing).unwrap(),
            "close" => close_search_panel(&state).unwrap(),
            "readonly" => Some(
                state
                    .resolve_transaction(&[TransactionSpec {
                        effects: &[read_only.reconfigure(
                            StateConfig::default().with_read_only(action["value"] == true),
                        )],
                        ..TransactionSpec::default()
                    }])
                    .unwrap(),
            ),
            "set" => {
                let effects = action["queries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(query)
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
            "field" => {
                let form = form.as_mut().unwrap();
                if let Some(value) = action.get("value") {
                    let fields = form.fields_mut();
                    match action["field"].as_str().unwrap() {
                        "search" => fields.search = serde_json::from_value(value.clone()).unwrap(),
                        "replace" => {
                            fields.replacement = serde_json::from_value(value.clone()).unwrap();
                        }
                        "case" => fields.case_sensitive = value.as_bool().unwrap(),
                        "re" => fields.regexp = value.as_bool().unwrap(),
                        "word" => fields.whole_word = value.as_bool().unwrap(),
                        _ => unreachable!(),
                    }
                }
                match action["event"].as_str().unwrap() {
                    "input" => None,
                    "change" | "keyup" => form.commit(&state).unwrap(),
                    _ => unreachable!(),
                }
            }
            "enter" => {
                let field = match action["field"].as_str().unwrap() {
                    "search" => SearchPanelField::Search,
                    "replace" => SearchPanelField::Replacement,
                    _ => unreachable!(),
                };
                let result = form
                    .as_ref()
                    .unwrap()
                    .enter(&state, field, action["shift"] == true)
                    .unwrap();
                prevented = Some(result.is_some());
                match result {
                    Some(QueryCommandResult::Update(plan)) => {
                        event = Some(plan.user_event);
                        Some(plan.transaction)
                    }
                    Some(QueryCommandResult::OpenPanel(plan)) => plan,
                    Some(QueryCommandResult::Unhandled) | None => None,
                }
            }
            _ => unreachable!(),
        };
        let mut transactions = Vec::new();
        if let Some(plan) = plan {
            let tx = state
                .resolve_transaction(&[TransactionSpec {
                    user_event: event,
                    ..plan.as_spec()
                }])
                .unwrap()
                .apply(&state)
                .unwrap();
            transactions.push(
                json!({"event": tx.annotation(ByteTransaction::user_event_annotation()),
                "effects": tx.effects.len() + usize::from(tx.scroll_into_view)}),
            );
            if !search_panel_open(&tx.state) {
                form = None;
            } else if let Some(form) = &mut form {
                let previous_fields = form.fields().clone();
                if !form.update(&tx) {
                    assert_eq!(form.fields(), &previous_fields);
                }
            } else {
                form = SearchPanelForm::mount(&tx.state);
            }
            state = tx.state;
        }
        let main = state.selection().main();
        assert_eq!(
            json!({"action": action, "prevented": prevented, "form": form.as_ref().map(describe_form),
                "query": describe_query(&get_search_query(&state)), "doc": state.text().to_lines(),
                "selection": [main.anchor(), main.head()], "transactions": transactions}),
            row,
            "step {}: {action}",
            step + 1
        );
    }
}
