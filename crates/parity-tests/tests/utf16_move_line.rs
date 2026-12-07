//! Lossless stored-line commands captured by `fixtures/utf16_move_line.mjs`.

use std::{num::NonZeroUsize, ops::Range};

use codemirror_rs::{
    Assoc, EditError, Transaction,
    commands::{IndentUnit, Indentation},
    language::IndentStyle,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        commands::{
            LineBoundaryGeometry, copy_line_down, copy_line_up, cursor_doc_end, cursor_doc_start,
            cursor_line_boundary, cursor_line_end, cursor_line_start, delete_line_boundary,
            delete_line_with, indent_less, indent_more, insert_newline, insert_newline_keep_indent,
            insert_tab, move_line_down, move_line_up, select_all, select_doc_end, select_doc_start,
            select_line, select_line_boundary, select_line_end, select_line_start,
            simplify_selection, split_line,
        },
        view::ANNOUNCE,
    },
};
use serde_json::{Value, json};

fn selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            let (anchor, head, assoc, bidi, goal, undirectional) =
                serde_json::from_value::<(usize, usize, i8, Option<u8>, Option<f64>, bool)>(
                    range.clone(),
                )
                .unwrap();
            if undirectional {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                let assoc = match assoc {
                    -1 => Some(Assoc::Before),
                    0 => None,
                    1 => Some(Assoc::After),
                    _ => panic!("invalid association"),
                };
                EditorSelection::range(anchor, head, goal, bidi, assoc)
            }
        })
        .collect();
    EditorSelection::new(ranges, value["main"].as_u64().unwrap() as usize).unwrap()
}

fn snapshot(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([
                range.anchor(),
                range.head(),
                assoc,
                range.bidi_level(),
                range.goal_column(),
                range.undirectional(),
            ])
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

struct Geometry<'a> {
    text: &'a Text,
    options: &'a Value,
    calls: Vec<Value>,
}

impl Geometry<'_> {
    fn block(&self, at: usize) -> Option<Range<usize>> {
        if let Some(block) = self.options["block"].as_array() {
            return Some(block[0].as_u64()? as usize..block[1].as_u64()? as usize);
        }
        Some(self.text.line_at(at)?.range)
    }
}

impl LineBoundaryGeometry for Geometry<'_> {
    fn line_block_at(&mut self, at: usize) -> Option<Range<usize>> {
        self.calls.push(json!(["block", at]));
        self.block(at)
    }

    fn move_to_boundary(
        &mut self,
        range: SelectionRange,
        direction: Assoc,
        wrap: bool,
    ) -> Option<SelectionRange> {
        let head = range.head();
        let forward = direction == Assoc::After;
        let assoc = match range.assoc() {
            None => 0,
            Some(Assoc::Before) => -1,
            Some(Assoc::After) => 1,
        };
        self.calls
            .push(json!(["measure", head, assoc, forward, wrap]));
        if self.options["unavailable"] == true {
            return None;
        }
        if wrap
            && let Some(target) = self.options["wrap"]
                .as_array()
                .and_then(|edges| edges.iter().find(|edge| edge[0] == head))
        {
            let assoc = if target[2] == -1 {
                Assoc::Before
            } else {
                Assoc::After
            };
            return Some(EditorSelection::cursor(
                target[1].as_u64()? as usize,
                Some(assoc),
                Some(2),
                Some(6.5),
            ));
        }
        let block = self.block(head)?;
        Some(EditorSelection::cursor(
            if forward { block.end } else { block.start },
            Some(direction),
            None,
            None,
        ))
    }
}

#[test]
fn unit_boundary_commands_reject_unavailable_or_out_of_bounds_geometry() {
    let doc = Text::from_lines(&[&[u16::from(b'x')]]).unwrap();
    let state = EditorState::new(doc, EditorSelection::single(0, 0)).unwrap();
    let mut geometry = Geometry {
        text: state.text(),
        options: &json!({"block": [0, 35]}),
        calls: Vec::new(),
    };
    assert!(matches!(
        cursor_line_boundary(&state, Assoc::After, &mut geometry),
        Err(EditError::InvalidRange)
    ));
    assert_eq!(geometry.calls, [json!(["block", 0])]);
    let outside = json!({"wrap": [[0, 2, 1]]});
    let missing = json!({"unavailable": true});
    for options in [&outside, &missing] {
        geometry.options = options;
        assert!(matches!(
            delete_line_boundary(&state, Assoc::After, &mut geometry),
            Err(EditError::InvalidSelection)
        ));
    }
    assert_eq!(state.text().to_units(), [u16::from(b'x')]);
}

