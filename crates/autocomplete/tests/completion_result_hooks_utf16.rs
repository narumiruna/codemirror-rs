//! Replay synchronous and deferred hook traces from the pinned completion plugin.

use std::{
    cmp::Ordering,
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionGetMatch, CompletionRequest, CompletionResultWithHooks,
    CompletionSourceConfig, CompletionSourceResult, CompletionSourceSession, CompletionValidity,
    DeferredCompletionSource, completion_source_with_hooks, deferred_completion_source,
    set_selected_completion,
};
use codemirror_state::{
    EditError,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;

const SEP: &[u16] = &[0xd800, 0x7c];
const LABEL: u16 = 0xd810;
const LOW: u16 = 0xdc01;

#[derive(Default)]
struct Host {
    now: u64,
    calls: usize,
    requests: Vec<CompletionRequest>,
    events: Vec<String>,
}

type Inbox = Arc<Mutex<Host>>;

impl Host {
    fn call(&mut self, state: &EditorState, pos: usize, explicit: bool) {
        self.events.push(format!(
            "call:{}:{}:{pos}:{}:{}",
            self.calls,
            self.now,
            u8::from(explicit),
            doc(state)
        ));
        self.calls += 1;
    }
}

fn joined(parts: impl IntoIterator<Item = String>, separator: &str) -> String {
    let parts = parts.into_iter().collect::<Vec<_>>();
    if parts.is_empty() {
        "-".into()
    } else {
        parts.join(separator)
    }
}

fn units(text: &[u16]) -> String {
    joined(text.iter().map(|unit| format!("{unit:x}")), ".")
}

fn doc(state: &EditorState) -> String {
    units(&state.slice_doc(0..state.text().len()).unwrap())
}

fn number(number: Option<usize>) -> String {
    number.map_or_else(|| "-".into(), |number| number.to_string())
}

fn valid_for(host: &Inbox, tag: u16) -> CompletionValidity {
    let host = host.clone();
    Arc::new(move |text, range, state| {
        host.lock().unwrap().events.push(format!(
            "valid:{tag}:{}:{}:{}:{}",
            range.start,
            range.end,
            state.selection().main().head(),
            units(text)
        ));
        tag != 0 && matches!(text.last(), Some(&0xdc00 | &LOW))
    })
}

fn get_match(host: &Inbox, tag: u16, enabled: bool) -> Option<CompletionGetMatch> {
    if !enabled {
        return None;
    }
    let host = host.clone();
    Some(Arc::new(move |item, found| {
        assert!(found.is_none());
        host.lock()
            .unwrap()
            .events
            .push(format!("match:{tag}:{}", units(&item.label)));
        let start = 1 + usize::from(tag % 2);
        std::iter::once(start..start + 1).collect()
    }))
}

fn payload(
    host: &Inbox,
    tag: u16,
    from: usize,
    to: Option<usize>,
    custom_match: bool,
) -> CompletionSourceResult {
    let label = [LABEL + tag];
    let item = Completion {
        display_label: custom_match.then_some(&[97, 0xd83d, 0xde00][..]),
        ..Completion::new(&label)
    };
    CompletionSourceResult {
        from,
        to,
        options: Arc::new([Arc::new((&item).into())]),
        filter: false,
        commit_characters: Vec::new(),
        valid_for: Some(valid_for(host, tag)),
    }
}

fn hooked(host: &Inbox, name: &'static str, pos: usize) -> Arc<CompletionResultWithHooks> {
    let from = if name == "guard-backspace" {
        pos - 1
    } else {
        2
    };
    let custom_match = name.starts_with("get-match");
    let mut result = payload(host, 0, from, None, custom_match);
    if name == "get-match-invalid" {
        return Arc::new(CompletionResultWithHooks {
            get_match: Some(Arc::new(|_, _| std::iter::once(3..4).collect())),
            ..result.into()
        });
    }
    if name == "get-match-retain" {
        result.valid_for = Some(Arc::new(|_, _, _| true));
        return Arc::new(CompletionResultWithHooks {
            get_match: get_match(host, 0, true),
            ..result.into()
        });
    }
    Arc::new(CompletionResultWithHooks {
        result,
        get_match: get_match(host, 0, custom_match),
        map: Some(Arc::new({
            let host = host.clone();
            move |current, changes| {
                let result = &current.result;
                let tag = result.options[0].label[0] - LABEL;
                let ranges = changes
                    .changed_ranges()
                    .map(|(a, b)| format!("{}-{}-{}-{}", a.start, a.end, b.start, b.end));
                host.lock().unwrap().events.push(format!(
                    "map:{tag}:{}:{}:{}:{}:{}",
                    result.from,
                    number(result.to),
                    changes.length(),
                    changes.new_length(),
                    joined(ranges, "/")
                ));
                (!name.starts_with("drop-")).then(|| {
                    let mut next = (**current).clone();
                    next.result = payload(&host, tag + 1, 0, Some(0), custom_match);
                    next.get_match = get_match(&host, tag + 1, custom_match);
                    Arc::new(next)
                })
            }
        })),
        update: Some(Arc::new({
            let host = host.clone();
            move |current, range, context| {
                let result = &current.result;
                let tag = result.options[0].label[0] - LABEL;
                host.lock().unwrap().events.push(format!(
                    "update:{tag}:{}:{}:{}:{}:{}:{}:{}",
                    result.from,
                    number(result.to),
                    range.start,
                    range.end,
                    context.position,
                    u8::from(context.explicit),
                    doc(context.state)
                ));
                if name.ends_with("-retry") {
                    return None;
                }
                if name == "active" && tag == 5 {
                    return Some(current.clone());
                }
                let mut next = (**current).clone();
                let to = if name == "invalid" {
                    Some(context.state.text().len() + 1)
                } else {
                    result.to.is_none().then_some(context.position + 1)
                };
                next.result = payload(&host, tag + 1, range.start + 1, to, custom_match);
                next.get_match = get_match(&host, tag + 1, custom_match && tag < 2);
                Some(Arc::new(next))
            }
        })),
    })
}

struct Replay {
    name: &'static str,
    host: Inbox,
    view: EditorView,
    session: CompletionSourceSession,
}

impl Replay {
    fn new(name: &'static str, deferred: bool) -> Self {
        let host = Inbox::default();
        let inbox = Arc::downgrade(&host);
        let source = if deferred {
            deferred_completion_source(DeferredCompletionSource::new(false, move |request| {
                let owner = inbox.upgrade().unwrap();
                let mut host = owner.lock().unwrap();
                host.call(request.state(), request.position(), request.explicit());
                host.requests.push(request);
            }))
        } else {
            completion_source_with_hooks(Arc::new(move |state, pos, explicit| {
                let host = inbox.upgrade().unwrap();
                host.lock().unwrap().call(state, pos, explicit);
                Ok(Some(hooked(&host, name, pos)))
            }))
        };
        let text =
            Text::from_lines(&[&[b'a'.into(), 0xd83d, 0xde00], &[0xdc00, b'z'.into()]]).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(5, 5),
            Extension::group([
                StateConfig::default().with_line_separator(SEP).into(),
                source,
            ]),
        )
        .unwrap();
        let session =
            CompletionSourceSession::new(&state, CompletionSourceConfig::default(), |_, _| {
                Ordering::Equal
            })
            .unwrap();
        Self {
            name,
            host,
            view: EditorView::new(state),
            session,
        }
    }

    fn action(&mut self, ms: u64, action: &str) -> Result<(), EditError> {
        let now = Duration::from_millis(ms);
        while let Some(due) = self.session.deadline().filter(|&due| due <= now) {
            self.host.lock().unwrap().now = due.as_millis().try_into().unwrap();
            assert!(self.session.poll(due)?);
        }
        assert!(!self.session.poll(now)?);
        self.host.lock().unwrap().now = ms;
        let pos = self.view.state().selection().main().head();
        let typing = Some("input.type.compose");
        let (edit, caret, user_event) = match action {
            "poll" => return Ok(()),
            "start" => {
                assert!(self.session.start_completion(now));
                return Ok(());
            }
            "close" => {
                assert!(self.session.close_completion());
                return Ok(());
            }
            "accept" => {
                let state = self.view.state().clone();
                let pick = self
                    .session
                    .ready()
                    .unwrap()
                    .accept_selected(&state)?
                    .unwrap();
                let update = self.view.dispatch_prepared(pick)?;
                for step in update.transactions() {
                    self.session.update(step, now)?;
                }
                return Ok(());
            }
            "reply" | "fresh" => {
                let id = usize::from(action == "fresh");
                let request = {
                    let mut host = self.host.lock().unwrap();
                    let request = host.requests[id].clone();
                    host.events
                        .push(format!("reply:{id}:{}", u8::from(request.aborted())));
                    request
                };
                let result = hooked(&self.host, self.name, request.position());
                assert_eq!(
                    self.session
                        .resolve_with_hooks(&request, Ok(Some(result)))?,
                    !request.aborted()
                );
                return Ok(());
            }
            "low" => (Some((pos..pos, &[LOW][..])), Some(pos + 1), typing),
            "type-unit" => (
                Some((pos..pos, &[LOW][..])),
                Some(pos + 1),
                Some("input.type"),
            ),
            "high" => (Some((pos..pos, &[0xd802][..])), Some(pos + 1), typing),
            "past" => (Some((pos..pos, &[0xd802][..])), Some(pos + 2), typing),
            "back" => (
                Some((pos - 1..pos, &[][..])),
                Some(pos - 1),
                Some("delete.backward"),
            ),
            "prefix" => (Some((0..0, &[0xd801][..])), None, None),
            "type-start" => (Some((2..2, &[0xd801][..])), None, typing),
            "touch" => (Some((pos..pos, &[0xd801][..])), None, None),
            "empty" => (None, None, typing),
            "empty-selected" => (None, Some(pos), typing),
            "move" => (None, Some(2), None),
            "unselect" => (None, None, None),
            _ => panic!("unexpected action {action}"),
        };
        let changes = edit.map(|(range, insert)| {
            [ChangeSpec {
                range,
                insert: TextInput::Units(insert),
            }]
        });
        let selection = caret.map(|pos| EditorSelection::single(pos, pos));
        let effect = (action == "unselect").then(|| set_selected_completion(None));
        let update = self.view.dispatch(&[TransactionSpec {
            changes: changes
                .as_ref()
                .map(|changes| TransactionChanges::Specs(changes)),
            selection: selection.as_ref(),
            effects: effect.as_slice(),
            user_event,
            ..TransactionSpec::default()
        }])?;
        for step in update.transactions() {
            self.session.update(step, now)?;
        }
        Ok(())
    }

    fn trace(&self, step: &str) -> String {
        let state = self.view.state();
        let ready = self.session.ready();
        assert!(ready.is_none_or(|ready| ready.is_open_for(state)));
        let rows = ready.into_iter().flat_map(|ready| ready.rows()).map(|row| {
            let mut trace = format!(
                "{}:{}:{}",
                row.range.start,
                row.range.end,
                units(&row.item.label)
            );
            if self.name.starts_with("get-match") {
                trace.push(':');
                trace.push_str(&joined(
                    row.match_ranges
                        .iter()
                        .flat_map(|range| [range.start, range.end])
                        .map(|n| n.to_string()),
                    ".",
                ));
            }
            trace
        });
        format!(
            "{step}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.session
                .deadline()
                .map_or_else(|| "-".into(), |due| due.as_millis().to_string()),
            format!("{:?}", self.session.status()).to_lowercase(),
            state.selection().main().head(),
            doc(state),
            joined(rows, ","),
            number(ready.and_then(|ready| ready.selected_index())),
            joined(self.host.lock().unwrap().events.drain(..), ",")
        )
    }
}

