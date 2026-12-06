use super::{BASE, doc, initial_state, joined, units};
use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionRequest, CompletionResultWithHooks, CompletionSourceConfig,
    CompletionSourceResult, CompletionSourceSession, DeferredCompletionSource, MatchMode,
    PickedCompletion, completion_source, completion_source_with_hooks, deferred_completion_source,
    set_selected_completion,
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, Extension, TextInput, TransactionChanges,
    TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use std::{
    cmp::Ordering,
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Host {
    now: u64,
    calls: usize,
    pending: Vec<(usize, usize, CompletionRequest)>,
    events: Vec<String>,
}

type Inbox = Arc<Mutex<Host>>;

impl Host {
    fn call(&mut self, id: usize, state: &EditorState, pos: usize, explicit: bool) -> usize {
        let call = self.calls;
        self.calls += 1;
        self.events.push(format!(
            "call:{id}:{call}:{}:{pos}:{}:{}",
            self.now,
            u8::from(explicit),
            doc(state)
        ));
        call
    }
}

fn result(
    host: &Inbox,
    name: &str,
    id: usize,
    call: usize,
    kind: char,
) -> CompletionResultWithHooks {
    let label = [BASE, &[0xdc01, 0xdc01, 0xd810 + id as u16]].concat();
    let option = Completion {
        insert: Some(&[0x49, 0xd802]),
        display_label: (kind != 'b').then_some(&[0x4c, 0xd811, 0xdc11]),
        ..Completion::new(&label)
    };
    let stock_selection = kind == 'b' && name.starts_with("selection-");
    let options: Arc<[Arc<PickedCompletion>]> = if stock_selection {
        [
            &[0xdc02, 0x61][..],
            &[0xdc01, 0xdc01, 0x62],
            &[0xdc01, 0xdc01, 0x63],
        ]
        .into_iter()
        .zip(0xd803..)
        .map(|(tail, insert)| {
            Arc::new(PickedCompletion::from(&Completion {
                insert: Some(&[insert]),
                ..Completion::new(&[BASE, tail].concat())
            }))
        })
        .collect()
    } else {
        Arc::new([Arc::new((&option).into())])
    };
    let invalidate = name.starts_with("sync-retry") && kind == 's';
    let mut result: CompletionResultWithHooks = CompletionSourceResult {
        from: 2,
        to: None,
        options,
        filter: true,
        commit_characters: vec![],
        valid_for: Some(Arc::new({
            let host = host.clone();
            move |text, range, state| {
                host.lock().unwrap().events.push(format!(
                    "valid:{id}:{call}:{}:{}:{}:{}",
                    range.start,
                    range.end,
                    state.selection().main().head(),
                    units(text)
                ));
                if stock_selection {
                    range.end <= 6
                } else {
                    !(invalidate && range.end == 6)
                }
            }
        })),
    }
    .into();
    if kind != 'b' {
        result.map = Some(Arc::new({
            let host = host.clone();
            move |value, changes| {
                host.lock().unwrap().events.push(format!(
                    "map:{id}:{call}:{}:{}",
                    changes.length(),
                    changes.new_length()
                ));
                Some(value.clone())
            }
        }));
        result.get_match = Some(Arc::new({
            let host = host.clone();
            move |item, found| {
                host.lock().unwrap().events.push(format!(
                    "match:{id}:{call}:{}:{}",
                    units(&item.label),
                    spans(found.unwrap())
                ));
                std::iter::once(1..2).collect()
            }
        }));
    }
    result
}

fn source(host: &Inbox, name: &'static str, id: usize, kind: char) -> Extension {
    let host = Arc::downgrade(host);
    match kind {
        'd' => deferred_completion_source(DeferredCompletionSource::new(false, move |request| {
            let host = host.upgrade().unwrap();
            let mut host = host.lock().unwrap();
            let call = host.call(id, request.state(), request.position(), request.explicit());
            host.pending.push((id, call, request));
        })),
        's' => completion_source_with_hooks(Arc::new(move |state, pos, explicit| {
            let host = host.upgrade().unwrap();
            let call = host.lock().unwrap().call(id, state, pos, explicit);
            Ok(Some(Arc::new(result(&host, name, id, call, kind))))
        })),
        'b' | 'm' => completion_source(Arc::new(move |state, pos, explicit| {
            let host = host.upgrade().unwrap();
            let call = host.lock().unwrap().call(id, state, pos, explicit);
            Ok((kind == 'b').then(|| result(&host, name, id, call, kind).result))
        })),
        _ => panic!("unknown provider kind: {kind}"),
    }
}

fn spans(ranges: &[Range<usize>]) -> String {
    joined(
        ranges
            .iter()
            .flat_map(|range| [range.start.to_string(), range.end.to_string()]),
        ".",
    )
}

#[test]
fn replay_pinned_mixed_source_batches() {
    replay(|name| !name.starts_with("selection-"));
}

#[test]
fn pinned_selection_effects_rearm_pending_batch() {
    replay(|name| name == "selection-pending");
}

#[test]
fn pinned_selection_effects_keep_rows_until_refilter() {
    replay(|name| matches!(name, "selection-ready" | "selection-no-default"));
}

fn replay(include: impl Fn(&str) -> bool) {
    let fixture = include_str!("../fixtures/completion_mixed_sync_utf16.tsv");
    let (mut view, mut session, mut host, mut name) = (None, None, Inbox::default(), "");
    let ms = Duration::from_millis;
    for line in fixture.lines().filter(|line| !line.starts_with('#')) {
        let fields = line.split('\t').collect::<Vec<_>>();
        if let &["case", case, kinds] = fields.as_slice() {
            name = case;
            if !include(name) {
                continue;
            }
            host = Inbox::default();
            let state = initial_state(Extension::group(
                kinds
                    .chars()
                    .enumerate()
                    .map(|(id, kind)| source(&host, name, id, kind)),
            ));
            let clock = Arc::downgrade(&host);
            session = Some(
                CompletionSourceSession::new_with_deferred_sync(
                    &state,
                    CompletionSourceConfig {
                        typing_delay: ms(117),
                        match_mode: MatchMode::Strict,
                        select_on_open: name != "selection-no-default",
                        ..CompletionSourceConfig::default()
                    },
                    |_, _| Ordering::Equal,
                    ms(13),
                    move || ms(clock.upgrade().unwrap().lock().unwrap().now),
                )
                .unwrap(),
            );
            view = Some(EditorView::new(state));
            continue;
        }
        if !include(name) {
            continue;
        }
        let &[
            at,
            action,
            arg,
            due,
            status,
            list,
            selected,
            caret,
            text,
            rows,
            handled,
            events,
        ] = fields.as_slice()
        else {
            panic!("bad fixture row: {line}")
        };
        let message = format!("{name}: {at} {action} {arg}");
        let at = at.parse().unwrap();
        let (view, session) = (view.as_mut().unwrap(), session.as_mut().unwrap());
        while let Some(due) = session.deadline().filter(|&due| due <= ms(at)) {
            host.lock().unwrap().now = due.as_millis().try_into().unwrap();
            assert!(session.poll(due).unwrap(), "{message}");
        }
        host.lock().unwrap().now = at;
        let pending = host
            .lock()
            .unwrap()
            .pending
            .iter()
            .filter(|(_, _, request)| !request.aborted())
            .cloned()
            .collect::<Vec<_>>();
        let previous_rows = (name.starts_with("selection-")
            && matches!(action, "select" | "type" | "back"))
        .then(|| session.displayed_rows().to_vec());
        let mut picked = "-";
        match action {
            "start" => assert!(session.start_completion(ms(at))),
            "close" => assert!(session.close_completion()),
            "poll" => assert!(!session.poll(ms(at)).unwrap()),
            "type" | "back" | "move" | "select" => {
                let pos = view.state().selection().main().head();
                let (target, edit, user_event) = match action {
                    "type" => (
                        Some(pos + 1),
                        Some((pos..pos, &[0xdc01][..])),
                        Some("input.type"),
                    ),
                    "back" => (
                        Some(pos - 1),
                        Some((pos - 1..pos, &[][..])),
                        Some("delete.backward"),
                    ),
                    "move" => (Some(2), None, None),
                    _ => (None, None, None),
                };
                let changes = edit.map(|(range, insert)| {
                    [ChangeSpec {
                        range,
                        insert: TextInput::Units(insert),
                    }]
                });
                let selection = target.map(|pos| EditorSelection::single(pos, pos));
                let effects = if action == "select" {
                    arg.split(',')
                        .map(|index| {
                            set_selected_completion((index != "-1").then(|| index.parse().unwrap()))
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let update = view
                    .dispatch(&[TransactionSpec {
                        changes: changes
                            .as_ref()
                            .map(|changes| TransactionChanges::Specs(changes)),
                        selection: selection.as_ref(),
                        effects: &effects,
                        user_event,
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                for step in update.transactions() {
                    session.update(step, ms(at)).unwrap();
                }
            }
            "pick" => {
                let state = view.state().clone();
                let prepared = session
                    .keyboard_ready(ms(at), ms(7))
                    .and_then(|ready| ready.accept_selected(&state).unwrap());
                picked = if let Some(prepared) = prepared {
                    let update = view.dispatch_prepared(prepared).unwrap();
                    for step in update.transactions() {
                        session.update(step, ms(at)).unwrap();
                    }
                    "1"
                } else {
                    "0"
                };
            }
            "reply" | "miss" => {
                let (id, call, request) =
                    host.lock().unwrap().pending[arg.parse::<usize>().unwrap()].clone();
                host.lock()
                    .unwrap()
                    .events
                    .push(format!("reply:{call}:{}", u8::from(request.aborted())));
                let reply =
                    (action == "reply").then(|| Arc::new(result(&host, name, id, call, 'd')));
                assert_eq!(
                    session.resolve_with_hooks(&request, Ok(reply)),
                    Ok(!request.aborted()),
                    "{message}"
                );
            }
            _ => panic!("unknown action: {action}"),
        }
        let mut host = host.lock().unwrap();
        for (_, call, request) in pending {
            if request.aborted() {
                host.events.push(format!("abort:{call}:{at}"));
            }
        }
        let ready = session.ready();
        let displayed = session.displayed_rows();
        if let Some(previous) = previous_rows {
            let same = previous.len() == displayed.len()
                && previous
                    .iter()
                    .zip(displayed)
                    .all(|(a, b)| Arc::ptr_eq(a, b));
            host.events.push(format!("same-list:{}", u8::from(same)));
        }
        assert_eq!(session.deadline(), due.parse().ok().map(ms), "{message}");
        assert_eq!(
            format!("{:?}", session.status()).to_lowercase(),
            status,
            "{message}"
        );
        assert_eq!(
            if ready.is_some() {
                "ready"
            } else if displayed.is_empty() {
                "-"
            } else {
                "disabled"
            },
            list,
            "{message}"
        );
        assert_eq!(
            ready.and_then(|r| r.selected_index()),
            selected.parse().ok(),
            "{message}"
        );
        assert_eq!(
            view.state().selection().main().head(),
            caret.parse::<usize>().unwrap(),
            "{message}"
        );
        assert_eq!(doc(view.state()), text, "{message}");
        assert_eq!(
            joined(
                displayed.iter().map(|row| format!(
                    "{}:{}:{}:{}",
                    row.range.start,
                    row.range.end,
                    units(&row.item.label),
                    spans(&row.match_ranges)
                )),
                ","
            ),
            rows,
            "{message}"
        );
        assert_eq!(picked, handled, "{message}");
        assert_eq!(joined(host.events.drain(..), ","), events, "{message}");
    }
}
