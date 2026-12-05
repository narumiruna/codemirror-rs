use std::{collections::HashMap, sync::Arc};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    language::{
        go::go_syntax_utf16,
        json::json_syntax_utf16,
        lezer::{LanguageFacet, NodeProp, ParseError, SyntaxTree},
        wast::{LANGUAGE_DATA, wast_syntax_utf16},
    },
    language_data::{go_language, json_language, wast_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        StateConfig, Text, TextInput, TransactionPlan, close_brackets::CloseBracketData,
        commands::CommentTokens,
    },
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    let mut output = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        output.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(output)
}

fn metadata(state: &EditorState, at: usize, side: Assoc) -> Value {
    let comments = state
        .language_data_at::<CommentTokens>("commentTokens", at, side)
        .unwrap()
        .into_iter()
        .map(|tokens| {
            let (open, close) = tokens.block.unwrap();
            [tokens.line.unwrap(), open, close]
        })
        .collect::<Vec<_>>();
    let brackets = state
        .language_data_at::<CloseBracketData>("closeBrackets", at, side)
        .unwrap()
        .into_iter()
        .map(|value| {
            assert!(value.before.is_none());
            assert!(value.string_prefixes.is_empty());
            value.brackets.unwrap()
        })
        .collect::<Vec<_>>();
    let probe = state.language_data_at::<&str>("probe", at, side).unwrap();
    json!({"comments": comments, "brackets": brackets, "probe": probe})
}

