//! Pinned editor replay for removing and restoring Python suite indentation.
//! Regenerate with `fixtures/python_missing_suite_indentation.mjs` and the pinned archives.

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Text, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, StreamSettings, fold::foldable_in_state,
        get_indentation, python::PythonDocument,
    },
    language_data::{
        CatalogLanguageExt as _, LANGUAGES, LanguageDescription, NativeSyntax,
        attached_language_snapshot,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

type Line = (usize, usize, Option<usize>, Option<[usize; 2]>);

#[test]
fn outdenting_a_suite_keeps_its_header_and_following_statements() {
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
    let python = Extension::group([python, INDENT_UNIT.of(IndentStyle::parse("    ").unwrap())]);
    let settings = StreamSettings {
        indent_unit: 4,
        ..StreamSettings::default()
    };
    let options = IndentOptions::default();
    let mut state = EditorState::new("");
    for line in include_str!("fixtures/python_missing_suite_indentation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if let Some(source) = row["source"].as_str() {
            state = EditorState::with_extensions(source, python.clone()).unwrap();
        } else {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["change"].clone()).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
        }
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Python(attached) = snapshot.syntax() else {
            panic!("expected attached Python syntax");
        };
        let text = state.text();
        let fresh = PythonDocument::parse(text.clone());
        for (kind, doc) in [("attached", attached), ("fresh", &fresh)] {
            let nodes: Vec<_> = doc
                .nodes()
                .map(|node| {
                    let range = node.range();
                    (
                        node.name(),
                        range.start,
                        range.end,
                        node.parent().map(|parent| parent.name()),
                    )
                })
                .collect();
            assert_eq!(json!(nodes), row["nodes"], "{name}: {kind} syntax tree");
            assert_eq!(
                doc.is_recovered(),
                name.ends_with(": outdent"),
                "{name}: {kind} recovery status"
            );
        }
        let lines: Vec<Line> = serde_json::from_value(row["lines"].clone()).unwrap();
        assert_eq!(text.line_count(), lines.len(), "{name}: line count");
        for (from, to, indent, fold) in lines {
            let fold = fold.map(|[start, end]| start..end);
            assert_eq!(
                get_indentation(&state, from, options, None).unwrap(),
                indent,
                "{name}: attached indentation at {from}"
            );
            assert_eq!(
                fresh.indentation(from, settings, options),
                indent,
                "{name}: fresh indentation at {from}"
            );
            assert_eq!(
                foldable_in_state(&state, from, to),
                fold,
                "{name}: attached fold at {from}"
            );
            assert_eq!(
                fresh.foldable(from, to),
                fold,
                "{name}: fresh fold at {from}"
            );
        }
    }
}

#[test]
fn missing_indent_with_another_error_keeps_normal_fallback() {
    for source in [
        "before = 1\ndef f():\npass\n?\n",
        "before = 1\ndef f():\npass\na =\n",
    ] {
        let doc = PythonDocument::parse(Text::new(source));
        assert!(doc.is_recovered(), "{source:?}");
        let error = doc.root().children().next_back().unwrap();
        assert_eq!(error.name(), "⚠", "{source:?}");
        assert_eq!(error.range(), 0..source.len(), "{source:?}");
    }
}
