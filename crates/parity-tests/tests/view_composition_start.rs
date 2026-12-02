use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditError, EditorSelection, EditorState, Extension, READ_ONLY,
    SelectionRange, Text,
    view::input::{input_handler, plan_composition_start},
};
use serde_json::{Value, json};

fn state(doc: Text, selected: Vec<[usize; 2]>, main: usize, read_only: bool) -> EditorState {
    let selection = EditorSelection::new(
        selected
            .into_iter()
            .map(|[anchor, head]| SelectionRange::new(anchor, head))
            .collect(),
        main,
    )
    .unwrap();
    EditorState::create_from_text(
        doc,
        Some(selection),
        Extension::group([
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            READ_ONLY.of(read_only),
            input_handler(|_, _| panic!("composition start does not run text input handlers")),
        ]),
    )
    .unwrap()
}

#[test]
fn initial_composition_notification_matches_pinned_line_block_policy() {
    for line in include_str!("fixtures/view_composition_start.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let read_only = row["readOnly"].as_bool().unwrap();
        let text = if let Some(lines) = row["lines"].as_array() {
            Text::from_lines(
                &lines
                    .iter()
                    .map(|line| line.as_str().unwrap())
                    .collect::<Vec<_>>(),
            )
        } else {
            Text::new(doc)
        };
        let mut state = state(
            text,
            serde_json::from_value(row["selected"].clone()).unwrap(),
            serde_json::from_value(row["main"].clone()).unwrap(),
            read_only,
        );
        let main = state.selection().main().range();
        let starts: [usize; 2] = serde_json::from_value(row["blockStarts"].clone()).unwrap();
        let mut looked_up = Vec::new();
        let proposal = plan_composition_start(&state, |position| {
            looked_up.push(position);
            Some(if position == main.start {
                starts[0]
            } else {
                assert_eq!(position, main.end, "{name}: unexpected endpoint");
                starts[1]
            })
        })
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        if main.is_empty() || read_only {
            assert!(looked_up.is_empty(), "{name}");
        } else {
            assert_eq!(looked_up, [main.start, main.end], "{name}");
        }
        assert_eq!(state.text().as_str(), doc, "{name}: planning is pure");
        let mut transactions = Vec::new();
        if let Some(tr) = proposal {
            let event = tr.user_event().map(str::to_owned);
            let scroll = tr.scroll_into_view();
            let selection_set = tr.selection().is_some();
            let applied = state.apply(tr).unwrap().unwrap();
            let edits: Vec<_> = applied
                .forward
                .changes()
                .map(|(range, insert)| json!([range.start, range.end, insert]))
                .collect();
            transactions.push(json!({"edits": edits, "event": event,
                "scroll": scroll, "selectionSet": selection_set}));
        }
        assert_eq!(json!(transactions), row["transactions"], "{name}");
        assert_eq!(state.text().as_str(), row["after"], "{name}");
        if !row["afterLines"].is_null() {
            assert_eq!(
                json!(state.text().to_lines()),
                row["afterLines"],
                "{name}: stored lines"
            );
        }
        let ranges: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|r| [r.anchor(), r.head()])
            .collect();
        assert_eq!(json!(ranges), row["ranges"], "{name}");
        assert_eq!(
            json!(state.selection().main_index()),
            row["afterMain"],
            "{name}"
        );
    }
}

#[test]
fn missing_layout_and_unrepresentable_raw_deletions_do_not_clear_the_selection() {
    let mut raw = state(Text::new("é\r\n😀x\ry"), vec![[0, 8]], 0, false);
    assert!(plan_composition_start(&raw, |_| None).unwrap().is_none());
    let tr = plan_composition_start(&raw, |position| Some(if position == 0 { 0 } else { 4 }))
        .unwrap()
        .unwrap();
    raw.update(tr).unwrap();
    assert_eq!(raw.text().as_str(), "x\ry");

    let joins_breaks = state(Text::new("a\rX\nb\ncc"), vec![[2, 3], [4, 7]], 1, false);
    // The secondary deletion would turn the two separate breaks into one CRLF.
    assert_eq!(
        plan_composition_start(&joins_breaks, |position| Some(if position == 4 {
            4
        } else {
            6
        }))
        .unwrap_err(),
        EditError::InvalidRange
    );
    let splits_crlf = state(Text::new("a\r\nX"), vec![[2, 4]], 0, false);
    assert_eq!(
        plan_composition_start(&splits_crlf, |_| panic!("invalid primary endpoint")).unwrap_err(),
        EditError::InvalidSelection
    );
}
