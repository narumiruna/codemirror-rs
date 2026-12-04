//! Replay the pinned synchronous source lifecycle, without a DOM or wall clock.

use std::{
    cmp::Ordering,
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionSession, CompletionSource, CompletionSourceConfig,
    CompletionSourceResult, CompletionSourceSession, CompletionValidity, MatchMode,
    completion_source,
};
use codemirror_state::{
    Assoc, EditError, LanguageData,
    utf16::{
        ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, Text, TextInput, TransactionChanges, TransactionSpec, language_data_provider,
    },
};
use codemirror_view::view::utf16::{EditorView, TransactionStep};

const SEP: &[u16] = &[0xd800, 0x7c];
const BASE: &[u16] = &[0xde00, 0xd800, 0x7c, 0xdc00];
const F: u16 = b'f' as u16;
const O: u16 = b'o' as u16;

#[derive(Default)]
struct Trace {
    now: u64,
    calls: Vec<String>,
    validity: Vec<String>,
}

type Tracer = Arc<Mutex<Trace>>;

fn sources(trace: &Tracer) -> [CompletionSource; 3] {
    ['a', 'b', 'c'].map(|id| {
        let trace = trace.clone();
        let validity: Option<CompletionValidity> = if id == 'a' {
            let trace = trace.clone();
            Some(Arc::new(move |text, range, state| {
                trace.lock().unwrap().validity.push(format!(
                    "{}:{}:{}:{}",
                    range.start,
                    range.end,
                    state.selection().main().head(),
                    units(text)
                ));
                matches!(text.strip_prefix(BASE), Some([] | [F] | [F, O] | [F, O, O]))
            }))
        } else {
            None
        };
        let label = if id == 'a' {
            [BASE, &[F, O, O]].concat()
        } else {
            vec![id as u16]
        };
        let options = Arc::new([Arc::new(
            (&Completion {
                insert: (id == 'a').then_some(&[u16::from(b'I'), 0xd801]),
                ..Completion::new(&label)
            })
                .into(),
        )]);
        let source: CompletionSource = Arc::new(move |state, pos, explicit| {
            let mut trace = trace.lock().unwrap();
            let now = trace.now;
            trace.calls.push(format!(
                "{id}:{now}:{pos}:{}:{}",
                u8::from(explicit),
                doc(state)
            ));
            if id == 'b' && pos > 7 {
                return Ok(None);
            }
            Ok(Some(CompletionSourceResult {
                from: match id {
                    'a' => 2,
                    'b' => pos - 1,
                    _ => 1,
                },
                to: (id == 'b').then_some(pos + 1),
                options: options.clone(),
                filter: id == 'a',
                commit_characters: Vec::new(),
                valid_for: validity.clone(),
            }))
        });
        source
    })
}

fn registrations(ids: &str, sources: &[CompletionSource; 3]) -> Extension {
    Extension::group(
        ids.bytes()
            .filter(|&id| id != b'-')
            .map(|id| completion_source(sources[usize::from(id - b'a')].clone())),
    )
}

fn initial_state(extensions: Extension) -> EditorState {
    let doc = Text::from_lines(&[
        &[u16::from(b'x'), 0xd83d, 0xde00],
        &[0xdc00, u16::from(b'z')],
    ])
    .unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(5, 5),
        extensions,
    )
    .unwrap()
}

struct Replay {
    view: EditorView,
    session: CompletionSourceSession,
    compartment: Compartment,
    sources: [CompletionSource; 3],
    trace: Tracer,
}

impl Replay {
    fn new(
        name: &str,
        initial: &str,
        read_only: bool,
        activate_on_typing: bool,
        typing_delay: Duration,
    ) -> Self {
        let trace = Tracer::default();
        let sources = sources(&trace);
        let compartment = Compartment::new();
        let mut config = StateConfig::default()
            .with_line_separator(SEP)
            .with_read_only(read_only);
        if name == "filtered" {
            config = config.with_change_filter(|_, _| ChangePermission::Reject);
        }
        let state = initial_state(Extension::group([
            config.into(),
            compartment.of(registrations(initial, &sources)),
        ]));
        Self {
            session: CompletionSourceSession::new(
                &state,
                CompletionSourceConfig {
                    activate_on_typing,
                    typing_delay,
                    match_mode: MatchMode::Strict,
                    ..CompletionSourceConfig::default()
                },
                |_, _| Ordering::Equal,
            )
            .unwrap(),
            view: EditorView::new(state),
            compartment,
            sources,
            trace,
        }
    }