#[test]
fn replay_pinned_result_hooks() {
    let mut replay = None;
    for line in include_str!("fixtures/completion_result_hooks_utf16.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let (step, rest) = line.split_once('\t').unwrap();
        let (action, rest) = rest.split_once('\t').unwrap();
        if step == "case" {
            replay = Some(Replay::new(action, rest == "deferred"));
        } else {
            let replay = replay.as_mut().unwrap();
            replay.action(step.parse().unwrap(), action).unwrap();
            assert_eq!(
                replay.trace(&line[..step.len() + 1 + action.len()]),
                line,
                "{}",
                replay.name
            );
        }
    }
}

#[test]
fn invalid_custom_ranges_close_both_sync_and_deferred_results() {
    for deferred in [false, true] {
        let mut replay = Replay::new("get-match-invalid", deferred);
        replay.action(0, "start").unwrap();
        let result = replay.action(50, "poll");
        if deferred {
            assert_eq!(result, Ok(()));
            assert_eq!(replay.action(51, "reply"), Err(EditError::InvalidRange));
        } else {
            assert_eq!(result, Err(EditError::InvalidRange));
        }
        assert!(replay.session.ready().is_none());
        assert!(replay.session.deadline().is_none());
    }
}

#[test]
fn invalid_update_range_closes_both_sync_and_deferred_results() {
    for deferred in [false, true] {
        let mut replay = Replay::new("invalid", deferred);
        replay.action(0, "start").unwrap();
        replay.action(50, "poll").unwrap();
        let result = replay.action(51, "high");
        if deferred {
            assert_eq!(result, Ok(()));
            assert_eq!(replay.action(52, "reply"), Err(EditError::InvalidRange));
        } else {
            assert_eq!(result, Err(EditError::InvalidRange));
        }
        assert!(replay.session.ready().is_none());
        assert!(replay.session.deadline().is_none());
    }
}
