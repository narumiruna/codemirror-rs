//! Replay the loaded JSX/TSX facet with the SHA-512-verified npm archives.
//! Regenerate with `fixtures/markdown_catalog_jsx_data.mjs`.

use std::sync::Arc;

use codemirror_rs::{
    Assoc, Compartment, EditorState, Extension, LanguageData, Transaction,
    commands::CommentTokens,
    language::{
        javascript::JavascriptOptions,
        markdown::{
            MarkdownConfig, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
            plan_markdown_refresh,
        },
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, NativeLanguage, ScriptCompletionSource,
        deferred_catalog_code_languages,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn comments<'a>(tokens: impl IntoIterator<Item = CommentTokens<'a>>) -> Value {
    json!(
        tokens
            .into_iter()
            .map(|tokens| {
                let (open, close) = tokens
                    .block
                    .map_or((None, None), |(open, close)| (Some(open), Some(close)));
                (tokens.line, open, close)
            })
            .collect::<Vec<_>>()
    )
}

fn check(state: &EditorState, row: &Value, pending: bool, marked: bool) {
    let snapshot = markdown_snapshot(state).unwrap();
    let child = NativeLanguage::Javascript(JavascriptOptions {
        jsx: true,
        typescript: row["name"] == "TSX",
    });
    for probe in row["probes"].as_array().unwrap() {
        let at = probe[0].as_u64().unwrap() as usize;
        for (side, want) in [(Assoc::Before, &probe[1]), (Assoc::After, &probe[2])] {
            let site = format!("{} {} at byte {at} {side:?}", row["name"], row["mode"]);
            let expected_comments = if pending {
                json!([[null, "<!--", "-->"]])
            } else {
                want[2].clone()
            };
            assert_eq!(
                comments(state.language_data_at::<CommentTokens>("commentTokens", at, side)),
                expected_comments,
                "configured comments: {site}",
            );
            assert_eq!(
                snapshot.markdown_language_presence_at(at, side) == Some(child),
                !pending && want[0].as_bool().unwrap(),
                "presence: {site}",
            );
            let markers = state.language_data_at::<&str>("fenceProbe", at, side);
            assert_eq!(
                json!(markers),
                if marked { want[1].clone() } else { json!([]) },
                "loaded root facet: {site}",
            );
            assert_eq!(
                json!(
                    state
                        .language_data_at::<ScriptCompletionSource>("autocomplete", at, side)
                        .len()
                ),
                want[3],
                "uninstalled child support: {site}",
            );
            assert_eq!(
                comments(
                    snapshot
                        .data_at(at, side)
                        .iter()
                        .filter_map(|data| { data.get::<CommentTokens>("commentTokens").copied() })
                ),
                expected_comments,
                "snapshot defaults: {site}",
            );
        }
    }
}

#[test]
fn deferred_catalog_jsx_fences_resolve_sublanguage_in_host_coordinates() {
    let host = markdown_with_parser(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownParserConfig {
            code_languages: Some(deferred_catalog_code_languages(None)),
            ..Default::default()
        },
    );
    let mut marker = Extension::default();
    for line in include_str!("fixtures/markdown_catalog_jsx_data.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let open = |extra| {
            EditorState::with_extensions(source, Extension::group([host.clone(), extra])).unwrap()
        };
        if row["mode"] == "flat" {
            let description = LANGUAGES.iter().find(|entry| entry.name == name).unwrap();
            let load = description.catalog_support_load().unwrap();
            assert!(load.pending_load().is_none());
            let slot = Compartment::new();
            let cold = open(slot.of(Extension::default()));
            let original = markdown_snapshot(&cold).unwrap();
            assert!(plan_markdown_refresh(&cold).unwrap().is_none());
            let support = load
                .pending_load()
                .unwrap()
                .now_or_never()
                .unwrap()
                .unwrap();
            marker = support
                .catalog_data_facet()
                .unwrap()
                .of(LanguageData::default().with("fenceProbe", description.name));
            let mut state = cold.clone();
            state
                .update(plan_markdown_refresh(&cold).unwrap().unwrap())
                .unwrap();
            let published = markdown_snapshot(&state).unwrap();
            assert!(!Arc::ptr_eq(&published, &original));
            check(&state, &row, false, false);
            state
                .update(Transaction::default().with_effects([slot.reconfigure(marker.clone())]))
                .unwrap();
            assert!(Arc::ptr_eq(&published, &markdown_snapshot(&state).unwrap()));
            let retained = state.clone();
            state
                .update(
                    Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
                )
                .unwrap();
            assert!(Arc::ptr_eq(&published, &markdown_snapshot(&state).unwrap()));
            check(&retained, &row, false, true);
            check(&state, &row, false, false);
            check(&cold, &row, true, false);
            assert!(Arc::ptr_eq(&original, &markdown_snapshot(&cold).unwrap()));
        }
        let warm = open(marker.clone());
        check(&warm, &row, false, true);
        if row["mode"] == "utf16" {
            let snapshot = markdown_snapshot(&warm).unwrap();
            let emoji = source.find('😀').unwrap();
            for at in [emoji + 1, emoji + '😀'.len_utf8() + 1] {
                for side in [Assoc::Before, Assoc::After] {
                    assert!(
                        warm.language_data_at::<&str>("fenceProbe", at, side)
                            .is_empty()
                    );
                    assert!(snapshot.data_at(at, side).is_empty());
                }
            }
        }
    }
}
