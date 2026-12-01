//! Regenerate with `node crates/parity-tests/tests/fixtures/commands_transpose.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, ChangeSet, EditorSelection, EditorState, Extension, History,
    READ_ONLY, SelectionRange, Text,
    commands::transpose_chars,
    line_projection::{editor_line_extension, splits_crlf},
};
use serde_json::Value;

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn selection(ranges: &Value, main: &Value) -> EditorSelection {
    EditorSelection::new(
        ranges
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| SelectionRange::new(byte(&pair[0]), byte(&pair[1])))
            .collect(),
        byte(main),
    )
    .unwrap()
}

fn check_changes(changes: &ChangeSet, source: &str, text: &str, row: &Value, name: &str) {
    let (mut old_end, mut new_end) = (0, 0);
    let actual: Vec<_> = changes
        .changes()
        .map(|(edit, insert)| {
            let start = new_end + (edit.start - old_end);
            let end = start + insert.len();
            (old_end, new_end) = (edit.end, end);
            for (doc, at) in [
                (source, edit.start),
                (source, edit.end),
                (text, start),
                (text, end),
            ] {
                assert!(
                    doc.is_char_boundary(at) && !splits_crlf(doc, at),
                    "{name}: endpoint {at}"
                );
            }
            (edit.start, edit.end, start, end, insert)
        })
        .collect();
    let expected: Vec<_> = row["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            (
                byte(&edit[0]),
                byte(&edit[1]),
                byte(&edit[2]),
                byte(&edit[3]),
                edit[4].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(actual, expected, "{name}: edit geometry");
}

#[test]
fn transpose_matches_pinned_cluster_edits_and_selections() {
    for line in include_str!("fixtures/commands_transpose.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let before = selection(&row["before"], &row["main"]);
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(before),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"].as_bool().unwrap()),
                editor_line_extension(),
            ]),
        )
        .unwrap();
        let edit = transpose_chars(&state).unwrap();
        assert_eq!(edit.is_some(), row["handled"].as_bool().unwrap(), "{name}");
        let Some(edit) = edit else { continue };
        assert_eq!(edit.user_event(), row["event"].as_str(), "{name}");
        assert_eq!(
            edit.scroll_into_view(),
            row["scroll"].as_bool().unwrap(),
            "{name}"
        );
        let text = row["text"].as_str().unwrap();
        check_changes(edit.changes(), source, text, &row, name);
        let accepted = state
            .apply(edit)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: edit was discarded"));
        assert_eq!(state.text().as_str(), text, "{name}: text");
        check_changes(&accepted.forward, source, text, &row, name);
        let after = selection(&row["after"], &row["afterMain"]);
        assert_eq!(state.selection(), &after, "{name}: selection");
        for range in after.ranges() {
            for at in [range.anchor(), range.head()] {
                assert!(
                    text.is_char_boundary(at) && !splits_crlf(text, at),
                    "{name}: selection endpoint {at}"
                );
            }
        }
    }
}

#[test]
fn transpose_of_identical_clusters_retains_undo_and_redo() {
    for line in include_str!("fixtures/commands_transpose.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(replay) = row["history"].as_array() else {
            continue;
        };
        let name = row["name"].as_str().unwrap();
        let state = EditorState::create_from_text(
            Text::new(row["source"].as_str().unwrap()),
            Some(selection(&row["before"], &row["main"])),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        )
        .unwrap();
        let mut history = History::new(state);
        let edit = transpose_chars(history.state()).unwrap().unwrap();
        history.update(edit, (), |_| (None, ())).unwrap();
        assert_eq!(
            history.undo_depth(),
            1,
            "{name}: transpose must record an edit"
        );
        for (step, expected) in [History::undo_reporting, History::redo_reporting]
            .into_iter()
            .zip(replay)
        {
            let (_, report) = step(&mut history, true).expect(name);
            assert!(
                report.changes.is_some_and(|changes| !changes.is_empty()),
                "{name}"
            );
            let state = history.state();
            assert_eq!(
                state.text().as_str(),
                expected["text"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(
                state.selection(),
                &selection(&expected["ranges"], &expected["main"]),
                "{name}"
            );
            assert_eq!(
                [history.undo_depth(), history.redo_depth()],
                [byte(&expected["depth"][0]), byte(&expected["depth"][1])],
                "{name}",
            );
        }
    }
}

#[test]
fn transpose_does_not_split_crlf_or_join_separate_editor_breaks() {
    // CodeMirror has no position inside CRLF. In Rust this caret must be ignored.
    // Also decline edits that cannot preserve both the original bytes and the breaks.
    for (source, at) in [
        ("猫\r\n😀", 4),
        ("a\n\rb", 2),
        ("a\rX\nb", 2),
        ("a\rX\nb", 3),
    ] {
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(at, at)),
            editor_line_extension(),
        )
        .unwrap();
        assert!(
            transpose_chars(&state).unwrap().is_none(),
            "{source:?} at {at}"
        );
    }
}
