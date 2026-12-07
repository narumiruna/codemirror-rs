use std::collections::VecDeque;

use codemirror_rs::{
    Assoc, EditError, Transaction,
    utf16::{
        EditorSelection, EditorState, History, SelectionRange, StateConfig, Text, TextInput,
        commands::{
            self, PAGE_SCROLL_INTO_VIEW, PageScrollGeometry, PageViewport, VerticalGeometry,
        },
    },
};
use serde_json::{Value, json};

fn at(v: &Value) -> usize {
    v.as_u64().unwrap().try_into().unwrap()
}

fn assoc(v: &Value) -> Option<Assoc> {
    match v.as_i64() {
        Some(-1) => Some(Assoc::Before),
        Some(1) => Some(Assoc::After),
        _ => None,
    }
}

fn metric(value: f64) -> Value {
    if value.fract() == 0.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn show_range(r: &SelectionRange) -> Value {
    json!([
        r.anchor(),
        r.head(),
        match r.assoc() {
            Some(Assoc::Before) => -1,
            Some(Assoc::After) => 1,
            None => 0,
        },
        r.bidi_level(),
        r.goal_column().map(metric),
        r.undirectional()
    ])
}

fn show(sel: &EditorSelection) -> Value {
    json!({"main": sel.main_index(), "ranges": sel.ranges().iter().map(show_range).collect::<Vec<_>>()})
}

fn make_state(row: &Value) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let ranges = row["before"]["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let (anchor, head) = (at(&r[0]), at(&r[1]));
            if r[5] == true {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                EditorSelection::range(
                    anchor,
                    head,
                    r[4].as_f64(),
                    r[3].as_u64().map(|b| b as u8),
                    assoc(&r[2]),
                )
            }
        })
        .collect();
    let selection = EditorSelection::new(ranges, at(&row["before"]["main"])).unwrap();
    let config = StateConfig::new(&[58, 58], row["multiple"] == true)
        .with_read_only(row["readOnly"] == true);
    EditorState::new_with_extensions(TextInput::Text(&text), selection, config.into()).unwrap()
}

struct Script<'a> {
    viewport: &'a Value,
    moves: VecDeque<Value>,
    boundaries: VecDeque<Value>,
    calls: Vec<Value>,
}

impl<'a> Script<'a> {
    fn new(viewport: &'a Value, step: &Value) -> Self {
        Self {
            viewport,
            moves: serde_json::from_value(step["moves"].clone()).unwrap(),
            boundaries: serde_json::from_value(step["boundaries"].clone()).unwrap(),
            calls: Vec::new(),
        }
    }
}

impl VerticalGeometry for Script<'_> {
    fn move_vertically(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange> {
        self.calls.push(json!([
            "move",
            show_range(&start),
            direction == Assoc::After,
            distance.map(metric)
        ]));
        let reply = self.moves.pop_front()?;
        Some(EditorSelection::cursor(
            at(&reply[0]),
            assoc(&reply[1]),
            reply[2].as_u64().map(|b| b as u8),
            reply[3].as_f64(),
        ))
    }

    fn move_to_line_boundary(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
    ) -> Option<SelectionRange> {
        self.calls.push(json!([
            "boundary",
            show_range(&start),
            direction == Assoc::After
        ]));
        let reply = self.boundaries.pop_front()?;
        Some(EditorSelection::cursor(
            at(&reply[0]),
            assoc(&reply[1]),
            None,
            None,
        ))
    }

    fn page_viewport(&mut self) -> Option<PageViewport> {
        let v = self.viewport;
        let margin = |key| {
            v["margins"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| m[key].as_f64())
                .fold(0.0, f64::max)
        };
        Some(PageViewport {
            client_height: v["client"].as_f64()?,
            scroll_height: v["scroll"].as_f64()?,
            window_height: v["window"].as_f64()?,
            default_line_height: v["row"].as_f64()?,
            margin_top: margin("top"),
            margin_bottom: margin("bottom"),
        })
    }

    fn page_scroll_geometry(&mut self, old_main_head: usize) -> Option<PageScrollGeometry> {
        self.calls.push(json!(["coords", old_main_head]));
        let bounds = &self.viewport["bounds"];
        Some(PageScrollGeometry {
            scroll_top: bounds[0].as_f64()?,
            scroll_bottom: bounds[1].as_f64()?,
            caret_top: bounds[2].as_f64()?,
            caret_bottom: bounds[3].as_f64()?,
        })
    }
}

