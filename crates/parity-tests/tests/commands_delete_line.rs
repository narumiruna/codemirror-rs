//! `deleteLine` from the pinned commands package, with the pinned view scan
//! driven by deterministic host measurements and hits.

use std::{cell::Cell, ops::Range};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, READ_ONLY, Text,
    Transaction, commands,
    line_projection::{editor_line_extension, splits_crlf},
    transaction_filter,
    view::{
        ScrollRect,
        cursor::{VerticalGeometry, VerticalHit, VerticalLineBlock},
    },
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/commands_delete_line.jsonl");

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn assoc(value: &Value) -> Option<Assoc> {
    match value.as_i64().unwrap() {
        -1 => Some(Assoc::Before),
        0 => None,
        1 => Some(Assoc::After),
        _ => panic!("invalid association: {value}"),
    }
}

fn selection(value: &Value) -> EditorSelection {
    EditorSelection::new(
        value["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                EditorSelection::range(
                    byte(&r[0]),
                    byte(&r[1]),
                    r[3].as_f64(),
                    r[4].as_u64().map(|n| n.try_into().unwrap()),
                    assoc(&r[2]),
                )
            })
            .collect(),
        byte(&value["main"]),
    )
    .unwrap()
}

fn check_selection(actual: &EditorSelection, expected: &Value, source: &str, name: &str) {
    let expected = selection(expected);
    assert_eq!(actual, &expected, "{name}: selection and goal");
    for (actual, expected) in actual.ranges().iter().zip(expected.ranges()) {
        assert_eq!(actual.assoc(), expected.assoc(), "{name}: association");
        assert_eq!(actual.bidi_level(), expected.bidi_level(), "{name}: bidi");
        for p in [actual.anchor(), actual.head()] {
            assert!(
                source.is_char_boundary(p) && !splits_crlf(source, p),
                "{name}: {p}"
            );
        }
    }
}

fn rect(value: &Value) -> ScrollRect {
    ScrollRect {
        left: number(&value[0]),
        top: number(&value[1]),
        right: number(&value[2]),
        bottom: number(&value[3]),
    }
}

#[derive(Default)]
struct Trace<'a> {
    calls: &'a [Value],
    used: Cell<usize>,
    atoms: Vec<Range<usize>>,
}

impl Trace<'_> {
    fn next(&self, method: &str) -> &Value {
        let index = self.used.get();
        let call = self
            .calls
            .get(index)
            .unwrap_or_else(|| panic!("unexpected {method} at {index}"));
        assert_eq!(call[0], method, "query {index}");
        self.used.set(index + 1);
        call
    }
}

impl VerticalGeometry for Trace<'_> {
    fn content_bounds(&self) -> ScrollRect {
        rect(&self.next("bounds")[1])
    }

    fn text_height(&self) -> f64 {
        number(&self.next("height")[1])
    }

    fn default_character_width(&self) -> f64 {
        number(&self.next("width")[1])
    }

    fn coords_at(&self, head: usize, side: Assoc) -> Option<ScrollRect> {
        let call = self.next("coords");
        assert_eq!(head, byte(&call[1]));
        assert_eq!(Some(side), assoc(&call[2]));
        (!call[3].is_null()).then(|| rect(&call[3]))
    }

    fn line_block_at(&self, head: usize) -> Option<VerticalLineBlock> {
        let call = self.next("block");
        assert_eq!(head, byte(&call[1]));
        let block = &call[2];
        Some(VerticalLineBlock {
            from: byte(&block[0]),
            top: number(&block[1]),
            bottom: number(&block[2]),
        })
    }

    fn hit_test(&self, x: f64, y: f64, scan: Assoc) -> Option<VerticalHit> {
        let call = self.next("hit");
        assert_eq!([x, y], [number(&call[1]), number(&call[2])]);
        assert_eq!(call[3], false);
        assert_eq!(Some(scan), assoc(&call[4]));
        Some(VerticalHit {
            position: byte(&call[5][0]),
            assoc: assoc(&call[5][1]).unwrap(),
        })
    }

    fn atomic_ranges(&self) -> &[Range<usize>] {
        &self.atoms
    }
}

