//! Replay the stock Python parser and editor services on stored and raw text.

use std::sync::LazyLock;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Text, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, StreamSettings, brackets::BracketConfig,
        fold::foldable_in_state, get_indentation, python::PythonDocument,
    },
    language_data::{
        CatalogLanguageExt as _, LANGUAGES, LanguageDescription, NativeSyntax,
        attached_language_snapshot,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

static PYTHON: LazyLock<Extension> = LazyLock::new(|| {
    let python = LanguageDescription::match_name(LANGUAGES, "Python", false)
        .unwrap()
        .catalog_support_load()
        .unwrap()
        .load()
        .now_or_never()
        .unwrap()
        .unwrap()
        .extension()
        .unwrap();
    Extension::group([python, INDENT_UNIT.of(IndentStyle::parse("    ").unwrap())])
});

type Line = (usize, usize, Option<usize>, Option<[usize; 2]>);

fn check(state: &EditorState, expected: &Value, name: &str, failures: &mut Vec<String>) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Python(attached) = snapshot.syntax() else {
        panic!("expected attached Python syntax");
    };
    let text = state.text();
    let fresh = PythonDocument::parse(text.clone());
    let mut compare = |what: &str, actual: Value, expected: &Value| {
        if &actual != expected {
            failures.push(format!("{name}: {what}: expected {expected}, got {actual}"));
        }
    };
    let settings = StreamSettings {
        indent_unit: 4,
        ..StreamSettings::default()
    };
    let options = IndentOptions::default();
    let lines: Vec<Line> = serde_json::from_value(expected["lines"].clone()).unwrap();
    let [start, close_from, close_to]: [usize; 3] =
        serde_json::from_value(expected["bracket"].clone()).unwrap();
    if text.has_explicit_lines() {
        assert_eq!(text.line_count(), lines.len(), "{name}");
        for (i, &(from, to, _, _)) in lines.iter().enumerate() {
            assert_eq!(text.line(i + 1).unwrap().range, from..to, "{name}");
        }
    }
    for (label, doc) in [("attached", attached), ("fresh", &fresh)] {
        assert_eq!(doc.text(), text, "{name} ({label})");
        let actual = doc
            .nodes()
            .map(|node| {
                let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
                let span = node.range();
                (node.name(), span.start, span.end, depth)
            })
            .collect::<Vec<_>>();
        compare(&format!("{label} tree"), json!(actual), &expected["nodes"]);
        compare(
            &format!("{label} recovery"),
            json!(doc.is_recovered()),
            &expected["recovered"],
        );
        let hit = doc.bracket_near_with_config(start, BracketConfig::default());
        compare(
            &format!("{label} bracket at {start}"),
            json!(hit.map(|hit| (hit.start, hit.end, hit.matched))),
            &json!([start..start + 1, close_from..close_to, true]),
        );
        for &(from, to, indent, fold) in &lines {
            let (actual_indent, actual_fold) = if label == "attached" {
                (
                    get_indentation(state, from, options, None).unwrap(),
                    foldable_in_state(state, from, to),
                )
            } else {
                (
                    doc.indentation(from, settings, options),
                    doc.foldable(from, to),
                )
            };
            compare(
                &format!("{label} indentation at {from}"),
                json!(actual_indent),
                &json!(indent),
            );
            compare(
                &format!("{label} fold at {from}..{to}"),
                json!(actual_fold.map(|r| [r.start, r.end])),
                &json!(fold),
            );
        }
    }
}

#[test]
fn python_root_parsing_and_queries_keep_stored_line_content() {
    let mut failures = Vec::new();
    for row in include_str!("fixtures/python_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let text = if let Some(raw) = row["input"].as_str() {
            Text::new(raw)
        } else {
            let lines: Vec<_> = row["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect();
            Text::from_lines(&lines)
        };
        let mut state = EditorState::create_from_text(text.clone(), None, PYTHON.clone()).unwrap();
        assert_eq!(state.text(), &text, "{name}");
        check(&state, &row["before"], name, &mut failures);
        if let Some(update) = row.get("update") {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(update["change"].clone()).unwrap();
            let mut content = text.as_str().to_owned();
            content.replace_range(from..to, &insert);
            let change = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(change)).unwrap();
            assert_eq!(state.text().as_str(), content);
            assert!(state.text().has_explicit_lines());
            check(
                &state,
                &update["after"],
                &format!("{name} after edit"),
                &mut failures,
            );
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
