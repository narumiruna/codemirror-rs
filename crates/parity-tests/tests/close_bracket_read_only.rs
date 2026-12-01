//! Replay `fixtures/close_bracket_read_only.mjs` with `capture_browser_fixture.mjs`
//! and the SHA-512-pinned `@codemirror/autocomplete` archives.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, READ_ONLY, SelectionRange,
    Transaction,
    autocomplete::brackets::{
        CloseBracketConfig, CloseBracketData, delete_bracket_pair, delete_bracket_pair_with,
    },
    language::{LanguageData, language_data_provider},
};
use serde_json::{Value, json};

fn replay(configured: bool) {
    for line in include_str!("fixtures/close_bracket_read_only.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let custom = case["custom"] == true;
        let read_only = case["readOnly"] == true;
        let mut extensions = vec![READ_ONLY.of(read_only), ALLOW_MULTIPLE_SELECTIONS.of(true)];
        let config_reads = Arc::new(AtomicUsize::new(0));
        let brackets: Option<&'static [&'static str]> = custom.then_some(&["<"]);
        if custom && !configured {
            let calls = Arc::clone(&config_reads);
            extensions.push(language_data_provider(move |_, _, _| {
                calls.fetch_add(1, Ordering::Relaxed);
                vec![Arc::new(LanguageData::default().with(
                    "closeBrackets",
                    CloseBracketData {
                        brackets,
                        ..CloseBracketData::default()
                    },
                ))]
            }));
        }
        let config = CloseBracketConfig {
            brackets: brackets.unwrap_or_else(|| CloseBracketConfig::default().brackets),
            ..CloseBracketConfig::default()
        };
        let mut state = EditorState::with_extensions(
            case["source"].as_str().unwrap(),
            Extension::group(extensions),
        )
        .unwrap();
        let heads: Vec<usize> = serde_json::from_value(case["heads"].clone()).unwrap();
        let main: usize = serde_json::from_value(case["main"].clone()).unwrap();
        let selection = EditorSelection::new(
            heads
                .into_iter()
                .map(|head| SelectionRange::new(head, head))
                .collect(),
            main,
        )
        .unwrap();
        state
            .update(Transaction::default().with_selection(selection))
            .unwrap();

        let proposal = if configured {
            delete_bracket_pair_with(&state, config)
        } else {
            delete_bracket_pair(&state)
        }
        .unwrap();
        let handled = proposal.is_some();
        let mut event = None;
        let mut scroll = false;
        if let Some(transaction) = proposal {
            event = transaction.user_event().map(str::to_owned);
            scroll = transaction.scroll_into_view();
            state.update(transaction).unwrap();
        }
        let result_heads: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|range| range.head())
            .collect();
        assert_eq!(
            json!([
                handled,
                event,
                scroll,
                state.text().as_str(),
                result_heads,
                state.selection().main_index()
            ]),
            json!([
                case["handled"],
                case["event"],
                case["scroll"],
                case["text"],
                case["resultHeads"],
                case["resultMain"]
            ]),
            "{} (read-only: {read_only})",
            case["name"],
        );
        if !configured {
            assert_eq!(
                json!(config_reads.load(Ordering::Relaxed)),
                case["configReads"]
            );
        }
    }
}

#[test]
fn bracket_pair_deletion_respects_read_only_before_reading_language_data() {
    replay(false);
}

#[test]
fn configured_bracket_pair_deletion_respects_read_only() {
    replay(true);
}
