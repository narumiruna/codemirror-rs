use std::{collections::HashMap, sync::Arc};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    language::{
        go::go_syntax_utf16,
        json::{JsonUnitViewport, json_syntax_utf16},
        lezer::{LANGUAGE_DATA, LanguageFacet, SyntaxTree},
    },
    language_data::{go_language, json_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence, Text,
        TextInput, TransactionPlan, close_brackets::CloseBracketData, commands::CommentTokens,
    },
};
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Value {
    let mut output = Vec::new();
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        let range = node.range();
        output.push(json!([node.name(), range.start, range.end]));
        pending.extend(node.children().rev());
    }
    json!(output)
}

fn data(state: &EditorState, at: usize, side: Assoc) -> Value {
    let probe = state.language_data_at::<&str>("probe", at, side).unwrap();
    let brackets = state
        .language_data_at::<CloseBracketData>("closeBrackets", at, side)
        .unwrap()
        .into_iter()
        .map(|value| {
            value
                .brackets
                .unwrap()
                .iter()
                .map(|token| String::from_utf16(token).unwrap())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let comments = state
        .language_data_at::<CommentTokens>("commentTokens", at, side)
        .unwrap()
        .into_iter()
        .map(|value| String::from_utf16(&value.line.unwrap()).unwrap())
        .collect::<Vec<_>>();
    json!({"probe":probe, "brackets":brackets, "comments":comments})
}

fn assert_snapshot(state: &EditorState, row: &Value) {
    let step = row["step"].as_str().unwrap();
    let go = go_syntax_utf16(state).unwrap();
    let json = json_syntax_utf16(state).unwrap();
    assert!(go.is_none() || json.is_none(), "two parsers at {step}");
    let syntax = go
        .as_ref()
        .map(|syntax| (syntax.language().name(), syntax.tree(), syntax.text()))
        .or_else(|| {
            json.as_ref()
                .map(|syntax| (syntax.language().name(), syntax.tree(), syntax.text()))
        });
    assert_eq!(
        json!(syntax.map(|(name, _, _)| name)),
        row["active"],
        "{step}"
    );
    assert_eq!(json!(state.text().to_units()), row["units"], "{step}");
    assert_eq!(
        syntax.map_or(json!([]), |(_, tree, text)| {
            assert_eq!(text, state.text(), "{step}");
            rows(tree)
        }),
        row["rows"],
        "{step}"
    );
    let positions = [0, state.text().len() / 2, state.text().len()];
    let sides = [Assoc::Before, Assoc::After];
    assert_eq!(
        json!(positions.map(|at| sides.map(|side| data(state, at, side)))),
        row["data"],
        "{step}"
    );
    let go = go_language();
    assert_eq!(
        json!(
            positions.map(|at| sides.map(|side| go.is_active_at_utf16(state, at, side).unwrap()))
        ),
        row["goPresence"],
        "{step}"
    );
    assert_eq!(
        json!(
            go.find_regions_utf16(state)
                .unwrap()
                .into_iter()
                .map(|r| [r.start, r.end])
                .collect::<Vec<_>>()
        ),
        row["goRegions"],
        "{step}"
    );
}

fn new_state(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

fn replay(viewport: bool) {
    let root = LanguageFacet::new(Some(probe("root default")));
    let root_props = |data: Option<LanguageFacet>| {
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| data.clone()))
    };
    let go = go_language();
    let json = json_language();
    let attach_json = |language: &codemirror_rs::language_data::JsonLanguage| {
        if viewport {
            language.viewport_extension_utf16()
        } else {
            language.utf16_extension()
        }
    };
    let handles = HashMap::from([
        ("go", go.utf16_extension()),
        ("json", attach_json(json)),
        (
            "go another",
            go.configure(None, Some("go another")).utf16_extension(),
        ),
        (
            "go strict",
            go.configure(Some(true), Some("go strict"))
                .utf16_extension(),
        ),
        (
            "json strict",
            json.configure(Some(true), Some("json strict"))
                .utf16_extension(),
        ),
        (
            "go root",
            go.configure(None, Some("go root"))
                .with_node_props(&[root_props(Some(root.clone()))])
                .utf16_extension(),
        ),
        (
            "json root",
            attach_json(
                &json
                    .configure(None, Some("json root"))
                    .with_node_props(&[root_props(Some(root.clone()))]),
            ),
        ),
        (
            "json go root",
            attach_json(
                &json
                    .configure(None, Some("json go root"))
                    .with_node_props(&[root_props(Some(go.data_facet().clone()))]),
            ),
        ),
        (
            "json no root",
            attach_json(
                &json
                    .configure(None, Some("json no root"))
                    .with_node_props(&[root_props(None)]),
            ),
        ),
    ]);
    let slot = Compartment::new();
    let mut state = new_state(
        &Text::default(),
        Extension::group([
            slot.of(Extension::default()),
            go.utf16_data(probe("go entry")),
            json.utf16_data(probe("json entry")),
            root.of_utf16(probe("root entry")),
            json.utf16_data(probe("json first"))
                .with_precedence(Precedence::High),
        ]),
    );
    let mut worker = JsonUnitViewport::default();
    let mut retained = HashMap::new();
    for line in include_str!("fixtures/unit_language_arbitration.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(read) = row["read"].as_str() {
            assert_snapshot(&retained[read], &row);
            continue;
        }
        let change = row["edit"].as_array().map(|edit| {
            let at = |index: usize| edit[index].as_u64().unwrap() as usize;
            let units: Vec<u16> = serde_json::from_value(edit[2].clone()).unwrap();
            let lines: Vec<_> = units.split(|&unit| unit == 10).collect();
            Change::new(at(0)..at(1), Text::from_lines(&lines).unwrap())
        });
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), change).unwrap());
        if let Some(install) = row["install"].as_array() {
            let extension = Extension::group(install.iter().map(|item| {
                if let Some(name) = item.as_str() {
                    handles[name].clone()
                } else {
                    handles[item[0].as_str().unwrap()].clone().with_precedence(
                        match item[1].as_str().unwrap() {
                            "high" => Precedence::High,
                            "low" => Precedence::Low,
                            value => panic!("unknown precedence: {value}"),
                        },
                    )
                }
            }));
            plan.effects.push(slot.reconfigure(extension));
        }
        let result = plan.apply(&state);
        let step = row["step"].as_str().unwrap();
        if row["reject"] == true {
            assert!(
                matches!(
                    result,
                    Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                        _
                    )))
                ),
                "{step}: {result:?}"
            );
        } else {
            state = result.unwrap_or_else(|err| panic!("{step}: {err:?}")).state;
            if viewport {
                let before = if !json.find_regions_utf16(&state).unwrap().is_empty()
                    && json_syntax_utf16(&state).unwrap().is_none()
                {
                    json!({"probe": [], "brackets": [], "comments": []})
                } else {
                    row["data"][0][1].clone()
                };
                assert_eq!(
                    data(&state, 0, Assoc::After),
                    before,
                    "before publication at {step}"
                );
                if let Some(tr) = worker.force(&state, state.text().len(), 200).unwrap() {
                    state = tr.state;
                }
            }
        }
        if let Some(keep) = row["keep"].as_str() {
            retained.insert(keep.to_owned(), state.clone());
        }
        assert_snapshot(&state, &row);
    }
}

