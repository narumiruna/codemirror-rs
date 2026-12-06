use super::*;
use codemirror_state::utf16::Compartment;

fn registrations(ids: &str, sources: &[DeferredCompletionSource; 2]) -> Extension {
    Extension::group(
        ids.bytes()
            .filter(|&id| id != b'-')
            .map(|id| deferred_completion_source(sources[usize::from(id - b'a')].clone())),
    )
}

#[derive(Default)]
struct RemovalHost {
    now: u64,
    requests: Vec<(char, CompletionRequest)>,
    events: Vec<String>,
}

struct ReplayRemoval {
    host: Arc<Mutex<RemovalHost>>,
    view: EditorView,
    session: CompletionSourceSession,
    slot: Compartment,
    sources: [DeferredCompletionSource; 2],
}

impl ReplayRemoval {
    fn new(initial: &str, coordinated: bool) -> Self {
        let host = Arc::new(Mutex::new(RemovalHost::default()));
        let sources = ['a', 'b'].map(|id| {
            let host = Arc::downgrade(&host);
            DeferredCompletionSource::new(false, move |request| {
                let host = host.upgrade().unwrap();
                let mut host = host.lock().unwrap();
                let index = host.requests.len();
                let now = host.now;
                host.events.push(format!(
                    "call:{index}:{id}:{now}:{}:{}",
                    request.position(),
                    u8::from(request.explicit()),
                ));
                host.requests.push((id, request));
            })
        });
        let slot = Compartment::new();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[0xd83d, 0xde00, u16::from(b'f')]),
            EditorSelection::single(3, 3),
            slot.of(registrations(initial, &sources)),
        )
        .unwrap();
        let config = CompletionSourceConfig {
            typing_delay: Duration::from_millis(117),
            ..CompletionSourceConfig::default()
        };
        let session = if coordinated {
            let clock = host.clone();
            CompletionSourceSession::new_with_deferred_sync(
                &state,
                config,
                |_, _| Ordering::Equal,
                Duration::from_millis(13),
                move || Duration::from_millis(clock.lock().unwrap().now),
            )
        } else {
            CompletionSourceSession::new(&state, config, |_, _| Ordering::Equal)
        }
        .unwrap();
        Self {
            host,
            view: EditorView::new(state),
            session,
            slot,
            sources,
        }
    }

    fn dispatch(&mut self, spec: TransactionSpec<'_>, now: Duration) {
        let report = self.view.dispatch(&[spec]).unwrap();
        self.session.update(&report.transactions()[0], now).unwrap();
    }

    fn action(&mut self, at: u64, action: &str, arg: &str) -> String {
        let now = Duration::from_millis(at);
        while let Some(due) = self.session.deadline().filter(|&due| due <= now) {
            self.host.lock().unwrap().now = due.as_millis().try_into().unwrap();
            assert!(self.session.poll(due).unwrap());
        }
        self.host.lock().unwrap().now = at;
        let requests = self.host.lock().unwrap().requests.clone();
        let was_aborted = requests
            .iter()
            .map(|(_, request)| request.aborted())
            .collect::<Vec<_>>();
        match action {
            "start" => assert!(self.session.start_completion(now)),
            "poll" => (),
            "sources" => self.dispatch(
                TransactionSpec {
                    effects: &[self.slot.reconfigure(registrations(arg, &self.sources))],
                    ..TransactionSpec::default()
                },
                now,
            ),
            "move" => self.dispatch(
                TransactionSpec {
                    selection: Some(&EditorSelection::single(2, 2)),
                    ..TransactionSpec::default()
                },
                now,
            ),
            "type" => {
                let pos = self.view.state().selection().main().head();
                self.dispatch(
                    TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: pos..pos,
                            insert: TextInput::Units(&[u16::from(b'o')]),
                        }])),
                        selection: Some(&EditorSelection::single(pos + 1, pos + 1)),
                        user_event: Some("input.type"),
                        ..TransactionSpec::default()
                    },
                    now,
                );
            }
            "reply" => {
                let index = arg.parse::<usize>().unwrap();
                let (id, request) = &requests[index];
                self.host
                    .lock()
                    .unwrap()
                    .events
                    .push(format!("reply:{arg}:{}", u8::from(request.aborted())));
                let label = format!("{id}{arg}").encode_utf16().collect::<Vec<_>>();
                assert_eq!(
                    self.session.resolve_with_hooks_at(
                        request,
                        Ok(Some(Arc::new(
                            unfiltered(2..request.position(), &label).into()
                        ))),
                        now,
                    ),
                    Ok(!request.aborted()),
                );
                assert_eq!(self.session.resolve(request, Ok(None)), Ok(false));
            }
            _ => panic!("unknown action: {action}"),
        }
        let mut host = self.host.lock().unwrap();
        for (index, ((_, request), was_aborted)) in requests.iter().zip(was_aborted).enumerate() {
            if !was_aborted && request.aborted() {
                host.events.push(format!("abort:{index}:{at}"));
            }
        }
        let labels = joined(
            self.session
                .displayed_rows()
                .iter()
                .map(|row| String::from_utf16(&row.item.label).unwrap()),
            ",",
        );
        format!(
            "{at}\t{action}\t{arg}\t{}\t{}\t{labels}\t{}",
            self.session
                .deadline()
                .map_or_else(|| "-".into(), |due| due.as_millis().to_string()),
            format!("{:?}", self.session.status()).to_lowercase(),
            joined(host.events.drain(..), ","),
        )
    }
}

#[test]
fn registered_source_removal_matches_pinned_deferred_requests() {
    let mut replay = None;
    let mut name = "";
    for line in include_str!("../fixtures/completion_source_removal_utf16.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let mut fields = line.split('\t');
        let at = fields.next().unwrap();
        if at == "case" {
            name = fields.next().unwrap();
            replay = Some(ReplayRemoval::new(fields.next().unwrap(), true));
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

#[test]
fn dropping_the_session_aborts_only_unsettled_detached_requests() {
    for settles in [false, true] {
        let mut replay = ReplayRemoval::new("a", false);
        replay.action(0, "start", "-");
        replay.action(50, "poll", "-");
        let request = replay.host.lock().unwrap().requests[0].1.clone();
        replay.action(51, "sources", "-");
        assert_eq!(replay.session.status(), CompletionStatus::Inactive);
        assert!(!request.aborted());
        if settles {
            replay.action(52, "reply", "0");
            assert!(replay.session.displayed_rows().is_empty());
        }
        drop(replay);
        assert_eq!(request.aborted(), !settles);
    }
}