#[test]
fn lossless_line_operations_match_pinned_commands() {
    for row in include_str!("fixtures/utf16_move_line.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let tab_size = NonZeroUsize::new(row["tab"].as_u64().unwrap_or(4) as usize).unwrap();
        let indent = Indentation {
            unit: IndentUnit::Configured(
                IndentStyle::parse(row["indent"].as_str().unwrap_or("  ")).unwrap(),
            ),
            tab_size,
        };
        let state = EditorState::new_with_config(
            TextInput::Text(&text),
            selection(&row["before"]),
            StateConfig::new(separator.as_deref().unwrap_or_default(), true)
                .with_read_only(row["readOnly"] == true)
                .with_tab_size(tab_size),
        )
        .unwrap();
        assert_eq!(snapshot(state.selection()), row["before"], "{name}: before");
        let mut heads = row["moves"].as_array().into_iter().flatten();
        let mut seen = Vec::new();
        let mut geometry = Geometry {
            text: &text,
            options: &row["boundary"],
            calls: Vec::new(),
        };
        let direction = if row["dir"] == "up" {
            Assoc::Before
        } else {
            Assoc::After
        };
        let result = match row["op"].as_str() {
            Some("select") => select_line(&state).map(Some),
            Some("copyUp") => copy_line_up(&state),
            Some("copyDown") => copy_line_down(&state),
            Some("delete") => delete_line_with(&state, |range| {
                seen.push(range);
                let head = heads.next()?.as_u64()? as usize;
                Some(EditorSelection::cursor(
                    head,
                    Some(Assoc::After),
                    Some(2),
                    Some(10.5),
                ))
            }),
            Some("split") => split_line(&state),
            Some("newline") => insert_newline(&state).map(Some),
            Some("keepIndent") => insert_newline_keep_indent(&state).map(Some),
            Some("indentMore") => indent_more(&state, indent),
            Some("indentLess") => indent_less(&state, indent),
            Some("insertTab") => insert_tab(&state, indent),
            Some("cursorDocStart") => cursor_doc_start(&state).map(Some),
            Some("cursorDocEnd") => cursor_doc_end(&state).map(Some),
            Some("selectDocStart") => select_doc_start(&state).map(Some),
            Some("selectDocEnd") => select_doc_end(&state).map(Some),
            Some("selectAll") => select_all(&state).map(Some),
            Some("simplifySelection") => simplify_selection(&state),
            Some("cursorLineStart") => cursor_line_start(&state),
            Some("cursorLineEnd") => cursor_line_end(&state),
            Some("selectLineStart") => select_line_start(&state),
            Some("selectLineEnd") => select_line_end(&state),
            Some("cursorBoundary") => cursor_line_boundary(&state, direction, &mut geometry),
            Some("selectBoundary") => select_line_boundary(&state, direction, &mut geometry),
            Some("deleteBoundary") => delete_line_boundary(&state, direction, &mut geometry),
            None if row["dir"] == "up" => move_line_up(&state),
            None if row["dir"] == "down" => move_line_down(&state),
            _ => panic!("{name}: invalid command"),
        };
        if row["geometry"].is_array() {
            assert_eq!(
                json!(geometry.calls),
                row["geometry"],
                "{name}: measurements"
            );
        } else {
            assert!(geometry.calls.is_empty(), "{name}: unexpected measurement");
        }
        assert!(heads.next().is_none(), "{name}: omitted host move");
        if row["moves"].is_array() {
            assert_eq!(seen, state.selection().ranges(), "{name}: host move order");
        } else {
            assert!(seen.is_empty(), "{name}: unexpected host move");
        }
        if row["invalid"] == true {
            assert!(
                matches!(result, Err(EditError::InvalidSelection)),
                "{name}: {result:?}"
            );
            continue;
        }
        let plan = result.unwrap_or_else(|err| panic!("{name}: {err:?}"));
        assert_eq!(json!(plan.is_some()), row["handled"], "{name}: handled");
        let Some(plan) = plan else { continue };
        let after = &row["after"];
        let decode = |key| ChangeSet::from_json(after[key].as_str().unwrap()).unwrap();
        assert_eq!(plan.changes, decode("changes"), "{name}: change sections");
        let expected_selection = &after["selection"];
        if let Some(pending) = &plan.pending_selection {
            let raw = pending.as_numeric();
            assert_eq!(raw.main().is_some(), after["hasMain"], "{name}");
            assert_eq!(Some(raw.main_index()), expected_selection["main"].as_f64());
            let ranges: Vec<_> = raw
                .ranges()
                .iter()
                .map(|r| r.unwrap().to_checked().unwrap())
                .collect();
            assert_eq!(
                snapshot(&EditorSelection::new(ranges, 0).unwrap())["ranges"],
                expected_selection["ranges"]
            );
            assert!(matches!(
                plan.apply(&state),
                Err(EditError::InvalidSelection)
            ));
            continue;
        }
        assert_eq!(after["hasMain"], true);
        assert_eq!(
            snapshot(plan.selection.as_ref().expect("explicit selection")),
            *expected_selection,
            "{name}: proposed selection",
        );
        let tr = state
            .resolve_transaction(&[plan.as_spec()])
            .unwrap()
            .apply(&state)
            .unwrap();
        if after["announce"].is_array() {
            let announcements: Vec<_> = tr
                .effects
                .iter()
                .filter_map(|effect| effect.get(&ANNOUNCE))
                .collect();
            assert_eq!(
                json!(announcements),
                after["announce"],
                "{name}: announcements"
            );
        }
        assert_eq!(
            json!(tr.state.text().to_lines()),
            after["lines"],
            "{name}: lines"
        );
        assert_eq!(
            snapshot(tr.state.selection()),
            *expected_selection,
            "{name}: selection"
        );
        assert_eq!(tr.inverse, decode("inverse"), "{name}: inverse sections");
        assert_eq!(
            tr.inverse.apply(tr.state.text()).unwrap(),
            text,
            "{name}: restored text"
        );
        assert_eq!(
            json!(tr.scroll_into_view),
            after["scroll"],
            "{name}: scroll"
        );
        assert_eq!(
            json!(tr.annotation(Transaction::user_event_annotation())),
            after["event"],
            "{name}: event"
        );
    }
}
