//! Replay real pinned Promise completions on a manually advanced clock.

#[path = "completion_deferred_utf16/sync_time.rs"]
mod sync_time;

use std::{
    cmp::Ordering,
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionRequest, CompletionSourceConfig, CompletionSourceResult,
    CompletionSourceSession, CompletionStatus, DeferredCompletionSource, MatchMode,
    completion_source, deferred_completion_source,
};
use codemirror_state::{
    EditError,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;

const SEP: &[u16] = &[0xd800, 0x7c];
const BASE: &[u16] = &[0xde00, 0xd800, 0x7c, 0xdc00];
const F: u16 = b'f' as u16;
const O: u16 = b'o' as u16;

#[derive(Default)]
struct Host {
    now: u64,
    requests: Vec<CompletionRequest>,
    events: Vec<String>,
}

type Inbox = Arc<Mutex<Host>>;

fn deferred(host: &Inbox, abort_on_doc_change: bool) -> Extension {
    let host = Arc::downgrade(host);
    deferred_completion_source(DeferredCompletionSource::new(
        abort_on_doc_change,
        move |request| {
            let host = host.upgrade().unwrap();
            let mut host = host.lock().unwrap();
            let event = format!(
                "call:{}:{}:{}:{}:{}",
                host.requests.len(),
                host.now,
                request.position(),
                u8::from(request.explicit()),
                doc(request.state())
            );
            host.events.push(event);
            host.requests.push(request);
        },
    ))
}

fn initial_state(source: Extension) -> EditorState {
    let doc = Text::from_lines(&[&[b'x'.into(), 0xd83d, 0xde00], &[0xdc00, b'z'.into()]]).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(5, 5),
        Extension::group([
            StateConfig::default().with_line_separator(SEP).into(),
            source,
        ]),
    )
    .unwrap()
}

fn session(state: &EditorState) -> CompletionSourceSession {
    CompletionSourceSession::new(
        state,
        CompletionSourceConfig {
            match_mode: MatchMode::Strict,
            ..CompletionSourceConfig::default()
        },
        |_, _| Ordering::Equal,
    )
    .unwrap()
}

fn doc(state: &EditorState) -> String {
    units(&state.slice_doc(0..state.text().len()).unwrap())
}

fn units(text: &[u16]) -> String {
    joined(text.iter().map(|unit| format!("{unit:x}")), ".")
}

fn joined(parts: impl IntoIterator<Item = String>, separator: &str) -> String {
    let parts = parts.into_iter().collect::<Vec<_>>();
    if parts.is_empty() {
        "-".into()
    } else {
        parts.join(separator)
    }
}

fn unfiltered(range: Range<usize>, label: &[u16]) -> CompletionSourceResult {
    CompletionSourceResult {
        from: range.start,
        to: Some(range.end),
        options: Arc::new([Arc::new((&Completion::new(label)).into())]),
        filter: false,
        commit_characters: Vec::new(),
        valid_for: None,
    }
}

fn reusable(host: Inbox) -> CompletionSourceResult {
    let label = [BASE, &[F, O, O]].concat();
    CompletionSourceResult {
        from: 2,
        to: None,
        options: Arc::new([Arc::new(
            (&Completion {
                insert: Some(&[b'I'.into(), 0xd801]),
                ..Completion::new(&label)
            })
                .into(),
        )]),
        filter: true,
        commit_characters: Vec::new(),
        valid_for: Some(Arc::new(move |text, range, state| {
            host.lock().unwrap().events.push(format!(
                "valid:{}:{}:{}:{}",
                range.start,
                range.end,
                state.selection().main().head(),
                units(text)
            ));
            matches!(text.strip_prefix(BASE), Some([] | [F] | [F, O] | [F, O, O]))
        })),
    }
}

struct Replay {
    host: Inbox,
    view: EditorView,
    session: CompletionSourceSession,
}

impl Replay {
    fn dispatch(&mut self, spec: TransactionSpec<'_>, now: Duration) {
        let update = self.view.dispatch(&[spec]).unwrap();
        for step in update.transactions() {
            self.session.update(step, now).unwrap();
        }
    }