#[test]
fn pinned_synchronous_arbitration() {
    replay(false);
}

#[test]
fn pinned_arbitration_with_json_viewport() {
    replay(true);
}

#[test]
fn json_viewport_tickets_do_not_cross_go_activation() {
    let slot = Compartment::new();
    let json = json_language();
    let go = go_language();
    let viewport = json.viewport_extension_utf16();
    let go = go.utf16_extension();
    let json_first = Extension::group([viewport.clone(), go.clone()]);
    let go_first = Extension::group([viewport.with_precedence(Precedence::Low), go.clone()]);
    let text = Text::from_lines(&[&"[1,2,3]".encode_utf16().collect::<Vec<_>>()]).unwrap();
    let start = new_state(&text, slot.of(json_first.clone()));
    let mut worker = JsonUnitViewport::default();
    let published = worker.force(&start, 2, 50).unwrap().unwrap().state;
    let prefix = json_syntax_utf16(&published).unwrap().unwrap();
    assert!(
        worker
            .ensure(&published, text.len(), 50)
            .unwrap()
            .1
            .unwrap()
            .complete()
    );
    let ticket = worker.publication_plan(&published).unwrap().unwrap();
    let switch = |state: &EditorState, extension| {
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(state).unwrap().state
    };
    // Changing only the inactive extension preserves the active revision and ticket.
    let same = switch(&published, json.viewport_extension_utf16());
    assert!(worker.publication_plan(&same).unwrap().is_some());
    let mut switch_with_ticket = ticket.clone();
    switch_with_ticket.effects.push(slot.reconfigure(go_first));
    let inactive = switch_with_ticket.apply(&same).unwrap().state;
    assert!(go_syntax_utf16(&inactive).unwrap().is_some());
    let active_again = switch(&inactive, json_first);
    let detached = switch(&active_again, Extension::default());
    for state in [&inactive, &active_again, &detached] {
        assert!(json_syntax_utf16(state).unwrap().is_none());
        assert!(!worker.available(state, 2).unwrap());
        assert!(worker.publication_plan(state).unwrap().is_none());
        assert!(
            json_syntax_utf16(&ticket.clone().apply(state).unwrap().state)
                .unwrap()
                .is_none()
        );
    }
    assert!(worker.available(&published, text.len()).unwrap());
    assert!(Arc::ptr_eq(
        &json_syntax_utf16(&published).unwrap().unwrap(),
        &prefix
    ));
    for state in [&inactive, &detached] {
        assert!(matches!(worker.ensure(state, 0, 50).unwrap(), (0, None)));
        assert!(worker.force(state, 0, 50).unwrap().is_none());
    }
    let repaired = worker
        .force(&active_again, text.len(), 50)
        .unwrap()
        .unwrap()
        .state;
    assert!(json_syntax_utf16(&repaired).unwrap().unwrap().complete());
    assert_eq!(repaired.text(), &text);
}
