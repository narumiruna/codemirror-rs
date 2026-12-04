//! Replay selection effects captured from the pinned completion popup.

use std::{num::NonZeroUsize, sync::Arc, time::Duration};

use codemirror_autocomplete::session::{
    CompletionConfig, CompletionItem, CompletionSession, SourceId, SourceResult,
    set_selected_completion_effect,
};
use codemirror_state::{
    Change, ChangeSet, EditError, EditorSelection, EditorState, Transaction, transaction_filter,
};
use codemirror_view::view::EditorView;

struct Replay {
    view: EditorView<()>,
    session: CompletionSession,
    options: Arc<[CompletionItem]>,
    now: Duration,
}

impl Replay {
    fn new() -> Self {
        let filter = transaction_filter(|_, tx| {
            Ok(if tx.is_user_event("test.drop") {
                Transaction::default()
            } else {
                tx
            })
        });
        let mut state = EditorState::with_extensions("前 a", filter).unwrap();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(5, 5)))
            .unwrap();
        let session = CompletionSession::new(
            &state,
            CompletionConfig {
                select_on_open: false,
                ..CompletionConfig::default()
            },
            [SourceId(1)],
        )
        .with_max_rendered_options(NonZeroUsize::MIN);
        Self {
            view: EditorView::new(state),
            session,
            options: ["abacus", "apple", "apricot"]
                .map(CompletionItem::new)
                .into(),
            now: Duration::ZERO,
        }
    }

    fn apply(&mut self, proposed: Transaction) -> Result<(), EditError> {
        let mut resolved = None;
        self.view.update_checked(
            proposed.clone(),
            (),
            |tx| {
                resolved = Some(tx.clone());
                Ok(())
            },
            |_| (None, ()),
        )?;
        assert!(!self.session.update_after_apply(
            self.view.state(),
            &proposed,
            &resolved.unwrap(),
            self.now,
        )?);
        Ok(())
    }

    fn reply(&mut self) {
        self.now = self.session.deadline().unwrap();
        let [query]: [_; 1] = self.session.take_queries(self.now).try_into().unwrap();
        let result = SourceResult::new(4, self.options.clone())
            .with_valid_for_regex("[a-z]*")
            .unwrap();
        assert!(
            self.session
                .finish_query(&query, Some(result), self.now)
                .unwrap()
        );
    }

    fn step(&mut self, action: &str) {
        if matches!(action, "open" | "disabled-select") {
            assert!(self.session.start_completion(self.now));
        }
        let tx = match action {
            "open" | "refresh" => return self.reply(),
            "before-open" | "disabled-select" => selection([Some(1)]),
            "select" => selection([Some(2)]),
            "ordered-effects" => selection([Some(1), Some(99)]),
            "filtered-clear" => selection([None]).with_user_event("test.drop"),
            "clear" => selection([None]),
            "edit-and-select" => edit(5..5, "p", 6, "input.type")
                .with_effects([set_selected_completion_effect(Some(0))]),
            "edit-and-clear" => edit(5..6, "", 5, "delete.backward")
                .with_effects([set_selected_completion_effect(None)]),
            "no-intermediate-scroll" => selection([Some(2), None]),
            _ => panic!("unknown action {action}"),
        };
        self.apply(tx).unwrap();
        if action == "select" {
            let invalid = edit(1..1, "?", 6, "input.type")
                .with_effects([set_selected_completion_effect(None)]);
            assert_eq!(self.apply(invalid), Err(EditError::InvalidRange));
        }
    }

    fn snapshot(&self) -> String {
        let options = self.session.options().unwrap();
        let labels = options
            .iter()
            .map(|o| o.item.label.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let index = self
            .session
            .selected_completion_index()
            .unwrap()
            .map_or_else(|| "-".into(), |i| i.to_string());
        let selected = self.session.selected_completion().unwrap();
        let plan = self.session.popup_render_plan();
        let rows = plan.as_ref().map_or(&[][..], |plan| plan.rows.as_slice());
        [
            self.view.state().text().as_str(),
            &labels,
            &index,
            selected.as_ref().map_or("-", |o| o.item.label.as_str()),
            rows.iter()
                .find(|r| r.option.selected)
                .map_or("-", |r| r.option.item.label.as_str()),
            rows.first().map_or("-", |r| r.option.item.label.as_str()),
        ]
        .join("\t")
    }
}

fn selection<const N: usize>(indices: [Option<usize>; N]) -> Transaction {
    Transaction::default().with_effects(indices.map(set_selected_completion_effect))
}

fn edit(range: std::ops::Range<usize>, text: &str, caret: usize, event: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(range, text)).unwrap())
        .with_selection(EditorSelection::single(caret, caret))
        .with_user_event(event)
}

#[test]
fn replay_selection_effects_after_accepted_transactions() {
    let mut replay = Replay::new();
    for row in include_str!("fixtures/completion_selection_effect.tsv").lines() {
        let (action, expected) = row.split_once('\t').unwrap();
        replay.step(action);
        assert_eq!(replay.snapshot(), expected, "{action}");
    }
}
