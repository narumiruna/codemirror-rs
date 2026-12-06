//! Pinned editor replay for a missing colon in a `try` statement.
//! Regenerate with `fixtures/python_missing_try_colon.mjs` and the pinned archives.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Text, Transaction,
    autocomplete::session::SourceResult,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, StreamSettings,
        fold::foldable_in_state,
        get_indentation,
        python::{PythonDocument, local_completion_source},
    },
    language_data::{
        CatalogLanguageExt as _, LANGUAGES, LanguageDescription, NativeSyntax,
        ScriptCompletionSource, attached_language_snapshot,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

type Line = (usize, Option<usize>, Option<[usize; 2]>);

fn completion(result: Option<SourceResult>) -> Value {
    result.map_or(Value::Null, |result| {
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| (&item.label, &item.kind))
            .collect();
        json!([result.from, options])
    })
}

fn check(state: &EditorState, expected: &Value, label: &str) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Python(attached) = snapshot.syntax() else {
        panic!("expected attached Python syntax");
    };
    let text = state.text();
    let fresh = PythonDocument::parse(text.clone());
    let error_at = expected["errorAt"].as_u64().map(|at| at as usize);
    for (kind, doc) in [("attached", attached), ("fresh", &fresh)] {
        assert_eq!(doc.is_recovered(), error_at.is_some(), "{label}: {kind}");
        let errors: Vec<_> = doc.nodes().filter(|node| node.name() == "⚠").collect();
        if let Some(at) = error_at {
            let [error] = errors.as_slice() else {
                panic!("{label}: {kind} expected one error, found {}", errors.len());
            };
            assert_eq!(error.range(), at..at, "{label}: {kind} error range");
            let body = error.parent().unwrap();
            assert_eq!(body.name(), "Body", "{label}: {kind} error parent");
            assert_eq!(
                body.parent().unwrap().name(),
                "TryStatement",
                "{label}: {kind}"
            );
        } else {
            assert!(errors.is_empty(), "{label}: {kind} unexpected errors");
        }
        let nodes: Vec<_> = doc
            .nodes()
            .map(|node| (node.name(), node.range().start, node.range().end))
            .collect();
        assert_eq!(json!(nodes), expected["nodes"], "{label}: {kind} nodes");
    }

    let lines: Vec<Line> = serde_json::from_value(expected["lines"].clone()).unwrap();
    let settings = StreamSettings {
        indent_unit: 4,
        ..StreamSettings::default()
    };
    let options = IndentOptions::default();
    assert_eq!(text.line_count(), lines.len(), "{label}: line count");
    for (i, (from, indent, fold)) in lines.into_iter().enumerate() {
        let line = text.line(i + 1).unwrap().range;
        assert_eq!(line.start, from, "{label}: line start");
        let fold = fold.map(|[start, end]| start..end);
        assert_eq!(
            get_indentation(state, from, options, None).unwrap(),
            indent,
            "{label}: attached indent at {from}"
        );
        assert_eq!(
            fresh.indentation(from, settings, options),
            indent,
            "{label}: fresh indent at {from}"
        );
        assert_eq!(
            foldable_in_state(state, from, line.end),
            fold,
            "{label}: attached fold at {from}"
        );
        assert_eq!(
            fresh.foldable(from, line.end),
            fold,
            "{label}: fresh fold at {from}"
        );
    }
    for query in expected["completions"].as_array().unwrap() {
        let at = query[0].as_u64().unwrap() as usize;
        let result = json!([query[1], query[2]]);
        let sources =
            state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
        let [local, _global] = sources.as_slice() else {
            panic!("{label}: expected the local and global Python sources at {at}");
        };
        assert_eq!(
            completion(local(state, at, false)),
            result,
            "{label}: attached completion at {at}"
        );
        assert_eq!(
            completion(local_completion_source(&fresh, at, false)),
            result,
            "{label}: fresh completion at {at}"
        );
    }
}

#[test]
fn missing_try_colon_keeps_the_suite_and_editor_services() {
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
    let extensions =
        Extension::group([python, INDENT_UNIT.of(IndentStyle::parse("    ").unwrap())]);
    for line in include_str!("fixtures/python_missing_try_colon.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let at = row["colon"].as_u64().unwrap() as usize;
        assert_eq!(&source[at..at + 1], ":");
        let mut state = EditorState::with_extensions(source, extensions.clone()).unwrap();
        check(&state, &row["before"], name);
        let delete = ChangeSet::single(Change::new(at..at + 1, "")).unwrap();
        state.update(Transaction::new(delete)).unwrap();
        check(&state, &row["after"], &format!("{name}: deleted"));
        let restore = ChangeSet::single(Change::new(at..at, ":")).unwrap();
        state.update(Transaction::new(restore)).unwrap();
        check(&state, &row["before"], &format!("{name}: restored"));
    }
}

#[test]
fn unsupported_try_colon_recovery_keeps_prefix_fallback() {
    const PREFIX: &str = "root = 1\n";
    for suffix in [
        "try\nfinally:\n    pass\n",              // No indented suite.
        "try\n    pass\nfinally:\n    value =\n", // Second error in another suite.
        "try\n    value =\nfinally:\n    pass\n", // Second error in the damaged suite.
        "try\n    pass\nfinally:\n    pass\n?\n", // Second error after the statement.
    ] {
        let source = format!("{PREFIX}{suffix}");
        let doc = PythonDocument::parse(Text::new(source.as_str()));
        assert!(doc.is_recovered(), "{suffix:?}");
        assert_eq!(
            doc.root()
                .children()
                .map(|node| (node.name(), node.range()))
                .collect::<Vec<_>>(),
            [("AssignStatement", 0..8), ("⚠", PREFIX.len()..source.len())],
            "{suffix:?}"
        );
    }
}

#[test]
fn try_colon_recovery_keeps_the_byte_repair_limit() {
    let source = "try\n    pass\nfinally:\n    pass\n#";
    let at_limit = format!("{source}{}", "x".repeat((1 << 16) - source.len()));
    let above_limit = format!("{at_limit}x");
    for (input, error_range) in [(&at_limit, 3..3), (&above_limit, 0..above_limit.len())] {
        let doc = PythonDocument::parse(Text::new(input.as_str()));
        let errors: Vec<_> = doc
            .nodes()
            .filter(|node| node.name() == "⚠")
            .map(|node| node.range())
            .collect();
        assert!(doc.is_recovered());
        assert_eq!(errors, [error_range], "{} bytes", input.len());
    }
}