    fn action(&mut self, at: u64, action: &str, arg: &str) -> String {
        let now = Duration::from_millis(at);
        while let Some(due) = self.session.deadline().filter(|&due| due <= now) {
            self.host.lock().unwrap().now = due.as_millis().try_into().unwrap();
            assert!(self.session.poll(due).unwrap());
        }
        assert!(!self.session.poll(now).unwrap());
        let requests = {
            let mut host = self.host.lock().unwrap();
            host.now = at;
            host.requests
                .iter()
                .enumerate()
                .filter(|(_, request)| !request.aborted())
                .map(|(id, request)| (id, request.clone()))
                .collect::<Vec<_>>()
        };
        let pos = self.view.state().selection().main().head();
        match action {
            "poll" => (),
            "start" => assert!(self.session.start_completion(now)),
            "close" => {
                let handled = self.session.close_completion();
                self.host
                    .lock()
                    .unwrap()
                    .events
                    .push(format!("close:{}", u8::from(handled)));
            }
            "type" | "type-unit" | "back" => {
                let (from, end, insert, event) = match action {
                    "type" => (
                        pos,
                        pos + 1,
                        vec![arg.as_bytes()[0].into()],
                        "input.type.compose",
                    ),
                    "type-unit" => (
                        pos,
                        pos + 1,
                        vec![u16::from_str_radix(arg, 16).unwrap()],
                        "input.type",
                    ),
                    _ => (pos - 1, pos - 1, vec![], "delete.backward"),
                };
                self.dispatch(
                    TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: from..pos,
                            insert: TextInput::Units(&insert),
                        }])),
                        selection: Some(&EditorSelection::single(end, end)),
                        user_event: Some(event),
                        ..TransactionSpec::default()
                    },
                    now,
                );
            }
            "move" => self.dispatch(
                TransactionSpec {
                    selection: Some(&EditorSelection::single(2, 2)),
                    ..TransactionSpec::default()
                },
                now,
            ),
            "reply" | "fresh" | "miss" => {
                let request = {
                    let mut host = self.host.lock().unwrap();
                    let request = host.requests[arg.parse::<usize>().unwrap()].clone();
                    host.events
                        .push(format!("reply:{arg}:{}", u8::from(request.aborted())));
                    request
                };
                let result = match action {
                    "reply" => Some(reusable(self.host.clone())),
                    "fresh" => Some(unfiltered(
                        1..request.position() + 1,
                        &[0xd801, b'!'.into()],
                    )),
                    _ => None,
                };
                assert_eq!(
                    self.session.resolve(&request, Ok(result)),
                    Ok(!request.aborted())
                );
            }
            "accept" => {
                let state = self.view.state().clone();
                let pick = self
                    .session
                    .ready()
                    .unwrap()
                    .accept_selected(&state)
                    .unwrap()
                    .unwrap();
                let update = self.view.dispatch_prepared(pick).unwrap();
                self.session.update(&update.transactions()[0], now).unwrap();
            }
            _ => panic!("unexpected action: {action}"),
        }
        let mut host = self.host.lock().unwrap();
        for (id, request) in requests {
            if request.aborted() {
                host.events.push(format!("abort:{id}:{at}"));
            }
        }
        let state = self.view.state();
        let ready = self.session.ready();
        assert!(ready.is_none_or(|ready| ready.is_open_for(state)));
        let rows = rows(ready);
        format!(
            "{at}\t{action}\t{arg}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.session
                .deadline()
                .map_or_else(|| "-".into(), |due| due.as_millis().to_string()),
            format!("{:?}", self.session.status()).to_lowercase(),
            state.selection().main().head(),
            doc(state),
            rows,
            joined(host.events.drain(..), ",")
        )
    }
}

fn rows(ready: Option<&codemirror_autocomplete::autocomplete::utf16::CompletionSession>) -> String {
    let rows = ready.into_iter().flat_map(|ready| ready.rows()).map(|row| {
        format!(
            "{}:{}:{}:{}",
            row.range.start,
            row.range.end,
            units(&row.item.label),
            joined(
                row.match_ranges
                    .iter()
                    .flat_map(|range| [range.start, range.end])
                    .map(|n| n.to_string()),
                "."
            )
        )
    });
    joined(rows, ",")
}

#[test]
fn replay_pinned_deferred_sources() {
    let mut replay = None;
    let mut name = "";
    for line in include_str!("fixtures/completion_deferred_utf16.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let mut fields = line.split('\t');
        let at = fields.next().unwrap();
        if at == "case" {
            name = fields.next().unwrap();
            let host = Inbox::default();
            let state = initial_state(deferred(&host, fields.next() == Some("1")));
            replay = Some(Replay {
                host,
                session: session(&state),
                view: EditorView::new(state),
            });
        } else {
            let actual = replay.as_mut().unwrap().action(
                at.parse().unwrap(),
                fields.next().unwrap(),
                fields.next().unwrap(),
            );
            assert_eq!(actual, line, "{name}");
        }
    }
}

fn start(session: &mut CompletionSourceSession) {
    assert!(session.start_completion(Duration::ZERO));
    assert!(session.poll(Duration::from_millis(50)).unwrap());
    assert_eq!(session.deadline(), None);
}

