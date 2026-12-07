use std::{num::NonZeroUsize, ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    autocomplete::utf16::CompletionSource,
    language::{
        HighlightTag, TagModifier,
        json::json_syntax_utf16,
        lezer::{
            CLOSED_BY, LanguageFacet, OPENED_BY, ParseError, SyntaxTree, unit_highlight_snapshot,
        },
        lezer_grammar::lezer_syntax_utf16,
        sql::{SqlDialect, SqlDialectSpec, SqlLanguage, sql_syntax_utf16},
    },
    language_data::{NativeLanguage, json_language, lezer_language},
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, TAB_SIZE, Text, TextInput, TransactionChanges, TransactionSpec,
        close_brackets::{CloseBracketData, close_brackets_enabled},
        commands::CommentTokens,
        language::{
            BracketConfig, INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, foldable,
            get_indentation, match_brackets,
        },
    },
};
use serde_json::{Value, json};

const STOCK: [&str; 8] = [
    "StandardSQL",
    "PostgreSQL",
    "MySQL",
    "MariaSQL",
    "MSSQL",
    "SQLite",
    "Cassandra",
    "PLSQL",
];
const FIXTURE: &str = include_str!("fixtures/sql_utf16_attachment.jsonl");

fn custom_language() -> SqlLanguage {
    SqlLanguage::define(SqlDialectSpec {
        keywords: "select from kind",
        types: "kind dtype",
        builtin: "kind probe",
        operator_chars: "+-§😀",
        special_var: "@¤",
        identifier_quotes: "«",
        slash_comments: true,
        hash_comments: true,
        space_after_dashes: true,
        backslash_escapes: true,
        treat_bits_as_bytes: true,
        ..SqlDialectSpec::DEFAULT
    })
}

fn sql<'a>(custom: &'a SqlLanguage, name: &str) -> (&'a SqlLanguage, bool) {
    match name {
        "Custom" => (custom, false),
        "StrictCustom" => (custom, true),
        "StrictSQL" => (SqlDialect::MySql.language(), true),
        "StrictMSSQL" => (SqlDialect::MsSql.language(), true),
        _ => (SqlDialect::from_export(name).unwrap().language(), false),
    }
}

fn data_facet<'a>(custom: &'a SqlLanguage, name: &str) -> &'a LanguageFacet {
    match name {
        "JSON" => json_language().data_facet(),
        "Lezer" => lezer_language().data_facet(),
        _ => sql(custom, name).0.utf16_data_facet(),
    }
}

fn language(custom: &SqlLanguage, name: &str) -> Extension {
    match name {
        "JSON" => json_language()
            .configure(Some(true), None)
            .utf16_extension(),
        "Lezer" => lezer_language()
            .configure(Some(true), None)
            .utf16_extension(),
        _ => {
            let (dialect, strict) = sql(custom, name);
            dialect.utf16_extension(strict)
        }
    }
}

fn languages(custom: &SqlLanguage, names: &Value) -> Extension {
    Extension::group(
        names
            .as_array()
            .unwrap()
            .iter()
            .map(|name| language(custom, name.as_str().unwrap())),
    )
}

