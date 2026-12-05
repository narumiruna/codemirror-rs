use std::sync::Arc;

use codemirror_rs::{
    Assoc, Compartment, EditorState, Extension, Transaction,
    autocomplete::session::StateCompletionSource,
    commands::CommentTokens,
    language::LanguageData,
    language_data::{
        CatalogLanguageExt, CloseBracketData, GoCompletionSource, LANGUAGES, NativeLanguage,
        attached_language_snapshot,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn data(state: &EditorState, position: usize, language: NativeLanguage) -> Value {
    let side = Assoc::After;
    let source = state.language_data_objects(position, side);
    json!({
        "active": attached_language_snapshot(state)
            .is_some_and(|snapshot| snapshot.root_language() == language),
        "comments": state.language_data_at::<CommentTokens>("commentTokens", position, side)
            .into_iter().map(|tokens| (tokens.line, tokens.block)).collect::<Vec<_>>(),
        "brackets": state.language_data_at::<CloseBracketData>("closeBrackets", position, side)
            .into_iter().map(|data| (data.brackets, data.before, data.string_prefixes)).collect::<Vec<_>>(),
        "wordChars": state.language_data_at::<&str>("wordChars", position, side),
        "triggers": state.language_data_at::<fn(&str) -> bool>("indentOnInput", position, side)
            .into_iter().map(|test| [" ]", " }", " end", "x"].map(test)).collect::<Vec<_>>(),
        "completion": source.iter().filter_map(|row| {
            if row.get::<StateCompletionSource>("autocomplete").is_some()
                || row.get::<GoCompletionSource>("autocomplete").is_some()
            {
                Some("function")
            } else {
                row.get::<&[&str]>("autocomplete").map(|_| "list")
            }
        }).collect::<Vec<_>>(),
    })
}

#[test]
fn install_and_replace_catalog_support_without_switching_the_parser() {
    let fixture: Vec<Value> = include_str!("fixtures/language_data_catalog_components.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(fixture.len(), LANGUAGES.len());
    let mut differences = Vec::new();
    let mut loaded = Vec::new();
    for (description, row) in LANGUAGES.iter().zip(fixture) {
        let name = description.name;
        assert_eq!(name, row["name"]);
        let source = row["source"].as_str().unwrap();
        let position = row["at"].as_u64().unwrap() as usize;
        let bundle = description
            .catalog_support_load()
            .unwrap()
            .load()
            .now_or_never()
            .unwrap()
            .unwrap();
        let language = bundle.language();
        let parser = bundle.language_extension().unwrap();
        let support = bundle.support_extension().unwrap();
        let installation = bundle.extension().unwrap();
        let facet = bundle.catalog_data_facet().unwrap();
        let info = bundle.catalog_language_info().unwrap();
        assert_eq!(info.name, row["parserName"], "{name} parser name");
        assert_eq!(
            info.allows_nesting, row["allowsNesting"],
            "{name} nesting flag"
        );
        let mut language_group = name;
        let mut facet_group = name;
        for (
            previous_name,
            previous_bundle,
            previous_parser,
            previous_facet,
            previous_support,
            previous_installation,
        ) in loaded.iter().rev()
        {
            assert!(
                !support.same_identity(previous_support),
                "{name} and {previous_name} share the support group"
            );
            assert!(
                !installation.same_identity(previous_installation),
                "{name} and {previous_name} share the combined installation"
            );
            assert!(
                !Arc::ptr_eq(&bundle, previous_bundle),
                "{name} and {previous_name} share loaded support"
            );
            if parser.same_identity(previous_parser) {
                language_group = *previous_name;
                let mut state = EditorState::with_extensions(
                    source,
                    Extension::group([previous_installation.clone(), installation.clone()]),
                )
                .unwrap();
                let shared = attached_language_snapshot(&state).unwrap();
                state
                    .update(
                        Transaction::default().with_effects([installation.clone().reconfigure()]),
                    )
                    .unwrap();
                assert!(Arc::ptr_eq(
                    &shared,
                    &attached_language_snapshot(&state).unwrap()
                ));
            }
            if facet == *previous_facet {
                facet_group = *previous_name;
            }
        }
        assert_eq!(
            language_group, row["languageGroup"],
            "{name} parser identity"
        );
        assert_eq!(facet_group, row["facetGroup"], "{name} facet identity");
        assert!(
            parser.same_identity(&bundle.language_extension().unwrap()),
            "{name} parser is not cached"
        );
        assert!(
            support.same_identity(&bundle.support_extension().unwrap()),
            "{name} support is not cached"
        );
        assert!(
            installation.same_identity(&bundle.extension().unwrap()),
            "{name} installation is not cached"
        );
        loaded.push((
            name,
            Arc::clone(&bundle),
            parser.clone(),
            facet,
            support,
            installation,
        ));
        let with_data = EditorState::with_extensions(
            source,
            Extension::group([
                parser.clone(),
                facet.of(LanguageData::default().with("catalogFacet", name)),
            ]),
        )
        .unwrap();
        let facet_at = [Assoc::Before, Assoc::After].map(|side| {
            (0..=source.len())
                .map(|pos| {
                    with_data
                        .language_data_at::<&str>("catalogFacet", pos, side)
                        .contains(&name)
                })
                .collect::<Vec<_>>()
        });
        let facet_at = json!(facet_at);
        if facet_at != row["facetAt"] {
            differences.push(format!(
                "{name} facetAt: pinned {}, native {facet_at}",
                row["facetAt"]
            ));
        }
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([parser, slot.of(Extension::default())]),
        )
        .unwrap();
        let first = attached_language_snapshot(&state).unwrap();
        let parser_only = data(&state, position, language);
        let support_only =
            EditorState::with_extensions(source, bundle.support_extension().unwrap()).unwrap();
        assert!(
            attached_language_snapshot(&support_only).is_none(),
            "{name} support selects a parser"
        );
        let support_only = data(&support_only, position, language);
        let support_twice = Extension::group([
            bundle.support_extension().unwrap(),
            bundle.support_extension().unwrap(),
        ]);
        state
            .update(Transaction::default().with_effects([slot.reconfigure(support_twice)]))
            .unwrap();
        let combined = data(&state, position, language);
        assert!(
            Arc::ptr_eq(&first, &attached_language_snapshot(&state).unwrap()),
            "{name} support changed the tree"
        );
        let full = EditorState::with_extensions(source, bundle.extension().unwrap()).unwrap();
        assert_eq!(
            data(&full, position, language),
            combined,
            "{name} recomposed bundle"
        );
        state
            .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
            .unwrap();
        assert!(
            Arc::ptr_eq(&first, &attached_language_snapshot(&state).unwrap()),
            "{name} support removal changed the tree"
        );
        assert_eq!(
            data(&state, position, language),
            parser_only,
            "{name} support removal changed its metadata"
        );
        for (key, actual) in [
            ("parserOnly", parser_only),
            ("supportOnly", support_only),
            ("combined", combined),
        ] {
            if actual != row[key] {
                differences.push(format!(
                    "{name} {key}: pinned {}, native {actual}",
                    row[key]
                ));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