#[test]
fn mixed_sources_share_one_ready_list_but_not_request_identity() {
    let host = Inbox::default();
    let delayed = deferred(&host, false);
    let state = initial_state(Extension::group([
        delayed.clone(),
        completion_source(Arc::new(|_, pos, _| {
            Ok(Some(unfiltered(pos..pos, &[b's'.into()])))
        })),
        delayed,
    ]));
    let mut first = session(&state);
    let mut second = session(&state);
    start(&mut first);
    start(&mut second);
    let [request, foreign] = host.lock().unwrap().requests.clone().try_into().unwrap();
    assert!(request.state().same_snapshot(foreign.state()));
    assert_eq!(first.status(), CompletionStatus::Pending);
    let old = first.ready().unwrap().rows()[0].clone();
    assert_eq!(old.item.label, [u16::from(b's')]);
    assert_eq!(
        first.resolve(&foreign, Err(EditError::InvalidRange)),
        Ok(false)
    );
    assert_eq!(
        first.resolve(&request, Ok(Some(unfiltered(1..6, &[0xd800])))),
        Ok(true)
    );
    let ready = first.ready().unwrap();
    assert_eq!(ready.rows().len(), 2);
    assert_eq!(ready.rows()[0].item.label, [0xd800]);
    assert_eq!(ready.rows()[1].item.label, [u16::from(b's')]);
    assert!(ready.accept(&state, &old).unwrap().is_none());
    assert_eq!(
        first.resolve(&request, Err(EditError::InvalidRange)),
        Ok(false)
    );
    assert_eq!(first.status(), CompletionStatus::Active);
    assert!(second.start_completion(Duration::from_millis(60)));
    assert!(!foreign.aborted());
    assert_eq!(host.lock().unwrap().requests.len(), 2);
    assert_eq!(
        second.resolve(&foreign, Ok(Some(unfiltered(1..6, &[0xdc00])))),
        Ok(true)
    );
    let replacement = host.lock().unwrap().requests[2].clone();
    assert!(replacement.state().same_snapshot(foreign.state()));
    assert_eq!(first.resolve(&replacement, Ok(None)), Ok(false));
    assert!(second.poll(Duration::from_millis(110)).unwrap());
    assert_eq!(second.resolve(&foreign, Ok(None)), Ok(false));
    assert!(!request.aborted());
}

#[test]
fn host_teardown_aborts_a_dismissed_request_only_if_unsettled() {
    for settles in [false, true] {
        let host = Inbox::default();
        let state = initial_state(deferred(&host, false));
        let mut session = session(&state);
        start(&mut session);
        let request = host.lock().unwrap().requests[0].clone();
        assert!(session.close_completion());
        assert!(!request.aborted());
        if settles {
            assert_eq!(session.resolve(&request, Ok(None)), Ok(true));
            assert_eq!(session.resolve(&request, Ok(None)), Ok(false));
        }
        drop(session);
        assert_eq!(request.aborted(), !settles);
    }
}

#[test]
fn source_removal_and_session_drop_abort_unsettled_requests() {
    let host = Inbox::default();
    let compartment = Compartment::new();
    let state = initial_state(compartment.of(deferred(&host, false)));
    let mut replay = Replay {
        host: host.clone(),
        session: session(&state),
        view: EditorView::new(state),
    };
    start(&mut replay.session);
    let old = host.lock().unwrap().requests[0].clone();
    replay.dispatch(
        TransactionSpec {
            effects: &[compartment.reconfigure(deferred(&host, false))],
            ..TransactionSpec::default()
        },
        Duration::from_millis(51),
    );
    assert!(old.aborted());
    assert_eq!(replay.session.resolve(&old, Ok(None)), Ok(false));
    assert_eq!(replay.session.deadline(), Some(Duration::from_millis(151)));
    assert!(replay.session.poll(Duration::from_millis(151)).unwrap());
    let new = host.lock().unwrap().requests[1].clone();
    assert!(!new.aborted());
    drop(replay);
    assert!(new.aborted());
}

#[test]
fn range_is_validated_in_the_query_snapshot_and_errors_close_the_batch() {
    let host = Inbox::default();
    let state = initial_state(Extension::group([
        deferred(&host, false),
        deferred(&host, false),
    ]));
    let mut replay = Replay {
        host: host.clone(),
        session: session(&state),
        view: EditorView::new(state),
    };
    start(&mut replay.session);
    replay.action(51, "type", "x");
    let [request, other] = host.lock().unwrap().requests.clone().try_into().unwrap();
    let end = replay.view.state().text().len();
    assert_eq!(end, request.state().text().len() + 1);
    assert_eq!(
        replay
            .session
            .resolve(&request, Ok(Some(unfiltered(1..end, &[b'x'.into()])))),
        Err(EditError::InvalidRange)
    );
    assert_eq!(replay.session.status(), CompletionStatus::Inactive);
    assert!(replay.session.ready().is_none());
    assert!(other.aborted());
    assert_eq!(replay.session.resolve(&other, Ok(None)), Ok(false));
}