fn state(custom: &SqlLanguage, lines: &Value, ext: Extension, read_result: bool) -> EditorState {
    let mut extensions = vec![
        ext,
        StateConfig::default().with_line_separator(&[13, 10]).into(),
        TAB_SIZE.of(NonZeroUsize::new(8).unwrap()),
        INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
    ];
    extensions.extend(
        STOCK
            .into_iter()
            .chain(["JSON", "Lezer", "Custom"])
            .map(|name| {
                data_facet(custom, name).of_utf16(LanguageData::default().with("probe", name))
            }),
    );
    if read_result {
        extensions.push(
            StateConfig::default()
                .with_candidate_filter(|candidate| {
                    candidate.state()?;
                    Ok(CandidateFilterResult::Keep)
                })
                .into(),
        );
    }
    EditorState::new_with_extensions(
        TextInput::Text(&text(lines)),
        EditorSelection::single(0, 0),
        Extension::group(extensions),
    )
    .unwrap()
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let span = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            span.start,
            span.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn metadata(state: &EditorState, side: Assoc) -> Value {
    let at = state.text().len() / 2;
    let data = state.language_data_objects(at, side).unwrap();
    let probe = data
        .iter()
        .filter_map(|row| row.get::<&str>("probe"))
        .collect::<Vec<_>>();
    let comments = data
        .iter()
        .filter_map(|row| row.get::<CommentTokens>("commentTokens"))
        .map(|value| json!([value.line, value.block]))
        .collect::<Vec<_>>();
    let close = data
        .iter()
        .filter_map(|row| row.get::<CloseBracketData>("closeBrackets"))
        .map(|value| value.brackets.as_ref().unwrap())
        .collect::<Vec<_>>();
    let autocomplete = data
        .iter()
        .filter(|row| row.get::<CompletionSource>("autocomplete").is_some())
        .count();
    json!({"probe": probe, "comments": comments, "close": close, "autocomplete": autocomplete})
}

fn assert_snapshot(state: &EditorState, row: &Value, custom: &SqlLanguage) {
    let label = &row["label"];
    let units = state.text().to_units();
    assert_eq!(state.text(), &text(&row["lines"]), "{label}");
    assert_eq!(json!(units), row["units"], "{label}");
    assert_eq!(
        json!(state.selection().main().head()),
        row["selection"],
        "{label}"
    );
    let current = sql_syntax_utf16(state).unwrap();
    let json_tree = json_syntax_utf16(state).unwrap();
    let lezer = lezer_syntax_utf16(state).unwrap();
    let tree = match row["name"].as_str() {
        Some("JSON") => {
            assert!(current.is_none() && lezer.is_none(), "{label}");
            Some(json_tree.as_ref().unwrap().tree())
        }
        Some("Lezer") => {
            assert!(current.is_none() && json_tree.is_none(), "{label}");
            Some(lezer.as_ref().unwrap().tree())
        }
        Some(name) => {
            assert!(json_tree.is_none() && lezer.is_none(), "{label}");
            let current = current.as_ref().unwrap();
            assert_eq!(current.text(), state.text());
            let tree = current.tree();
            let (language, strict) = sql(custom, name);
            let raw = language.parse_raw_utf16(&units, strict).unwrap();
            assert_eq!(rows(tree), rows(&raw));
            assert_eq!(
                raw.root().node_type().unwrap().id(),
                tree.root().node_type().unwrap().id()
            );
            assert!(!tree.has_incremental_state());
            let types = tree.configured_node_types().unwrap();
            assert!(types.get(25).unwrap().is_top());
            assert!(types.get(1).unwrap().is_skipped());
            assert!(types.get(2).unwrap().is_skipped());
            assert!(types.get(7).unwrap().prop(&CLOSED_BY).is_none());
            assert!(types.get(8).unwrap().prop(&OPENED_BY).is_none());
            if let Some(dialect) = SqlDialect::from_export(name) {
                assert!(language.utf16_data_facet() == dialect.data_facet());
                assert_eq!(
                    tree.highlight_context().unwrap().language(),
                    NativeLanguage::Sql(dialect).highlight_id()
                );
            }
            Some(tree)
        }
        None => {
            assert!(current.is_none() && json_tree.is_none() && lezer.is_none());
            None
        }
    };
    if let Some(tree) = tree {
        let name = row["name"].as_str().unwrap();
        let root = tree.root();
        assert_eq!(root.range(), 0..state.text().len());
        assert_eq!(
            json!(
                root.node_type().and_then(|row| row.data_facet()) == Some(data_facet(custom, name))
            ),
            row["scoped"]
        );
        let highlights = unit_highlight_snapshot(state).unwrap().unwrap();
        assert_eq!(
            highlights.highlight_context(root.range()),
            tree.highlight_context()
        );
        assert!(
            highlights
                .highlight_context(0..state.text().len() + 1)
                .is_none()
        );
    } else {
        assert!(unit_highlight_snapshot(state).unwrap().is_none());
    }
    assert_eq!(
        tree.map_or(Value::Null, rows),
        row["nodes"],
        "{label}: nodes"
    );
    assert_eq!(
        json!([
            metadata(state, Assoc::Before),
            metadata(state, Assoc::After)
        ]),
        row["data"],
        "{label}: metadata"
    );
    assert!(
        !close_brackets_enabled(state).unwrap(),
        "{label}: active input handler"
    );
    assert!(
        state
            .language_data_objects(state.text().len() + 1, Assoc::After)
            .unwrap()
            .is_empty()
    );
}

fn pair_offset(text: &Text) -> Option<usize> {
    text.to_units()
        .windows(2)
        .position(|w| w == [0xd83d, 0xde00])
        .map(|at| at + 1)
}

fn labels(tags: &[HighlightTag]) -> String {
    tags.iter()
        .map(|tag| match tag.modifiers() {
            [TagModifier::Standard] => format!("standard({})", tag.name()),
            [TagModifier::Special] => format!("special({})", tag.name()),
            [TagModifier::Definition] => format!("definition({})", tag.name()),
            modifiers => {
                assert!(
                    modifiers.is_empty(),
                    "unexpected style modifier {modifiers:?}"
                );
                tag.name().to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn assert_services(state: &EditorState, row: &Value) {
    let label = &row["label"];
    let expected = &row["services"];
    let doc = state.text();
    let pair = pair_offset(doc);
    let highlight = unit_highlight_snapshot(state).unwrap();
    let highlights = std::iter::once(0..doc.len())
        .chain(pair.map(|at| at..at + 1))
        .map(|range| {
            highlight
                .as_ref()
                .into_iter()
                .flat_map(|highlight| highlight.highlights(range.clone()).unwrap())
                .map(|span| json!([span.range.start, span.range.end, labels(span.tags)]))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        json!(highlights),
        expected["highlights"],
        "{label}: highlights"
    );
    let folds = (1..=doc.line_count())
        .map(|i| foldable(state, doc.line(i).unwrap().range).map(bounds))
        .collect::<Vec<_>>();
    assert_eq!(json!(folds), expected["folds"], "{label}: folds");
    let brackets = [
        BracketConfig::default(),
        BracketConfig {
            brackets: &[40, 41, 123, 125],
            max_scan_distance: 1,
            ..BracketConfig::default()
        },
    ]
    .map(|config| {
        (0..=doc.len())
            .flat_map(|at| [(at, Assoc::Before, -1), (at, Assoc::After, 1)])
            .filter_map(|(at, side, direction)| {
                let m = match_brackets(state, at, side, config).unwrap()?;
                Some(json!([
                    at,
                    direction,
                    bounds(m.start),
                    m.end.map(bounds),
                    m.matched
                ]))
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(json!(brackets), expected["brackets"], "{label}: brackets");
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    let columns = (0..=doc.len())
        .map(|at| get_indentation(&cx, at).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(json!(columns), expected["columns"], "{label}: indentation");
    let simulated: Vec<(usize, bool, Option<usize>)> =
        serde_json::from_value(expected["simulated"].clone()).unwrap();
    for (at, double, expected) in simulated {
        let cx = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(at),
                simulate_double_break: double,
                override_indentation: Some(&|from| Some(if from == 0 { 11 } else { 5 })),
            },
        )
        .unwrap();
        assert_eq!(
            get_indentation(&cx, at).unwrap(),
            expected,
            "{label}: simulated indent at {at}, double={double}"
        );
    }
}

fn fixture(kind: &str) -> impl Iterator<Item = Value> + '_ {
    FIXTURE
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

#[test]
fn stock_and_custom_services_use_the_offline_pin() {
    let custom = custom_language();
    for row in fixture("services") {
        let state = state(
            &custom,
            &row["lines"],
            language(&custom, row["name"].as_str().unwrap()),
            false,
        );
        assert_snapshot(&state, &row, &custom);
        assert_services(&state, &row);
    }
}

#[test]
fn synchronous_services_follow_the_winning_parser_and_retain_old_snapshots() {
    let custom = custom_language();
    let slot = Compartment::new();
    let start = fixture("start").next().unwrap();
    let mut state = state(
        &custom,
        &start["lines"],
        slot.of(language(&custom, "StandardSQL")),
        false,
    );
    let retained = state.clone();
    let retained_syntax = sql_syntax_utf16(&retained).unwrap().unwrap();
    for row in fixture("step") {
        let previous = sql_syntax_utf16(&state).unwrap();
        let effects = row
            .get("names")
            .map(|names| slot.reconfigure(languages(&custom, names)))
            .into_iter()
            .collect::<Vec<_>>();
        let selection = row.get("select").map(|value| {
            let at = value.as_u64().unwrap() as usize;
            EditorSelection::single(at, at)
        });
        let change = row.get("change").map(|value| {
            let at = |key| value[key].as_u64().unwrap() as usize;
            ChangeSet::of(
                state.text().len(),
                [Change::new(at("from")..at("to"), text(&value["insert"]))],
            )
            .unwrap()
        });
        let result = state
            .prepare_transaction(&[TransactionSpec {
                effects: &effects,
                selection: selection.as_ref(),
                changes: change.as_ref().map(TransactionChanges::Prepared),
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            result.inverse.apply(result.state.text()).unwrap(),
            *state.text()
        );
        state = result.state;
        let next = sql_syntax_utf16(&state).unwrap();
        if let (Some(previous), Some(next)) = (previous.as_ref(), next.as_ref()) {
            assert_eq!(
                json!(Arc::ptr_eq(previous, next)),
                row["same"],
                "{}",
                row["label"]
            );
            assert_eq!(
                json!(previous.tree().highlight_context() == next.tree().highlight_context()),
                row["sameRoot"],
                "{}",
                row["label"],
            );
        }
        assert_snapshot(&state, &row, &custom);
        assert_services(&state, &row);
    }
    assert!(Arc::ptr_eq(
        &retained_syntax,
        &sql_syntax_utf16(&retained).unwrap().unwrap()
    ));
    assert_snapshot(&retained, &fixture("retained").next().unwrap(), &custom);
}

#[test]
fn strict_switches_reject_the_result_without_mutating_the_old_state() {
    let custom = custom_language();
    for row in fixture("reject") {
        let slot = Compartment::new();
        let state = state(
            &custom,
            &row["before"],
            slot.of(languages(&custom, &row["from"])),
            row["readResult"] == true,
        );
        let retained = state.clone();
        let before = sql_syntax_utf16(&state).unwrap();
        let change = ChangeSet::of(
            state.text().len(),
            [Change::new(0..state.text().len(), text(&row["invalid"]))],
        )
        .unwrap();
        let attempt = state.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&change)),
            effects: &[slot.reconfigure(languages(&custom, &row["to"]))],
            ..TransactionSpec::default()
        }]);
        let (phase, error) = match attempt {
            Err(error) => ("prepare", error),
            Ok(candidate) => {
                let error = candidate.state().unwrap_err();
                assert_eq!(candidate.apply().unwrap_err(), error);
                ("result", error)
            }
        };
        let EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) = error
        else {
            panic!("expected strict syntax error for {row}, got {error:?}");
        };
        assert_eq!(
            json!({"phase": phase, "offset": offset}),
            row["result"],
            "{row}"
        );
        assert!(state.same_snapshot(&retained));
        assert_eq!(state.text(), &text(&row["before"]));
        let after = sql_syntax_utf16(&state).unwrap();
        match (&before, &after) {
            (Some(before), Some(after)) => assert!(Arc::ptr_eq(before, after)),
            _ => assert!(before.is_none() && after.is_none()),
        }
    }
}
