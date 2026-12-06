use std::{cmp::Ordering, ops::Range, sync::Arc, time::Duration};

use codemirror_rs::{
    autocomplete::{
        Snippet,
        utf16::{
            Completion, CompletionSourceResult, CompletionSourceSession, CompletionStatus,
            PickedCompletion, completion_source, picked_completion,
        },
    },
    utf16::{
        EditorSelection, EditorState, Extension, TextInput,
        command_keys::{
            CommandKeyContext, CommandKeyDispatcher, CompletionCommitSession,
            SourceCompletionKeyContext, commit_completion_character,
        },
        setup::basic_setup,
        view::{
            EditorView,
            keymap::{KeyEvent, KeyPlatform},
        },
    },
};
use serde_json::{Value, json};

fn option(label: u16, suffix: &str, snippet: Option<Arc<Snippet>>) -> Arc<PickedCompletion> {
    let label: Vec<_> = [label].into_iter().chain(suffix.encode_utf16()).collect();
    Arc::new(PickedCompletion::from(&Completion {
        snippet: snippet.as_ref(),
        ..Completion::new(&label)
    }))
}

fn source(range: Range<usize>, item: Arc<PickedCompletion>, keys: Vec<Vec<u16>>) -> Extension {
    let options = Arc::new([item]);
    completion_source(Arc::new(move |_, _, _| {
        Ok(Some(CompletionSourceResult {
            from: range.start,
            to: Some(range.end),
            options: options.clone(),
            filter: false,
            commit_characters: keys.clone(),
            valid_for: None,
        }))
    }))
}

#[test]
fn fieldless_snippet_picks_only_reset_sources_touched_by_the_transaction() {
    let mut fixture = include_str!("fixtures/completion_fieldless_snippet_utf16.jsonl").lines();
    let pin: Value = serde_json::from_str(fixture.next().unwrap()).unwrap();
    assert_eq!(pin["package"], "@codemirror/autocomplete@6.20.4");
    for line in fixture {
        let row: Value = serde_json::from_str(line).unwrap();
        let route = row["route"].as_str().unwrap();
        let from = row["from"].as_u64().unwrap() as usize;
        let template: Vec<u16> = serde_json::from_value(row["template"].clone()).unwrap();
        let key: Vec<u16> = serde_json::from_value(row["key"].clone()).unwrap();
        let item = option(
            0xd801,
            "snippet",
            Some(Arc::new(Snippet::parse_utf16(&template))),
        );
        let primary = source(from..4, item.clone(), vec![key.clone()]);
        let secondary = source(1..2, option(0xdc01, "other", None), Vec::new());
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[0xd83d, 0xde00, 0xdc00, 120, 0xdc01, 113]),
            EditorSelection::single(4, 4),
            Extension::group([basic_setup(), primary, secondary]),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let mut session =
            CompletionSourceSession::new(view.state(), Default::default(), |_, _| Ordering::Equal)
                .unwrap();
        let opened_at = Duration::from_millis(50);
        let now = if route == "commit" {
            opened_at
        } else {
            Duration::from_millis(125)
        };
        assert!(session.start_completion(Duration::ZERO));
        assert!(session.poll(opened_at).unwrap());
        assert_eq!(session.displayed_rows().len(), 2);
        let update = match route {
            "commit" => commit_completion_character(
                &mut view,
                CompletionCommitSession::Sources(&mut session),
                &key,
                Default::default(),
                KeyPlatform::Linux,
                now,
            )
            .unwrap(),
            "enter" => {
                let routed = CommandKeyDispatcher::new(KeyPlatform::Linux)
                    .dispatch_with_completion_sources(
                        &mut view,
                        "editor",
                        KeyEvent::new("Enter", Default::default()),
                        now,
                        CommandKeyContext::default(),
                        SourceCompletionKeyContext {
                            session: &mut session,
                            opened_at,
                            visible_rows: None,
                        },
                    )
                    .unwrap();
                assert_eq!(json!(routed.key.handled), row["handled"]);
                routed.update
            }
            _ => panic!("unexpected route {route}"),
        }
        .unwrap();
        let [step] = update.transactions() else {
            panic!("expected one pick transaction")
        };
        assert_eq!(
            step.transaction().annotation(picked_completion()),
            Some(item.as_ref())
        );
        assert!(step.transaction().is_user_event("input.complete"));
        assert_eq!(json!(step.selection_set()), row["selectionSet"]);
        assert_eq!(json!(update.doc_changed()), row["docChanged"]);
        assert_eq!(json!(view.state().text().to_units()), row["doc"]);
        assert_eq!(json!(view.state().selection().main().head()), row["head"]);

        session.update(step, now).unwrap();
        assert!(session.is_current(view.state()));
        assert_eq!(row["status"], "active");
        assert_eq!(
            session.status(),
            CompletionStatus::Active,
            "{route} at {from}"
        );
        let rows: Vec<_> = session
            .ready()
            .unwrap()
            .rows()
            .iter()
            .map(|row| &row.item.label)
            .collect();
        assert_eq!(json!(rows), row["rows"], "{route} at {from}");
    }
}
