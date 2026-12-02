//! Replay the rendered completion-list window from pinned Chromium.

use std::{num::NonZeroUsize, sync::Arc, time::Duration};

use codemirror_autocomplete::{
    SectionRank,
    session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStep, SourceId, SourceResult,
    },
};
use codemirror_state::EditorState;

struct Replay {
    session: CompletionSession,
    items: Arc<[CompletionItem]>,
    now: Duration,
}

impl Replay {
    fn new(total: usize, limit: Option<NonZeroUsize>) -> Self {
        let session = CompletionSession::new(
            &EditorState::new(""),
            CompletionConfig {
                select_on_open: limit.is_none(),
                interaction_delay: Duration::ZERO,
                ..Default::default()
            },
            [SourceId(1)],
        );
        let session = match limit {
            Some(limit) => session.with_max_rendered_options(limit),
            None => session,
        };
        let items = (0..total)
            .map(|i| {
                let mut item = CompletionItem::new(format!("x{i:03}"));
                let section = match i {
                    0..3 => "A",
                    3..7 => "B",
                    _ => "C",
                };
                item.section = Some((section.to_owned(), SectionRank::ByName));
                item
            })
            .collect();
        Self {
            session,
            items,
            now: Duration::ZERO,
        }
    }

    fn reply(&mut self, action: &str) {
        self.now = self.session.deadline().unwrap();
        let queries = self.session.take_queries(self.now);
        let [query] = &queries[..] else {
            panic!("expected one query");
        };
        let result = (action != "empty").then(|| {
            let items = if action == "short" {
                Arc::from(&self.items[..3])
            } else {
                Arc::clone(&self.items)
            };
            SourceResult::new(0, items)
                .with_valid_for_regex("x?")
                .unwrap()
        });
        assert!(self.session.finish_query(query, result, self.now).unwrap());
    }

    fn step(&mut self, action: &str) -> Option<bool> {
        match action {
            "open" | "refresh" => {
                assert!(self.session.start_completion(self.now));
                if action == "open" {
                    self.reply(action);
                }
            }
            "reply" | "short" | "empty" => self.reply(action),
            "close" => assert!(self.session.close_completion()),
            "type" => {
                let mut state = self.session.state().clone();
                let transaction = state
                    .replace_selection("x")
                    .unwrap()
                    .with_user_event("input.type");
                let changes = transaction.changes().desc(state.text().len()).unwrap();
                state.update(transaction).unwrap();
                self.session
                    .update(&state, &changes, true, Some("input.type"), self.now)
                    .unwrap();
            }
            "up" | "down" => {
                return Some(
                    self.session
                        .move_selection(action == "down", CompletionStep::Option, self.now)
                        .unwrap(),
                );
            }
            "top" | "bottom" => {
                let plan = self.session.popup_render_plan().unwrap();
                let index = if action == "top" {
                    plan.previous_index()
                } else {
                    plan.next_index()
                };
                assert!(index.is_some(), "no continuation for {action}");
                self.session.set_selected_completion(index).unwrap();
            }
            command => {
                let index = (command != "clear")
                    .then(|| command.strip_prefix('s').unwrap().parse().unwrap());
                self.session.set_selected_completion(index).unwrap();
            }
        }
        None
    }

    fn snapshot(&self, handled: Option<bool>) -> String {
        let mut columns = vec![
            number(handled.map(u8::from)),
            self.session.options().unwrap().len().to_string(),
            number(self.session.selected_completion_index().unwrap()),
        ];
        match (self.session.popup_render_plan(), self.session.popup()) {
            (Some(plan), Some(full)) => {
                assert_eq!(plan.anchor, full.anchor);
                assert_eq!(plan.disabled, full.disabled);
                assert_eq!(plan.total_options, full.rows.len());
                assert_eq!(plan.rows.len(), plan.range.len());
                let mut selected = None;
                let mut headers = Vec::new();
                for (i, row) in plan.range.clone().zip(&plan.rows) {
                    let full_row = &full.rows[i];
                    assert_eq!(row.option.id, full_row.id);
                    assert_eq!(row.option.item.label, format!("x{i:03}"));
                    assert_eq!(row.option.match_ranges, full_row.match_ranges);
                    assert_eq!(row.option.selected, full_row.selected);
                    if row.option.selected {
                        assert!(selected.replace(i).is_none());
                    }
                    if let Some(header) = row.section_header {
                        headers.push(format!("{i}:{header}"));
                    }
                }
                columns.extend([
                    format!("{}..{}", plan.range.start, plan.range.end),
                    number(plan.previous_index()),
                    number(plan.next_index()),
                    u8::from(plan.disabled).to_string(),
                    number(selected),
                    if headers.is_empty() {
                        "-".to_owned()
                    } else {
                        headers.join(",")
                    },
                ]);
            }
            (None, None) => columns.extend(std::iter::repeat_n("-".to_owned(), 6)),
            _ => panic!("render plan and full popup disagree on whether the popup is open"),
        }
        columns.join("\t")
    }
}

fn number(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "-".to_owned(), |number| number.to_string())
}

#[test]
fn replay_render_windows_headers_and_continuations() {
    let mut scenario = "";
    let mut replay = Replay::new(0, None);
    for row in include_str!("fixtures/completion_render_window.tsv").lines() {
        let mut columns = row.splitn(5, '\t');
        let name = columns.next().unwrap();
        let total = columns.next().unwrap();
        let limit = columns.next().unwrap();
        let action = columns.next().unwrap();
        let expected = columns.next().unwrap();
        if name != scenario {
            scenario = name;
            let limit = (limit != "-").then(|| limit.parse().unwrap());
            replay = Replay::new(total.parse().unwrap(), limit);
        }
        let handled = replay.step(action);
        assert_eq!(replay.snapshot(handled), expected, "{name}: {action}");
    }
}
