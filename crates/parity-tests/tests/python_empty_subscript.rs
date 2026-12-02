//! Pinned Python replay for typing an empty subscript closer and editing its index.
//! Regenerate with `fixtures/python_empty_subscript.mjs` and the pinned archives.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, Text, Transaction,
    autocomplete::session::SourceResult,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, StreamSettings, get_indentation,
        lezer::ReuseStats,
        python::{PythonDocument, local_completion_source},
    },
    language_data::{
        CatalogLanguageExt as _, LANGUAGES, LanguageDescription, NativeSyntax,
        ScriptCompletionSource, attached_language_snapshot,
    },
    setup::basic_setup,
    view::keymap::KeyPlatform,
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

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

fn check(state: &EditorState, expected: &Value, name: &str) {
    let text = state.text();
    assert_eq!(text.as_str(), expected["source"], "{name}: text");
    let head = state.selection().main().head();
    assert_eq!(head, offset(&expected["head"]), "{name}: caret");
    let line_start = text.line_at(head).unwrap().range.start;
    let indent = serde_json::from_value::<Option<usize>>(expected["indent"].clone()).unwrap();
    assert_eq!(
        get_indentation(state, line_start, IndentOptions::default(), None).unwrap(),
        indent,
        "{name}: attached indentation"
    );
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Python(attached) = snapshot.syntax() else {
        panic!("expected attached Python syntax");
    };
    let fresh = PythonDocument::parse(text.clone());
    for (kind, doc) in [("attached", attached), ("fresh", &fresh)] {
        let nodes: Vec<_> = doc
            .nodes()
            .map(|node| (node.name(), node.range().start, node.range().end))
            .collect();
        assert_eq!(json!(nodes), expected["nodes"], "{name}: {kind} tree");
        assert_eq!(doc.is_recovered(), expected["empty"], "{name}: {kind}");
        if doc.is_recovered() {
            assert_eq!(doc.reuse_stats(), ReuseStats::default(), "{name}");
        }
    }
    let settings = StreamSettings {
        indent_unit: 4,
        ..StreamSettings::default()
    };
    assert_eq!(
        fresh.indentation(line_start, settings, IndentOptions::default()),
        indent,
        "{name}: fresh indentation"
    );
    for query in expected["completions"].as_array().unwrap() {
        let at = offset(&query[0]);
        let expected = json!([query[1], query[2]]);
        let sources =
            state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
        let [local, _global] = sources.as_slice() else {
            panic!("expected local and global Python completion sources");
        };
        assert_eq!(completion(local(state, at, false)), expected, "{name}");
        assert_eq!(
            completion(local_completion_source(&fresh, at, false)),
            expected,
            "{name}"
        );
    }
}

#[test]
fn empty_subscript_closer_uses_member_indentation_and_keeps_following_syntax() {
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
    for line in include_str!("fixtures/python_empty_subscript.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let head = offset(&row["head"]);
        let original = EditorSelection::single(head, head);
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(original.clone()),
            python.clone(),
        )
        .unwrap();
        let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let input = setup
            .view()
            .state()
            .replace_selection("]")
            .unwrap()
            .with_user_event(row["event"].as_str().unwrap());
        setup.view_mut().update(input, (), |_| (None, ())).unwrap();
        let mut state = setup.view().state().clone();
        check(&state, &row["typed"], name);
        assert_eq!(setup.view().undo_depth(), 1, "{name}");
        assert_eq!(setup.view_mut().undo(), Some(()), "{name}");
        assert_eq!(setup.view().state().text().as_str(), source, "{name}");
        assert_eq!(setup.view().state().selection(), &original, "{name}");

        if let Some(fixed) = row.get("fixed") {
            let before_closer = state.selection().main().head() - 1;
            let changes =
                ChangeSet::single(Change::new(before_closer..before_closer, "0")).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            check(&state, fixed, &format!("{name}: insert index"));
            let changes =
                ChangeSet::single(Change::new(before_closer..before_closer + 1, "")).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            check(&state, &row["typed"], &format!("{name}: remove index"));
        }
    }
}

#[test]
fn empty_subscript_recovery_does_not_publish_other_errors() {
    const PREFIX: &str = "items = [1]\n";
    for suffix in [
        "x = items[1 +]\nafter = items\n", // Not an empty index.
        "x = items[?]\nafter = items\n",   // A token must be deleted.
        "x = items[]\ny = items[]\n",      // Two missing indices.
        "x = items[]\ny = ?\n",            // Unrelated second error.
    ] {
        let source = format!("{PREFIX}{suffix}");
        let doc = PythonDocument::parse(Text::new(source.as_str()));
        assert!(doc.is_recovered(), "{suffix:?}");
        let error = doc.root().children().next_back().unwrap();
        assert_eq!(error.name(), "⚠", "{suffix:?}");
        assert_eq!(error.range(), PREFIX.len()..source.len(), "{suffix:?}");
    }
}
