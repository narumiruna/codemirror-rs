use super::{
    BASE, Completion, CompletionRequest, CompletionSourceConfig, CompletionSourceResult,
    CompletionSourceSession, DeferredCompletionSource, Duration, EditError, EditorSelection,
    EditorView, Extension, Inbox, MatchMode, Ordering, Replay, TextInput, TransactionChanges,
    TransactionSpec, deferred_completion_source, doc, initial_state, joined, rows, units,
};
use codemirror_autocomplete::autocomplete::utf16::CompletionResultWithHooks;
use codemirror_state::utf16::ChangeSpec;
use std::{collections::HashSet, sync::Arc};

fn source(id: usize, host: &Inbox) -> Extension {
    let host = Arc::downgrade(host);
    deferred_completion_source(DeferredCompletionSource::new(false, move |request| {
        let host = host.upgrade().unwrap();
        let mut host = host.lock().unwrap();
        let event = format!(
            "call:{}:{id}:{}:{}:{}:{}",
            host.requests.len(),
            host.now,
            request.position(),
            u8::from(request.explicit()),
            doc(request.state())
        );
        host.events.push(event);
        host.requests.push(request);
    }))
}

fn reply(name: &str, id: usize, index: usize, host: &Inbox) -> Arc<CompletionResultWithHooks> {
    let tag = format!("{id}:{index}");
    let mapped = name == "last-settles";
    let valid = !(mapped || name.starts_with("disabled-") && id == 0);
    let label = [BASE, &[0xdc01, 0xd810 + id as u16]].concat();
    let mut result: CompletionResultWithHooks = CompletionSourceResult {
        from: 2,
        to: None,
        options: Arc::new([Arc::new((&Completion::new(&label)).into())]),
        filter: true,
        commit_characters: vec![],
        valid_for: Some(Arc::new({
            let host = host.clone();
            let tag = tag.clone();
            move |text, range, state| {
                host.lock().unwrap().events.push(format!(
                    "valid:{tag}:{}:{}:{}:{}",
                    range.start,
                    range.end,
                    state.selection().main().head(),
                    units(text)
                ));
                valid
            }
        })),
    }
    .into();
    if mapped {
        result.map = Some(Arc::new({
            let host = host.clone();
            let tag = tag.clone();
            move |current, changes| {
                host.lock().unwrap().events.push(format!(
                    "map:{tag}:{}:{}",
                    changes.length(),
                    changes.new_length()
                ));
                let mut result = (**current).clone();
                let mut label = result.result.options[0].label.clone();
                label.push(0xd820);
                result.result.options = Arc::new([Arc::new((&Completion::new(&label)).into())]);
                Some(Arc::new(result))
            }
        }));
        result.update = Some(Arc::new({
            let host = host.clone();
            move |current, range, cx| {
                host.lock().unwrap().events.push(format!(
                    "update:{tag}:{}:{}:{}:{}:{}",
                    range.start,
                    range.end,
                    cx.position,
                    u8::from(cx.explicit),
                    doc(cx.state)
                ));
                let mut result = (**current).clone();
                result.result.from = range.start;
                result.result.to = Some(range.end);
                Some(Arc::new(result))
            }
        }));
    }
    Arc::new(result)
}

fn drive(replay: &mut Replay, at: u64) {
    let now = Duration::from_millis(at);
    while let Some(due) = replay.session.deadline().filter(|&due| due <= now) {
        replay.host.lock().unwrap().now = due.as_millis().try_into().unwrap();
        assert!(replay.session.poll(due).unwrap());
    }
    assert!(!replay.session.poll(now).unwrap());
    replay.host.lock().unwrap().now = at;
}

