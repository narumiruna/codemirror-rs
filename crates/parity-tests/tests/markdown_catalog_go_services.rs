use std::{future::ready, ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, LanguageData, Transaction,
    commands::CommentTokens,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeParser, MarkdownCodeSelection,
            MarkdownConfig, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
            plan_markdown_refresh,
        },
    },
    language_data::{
        CatalogLanguageExt, GoCompletionSource, LANGUAGES, NativeLanguage,
        deferred_catalog_code_languages, go_language,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn inspect(state: &EditorState) -> Value {
    let span = |r: Range<usize>| [r.start, r.end];
    let block = state.text().line(5).unwrap().range;
    let body = state.text().line(6).unwrap().range;
    let at = block.start + "> func ".len();
    let open = block.end - 1;
    let mut caret = state.clone();
    caret
        .update(Transaction::default().with_selection(EditorSelection::single(open, open)))
        .unwrap();
    let bracket = state_bracket_matches(&caret).unwrap();
    json!({
        "fold": foldable_in_state(state, block.start, block.end).map(span),
        "bracket": bracket.first().map(|hit| json!([span(hit.start.clone()), hit.end.clone().map(span), hit.matched])),
        "indent": get_indentation(state, body.start + 2, Default::default(), None).unwrap(),
        "go": go_language().is_active_at(state, at, Assoc::Before),
        "markers": state.language_data_at::<&str>("fenceProbe", at, Assoc::Before),
        "comments": state.language_data_at::<CommentTokens>("commentTokens", at, Assoc::Before)
            .iter().map(|tokens| tokens.line).collect::<Vec<_>>(),
        "autocomplete": state.language_data_at::<GoCompletionSource>("autocomplete", at, Assoc::Before).len(),
    })
}

fn check(state: &EditorState, expected: &Value) {
    let mut expected = expected.clone();
    let step = expected.as_object_mut().unwrap().remove("step").unwrap();
    assert_eq!(inspect(state), expected, "{step}");
}

fn fence(source: &str) -> Range<usize> {
    source.find("```Go").unwrap()..source.rfind("```").unwrap() + 3
}

#[test]
fn published_catalog_go_fence_uses_the_stock_parser_without_installing_go_support() {
    let rows: Vec<Value> = include_str!("fixtures/markdown_catalog_go_services.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let [setup, pending, published, edited] = rows.as_slice() else {
        panic!("expected four fixture rows");
    };
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = setup["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 6);
    let pins = ["packages", "referenceDependencies", "runtimeDependencies"]
        .into_iter()
        .flat_map(|key| manifest[key].as_array().unwrap());
    for (pin, name) in packages.iter().zip([
        "@codemirror/lang-markdown",
        "@codemirror/language-data",
        "@codemirror/lang-go",
        "@codemirror/state",
        "@codemirror/language",
        "@lezer/go",
    ]) {
        assert_eq!(pin["name"], name);
        let want = pins.clone().find(|entry| entry["name"] == name).unwrap();
        for key in ["version", "tarball", "integrity", "commit"] {
            assert_eq!(pin[key], want[key], "{name}: {key}");
        }
    }

    let source = setup["source"].as_str().unwrap();
    let description = LANGUAGES.iter().find(|entry| entry.name == "Go").unwrap();
    let load = description.catalog_support_load().unwrap();
    let config = MarkdownParserConfig {
        code_languages: Some(deferred_catalog_code_languages(None)),
        ..Default::default()
    };
    let open = |parser: MarkdownParserConfig| {
        EditorState::with_extensions(
            source,
            Extension::group([
                markdown_with_parser(
                    MarkdownConfig {
                        complete_html_tags: false,
                        ..Default::default()
                    },
                    parser,
                ),
                bracket_matching(BracketMatchingOptions::default()),
                go_language().data(LanguageData::default().with("fenceProbe", "go").with(
                    "commentTokens",
                    CommentTokens {
                        line: Some("// probe"),
                        block: None,
                    },
                )),
            ]),
        )
        .unwrap()
    };
    assert!(load.support().is_none());
    assert!(config.code_parser("Go").is_none());
    assert!(load.pending_load().is_none());
    let cold = open(config.clone());
    let original = markdown_snapshot(&cold).unwrap();
    assert!(
        original
            .published_markdown_code_parser(&fence(source))
            .is_none()
    );
    assert!(plan_markdown_refresh(&cold).unwrap().is_none());
    check(&cold, pending);

    let attempt = load.pending_load().unwrap();
    assert!(attempt.same_attempt(&load.load()));
    let support = attempt.now_or_never().unwrap().unwrap();
    let stock = MarkdownCodeParser::Go(support.go_language().unwrap().clone());
    assert!(Arc::ptr_eq(&original, &markdown_snapshot(&cold).unwrap()));
    check(&cold, pending);

    let mut state = cold.clone();
    state
        .update(plan_markdown_refresh(&cold).unwrap().unwrap())
        .unwrap();
    assert_eq!(state.text(), cold.text());
    assert_eq!(state.selection(), cold.selection());
    assert!(plan_markdown_refresh(&state).unwrap().is_none());
    check(&state, published);
    assert!(config.code_parser("Go").as_ref() == Some(&stock));
    let check_parser = |state: &EditorState, parser: &MarkdownCodeParser| {
        let snapshot = markdown_snapshot(state).unwrap();
        assert!(
            snapshot.published_markdown_code_parser(&fence(state.text().as_str())) == Some(parser)
        );
    };
    check_parser(&state, &stock);
    let warm = open(config);
    check(&warm, published);
    check_parser(&warm, &stock);

    let retained = state.clone();
    let (from, to, insert): (usize, usize, String) =
        serde_json::from_value(setup["change"].clone()).unwrap();
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(from..to, insert)).unwrap(),
        ))
        .unwrap();
    check(&state, edited);
    check_parser(&state, &stock);
    check(&retained, published);
    check(&cold, pending);
    assert!(
        original
            .published_markdown_code_parser(&fence(source))
            .is_none()
    );

    // Eager selection and a custom load of the bare Go recipe still use the recipe.
    let recipe = MarkdownCodeParser::Native(NativeLanguage::Go);
    let eager = MarkdownParserConfig {
        code_languages: Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
        ..Default::default()
    };
    assert!(eager.code_parser("Go").as_ref() == Some(&recipe));
    check_parser(&open(eager), &recipe);
    let custom = Arc::new(MarkdownCodeLoad::new(description, |_| {
        ready(Ok(NativeLanguage::Go.support()))
    }));
    custom.load().now_or_never().unwrap().unwrap();
    let deferred_recipe = MarkdownParserConfig {
        code_languages: Some(MarkdownCodeLanguages::Deferred {
            resolve: Arc::new(move |info| {
                (info == "Go").then(|| MarkdownCodeSelection::Load(Arc::clone(&custom)))
            }),
            fallback: None,
        }),
        ..Default::default()
    };
    assert!(deferred_recipe.code_parser("Go").as_ref() == Some(&recipe));
    check_parser(&open(deferred_recipe), &recipe);
}