fn fixture_state(row: &Value) -> EditorState {
    EditorState::create_from_text(
        Text::new(row["source"].as_str().unwrap()),
        Some(selection(&row["before"])),
        Extension::group([
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            READ_ONLY.of(row["readOnly"] == true),
            editor_line_extension(),
            if row["veto"] == true {
                transaction_filter(|_, _| Ok(Transaction::default()))
            } else {
                Extension::default()
            },
        ]),
    )
    .unwrap()
}

#[test]
fn delete_line_matches_pinned_view_geometry_and_state_update() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = fixture_state(&row);
        let geometry = Trace {
            calls: row["trace"].as_array().unwrap(),
            atoms: row["atoms"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| byte(&r[0])..byte(&r[1]))
                .collect(),
            ..Trace::default()
        };
        let edit = commands::visual::delete_line(&state, &geometry, row["wrap"].as_f64()).unwrap();
        assert_eq!(edit.is_some(), row["handled"] == true, "{name}");
        if let Some(edit) = edit {
            assert_eq!(edit.user_event(), row["event"].as_str(), "{name}");
            assert_eq!(edit.scroll_into_view(), row["scroll"] == true, "{name}");
            let edits: Vec<_> = edit
                .changes()
                .changes()
                .map(|(r, insert)| {
                    assert!(insert.is_empty(), "{name}");
                    assert!(source.get(r.clone()).is_some(), "{name}");
                    assert!(
                        !splits_crlf(source, r.start) && !splits_crlf(source, r.end),
                        "{name}"
                    );
                    [r.start, r.end]
                })
                .collect();
            let expected: Vec<[usize; 2]> = serde_json::from_value(row["edits"].clone()).unwrap();
            assert_eq!(edits, expected, "{name}: edits");
            check_selection(
                edit.selection().unwrap(),
                &row["after"],
                row["text"].as_str().unwrap(),
                name,
            );
            assert_eq!(
                state.text().as_str(),
                source,
                "{name}: state before acceptance"
            );
            check_selection(state.selection(), &row["before"], source, name);
            let applied = state.apply(edit).unwrap();
            assert_eq!(
                applied.is_some(),
                !expected.is_empty() && row["veto"] != true,
                "{name}: accepted edit"
            );
            let accepted = row["acceptedText"].as_str().unwrap();
            assert_eq!(state.text().as_str(), accepted, "{name}: document");
            check_selection(state.selection(), &row["accepted"], accepted, name);
        }
        assert_eq!(
            geometry.used.get(),
            geometry.calls.len(),
            "{name}: geometry queries"
        );
    }
}

#[test]
fn delete_line_declines_invalid_host_positions() {
    let row: Value = serde_json::from_str(FIXTURE.lines().next().unwrap()).unwrap();
    let state = fixture_state(&row);
    let source = state.text().as_str();
    let mid_crlf = source.find("\r\n").unwrap() + 1;
    // The host cannot return positions inside a scalar, inside CRLF, or past EOF.
    for head in [source.find('😀').unwrap() + 1, mid_crlf, source.len() + 1] {
        let mut calls = row["trace"].as_array().unwrap().clone();
        let hit = calls.iter().position(|call| call[0] == "hit").unwrap();
        calls[hit][5][0] = json!(head);
        calls[hit + 1][1] = json!(head);
        let geometry = Trace {
            calls: &calls,
            ..Trace::default()
        };
        assert!(
            commands::visual::delete_line(&state, &geometry, Some(18.0))
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn delete_line_declines_unsafe_original_breaks() {
    // A caret inside CRLF has no editor position. Removing `drop` with its
    // preceding break would make a new CRLF, with or without projection.
    for (source, head, extension) in [
        ("a\r\nb", 2, editor_line_extension()),
        ("a\r\rdrop\nkeep", 3, editor_line_extension()),
        ("a\r\r\ndrop\nkeep", 4, Extension::default()),
    ] {
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(head, head)),
            extension,
        )
        .unwrap();
        assert!(
            commands::visual::delete_line(&state, &Trace::default(), None)
                .unwrap()
                .is_none()
        );
    }
}