fn act(
    replay: &mut Replay,
    at: u64,
    action: &str,
    arg: &str,
    provider: impl FnOnce(usize) -> usize,
    name: &str,
    delivered: &mut HashSet<usize>,
) {
    let now = Duration::from_millis(at);
    let pos = replay.view.state().selection().main().head();
    match action {
        "poll" => (),
        "start" => assert!(replay.session.start_completion(now)),
        "close" => assert!(replay.session.close_completion_at(now)),
        "move" => replay.dispatch(
            TransactionSpec {
                selection: Some(&EditorSelection::single(2, 2)),
                ..TransactionSpec::default()
            },
            now,
        ),
        "back-steps" => {
            for _ in 0..arg.parse::<usize>().unwrap() {
                replay.dispatch(
                    TransactionSpec {
                        selection: Some(&EditorSelection::single(pos, pos)),
                        user_event: Some("delete.backward"),
                        ..TransactionSpec::default()
                    },
                    now,
                );
            }
        }
        "type" => replay.dispatch(
            TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: pos..pos,
                    insert: TextInput::Units(&[u16::from_str_radix(arg, 16).unwrap()]),
                }])),
                selection: Some(&EditorSelection::single(pos + 1, pos + 1)),
                user_event: Some("input.type"),
                ..TransactionSpec::default()
            },
            now,
        ),
        "miss" | "reply" => {
            let index = arg.parse::<usize>().unwrap();
            let request: CompletionRequest = {
                let mut host = replay.host.lock().unwrap();
                let request = host.requests[index].clone();
                host.events
                    .push(format!("reply:{index}:{}", u8::from(request.aborted())));
                request
            };
            let result =
                (action == "reply").then(|| reply(name, provider(index), index, &replay.host));
            assert_eq!(
                replay.session.resolve_with_hooks(&request, Ok(result)),
                Ok(!request.aborted())
            );
            assert!(delivered.insert(index));
            // A buffered reply is already settled, including for duplicate errors.
            assert_eq!(
                replay
                    .session
                    .resolve(&request, Err(EditError::InvalidRange)),
                Ok(false)
            );
        }
        _ => panic!("unexpected action: {action}"),
    }
}

#[test]
fn replay_pinned_shared_publication() {
    let mut replay = None;
    let mut delivered = HashSet::new();
    let mut name = "";
    let mut count = 0;
    for line in include_str!("../fixtures/completion_sync_time_utf16.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields[0] == "case" {
            name = fields[1];
            count = fields[3].parse().unwrap();
            let host = Inbox::default();
            let clock = Arc::downgrade(&host);
            let state = initial_state(Extension::group((0..count).map(|id| source(id, &host))));
            let session = CompletionSourceSession::new_with_deferred_sync(
                &state,
                CompletionSourceConfig {
                    match_mode: MatchMode::Strict,
                    typing_delay: Duration::from_millis(117),
                    ..CompletionSourceConfig::default()
                },
                |_, _| Ordering::Equal,
                Duration::from_millis(fields[2].parse().unwrap()),
                move || Duration::from_millis(clock.upgrade().unwrap().lock().unwrap().now),
            )
            .unwrap();
            replay = Some(Replay {
                host,
                view: EditorView::new(state),
                session,
            });
            delivered.clear();
            continue;
        }
        let &[
            at,
            action,
            arg,
            query_due,
            publication_due,
            status,
            list,
            caret,
            text,
            expected_rows,
            events,
        ] = fields.as_slice()
        else {
            panic!("bad fixture row: {line}");
        };
        let replay = replay.as_mut().unwrap();
        let at = at.parse().unwrap();
        let requests = replay.host.lock().unwrap().requests.clone();
        let previously_aborted = requests
            .iter()
            .map(CompletionRequest::aborted)
            .collect::<Vec<_>>();
        drive(replay, at);
        act(
            replay,
            at,
            action,
            arg,
            |index| if index < count { index } else { 0 },
            name,
            &mut delivered,
        );
        let mut host = replay.host.lock().unwrap();
        for (index, request) in requests.iter().enumerate() {
            if request.aborted() && !previously_aborted[index] {
                host.events.push(format!("abort:{index}:{at}"));
            }
        }
        let state = replay.view.state();
        let ready = replay.session.ready();
        assert!(ready.is_none_or(|ready| ready.is_open_for(state)));
        let due = [query_due, publication_due]
            .into_iter()
            .filter_map(|s| s.parse().ok().map(Duration::from_millis))
            .min();
        let message = format!("{name}: {at} {action} {arg}");
        assert_eq!(replay.session.deadline(), due, "{message}");
        assert_eq!(
            format!("{:?}", replay.session.status()).to_lowercase(),
            status,
            "{message}"
        );
        assert_eq!(ready.is_some(), list == "ready", "{message}");
        assert_eq!(
            state.selection().main().head().to_string(),
            caret,
            "{message}"
        );
        assert_eq!(doc(state), text, "{message}");
        assert_eq!(rows(ready), expected_rows, "{message}");
        if list == "disabled" {
            assert!(!replay.session.move_selection(true), "{message}");
        }
        assert_eq!(joined(host.events.drain(..), ","), events, "{message}");
    }
}
