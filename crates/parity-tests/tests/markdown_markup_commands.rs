use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, Compartment, EditorSelection, EditorState,
    Extension, History, READ_ONLY, SelectionRange, Transaction,
    language::markdown::{
        MarkdownConfig, MarkdownMarkupCommand, MarkdownNewlineConfig, MarkdownParserConfig,
        delete_markup_backward, insert_newline_continue_markup,
        insert_newline_continue_markup_command, markdown, markdown_keymap_for,
        markdown_with_parser, plan_markdown_markup,
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeLanguage,
        plan_catalog_markdown_markup,
    },
};
use serde_json::{Value, json};

fn catalog_markdown() -> Extension {
    let entry = LanguageDescription::match_name(LANGUAGES, "Markdown", false).unwrap();
    let mut load = entry.catalog_support_load().unwrap().load();
    let Poll::Ready(Ok(support)) =
        Pin::new(&mut load).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected native Markdown support");
    };
    support.extension().unwrap()
}

fn no_keymap() -> MarkdownConfig {
    MarkdownConfig {
        add_keymap: false,
        ..MarkdownConfig::default()
    }
}

#[test]
fn explicit_markup_commands_match_pinned_transactions_without_the_stock_keymap() {
    let mut rows = include_str!("fixtures/markdown_markup_commands.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let captured = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lang-markdown")
        .unwrap();
    for key in ["name", "version", "integrity", "commit"] {
        assert_eq!(captured[key], pin[key]);
    }

    let tight = insert_newline_continue_markup_command(MarkdownNewlineConfig {
        non_tight_lists: false,
    });
    let default = insert_newline_continue_markup_command(MarkdownNewlineConfig::default());
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mode = row["mode"].as_str().unwrap();
        let extension = match mode {
            "stock" => markdown(MarkdownConfig::default()),
            "no-keymap" => markdown(no_keymap()),
            "mounted" => markdown_with_parser(
                no_keymap(),
                MarkdownParserConfig {
                    default_code_language: Some(NativeLanguage::Json),
                    ..MarkdownParserConfig::default()
                },
            ),
            "catalog" => catalog_markdown(),
            "none" => Extension::default(),
            _ => panic!("unknown mode {mode}"),
        };
        let original: Vec<[usize; 2]> = serde_json::from_value(row["selection"].clone()).unwrap();
        let main: usize = serde_json::from_value(row["main"].clone()).unwrap();
        let selection = EditorSelection::new(
            original
                .into_iter()
                .map(|[a, b]| SelectionRange::new(a, b))
                .collect(),
            main,
        )
        .unwrap();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([extension, ALLOW_MULTIPLE_SELECTIONS.of(true)]),
        )
        .unwrap();
        state
            .update(Transaction::default().with_selection(selection.clone()))
            .unwrap();
        let command = if row["command"] == "delete" {
            MarkdownMarkupCommand::DeleteBackward
        } else {
            MarkdownMarkupCommand::Continue
        };
        assert_eq!(
            markdown_keymap_for(&state).is_some(),
            mode == "stock",
            "{name}"
        );
        let bound = if mode == "catalog" {
            plan_catalog_markdown_markup(&state, command)
        } else {
            plan_markdown_markup(&state, command)
        };
        assert_eq!(
            json!(bound.unwrap().is_some()),
            row["bound"],
            "stock binding: {name}"
        );
        let planned = match row["command"].as_str().unwrap() {
            "enter" => insert_newline_continue_markup(&state),
            "tight" => tight(&state),
            "delete" => delete_markup_backward(&state),
            _ => panic!("unknown command: {name}"),
        }
        .unwrap();
        if row["command"] == "enter" {
            let from_factory = default(&state).unwrap();
            assert_eq!(
                planned.as_ref().map(Transaction::changes),
                from_factory.as_ref().map(Transaction::changes),
                "default factory: {name}"
            );
            assert_eq!(
                planned.as_ref().and_then(Transaction::selection),
                from_factory.as_ref().and_then(Transaction::selection),
                "default factory selection: {name}"
            );
        }
        assert_eq!(
            state.text().as_str(),
            source,
            "plan has no side effects: {name}"
        );
        assert_eq!(state.selection(), &selection, "{name}");
        let expected = &row["result"];
        assert_eq!(planned.is_none(), expected.is_null(), "{name}");
        if let Some(transaction) = planned {
            let changes: Vec<_> = transaction
                .changes()
                .changes()
                .map(|(range, insert)| (range.start, range.end, insert))
                .collect();
            assert_eq!(json!(changes), expected["changes"], "{name}");
            assert_eq!(json!(transaction.user_event()), expected["event"], "{name}");
            assert_eq!(
                json!(transaction.scroll_into_view()),
                expected["scroll"],
                "{name}"
            );
            let mut history = History::new(state);
            history.update(transaction, (), |_| (None, ())).unwrap();
            let next = history.state();
            let heads: Vec<_> = next
                .selection()
                .ranges()
                .iter()
                .map(|range| range.head())
                .collect();
            assert_eq!(json!(heads), expected["heads"], "{name}");
            assert_eq!(
                json!(next.selection().main_index()),
                expected["main"],
                "{name}"
            );
            assert_eq!(
                next.text().as_str(),
                expected["text"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(history.undo_depth(), 1, "{name}");
            assert!(history.undo().is_some(), "{name}");
            assert_eq!(history.state().text().as_str(), source, "{name}");
            assert_eq!(history.state().selection(), &selection, "{name}");
        }
    }
}

#[test]
fn an_explicit_command_reads_the_current_snapshot_after_edits_and_removal() {
    let compartment = Compartment::new();
    let mut state =
        EditorState::with_extensions("plain", compartment.of(markdown(no_keymap()))).unwrap();
    let enter = insert_newline_continue_markup_command(MarkdownNewlineConfig::default());
    assert!(enter(&state).unwrap().is_none());

    state
        .update(
            Transaction::new(ChangeSet::single(Change::new(0..5, "- 猫")).unwrap())
                .with_selection(EditorSelection::single(5, 5)),
        )
        .unwrap();
    assert!(
        plan_markdown_markup(&state, MarkdownMarkupCommand::Continue)
            .unwrap()
            .is_none()
    );
    state.update(enter(&state).unwrap().unwrap()).unwrap();
    assert_eq!(state.text().as_str(), "- 猫\n- ");
    assert!(delete_markup_backward(&state).unwrap().is_some());

    state
        .update(
            Transaction::default().with_effects([compartment.reconfigure(Extension::default())]),
        )
        .unwrap();
    assert!(enter(&state).unwrap().is_none());
    assert!(delete_markup_backward(&state).unwrap().is_none());
}

#[test]
fn explicit_commands_keep_native_read_only_and_line_boundary_guards() {
    let check = |mut state: EditorState, at| {
        state
            .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
            .unwrap();
        assert!(insert_newline_continue_markup(&state).unwrap().is_none());
        assert!(delete_markup_backward(&state).unwrap().is_none());
    };
    check(
        EditorState::with_extensions(
            "- 猫",
            Extension::group([markdown(no_keymap()), READ_ONLY.of(true)]),
        )
        .unwrap(),
        2,
    );
    check(
        EditorState::with_extensions("- \r\n- 猫", markdown(no_keymap())).unwrap(),
        3,
    );
}