#[test]
fn unit_vertical_commands_match_pinned_geometry_selection_history_and_page_alignment() {
    for line in include_str!("fixtures/utf16_vertical_geometry.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let state = make_state(&row);
        let saved_text = state.text().clone();
        assert_eq!(show(state.selection()), row["before"], "{name}");
        let mut history = History::new(state);
        for step in row["replay"].as_array().unwrap() {
            let command = step["command"].as_str().unwrap();
            let mut geometry = Script::new(&row["viewport"], step);
            let updated = match command {
                "undoSelection" => history.undo_selection_transaction().unwrap(),
                "redoSelection" => history.redo_selection_transaction().unwrap(),
                _ => {
                    let run = match command {
                        "cursorLineUp" => commands::cursor_line_up,
                        "cursorLineDown" => commands::cursor_line_down,
                        "selectLineUp" => commands::select_line_up,
                        "selectLineDown" => commands::select_line_down,
                        "cursorPageUp" => commands::cursor_page_up,
                        "cursorPageDown" => commands::cursor_page_down,
                        "selectPageUp" => commands::select_page_up,
                        "selectPageDown" => commands::select_page_down,
                        "addCursorAbove" => commands::add_cursor_above,
                        "addCursorBelow" => commands::add_cursor_below,
                        _ => panic!("unknown command {command}"),
                    };
                    run(history.state(), &mut geometry)
                        .unwrap_or_else(|err| panic!("{name}: {command}: {err:?}"))
                        .map(|mut plan| {
                            plan.annotations.push(
                                Transaction::time_annotation().of(step["time"].as_u64().unwrap()),
                            );
                            history.dispatch(&[plan.as_spec()]).unwrap()
                        })
                }
            };
            assert!(
                geometry.moves.is_empty() && geometry.boundaries.is_empty(),
                "{name}: {command}"
            );
            assert_eq!(
                json!(geometry.calls),
                step["calls"],
                "{name}: {command} calls"
            );
            assert_eq!(
                json!(updated.is_some()),
                step["handled"],
                "{name}: {command} handled"
            );
            let tx = updated.as_ref().map(|update| {
                assert!(update.changes.is_empty(), "{name}: {command} changes");
                &update.transaction
            });
            let effects: Vec<_> = tx
                .into_iter()
                .flat_map(|tr| &tr.effects)
                .map(|effect| {
                    let target = effect.get(&PAGE_SCROLL_INTO_VIEW).unwrap();
                    assert_eq!(target.y, codemirror_rs::view::ScrollStrategy::Start);
                    assert_eq!(target.x, codemirror_rs::view::ScrollStrategy::Nearest);
                    json!([
                        target.range.head(),
                        "start",
                        metric(target.y_margin),
                        "nearest",
                        metric(target.x_margin)
                    ])
                })
                .collect();
            assert_eq!(json!(effects), step["effects"], "{name}: {command} effects");
            assert_eq!(
                json!(tx.and_then(|tr| tr.annotation(Transaction::user_event_annotation()))),
                step["event"],
                "{name}: {command} event"
            );
            assert_eq!(
                json!(tx.is_some_and(|tr| tr.scroll_into_view)),
                step["scroll"],
                "{name}: {command} scroll"
            );
            assert_eq!(
                show(history.state().selection()),
                step["after"],
                "{name}: {command} selection"
            );
            assert_eq!(
                serde_json::from_str::<Value>(&history.to_json()).unwrap(),
                step["history"],
                "{name}: {command} history"
            );
            assert_eq!(
                *history.state().text(),
                saved_text,
                "{name}: {command} document"
            );
        }
    }
}

#[test]
fn invalid_or_cycling_unit_geometry_cannot_publish_a_plan() {
    let row: Value = serde_json::from_str(
        include_str!("fixtures/utf16_vertical_geometry.jsonl")
            .lines()
            .nth(12)
            .unwrap(),
    )
    .unwrap();
    let state = make_state(&row);
    let mut invalid = Script::new(
        &Value::Null,
        &json!({"moves": [[999, 1]], "boundaries": []}),
    );
    assert!(matches!(
        commands::cursor_line_up(&state, &mut invalid),
        Err(EditError::InvalidSelection)
    ));
    let mut cycle = Script::new(
        &Value::Null,
        &json!({"moves": [[3, 1], [2, -1]], "boundaries": []}),
    );
    assert!(matches!(
        commands::add_cursor_below(&state, &mut cycle),
        Err(EditError::InvalidSelection)
    ));
}
