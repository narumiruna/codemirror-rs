//! Replay the pinned tooltip's pointer picks without a browser or a renderer.

use std::{
    cmp::Ordering,
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionAction, CompletionRequest, CompletionResultWithHooks,
    CompletionSourceConfig, CompletionSourceResult, CompletionSourceSession, CompletionStatus,
    DeferredCompletionSource, PickedCompletion, completion_source_with_hooks,
    deferred_completion_source, picked_completion,
};
use codemirror_state::{
    Transaction,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, READ_ONLY, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;

const INITIAL: &[u16] = &[0xd800, 0xd83d, 0xde00, 0x20, 0x66, 0x21];
const TYPED: &[u16] = &[0xd800, 0xd83d, 0xde00, 0x20, 0x66, 0x6f, 0x21];

fn units(text: &[u16]) -> String {
    text.iter()
        .map(|u| format!("{u:x}"))
        .collect::<Vec<_>>()
        .join(".")
}

fn range(range: Range<usize>) -> String {
    format!("{}:{}", range.start, range.end)
}

fn result(from: usize, item: &Arc<PickedCompletion>, filter: bool) -> CompletionSourceResult {
    CompletionSourceResult {
        from,
        to: None,
        options: Arc::new([item.clone()]),
        filter,
        commit_characters: vec![],
        valid_for: None,
    }
}

#[test]
fn pointer_uses_the_ranked_source_and_the_retained_item() {
    for line in include_str!("fixtures/completion_pointer_utf16.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let [
            name,
            initial,
            disabled,
            keyboard,
            origin,
            replaced,
            consumed,
            edit,
            caret,
            doc,
            event,
            label,
            detail,
            insert,
        ] = line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let shared = name.starts_with("shared-");
        let item = Arc::new(PickedCompletion::from(&Completion {
            detail: Some(&[0xd803]),
            insert: Some(&[0xdc01, 0x50]),
            ..Completion::new(&[0x66, 0xd801])
        }));
        let other = Arc::new(PickedCompletion::from(&Completion::new(&[
            0x66, 0x6f, 0x78,
        ])));
        let target = if matches!(name, "pending" | "stale") {
            &other
        } else {
            &item
        };
        let stable = completion_source_with_hooks(Arc::new({
            let item = item.clone();
            move |_, _, _| {
                let mut hooks = CompletionResultWithHooks::from(result(4, &item, shared));
                if matches!(name, "updated" | "empty-rank") {
                    hooks.update = Some(Arc::new(move |_, range, _| {
                        let replacement =
                            Arc::new(PickedCompletion::from(&Completion::new(&[0x52])));
                        let mut result = result(5, &replacement, name == "empty-rank");
                        result.to = Some(range.end);
                        Some(Arc::new(result.into()))
                    }));
                } else {
                    hooks.result.valid_for =
                        Some(Arc::new(|text, _, _| matches!(text, [0x66] | [0x66, 0x6f])));
                }
                Ok(Some(Arc::new(hooks)))
            }
        }));
        let requests = Arc::new(Mutex::new(Vec::<CompletionRequest>::new()));
        let deferred = deferred_completion_source(DeferredCompletionSource::new(false, {
            let requests = requests.clone();
            move |request| requests.lock().unwrap().push(request)
        }));
        let state = EditorState::new_with_extensions(
            TextInput::Units(INITIAL),
            EditorSelection::single(5, 5),
            Extension::group([stable, deferred, READ_ONLY.of(name == "read-only")]),
        )
        .unwrap();
        let mut view = EditorView::new(state.clone());
        let ms = Duration::from_millis;
        let mut session = CompletionSourceSession::new_with_deferred_sync(
            &state,
            CompletionSourceConfig {
                typing_delay: ms(113),
                ..CompletionSourceConfig::default()
            },
            |_, _| Ordering::Equal,
            ms(23),
            || Duration::ZERO,
        )
        .unwrap();
        assert!(session.start_completion(ms(0)));
        assert!(session.poll(ms(50)).unwrap());
        let request = requests.lock().unwrap().pop().unwrap();
        let second = if shared {
            result(3, &item, false)
        } else {
            result(4, &other, false)
        };
        assert!(
            session
                .resolve_with_hooks_at(&request, Ok(Some(Arc::new(second.into()))), ms(50))
                .unwrap()
        );
        let row = session
            .displayed_rows()
            .iter()
            .find(|row| Arc::ptr_eq(&row.item, target))
            .unwrap()
            .clone();
        assert_eq!(range(row.range.clone()), initial, "{name}");
        if shared {
            assert_eq!(session.displayed_rows().len(), 1);
        }
        if !matches!(name, "early" | "shared-live") {
            let update = view
                .dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: 5..5,
                        insert: TextInput::Units(&[0x6f]),
                    }])),
                    selection: Some(&EditorSelection::single(6, 6)),
                    user_event: Some("input.type"),
                    ..TransactionSpec::default()
                }])
                .unwrap();
            for step in update.transactions() {
                session.update(step, ms(51)).unwrap();
            }
            assert_eq!(session.status(), CompletionStatus::Pending, "{name}");
            assert!(session.ready().is_none(), "{name}");
            assert!(
                session
                    .displayed_rows()
                    .iter()
                    .any(|current| Arc::ptr_eq(current, &row)),
                "{name}"
            );
            assert!(
                session.accept_pointer(&state, &row).unwrap().is_none(),
                "old editor snapshot"
            );
        }
        assert_eq!(
            session.keyboard_ready(ms(51), ms(75)).is_some(),
            keyboard == "1",
            "{name}"
        );
        let picked_at = if name == "empty-rank" {
            assert!(session.poll(ms(164)).unwrap());
            assert!(session.poll(ms(187)).unwrap());
            assert!(session.keyboard_ready(ms(187), ms(75)).is_none(), "{name}");
            ms(187)
        } else {
            ms(51)
        };
        if name == "stale" {
            assert!(session.poll(ms(164)).unwrap());
            let request = requests.lock().unwrap().pop().unwrap();
            assert!(
                session
                    .resolve_with_hooks_at(
                        &request,
                        Ok(Some(Arc::new(result(4, &other, false).into()))),
                        ms(164)
                    )
                    .unwrap()
            );
            let new = session
                .displayed_rows()
                .iter()
                .find(|new| Arc::ptr_eq(&new.item, target))
                .unwrap();
            assert_eq!(range(new.range.clone()), origin);
            assert!(!Arc::ptr_eq(new, &row));
            assert!(session.accept_pointer(view.state(), new).unwrap().is_some());
        }
        assert_eq!(session.ready().is_none(), disabled == "1", "{name}");
        assert_eq!(
            !session
                .displayed_rows()
                .iter()
                .any(|current| Arc::ptr_eq(current, &row)),
            replaced == "1",
            "{name}"
        );
        assert_eq!(
            consumed == "1",
            replaced == "0",
            "the pinned listener consumes even a rejected click"
        );

        let current = view.state().clone();
        // The pinned pointer listener does not check readOnly. Native picks do,
        // as in the byte session and the raw UTF-16 ready session.
        if edit == "-" || name == "read-only" {
            assert!(
                session
                    .accept_pointer_with_action(&current, &row, &[], |_| panic!(
                        "ineligible row: {name}"
                    ))
                    .unwrap()
                    .is_none(),
                "{name}"
            );
            assert_eq!(
                view.state()
                    .slice_doc(0..view.state().text().len())
                    .unwrap(),
                TYPED,
                "{name}"
            );
            if name != "read-only" {
                assert_eq!(units(TYPED), doc);
            }
            continue;
        }

        let candidate = if name == "updated" {
            session
                .accept_pointer_with_action(
                    &current,
                    &row,
                    &[Transaction::time_annotation().of(51)],
                    |displayed| {
                        assert!(std::ptr::eq(displayed, row.as_ref()));
                        Ok(CompletionAction::Text)
                    },
                )
                .unwrap()
                .unwrap()
        } else {
            session.accept_pointer(&current, &row).unwrap().unwrap()
        };
        let plan = candidate.plan();
        let pick = plan.annotation(picked_completion()).unwrap();
        assert_eq!(pick, target.as_ref(), "{name}");
        assert_eq!(units(&pick.label), label, "{name}");
        assert_eq!(units(pick.detail.as_deref().unwrap()), detail, "{name}");
        assert_eq!(units(pick.insert.as_deref().unwrap()), insert, "{name}");
        assert!(plan.is_user_event(event));
        assert!(plan.scroll_into_view);
        assert_eq!(
            plan.changes
                .desc()
                .changed_ranges()
                .map(|(old, _)| range(old))
                .collect::<Vec<_>>(),
            [edit]
        );
        assert_eq!(edit, origin, "the pin uses the current origin range");
        if name == "updated" {
            assert_eq!(plan.annotation(Transaction::time_annotation()), Some(&51));
        }
        let update = view.dispatch_prepared(candidate).unwrap();
        for step in update.transactions() {
            session.update(step, picked_at).unwrap();
        }
        assert_eq!(
            view.state().selection().main().head().to_string(),
            caret,
            "{name}"
        );
        let text = view
            .state()
            .slice_doc(0..view.state().text().len())
            .unwrap();
        assert_eq!(units(&text), doc, "{name}");
        assert!(session.displayed_rows().is_empty());
    }
}