fn assert_snapshot(state: &EditorState, expected: &Value, marker: &NodeProp<u8>) {
    let step = expected["step"].as_str().unwrap();
    assert_eq!(state.text(), &text(&expected["lines"]), "{step}");
    let units = state.text().to_units();
    assert_eq!(json!(units), expected["units"], "{step}");
    assert_eq!(
        state.selection().main().anchor(),
        number(&expected["anchor"]),
        "{step}"
    );

    let wast = wast_syntax_utf16(state).unwrap();
    let go = go_syntax_utf16(state).unwrap();
    let json = json_syntax_utf16(state).unwrap();
    let active = [
        wast.as_ref()
            .map(|s| (s.language().name(), s.tree(), s.text())),
        go.as_ref()
            .map(|s| (s.language().name(), s.tree(), s.text())),
        json.as_ref()
            .map(|s| (s.language().name(), s.tree(), s.text())),
    ];
    assert!(active.iter().flatten().count() <= 1, "{step}");
    let active = active.into_iter().flatten().next();
    assert_eq!(
        json!(active.map(|(name, _, _)| name)),
        expected["name"],
        "{step}"
    );
    assert_eq!(
        active.map_or(Value::Null, |(_, tree, parsed)| {
            assert_eq!(parsed, state.text(), "{step}");
            rows(tree)
        }),
        expected["rows"],
        "{step}"
    );
    if let Some(syntax) = wast {
        let tree = syntax.tree();
        assert!(!tree.has_incremental_state());
        let root = tree.root().node_type().unwrap();
        let configured_root = syntax
            .language()
            .node_types()
            .find(|row| row.is_top())
            .unwrap();
        assert!(std::ptr::eq(root, configured_root));
        assert!(std::ptr::eq(
            root,
            tree.configured_node_types()
                .unwrap()
                .get(tree.root().term())
                .unwrap()
        ));
        assert_eq!(json!(root.prop(marker)), expected["marker"]);
        assert_eq!(
            rows(tree),
            rows(&syntax.language().parse_utf16(&units).unwrap()),
            "{step}"
        );
    }

    let stock = wast_language();
    let pair = units.windows(2).position(|units| units == [0xd83d, 0xde00]);
    let positions = [0, pair.map_or(0, |at| at + 1), units.len()];
    let sides = [Assoc::Before, Assoc::After];
    let regions = stock
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect::<Vec<_>>();
    assert_eq!(json!(regions), expected["regions"], "{step}");
    let presence =
        positions.map(|at| sides.map(|side| stock.is_active_at_utf16(state, at, side).unwrap()));
    assert_eq!(json!(presence), expected["presence"], "{step}");
    assert!(
        !stock
            .is_active_at_utf16(state, units.len() + 1, Assoc::After)
            .unwrap()
    );
    assert_eq!(
        json!(positions.map(|at| sides.map(|side| metadata(state, at, side)))),
        expected["data"],
        "{step}"
    );
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

#[test]
fn synchronous_wast_state_matches_pins() {
    let wast = wast_language();
    let go = go_language();
    let json = json_language();
    let marker = NodeProp::new();
    let alternate = LanguageFacet::new(Some(probe("alternate default")));
    let root = alternate.clone();
    let configured = wast
        .configure(None, Some("configured WAST"))
        .with_node_props(&[
            LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(root.clone()))),
            marker.add(|row| row.is_top().then_some(7)),
        ]);
    let strict = wast.configure(Some(true), Some("strict WAST"));
    let handles = HashMap::from([
        ("wast", wast.utf16_extension()),
        ("configured", configured.utf16_extension()),
        (
            "same settings",
            configured.configure(None, None).utf16_extension(),
        ),
        ("strict", strict.utf16_extension()),
        ("go", go.utf16_extension()),
        ("json", json.utf16_extension()),
        (
            "strict Go",
            go.configure(Some(true), Some("strict Go"))
                .utf16_extension(),
        ),
        (
            "strict JSON",
            json.configure(Some(true), Some("strict JSON"))
                .utf16_extension(),
        ),
    ]);
    let slot = Compartment::new();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&Text::default()),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(&[13, 10]).into(),
            slot.of(Extension::default()),
            wast.utf16_data(probe("stock entry")),
            wast.utf16_data(probe("stock first"))
                .with_precedence(Precedence::High),
            alternate.of_utf16(probe("alternate entry")),
            go.utf16_data(probe("Go entry")),
            json.utf16_data(probe("JSON entry")),
        ]),
    )
    .unwrap();
    let mut retained = HashMap::new();
    for line in include_str!("fixtures/wast_utf16_state.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        if let Some(read) = row["read"].as_str() {
            assert_snapshot(&retained[read], &row, &marker);
            continue;
        }
        let change = row["change"]
            .as_array()
            .map(|edit| Change::new(number(&edit[0])..number(&edit[1]), text(&edit[2])));
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), change).unwrap());
        plan.selection = row["selection"].as_u64().map(|_| {
            let at = number(&row["selection"]);
            EditorSelection::single(at, at)
        });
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
        let before = wast_syntax_utf16(&state).unwrap();
        if row["offset"].is_number() {
            let invalid = plan.new_doc(&state).unwrap();
            let error = strict.parse_utf16(&invalid.to_units()).unwrap_err();
            assert!(
                matches!(error, ParseError::UnexpectedToken { offset, .. } if offset == number(&row["offset"]))
            );
            let result = plan.apply(&state);
            let Err(EditError::Configuration(ConfigurationError::StrictSyntax(actual))) = result
            else {
                panic!("{step}: strict WAST accepted an invalid transaction");
            };
            assert_eq!(actual, error);
            let creation = EditorState::new_with_extensions(
                TextInput::Text(&invalid),
                EditorSelection::single(0, 0),
                strict.utf16_extension(),
            );
            assert!(
                matches!(creation, Err(EditError::Configuration(ConfigurationError::StrictSyntax(actual))) if actual == error)
            );
        } else {
            state = plan
                .apply(&state)
                .unwrap_or_else(|err| panic!("{step}: {err:?}"))
                .state;
        }
        let after = wast_syntax_utf16(&state).unwrap();
        if before.is_some() || after.is_some() {
            let same = before
                .as_ref()
                .zip(after.as_ref())
                .is_some_and(|(a, b)| Arc::ptr_eq(a, b));
            assert_eq!(json!(same), row["same"], "{step}");
        }
        if let Some(keep) = row["keep"].as_str() {
            retained.insert(keep.to_owned(), state.clone());
        }
        assert_snapshot(&state, &row, &marker);
    }
}
