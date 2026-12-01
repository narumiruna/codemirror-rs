//! Compare command dismissal with the pinned autocomplete package in Chromium.

use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionQuery, CompletionSession, CompletionStatus,
        SourceId, SourceResult,
    },
};

fn at(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

struct Replay {
    name: &'static str,
    state: EditorState,
    session: CompletionSession,
    queries: Vec<CompletionQuery>,
}

impl Replay {
    fn new(name: &'static str) -> Self {
        let mut state = EditorState::new("前 f");
        state
            .update(Transaction::default().with_selection(EditorSelection::single(5, 5)))
            .unwrap();
        let mut session = CompletionSession::new(
            &state,
            CompletionConfig {
                typing_delay: at(80),
                ..Default::default()
            },
            [SourceId(1)],
        );
        assert!(session.start_completion(at(0)));
        Self {
            name,
            state,
            session,
            queries: Vec::new(),
        }
    }

    fn tick(&mut self, ms: u64) {
        self.queries.extend(self.session.take_queries(at(ms)));
    }

    fn edit(&mut self, transaction: Transaction) {
        let changes = transaction.changes().desc(self.state.text().len()).unwrap();
        let selection_set = transaction.selection().is_some();
        let event = transaction.user_event().map(str::to_owned);
        self.state.update(transaction).unwrap();
        self.session
            .update(
                &self.state,
                &changes,
                selection_set,
                event.as_deref(),
                at(55),
            )
            .unwrap();
    }

    fn record(&self, rows: &mut Vec<String>, step: &str, handled: Option<bool>) {
        let calls = self
            .queries
            .iter()
            .map(|query| {
                format!(
                    "{}@{}:{}",
                    query.state().text().as_str(),
                    query.position,
                    u8::from(query.explicit)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let aborts = self
            .queries
            .iter()
            .filter(|query| query.is_cancelled())
            .count();
        let status = match self.session.status() {
            CompletionStatus::Inactive => "-",
            CompletionStatus::Pending => "pending",
            CompletionStatus::Active => "active",
        };
        let labels = self
            .session
            .options()
            .unwrap()
            .iter()
            .map(|option| option.item.label.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let nonempty = |value: String| {
            if value.is_empty() {
                "-".to_owned()
            } else {
                value
            }
        };
        rows.push(format!(
            "{}\t{step}\t{}\t{}\t{aborts}\t{status}\t{}",
            self.name,
            handled.map_or("-", |handled| if handled { "true" } else { "false" }),
            nonempty(calls),
            nonempty(labels),
        ));
    }
}

#[test]
fn command_dismissal_keeps_the_provider_busy_until_reply_or_cancellation() {
    let mut rows = Vec::new();
    for name in [
        "close",
        "restart",
        "restart_empty",
        "type",
        "move",
        "before_timer",
    ] {
        let mut replay = Replay::new(name);
        if name != "before_timer" {
            replay.tick(55);
        }
        let handled = replay.session.close_completion();
        replay.record(&mut rows, "closed", Some(handled));
        let handled = replay.session.close_completion();
        replay.record(&mut rows, "close_again", Some(handled));
        if name.starts_with("restart") {
            let handled = replay.session.start_completion(at(55));
            replay.record(&mut rows, "start_again", Some(handled));
        } else if name == "type" {
            replay.edit(
                replay
                    .state
                    .replace_selection("o")
                    .unwrap()
                    .with_user_event("input.type"),
            );
            replay.record(&mut rows, "typed", None);
        } else if name == "move" {
            replay.edit(Transaction::default().with_selection(EditorSelection::single(4, 4)));
            replay.record(&mut rows, "moved", None);
        }
        replay.tick(155);
        replay.record(&mut rows, "after_wait", None);
        if name == "before_timer" {
            continue;
        }
        let result = (name != "restart_empty").then(|| {
            SourceResult::new(4, [CompletionItem::new("fox")])
                .with_valid_for_regex("[A-Za-z0-9_]*")
                .unwrap()
        });
        replay
            .session
            .finish_query(&replay.queries[0], result, at(155))
            .unwrap();
        replay.tick(155);
        replay.record(&mut rows, "old_reply", None);
        if name == "restart_empty" {
            replay.tick(255);
            replay.record(&mut rows, "after_empty", None);
        }
        if let Some(query) = replay.queries.get(1) {
            replay
                .session
                .finish_query(
                    query,
                    Some(SourceResult::new(4, [CompletionItem::new("follow")])),
                    at(255),
                )
                .unwrap();
            replay.record(&mut rows, "new_reply", None);
        }
    }
    let expected: Vec<_> = include_str!("fixtures/autocomplete_close_requests.tsv")
        .lines()
        .collect();
    for (actual, expected) in rows.iter().zip(&expected) {
        assert_eq!(actual, expected);
    }
    assert_eq!(rows.len(), expected.len());
}

#[test]
fn host_close_cancels_a_request_retained_after_command_dismissal() {
    let mut replay = Replay::new("host_close");
    replay.tick(55);
    let query = &replay.queries[0];
    assert!(replay.session.close_completion());
    assert!(!query.is_cancelled());
    replay.session.close();
    assert!(query.is_cancelled());
    assert!(!replay.session.finish_query(query, None, at(60)).unwrap());
    assert_eq!(replay.session.deadline(), None);
}
