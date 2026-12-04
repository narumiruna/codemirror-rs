use std::sync::Arc;

use codemirror_rs::{
    Assoc, Compartment, EditorState, Transaction,
    autocomplete::session::StateCompletionSource,
    commands::CommentTokens,
    language_data::{
        CatalogLanguageExt, CloseBracketData, GoCompletionSource, LANGUAGES, LanguageDescription,
        NativeLanguageSupport, attached_language_snapshot,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn load(entry: &LanguageDescription) -> Arc<NativeLanguageSupport> {
    entry
        .catalog_support_load()
        .unwrap()
        .load()
        .now_or_never()
        .unwrap()
        .unwrap()
}

#[test]
fn installed_catalog_metadata_and_parser_switches_replay_the_pin() {
    let mut replay = include_str!("fixtures/language_data_catalog_defaults.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = replay.next().unwrap();
    let triggers: Vec<_> = header["triggers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|trigger| trigger.as_str().unwrap())
        .collect();
    assert_eq!(LANGUAGES.len(), 143);
    let bundles: Vec<_> = LANGUAGES.iter().map(load).collect();
    for (id, support) in bundles.iter().enumerate() {
        assert!(
            bundles[..id]
                .iter()
                .all(|other| !Arc::ptr_eq(support, other))
        );
    }
    let mut differences = Vec::new();
    for (entry, support) in LANGUAGES.iter().zip(&bundles) {
        let expected = replay.next().unwrap();
        let name = entry.name;
        assert_eq!(name, expected["name"]);
        let source = expected["source"].as_str().unwrap();
        let at: usize = serde_json::from_value(expected["at"].clone()).unwrap();
        let state = EditorState::with_extensions(source, support.extension().unwrap()).unwrap();
        let side = Assoc::After;
        let rows = state.language_data_objects(at, side);
        let test = |key| {
            state
                .language_data_at::<fn(&str) -> bool>(key, at, side)
                .into_iter()
                .map(|trigger| {
                    triggers
                        .iter()
                        .map(|text| trigger(text))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let names = state.language_data_at::<&str>("name", at, side);
        let dont_indent = state.language_data_at::<&[&str]>("dontIndentStates", at, side);
        let typo = test("indentOnInut");
        let electric = test("electricInput");
        let extras = (!names.is_empty() || !dont_indent.is_empty() || !typo.is_empty() || !electric.is_empty())
            .then(|| json!({"name": names, "dontIndentStates": dont_indent, "indentOnInut": typo, "electricInput": electric}));
        let data = json!({
            "comments": state.language_data_at::<CommentTokens>("commentTokens", at, side)
                .into_iter().map(|tokens| (tokens.line, tokens.block)).collect::<Vec<_>>(),
            "brackets": state.language_data_at::<CloseBracketData>("closeBrackets", at, side)
                .into_iter().map(|data| (data.brackets, data.before, data.string_prefixes)).collect::<Vec<_>>(),
            "wordChars": state.language_data_at::<&str>("wordChars", at, side),
            "indentOnInput": test("indentOnInput"),
            "extras": extras,
            "completion": rows.iter().filter_map(|row| {
                if row.get::<StateCompletionSource>("autocomplete").is_some()
                    || row.get::<GoCompletionSource>("autocomplete").is_some()
                {
                    Some("function")
                } else {
                    row.get::<&[&str]>("autocomplete").map(|_| "list")
                }
            }).collect::<Vec<_>>(),
        });
        for (key, got) in data.as_object().unwrap() {
            if *got != expected[key] {
                differences.push(format!(
                    "{name} {key}: pinned {}, native {got}",
                    expected[key]
                ));
            }
        }
    }

    let bundle = |name: &str| {
        let entry = LanguageDescription::match_name(LANGUAGES, name, false).unwrap();
        &bundles[LANGUAGES
            .iter()
            .position(|d| std::ptr::eq(d, entry))
            .unwrap()]
    };
    let mut switches = 0;
    for row in replay {
        switches += 1;
        let (from, to) = (row["from"].as_str().unwrap(), row["to"].as_str().unwrap());
        let (a, b) = (bundle(from), bundle(to));
        let slot = Compartment::new();
        let mut state =
            EditorState::with_extensions("x\n", slot.of(a.extension().unwrap())).unwrap();
        let before = attached_language_snapshot(&state).unwrap();
        let before_data = state.language_data_objects(0, Assoc::After);
        state
            .update(Transaction::default().with_effects([slot.reconfigure(b.extension().unwrap())]))
            .unwrap();
        let after = attached_language_snapshot(&state).unwrap();
        let after_data = state.language_data_objects(0, Assoc::After);
        let same_data = match (before_data.last(), after_data.last()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        assert_eq!(after.language_at(0, Assoc::After), Some(b.language()));
        assert_eq!(
            json!(Arc::ptr_eq(&before, &after)),
            row["sameTree"],
            "{from} / {to}"
        );
        if let (Some(a), Some(b)) = (a.stream_data_facet(), b.stream_data_facet()) {
            assert_eq!(json!(a == b), row["sameFacet"], "{from} / {to}");
        } else {
            assert_eq!(
                json!(a.language() == b.language()),
                row["sameLanguage"],
                "{from} / {to}"
            );
        }
        assert_eq!(json!(same_data), row["sameDefaultData"], "{from} / {to}");
    }
    assert_eq!(switches, 10);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
