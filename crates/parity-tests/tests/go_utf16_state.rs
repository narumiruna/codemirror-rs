use std::sync::Arc;

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    language::{
        go::{GoUnitSyntax, go_syntax_utf16},
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, SyntaxTree},
    },
    language_data::{GoLanguage, go_language},
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Precedence, StateConfig,
        Text, TextInput, TransactionChanges, TransactionSpec, close_brackets::CloseBracketData,
        commands::CommentTokens,
    },
};
use serde_json::{Value, json};

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn inside_pair(text: &Text, pair: &str) -> usize {
    let pair: Vec<_> = pair.encode_utf16().collect();
    text.to_units()
        .windows(2)
        .position(|units| units == pair)
        .map_or(0, |at| at + 1)
}

fn rows(tree: &SyntaxTree) -> Value {
    let types = tree.configured_node_types().unwrap();
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        assert!(std::ptr::eq(
            node.node_type().unwrap(),
            types.get(node.term()).unwrap(),
        ));
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn metadata(state: &EditorState, at: usize) -> Value {
    let comments = state
        .language_data_at::<CommentTokens>("commentTokens", at, Assoc::Before)
        .unwrap()
        .into_iter()
        .map(|value| {
            let (open, close) = value.block.unwrap();
            json!([value.line.unwrap(), open, close])
        })
        .collect::<Vec<_>>();
    let brackets = state
        .language_data_at::<CloseBracketData>("closeBrackets", at, Assoc::Before)
        .unwrap()
        .into_iter()
        .map(|value| {
            assert!(value.before.is_none());
            assert!(value.string_prefixes.is_empty());
            value.brackets.unwrap()
        })
        .collect::<Vec<_>>();
    let indent = state
        .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", at, Assoc::Before)
        .unwrap()
        .into_iter()
        .map(|test| {
            [
                "case",
                "\tdefault",
                "\u{a0}}",
                "\u{feff}case",
                "\u{85}}",
                "case x",
                "}\n",
            ]
            .into_iter()
            .map(|s| test(&s.encode_utf16().collect::<Vec<_>>()))
            .chain([test(&[0xd800, 99, 97, 115, 101])])
            .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let probe = state
        .language_data_at::<&'static str>("probe", at, Assoc::Before)
        .unwrap();
    json!({"comments": comments, "brackets": brackets, "indent": indent, "probe": probe})
}

fn assert_snapshot(
    row: &Value,
    state: &EditorState,
    syntax: Option<&GoUnitSyntax>,
    handle: Option<&GoLanguage>,
    marker: &NodeProp<u8>,
) {
    let expected_text = text(&row["lines"]);
    let units = state.text().to_units();
    assert_eq!(state.text(), &expected_text);
    assert_eq!(json!(units), row["units"]);
    assert_eq!(json!(syntax.map(|s| s.language().name())), row["name"]);
    assert!(syntax.map(GoUnitSyntax::language) == handle);
    if let Some(syntax) = syntax {
        assert_eq!(syntax.text(), &expected_text);
        let tree = syntax.tree();
        assert!(!tree.has_incremental_state());
        let root = tree.root().node_type().unwrap();
        assert!(std::ptr::eq(
            root,
            syntax
                .language()
                .node_types()
                .find(|row| row.is_top())
                .unwrap()
        ));
        assert_eq!(json!(root.prop(marker)), row["marker"]);
        assert_eq!(
            rows(tree),
            rows(&syntax.language().parse_utf16(&units).unwrap())
        );
    }
    assert_eq!(syntax.map_or(Value::Null, |s| rows(s.tree())), row["rows"]);
    let regions = go_language().find_regions_utf16(state).unwrap();
    assert_eq!(
        json!(
            regions
                .iter()
                .map(|range| [range.start, range.end])
                .collect::<Vec<_>>()
        ),
        row["regions"],
    );
    let at = inside_pair(state.text(), "😀");
    let active = [0, at, state.text().len()].map(|pos| {
        [Assoc::Before, Assoc::After]
            .map(|side| go_language().is_active_at_utf16(state, pos, side).unwrap())
    });
    assert_eq!(json!(active), row["active"]);
    assert!(
        !go_language()
            .is_active_at_utf16(state, state.text().len() + 1, Assoc::After)
            .unwrap()
    );
    assert_eq!(metadata(state, at), row["data"]);
}

#[test]
fn go_attachment_tracks_exact_units_configured_rows_and_editor_lifecycle() {
    let mut fixtures = include_str!("fixtures/go_utf16_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .peekable();
    let stock = go_language();
    let slot = Compartment::new();
    let alternate = LanguageFacet::new(Some(
        LanguageData::default().with("probe", "alternate default"),
    ));
    let alternate_row = alternate.clone();
    let marker = NodeProp::new();
    let configured = stock
        .configure(None, Some("configured Go"))
        .with_node_props(&[
            LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(alternate_row.clone()))),
            marker.add(|row| row.is_top().then_some(7)),
        ]);
    let new_identity = configured.configure(None, None);
    let strict = stock.configure(Some(true), Some("strict Go"));
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text(&fixtures.peek().unwrap()["lines"])),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(&[13, 10]).into(),
            slot.of(stock.utf16_extension()),
            stock.utf16_data(LanguageData::default().with("probe", "stock entry")),
            alternate.of_utf16(LanguageData::default().with("probe", "alternate entry")),
            stock
                .utf16_data(LanguageData::default().with("probe", "stock first"))
                .with_precedence(Precedence::High),
        ]),
    )
    .unwrap();
    let retained = state.clone();
    let retained_syntax = go_syntax_utf16(&state).unwrap().unwrap();
    for row in fixtures {
        let step = row["step"].as_str().unwrap();
        let before = go_syntax_utf16(&state).unwrap();
        let repaired = (step == "strict repair").then(|| text(&row["lines"]));
        let apply = |ext: Option<Extension>,
                     change: Option<ChangeSpec<'_>>,
                     selection: Option<EditorSelection>| {
            let effects = ext
                .map(|ext| slot.reconfigure(ext))
                .into_iter()
                .collect::<Vec<_>>();
            let changes = change.map(|change| [change]);
            state
                .resolve_transaction(&[TransactionSpec {
                    effects: &effects,
                    changes: changes
                        .as_ref()
                        .map(|specs| TransactionChanges::Specs(specs)),
                    selection: selection.as_ref(),
                    ..TransactionSpec::default()
                }])
                .and_then(|plan| plan.apply(&state))
        };
        let (next, handle) = match step {
            "create" => (state.clone(), Some(stock)),
            "selection" => {
                let at = inside_pair(state.text(), "😀");
                (
                    apply(None, None, Some(EditorSelection::single(at, at)))
                        .unwrap()
                        .state,
                    Some(stock),
                )
            }
            "split pair" => {
                let at = inside_pair(state.text(), "🦀");
                let change = ChangeSpec {
                    range: at..at + 1,
                    insert: TextInput::Units(&[120]),
                };
                (apply(None, Some(change), None).unwrap().state, Some(stock))
            }
            "configured" | "same handle" | "new identity" => {
                let (extension, handle) = match step {
                    "configured" => (
                        Extension::group([configured.utf16_extension(), stock.utf16_extension()]),
                        &configured,
                    ),
                    "same handle" => (
                        Extension::group([
                            configured.utf16_extension(),
                            configured.clone().utf16_extension(),
                        ]),
                        &configured,
                    ),
                    _ => (new_identity.utf16_extension(), &new_identity),
                };
                (
                    apply(Some(extension), None, None).unwrap().state,
                    Some(handle),
                )
            }
            "strict repair" => {
                let change = ChangeSpec {
                    range: 0..state.text().len(),
                    insert: TextInput::Text(repaired.as_ref().unwrap()),
                };
                (
                    apply(Some(strict.utf16_extension()), Some(change), None)
                        .unwrap()
                        .state,
                    Some(&strict),
                )
            }
            "strict rejects" | "strict edit" => {
                let end = state.text().len();
                let insert = if step == "strict rejects" {
                    &[0xd800][..]
                } else {
                    &[50, 48]
                };
                let result = apply(
                    None,
                    Some(ChangeSpec {
                        range: end - 1..end,
                        insert: TextInput::Units(insert),
                    }),
                    None,
                );
                if step == "strict rejects" {
                    let Err(EditError::Configuration(ConfigurationError::StrictSyntax(error))) =
                        result
                    else {
                        panic!("strict Go accepted an invalid edit");
                    };
                    error.map_offset(|offset| {
                        assert_eq!(json!(offset), row["offset"]);
                        offset
                    });
                    assert!(Arc::ptr_eq(
                        before.as_ref().unwrap(),
                        &go_syntax_utf16(&state).unwrap().unwrap()
                    ));
                    continue;
                }
                (result.unwrap().state, Some(&strict))
            }
            "detach" => (
                apply(Some(Extension::default()), None, None).unwrap().state,
                None,
            ),
            "retained" => {
                let syntax = go_syntax_utf16(&retained).unwrap().unwrap();
                assert!(Arc::ptr_eq(&syntax, &retained_syntax));
                assert_snapshot(&row, &retained, Some(&syntax), Some(stock), &marker);
                continue;
            }
            "empty" => (
                EditorState::new_with_extensions(
                    TextInput::Units(&[]),
                    EditorSelection::single(0, 0),
                    stock.utf16_extension(),
                )
                .unwrap(),
                Some(stock),
            ),
            _ => panic!("unknown step {step}"),
        };
        let syntax = go_syntax_utf16(&next).unwrap();
        if step != "empty" {
            assert_eq!(
                json!(
                    before
                        .as_ref()
                        .zip(syntax.as_ref())
                        .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                ),
                row["same"],
                "{step}"
            );
        }
        assert_snapshot(&row, &next, syntax.as_deref(), handle, &marker);
        state = next;
    }
}