    fn dispatch(&mut self, spec: TransactionSpec<'_>, now: Duration) {
        let report = self.view.dispatch(&[spec]).unwrap();
        for step in report.transactions() {
            self.session.update(step, now).unwrap();
        }
    }

    fn edit(
        &mut self,
        range: Range<usize>,
        insert: &[u16],
        head: Option<usize>,
        event: Option<&str>,
        now: Duration,
    ) {
        let selection = head.map(|p| EditorSelection::single(p, p));
        self.dispatch(
            TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range,
                    insert: TextInput::Units(insert),
                }])),
                selection: selection.as_ref(),
                user_event: event,
                ..TransactionSpec::default()
            },
            now,
        );
    }

    fn action(&mut self, at: u64, action: &str, arg: &str) -> String {
        let now = Duration::from_millis(at);
        while let Some(due) = self.session.deadline().filter(|&due| due <= now) {
            self.trace.lock().unwrap().now = due.as_millis().try_into().unwrap();
            assert!(self.session.poll(due).unwrap());
        }
        assert!(!self.session.poll(now).unwrap());
        self.trace.lock().unwrap().now = at;
        let state = self.view.state().clone();
        let pos = state.selection().main().head();
        let old_row = self
            .session
            .ready()
            .and_then(|ready| ready.rows().first())
            .cloned();
        let mut handled = None;
        match action {
            "type" => self.edit(
                pos..pos,
                &[u16::from(arg.as_bytes()[0])],
                Some(pos + 1),
                Some("input.type.compose"),
                now,
            ),
            "back" => {
                let from = arg.parse().unwrap();
                self.edit(from..pos, &[], Some(from), Some("delete.backward"), now);
            }
            "patch" => {
                let from = arg.parse().unwrap();
                self.edit(from..from, &[u16::from(b'!')], None, None, now);
            }
            "event" => self.dispatch(
                TransactionSpec {
                    user_event: Some("input.type"),
                    ..TransactionSpec::default()
                },
                now,
            ),
            "move" => {
                let head = arg.parse().unwrap();
                self.dispatch(
                    TransactionSpec {
                        selection: Some(&EditorSelection::single(head, head)),
                        ..TransactionSpec::default()
                    },
                    now,
                );
            }
            "sources" => self.dispatch(
                TransactionSpec {
                    effects: &[self
                        .compartment
                        .reconfigure(registrations(arg, &self.sources))],
                    ..TransactionSpec::default()
                },
                now,
            ),
            "start" => handled = Some(self.session.start_completion(now)),
            "close" => handled = Some(self.session.close_completion()),
            "accept" => {
                let pick = self
                    .session
                    .ready()
                    .and_then(|ready| ready.accept_selected(&state).unwrap());
                handled = Some(pick.is_some());
                if let Some(pick) = pick {
                    let report = self.view.dispatch_prepared(pick).unwrap();
                    self.session.update(&report.transactions()[0], now).unwrap();
                }
            }
            "poll" => (),
            _ => panic!("unexpected action: {action}"),
        }
        let current = self.view.state();
        if let Some(ready) = self.session.ready() {
            assert!(ready.is_open_for(current));
            if !current.same_snapshot(&state)
                && let Some(old) = old_row
            {
                assert!(ready.accept(current, &old).unwrap().is_none());
                if action == "sources" && arg == "ab" {
                    assert!(Arc::ptr_eq(&old.item, &ready.rows()[0].item));
                }
            }
        }
        let mut trace = self.trace.lock().unwrap();
        format!(
            "{at}\t{action}\t{arg}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            handled.map_or_else(|| "-".into(), |b| u8::from(b).to_string()),
            self.session
                .deadline()
                .map_or_else(|| "-".into(), |due| due.as_millis().to_string()),
            format_args!("{:?}", self.session.status())
                .to_string()
                .to_lowercase(),
            current.selection().main().head(),
            doc(current),
            rows(self.session.ready()),
            fields(std::mem::take(&mut trace.calls)),
            fields(std::mem::take(&mut trace.validity)),
        )
    }
}

fn units(text: &[u16]) -> String {
    text.iter()
        .map(|unit| format!("{unit:x}"))
        .collect::<Vec<_>>()
        .join(".")
}

