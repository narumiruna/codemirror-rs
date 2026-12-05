use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_rs::{
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateEffect, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
    view::utf16::tooltips::{
        HoverOptions, HoverPointer, HoverRequest, HoverSession, HoverSide, HoverTarget,
        HoverTooltip, Tooltip, hover_tooltip_with_time,
    },
};
use serde_json::{Value, json};

fn position(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn millis(value: &Value) -> Duration {
    Duration::from_millis(value.as_u64().unwrap())
}

fn target(value: &Value) -> HoverTarget {
    HoverTarget {
        pos: position(&value[0]),
        side: match value[1].as_i64().unwrap() {
            -1 => HoverSide::Before,
            1 => HoverSide::After,
            _ => unreachable!(),
        },
    }
}

fn tips(value: &Value) -> Vec<Tooltip> {
    if value.is_null() {
        return Vec::new();
    }
    let mut tip = Tooltip::new(position(&value[0]));
    tip.end = value[1].as_u64().map(|end| end.try_into().unwrap());
    vec![tip]
}

fn apply(state: &EditorState, spec: TransactionSpec<'_>) -> EditorState {
    state
        .prepare_transaction(&[spec])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

struct Replay {
    state: EditorState,
    epoch: Instant,
    sources: Vec<HoverTooltip>,
    session: HoverSession,
    hit: Option<HoverTarget>,
    deferred: HashMap<String, HoverRequest>,
}

impl Replay {
    fn new(text: &Text, times: &Value) -> Self {
        let sources: Vec<_> = times
            .as_array()
            .unwrap()
            .iter()
            .map(|time| hover_tooltip_with_time(HoverOptions::default(), millis(time)))
            .collect();
        let state = EditorState::new_with_extensions(
            TextInput::Text(text),
            EditorSelection::single(0, 0),
            Extension::group(sources.iter().map(HoverTooltip::extension)),
        )
        .unwrap();
        let epoch = Instant::now();
        let mut session = HoverSession::default();
        session.view_updated(&state, epoch);
        Self {
            state,
            epoch,
            sources,
            session,
            hit: None,
            deferred: HashMap::new(),
        }
    }

    fn complete(&mut self, now: Instant, request: HoverRequest, value: &Value) {
        if let Some(effect) = self.session.complete(&self.state, request, tips(value)) {
            self.state = apply(
                &self.state,
                TransactionSpec {
                    effects: &[effect],
                    ..TransactionSpec::default()
                },
            );
            self.session.view_updated(&self.state, now);
        }
    }

    fn call(&mut self, now: Instant, request: HoverRequest, reply: &Value) -> Value {
        let source = self
            .sources
            .iter()
            .position(|source| source.id() == request.source)
            .unwrap();
        let side = match request.target.side {
            HoverSide::Before => -1,
            HoverSide::After => 1,
        };
        let label = reply[0].as_str().unwrap();
        if reply[1] == "defer" {
            assert!(self.session.defer(request));
            assert!(self.deferred.insert(label.into(), request).is_none());
        } else {
            self.complete(now, request, &reply[1]);
        }
        json!([label, source, request.target.pos, side])
    }

    fn step(&mut self, step: &Value) -> Value {
        let now = self.epoch + millis(&step["at"]);
        if let Some(hit) = step.get("hit") {
            self.hit = (!hit.is_null()).then(|| target(hit));
        }
        let mut replies = step["replies"].as_array().into_iter().flatten();
        let mut calls = Vec::new();
        while let Some(at) = self.session.next_deadline().filter(|&at| at <= now) {
            if let Some(request) = self.session.poll(&self.state, at, self.hit) {
                calls.push(self.call(at, request, replies.next().expect("unexpected timer call")));
            }
        }
        if let Some(input) = step["activate"].as_array() {
            let source = input.get(2).map(|value| &self.sources[position(value)]);
            let until = Arc::new(|update: &codemirror_rs::utf16::StateUpdate<'_>| {
                update.state().selection().main().head() >= 5
            });
            let requests = self.session.activate_hover(
                &self.state,
                target(&step["activate"]),
                source,
                Some(until),
            );
            for request in requests {
                calls.push(self.call(now, request, replies.next().expect("unexpected activation")));
            }
        } else if let Some(resolve) = step["resolve"].as_array() {
            let request = self.deferred.remove(resolve[0].as_str().unwrap()).unwrap();
            self.complete(now, request, &resolve[1]);
        } else if let Some(state) = self.update(step) {
            self.state = state;
            self.session.view_updated(&self.state, now);
        } else {
            let before = self.state.clone();
            let dispatch = |effect: StateEffect| {
                self.state = apply(
                    &self.state,
                    TransactionSpec {
                        effects: &[effect],
                        ..TransactionSpec::default()
                    },
                );
                Some(self.state.clone())
            };
            if let Some(pointer) = step["move"].as_array() {
                self.session.pointer_move(
                    &before,
                    now,
                    HoverPointer {
                        position: (!pointer[0].is_null()).then(|| position(&pointer[0])),
                        range_position: (!pointer[1].is_null()).then(|| position(&pointer[1])),
                        over_tooltip: pointer[2].as_bool(),
                    },
                    dispatch,
                );
            } else if let Some(into_tooltip) = step["leave"].as_bool() {
                self.session
                    .pointer_leave(&before, now, into_tooltip, dispatch);
            } else if let Some(into_editor) = step["boxLeave"].as_bool() {
                self.session
                    .tooltip_leave(&before, now, into_editor, dispatch);
            }
        }
        assert!(replies.next().is_none(), "missing call at {step}");
        let active = self
            .sources
            .iter()
            .map(|source| {
                let active = source.active(&self.state).unwrap();
                json!({"locked": active.is_locked(), "tips": active.tooltips().iter()
                .map(|tip| (tip.pos, tip.end)).collect::<Vec<_>>()})
            })
            .collect::<Vec<_>>();
        let deadline = self
            .session
            .next_deadline()
            .map(|at| (at - self.epoch).as_millis());
        json!({"calls": calls, "active": active, "deadline": deadline})
    }

    fn update(&self, step: &Value) -> Option<EditorState> {
        let mut effects = Vec::new();
        if let Some(order) = step["order"].as_array() {
            effects.push(
                Extension::group(
                    order
                        .iter()
                        .map(|at| self.sources[position(at)].extension()),
                )
                .reconfigure(),
            );
        }
        let selection = (!step["selection"].is_null()).then(|| {
            let at = position(&step["selection"]);
            EditorSelection::single(at, at)
        });
        let changes = (!step["insert"].is_null()).then(|| {
            let units: Vec<u16> = serde_json::from_value(step["insert"].clone()).unwrap();
            ChangeSet::of(
                self.state.text().len(),
                [Change::new(0..0, self.state.to_text(&units).unwrap())],
            )
            .unwrap()
        });
        (!effects.is_empty() || selection.is_some() || changes.is_some()).then(|| {
            apply(
                &self.state,
                TransactionSpec {
                    effects: &effects,
                    selection: selection.as_ref(),
                    changes: changes.as_ref().map(TransactionChanges::Prepared),
                    ..TransactionSpec::default()
                },
            )
        })
    }
}

#[test]
fn replay_pinned_view_hover_timing_and_replies() {
    let mut lines = include_str!("fixtures/view_utf16_hover_timing.jsonl").lines();
    let pin: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(pin["package"], "@codemirror/view@6.44.0");
    let units: Vec<u16> = serde_json::from_value(pin["line"].clone()).unwrap();
    let text = Text::from_lines(&[&units]).unwrap();
    let mut replay = None;
    let mut trace = String::new();
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(name) = row["trace"].as_str() {
            trace = name.into();
            replay = Some(Replay::new(&text, &row["times"]));
        } else {
            assert_eq!(
                replay.as_mut().unwrap().step(&row["step"]),
                row["post"],
                "{trace}: {}",
                row["step"]
            );
        }
    }
}
