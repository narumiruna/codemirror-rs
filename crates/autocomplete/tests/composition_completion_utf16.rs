//! Replay controlled composition callbacks from the pinned completion plugin.

use std::{
    cmp::Ordering,
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionRequest, CompletionSourceConfig, CompletionSourceResult,
    CompletionSourceSession, DeferredCompletionSource, deferred_completion_source,
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;

fn units(text: &[u16]) -> String {
    text.iter()
        .map(|unit| format!("{unit:x}"))
        .collect::<Vec<_>>()
        .join(".")
}

fn doc(state: &EditorState) -> String {
    units(&state.slice_doc(0..state.text().len()).unwrap())
}

struct Replay {
    view: EditorView,
    session: CompletionSourceSession,
    calls: Arc<Mutex<Vec<(u128, CompletionRequest)>>>,
    now: Arc<Mutex<Duration>>,
}

impl Replay {
    fn new(activate_on_typing: bool, abort_on_change: bool, coordinated: bool) -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let now = Arc::new(Mutex::new(Duration::ZERO));
        let source = DeferredCompletionSource::new(abort_on_change, {
            let calls = Arc::clone(&calls);
            let now = Arc::clone(&now);
            move |request| {
                calls
                    .lock()
                    .unwrap()
                    .push((now.lock().unwrap().as_millis(), request))
            }
        });
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[0x78, 0xd83d, 0xde00, 0xdc00, 0x7a]),
            EditorSelection::single(4, 4),
            deferred_completion_source(source),
        )
        .unwrap();
        let config = CompletionSourceConfig {
            activate_on_typing,
            typing_delay: Duration::from_millis(10),
            ..Default::default()
        };
        let compare = |_: &Completion<'_>, _: &Completion<'_>| Ordering::Equal;
        let session = if coordinated {
            let now = Arc::clone(&now);
            CompletionSourceSession::new_with_deferred_sync(
                &state,
                config,
                compare,
                Duration::from_millis(100),
                move || *now.lock().unwrap(),
            )
        } else {
            CompletionSourceSession::new(&state, config, compare)
        }
        .unwrap();
        Self {
            view: EditorView::new(state),
            session,
            calls,
            now,
        }
    }

    fn step(&mut self, at: u64, action: &str) {
        let now = Duration::from_millis(at);
        while let Some(due) = self.session.deadline().filter(|&due| due <= now) {
            *self.now.lock().unwrap() = due;
            assert!(self.session.poll(due).unwrap());
        }
        *self.now.lock().unwrap() = now;
        let pos = self.view.state().selection().main().head();
        let selection = EditorSelection::single(pos + 1, pos + 1);
        let changes = [ChangeSpec {
            range: pos..pos,
            insert: TextInput::Units(&[0xd801]),
        }];
        let moved = EditorSelection::single(2, 2);
        let spec = match action {
            "type" => TransactionSpec {
                changes: Some(TransactionChanges::Specs(&changes)),
                selection: Some(&selection),
                user_event: Some("input.type.compose"),
                ..Default::default()
            },
            "inert" => TransactionSpec {
                user_event: Some("input.type.compose"),
                ..Default::default()
            },
            "move" => TransactionSpec {
                selection: Some(&moved),
                ..Default::default()
            },
            "start" => return self.session.composition_start(),
            "end" => return self.session.composition_end(now),
            "tick" => return,
            "explicit" => return assert!(self.session.start_completion(now)),
            "close" => return assert!(self.session.close_completion()),
            reply => {
                let (id, has_result) = if let Some(id) = reply.strip_prefix("reply") {
                    (id, true)
                } else {
                    (reply.strip_prefix("miss").unwrap(), false)
                };
                let request = self.calls.lock().unwrap()[id.parse::<usize>().unwrap()]
                    .1
                    .clone();
                let label: Vec<_> = [0xdc01].into_iter().chain(id.encode_utf16()).collect();
                let result = has_result.then(|| CompletionSourceResult {
                    from: 1,
                    to: None,
                    options: Arc::new([Arc::new((&Completion::new(&label)).into())]),
                    filter: false,
                    commit_characters: vec![],
                    valid_for: None,
                });
                assert_eq!(
                    self.session.resolve(&request, Ok(result)),
                    Ok(!request.aborted())
                );
                return;
            }
        };
        let update = self.view.dispatch(&[spec]).unwrap();
        for step in update.transactions() {
            self.session.update(step, now).unwrap();
        }
    }

    fn observation(&self) -> String {
        let state = self.view.state();
        assert!(self.session.is_current(state));
        let calls = self.calls.lock().unwrap();
        let rows = self
            .session
            .ready()
            .into_iter()
            .flat_map(|ready| ready.rows());
        fn joined(items: impl Iterator<Item = String>) -> String {
            let text = items.collect::<Vec<_>>().join(",");
            if text.is_empty() { "-".into() } else { text }
        }
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.session
                .deadline()
                .map_or_else(|| "-".into(), |due| due.as_millis().to_string()),
            format!("{:?}", self.session.status()).to_lowercase(),
            state.selection().main().head(),
            doc(state),
            joined(calls.iter().map(|(at, request)| format!(
                "{at}:{}:{}:{}",
                request.position(),
                u8::from(request.explicit()),
                doc(request.state())
            ))),
            calls
                .iter()
                .filter(|(_, request)| request.aborted())
                .count(),
            joined(rows.map(|row| units(&row.item.label))),
        )
    }
}

#[test]
fn composition_restart_matches_stock_callbacks_in_exact_units() {
    for coordinated in [false, true] {
        let mut scenario = "";
        let mut replay = None;
        for row in include_str!("fixtures/composition_completion_utf16.tsv").lines() {
            if row.starts_with('#') {
                continue;
            }
            if row.starts_with("case\t") {
                let fields: Vec<_> = row.split('\t').collect();
                scenario = fields[1];
                replay = Some(Replay::new(fields[2] == "1", fields[3] == "1", coordinated));
                continue;
            }
            let (ms, rest) = row.split_once('\t').unwrap();
            let (action, expected) = rest.split_once('\t').unwrap();
            let replay = replay.as_mut().unwrap();
            replay.step(ms.parse().unwrap(), action);
            assert_eq!(
                replay.observation(),
                expected,
                "{scenario}, {ms}:{action}, coordinated={coordinated}"
            );
        }
    }
}