fn doc(state: &EditorState) -> String {
    units(&state.slice_doc(0..state.text().len()).unwrap())
}

fn fields(parts: Vec<String>) -> String {
    if parts.is_empty() {
        "-".into()
    } else {
        parts.join(",")
    }
}

fn rows(ready: Option<&CompletionSession>) -> String {
    fields(
        ready
            .into_iter()
            .flat_map(CompletionSession::rows)
            .map(|row| {
                let matches = if row.match_ranges.is_empty() {
                    "-".into()
                } else {
                    row.match_ranges
                        .iter()
                        .flat_map(|r| [r.start, r.end])
                        .map(|at| at.to_string())
                        .collect::<Vec<_>>()
                        .join(".")
                };
                format!(
                    "{}:{}:{}:{matches}",
                    row.range.start,
                    row.range.end,
                    units(&row.item.label)
                )
            })
            .collect(),
    )
}

#[test]
fn replay_pinned_source_lifecycle() {
    let mut replay = None;
    let mut name = "";
    for line in include_str!("fixtures/completion_source_lifecycle_utf16.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let mut columns = line.split('\t');
        let first = columns.next().unwrap();
        if first == "case" {
            name = columns.next().unwrap();
            replay = Some(Replay::new(
                name,
                columns.next().unwrap(),
                columns.next() == Some("1"),
                columns.next() == Some("1"),
                Duration::from_millis(columns.next().unwrap().parse().unwrap()),
            ));
            continue;
        }
        let actual = replay.as_mut().unwrap().action(
            first.parse().unwrap(),
            columns.next().unwrap(),
            columns.next().unwrap(),
        );
        assert_eq!(actual, line, "{name}");
    }
}

#[test]
fn positional_registration_and_foreign_snapshots() {
    let trace = Tracer::default();
    let [source, ..] = sources(&trace);
    let data = Arc::new(LanguageData::default().with("autocomplete", source));
    let ignored = Arc::new(LanguageData::default().with("autocomplete", "not a typed callback"));
    let ext = language_data_provider(move |_, pos, side| {
        assert_eq!(side, Assoc::Before);
        if pos == 5 {
            vec![ignored.clone(), data.clone()]
        } else {
            vec![ignored.clone()]
        }
    });
    let state = initial_state(ext.clone());
    let mut session =
        CompletionSourceSession::new(&state, CompletionSourceConfig::default(), |_, _| {
            Ordering::Equal
        })
        .unwrap();
    let now = Duration::ZERO;
    assert!(session.start_completion(now));
    let foreign = initial_state(ext);
    let spec = TransactionSpec {
        selection: Some(&EditorSelection::single(4, 4)),
        ..TransactionSpec::default()
    };
    let step = |state: &EditorState| {
        TransactionStep::apply(state.prepare_transaction(&[spec]).unwrap()).unwrap()
    };
    assert_eq!(
        session.update(&step(&foreign), now),
        Err(EditError::MismatchedSnapshot)
    );
    assert_eq!(session.deadline(), Some(Duration::from_millis(50)));
    session.update(&step(&state), now).unwrap();
    assert_eq!(session.deadline(), None);
    assert!(!session.start_completion(now));
    assert!(!session.close_completion());
    assert!(trace.lock().unwrap().calls.is_empty());
}

#[test]
fn malformed_source_fails_closed_even_after_a_good_reply() {
    let [good, ..] = sources(&Tracer::default());
    let bad: CompletionSource = Arc::new(|_, _, _| {
        Ok(Some(CompletionSourceResult {
            from: 1,
            to: Some(usize::MAX),
            options: Arc::new([]),
            filter: false,
            commit_characters: Vec::new(),
            valid_for: None,
        }))
    });
    let state = initial_state(Extension::group([
        StateConfig::default().with_line_separator(SEP).into(),
        completion_source(good),
        completion_source(bad),
    ]));
    let mut session =
        CompletionSourceSession::new(&state, CompletionSourceConfig::default(), |_, _| {
            Ordering::Equal
        })
        .unwrap();
    assert!(session.start_completion(Duration::ZERO));
    assert_eq!(
        session.poll(Duration::from_millis(50)),
        Err(EditError::InvalidRange)
    );
    assert_eq!(session.deadline(), None);
    assert!(session.ready().is_none());
    assert!(!session.close_completion());
}
