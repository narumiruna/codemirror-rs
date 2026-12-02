//! Replay composition events from pinned `@codemirror/autocomplete` in Chromium.

use std::time::Duration;

use codemirror_autocomplete::session::{
    CompletionConfig, CompletionItem, CompletionQuery, CompletionSession, CompletionStatus,
    SourceId, SourceResult,
};
use codemirror_state::{EditorSelection, EditorState, Transaction};

struct Replay {
    state: EditorState,
    session: CompletionSession,
    calls: Vec<CompletionQuery>,
}

impl Replay {
    fn new(activate_on_typing: bool) -> Self {
        let mut state = EditorState::new("😀 fa");
        state
            .update(Transaction::default().with_selection(EditorSelection::single(7, 7)))
            .unwrap();
        let session = CompletionSession::new(
            &state,
            CompletionConfig {
                activate_on_typing,
                typing_delay: Duration::from_millis(10),
                ..Default::default()
            },
            [SourceId(1)],
        );
        Self {
            state,
            session,
            calls: Vec::new(),
        }
    }

    fn advance(&mut self, now: Duration) {
        while let Some(due) = self.session.deadline().filter(|&due| due <= now) {
            self.calls.extend(self.session.take_queries(due));
        }
    }

    fn apply(&mut self, transaction: Transaction, now: Duration) {
        let changes = transaction.changes().desc(self.state.text().len()).unwrap();
        self.state.update(transaction.clone()).unwrap();
        self.session
            .update(
                &self.state,
                &changes,
                transaction.selection().is_some(),
                transaction.user_event(),
                now,
            )
            .unwrap();
    }

    fn step(&mut self, action: &str, now: Duration) {
        self.advance(now);
        match action {
            "tick" => (),
            "start" => self.session.composition_start(),
            "end" => self.session.composition_end(now),
            "type" => self.apply(
                self.state
                    .replace_selection("x")
                    .unwrap()
                    .with_user_event("input.type.compose"),
                now,
            ),
            "move" => self.apply(
                Transaction::default().with_selection(EditorSelection::single(6, 6)),
                now,
            ),
            "explicit" => assert!(self.session.start_completion(now)),
            "close" => assert!(self.session.close_completion()),
            reply => {
                let index: usize = reply.strip_prefix("reply").unwrap().parse().unwrap();
                let mut result =
                    SourceResult::new(5, [CompletionItem::new(format!("option{index}"))]);
                result.filter = false;
                let query = &self.calls[index];
                assert_eq!(
                    self.session.finish_query(query, Some(result), now).unwrap(),
                    !query.is_cancelled(),
                );
                self.advance(now);
            }
        }
    }
}

#[test]
fn replay_composition_and_async_provider_lifetimes() {
    let mut scenario = "";
    let mut replay = Replay::new(true);
    for row in include_str!("fixtures/composition_completion.tsv").lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let [name, activates, ms, action, status, calls, aborts, labels] = fields[..] else {
            panic!("invalid fixture row: {row}");
        };
        if name != scenario {
            scenario = name;
            replay = Replay::new(activates == "1");
        }
        replay.step(action, Duration::from_millis(ms.parse().unwrap()));
        let actual_status = match replay.session.status() {
            CompletionStatus::Inactive => "-",
            CompletionStatus::Pending => "pending",
            CompletionStatus::Active => "active",
        };
        let actual_calls = replay
            .calls
            .iter()
            .map(|query| format!("{}:{}", query.position, u8::from(query.explicit)))
            .collect::<Vec<_>>()
            .join(",");
        let actual_aborts = replay
            .calls
            .iter()
            .filter(|query| query.is_cancelled())
            .count();
        let options = replay.session.options().unwrap();
        let actual_labels = options
            .iter()
            .map(|option| option.item.label.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let dash_if_empty = |value: String| {
            if value.is_empty() {
                "-".to_owned()
            } else {
                value
            }
        };
        assert_eq!(actual_status, status, "{row}");
        assert_eq!(dash_if_empty(actual_calls), calls, "{row}");
        assert_eq!(actual_aborts.to_string(), aborts, "{row}");
        assert_eq!(dash_if_empty(actual_labels), labels, "{row}");
    }
}

#[test]
fn host_teardown_clears_deferred_composition_restart() {
    let mut replay = Replay::new(false);
    for action in ["start", "type", "move", "end"] {
        replay.step(action, Duration::ZERO);
    }
    assert_eq!(replay.session.deadline(), Some(Duration::from_millis(20)));
    replay.session.close();
    assert_eq!(replay.session.deadline(), None);
    assert!(
        replay
            .session
            .take_queries(Duration::from_millis(100))
            .is_empty()
    );
    assert_eq!(replay.session.status(), CompletionStatus::Inactive);
}
