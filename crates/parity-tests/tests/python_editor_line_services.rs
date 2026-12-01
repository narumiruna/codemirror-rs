//! Default Python indentation and folds from `fixtures/python_editor_line_services.mjs`.

use std::sync::LazyLock;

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
use serde_json::Value;

type Line = (usize, usize, Option<usize>, Option<[usize; 2]>);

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

fn replay(mut check: impl FnMut(&str, &EditorState, &PythonDocument, &[Line])) {
    let mut source = String::new();
    let mut state = EditorState::new("");
    for row in include_str!("fixtures/python_editor_line_services.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        if let Some(raw) = row["source"].as_str() {
            source = raw.to_owned();
            state = EditorState::with_extensions(raw, PYTHON.clone()).unwrap();
        } else {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["change"].clone()).unwrap();
            source.replace_range(from..to, &insert);
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
        }
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Python(attached) = snapshot.syntax() else {
            panic!("expected attached Python syntax");
        };
        let fresh = PythonDocument::parse(Text::new(source.as_str()));
        assert_eq!(state.text().as_str(), source, "{name}");
        for doc in [attached, &fresh] {
            assert_eq!(doc.text().as_str(), source, "{name}");
            assert!(!doc.is_recovered(), "{name}");
        }
        let lines: Vec<Line> = serde_json::from_value(row["lines"].clone()).unwrap();
        check(name, &state, &fresh, &lines);
    }
}

#[test]
fn indentation_uses_logical_editor_lines() {
    let settings = StreamSettings {
        indent_unit: 4,
        ..StreamSettings::default()
    };
    let options = IndentOptions::default();
    replay(|name, state, fresh, lines| {
        for &(from, _, expected, _) in lines {
            assert_eq!(
                fresh.indentation(from, settings, options),
                expected,
                "fresh indentation: {name} at byte {from}"
            );
            assert_eq!(
                get_indentation(state, from, options, None).unwrap(),
                expected,
                "attached indentation: {name} at byte {from}"
            );
        }
    });
}

#[test]
fn multiline_strings_fold_from_the_end_of_the_logical_opening_line() {
    replay(|name, state, fresh, lines| {
        for &(from, to, _, expected) in lines {
            let expected = expected.map(|[start, end]| start..end);
            assert_eq!(
                fresh.foldable(from, to),
                expected,
                "fresh fold: {name} at bytes {from}..{to}"
            );
            assert_eq!(
                foldable_in_state(state, from, to),
                expected,
                "attached fold: {name} at bytes {from}..{to}"
            );
        }
    });
}
