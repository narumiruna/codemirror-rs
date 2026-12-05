use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, LanguageData, Transaction,
    commands::CommentTokens,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownConfig, MarkdownParserConfig, markdown_snapshot,
        markdown_with_parser, plan_markdown_refresh,
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, NativeLanguage, ScriptCompletionSource,
        deferred_catalog_code_languages,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn check(state: &EditorState, row: &Value) {
    let snapshot = markdown_snapshot(state).unwrap();
    for probe in row["probes"].as_array().unwrap() {
        let at: usize = serde_json::from_value(probe[0].clone()).unwrap();
        for (side, want) in [(Assoc::Before, &probe[1]), (Assoc::After, &probe[2])] {
            let active =
                snapshot.markdown_language_presence_at(at, side) == Some(NativeLanguage::Python);
            let markers = state.language_data_at::<&str>("fenceProbe", at, side);
            let comments: Vec<_> = state
                .language_data_at::<CommentTokens>("commentTokens", at, side)
                .into_iter()
                .map(|tokens| tokens.line)
                .collect();
            let autocomplete = state
                .language_data_at::<ScriptCompletionSource>("autocomplete", at, side)
                .len();
            assert_eq!(
                json!([active, markers, comments, autocomplete]),
                *want,
                "{} at byte {at} {side:?}",
                row["step"]
            );
        }
    }
}

#[test]
fn published_python_fence_reads_its_catalog_root_facet_without_installing_support() {
    let rows: Vec<Value> = include_str!("fixtures/markdown_catalog_python_data.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let [setup, pending, published, configured, edited, cleared] = rows.as_slice() else {
        panic!("expected six fixture rows");
    };
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = setup["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 3);
    for (pin, (name, version)) in packages.iter().zip([
        ("@codemirror/lang-markdown", "6.5.2"),
        ("@codemirror/language-data", "6.5.2"),
        ("@codemirror/lang-python", "6.2.1"),
    ]) {
        assert_eq!(pin["name"], name);
        assert_eq!(pin["version"], version);
        let want = manifest["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap();
        for key in ["version", "tarball", "integrity", "commit"] {
            assert_eq!(pin[key], want[key], "{name}: {key}");
        }
    }
    let load = LANGUAGES
        .iter()
        .find(|entry| entry.name == "Python")
        .unwrap()
        .catalog_support_load()
        .unwrap();
    assert!(load.pending_load().is_none());
    let source = setup["source"].as_str().unwrap();
    let host = |code_languages| {
        markdown_with_parser(
            MarkdownConfig {
                complete_html_tags: false,
                ..Default::default()
            },
            MarkdownParserConfig {
                code_languages: Some(code_languages),
                ..Default::default()
            },
        )
    };
    let markdown = host(deferred_catalog_code_languages(None));
    let slot = Compartment::new();
    let open = |host, extra| {
        EditorState::with_extensions(source, Extension::group([host, extra])).unwrap()
    };
    let cold = open(markdown.clone(), slot.of(Extension::default()));
    let original = markdown_snapshot(&cold).unwrap();
    assert!(plan_markdown_refresh(&cold).unwrap().is_none());
    assert!(load.support().is_none());
    let attempt = load.pending_load().unwrap();
    assert!(attempt.same_attempt(&load.load()));
    let support = attempt.now_or_never().unwrap().unwrap();
    let facet = support.catalog_data_facet().unwrap();
    check(&cold, pending);

    let mut state = cold.clone();
    state
        .update(plan_markdown_refresh(&cold).unwrap().unwrap())
        .unwrap();
    assert_eq!(state.text(), cold.text());
    assert_eq!(state.selection(), cold.selection());
    assert!(plan_markdown_refresh(&state).unwrap().is_none());
    let snapshot = markdown_snapshot(&state).unwrap();
    assert!(!Arc::ptr_eq(&snapshot, &original));
    check(&state, published);

    let marker = facet.of(LanguageData::default().with("fenceProbe", "python").with(
        "commentTokens",
        CommentTokens {
            line: Some("# probe"),
            block: None,
        },
    ));
    state
        .update(Transaction::default().with_effects([slot.reconfigure(marker.clone())]))
        .unwrap();
    assert!(Arc::ptr_eq(&snapshot, &markdown_snapshot(&state).unwrap()));
    check(&state, configured);
    let warm = open(markdown, marker.clone());
    check(&warm, configured);
    let at = source.find("greet").unwrap();
    for doc in [&snapshot, &markdown_snapshot(&warm).unwrap()] {
        let rows = doc.data_at(at, Assoc::After);
        assert_eq!(rows.len(), 1);
        assert!(Arc::ptr_eq(&rows[0], facet.base().unwrap()));
    }
    for at in [
        source.find('猫').unwrap() + 1,
        source.find("():\r\n").unwrap() + "():\r".len(),
    ] {
        for side in [Assoc::Before, Assoc::After] {
            assert_eq!(snapshot.markdown_language_presence_at(at, side), None);
            assert!(
                state
                    .language_data_at::<&str>("fenceProbe", at, side)
                    .is_empty()
            );
        }
    }

    let retained = state.clone();
    state
        .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
        .unwrap();
    assert!(Arc::ptr_eq(&snapshot, &markdown_snapshot(&state).unwrap()));
    check(&state, cleared);
    let mut changed = retained.clone();
    let (from, to, insert): (usize, usize, String) =
        serde_json::from_value(setup["change"].clone()).unwrap();
    changed
        .update(Transaction::new(
            ChangeSet::single(Change::new(from..to, insert)).unwrap(),
        ))
        .unwrap();
    check(&changed, edited);
    check(&retained, configured);
    check(&cold, pending);
    assert!(Arc::ptr_eq(&original, &markdown_snapshot(&cold).unwrap()));

    // The eager catalog still selects a recipe rather than using the loaded facet.
    let eager = open(
        host(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
        marker,
    );
    assert!(
        eager
            .language_data_at::<&str>("fenceProbe", at, Assoc::After)
            .is_empty()
    );
    assert_eq!(
        eager.language_data_at::<CommentTokens>("commentTokens", at, Assoc::After)[0].line,
        Some("#")
    );
}
