//! Pinned Commands package inventory, absent history, and live WPF key replay.
use codemirror_rs::utf16::{EditorSelection, EditorState, Text, history};
use serde_json::{Value, json};

#[cfg(windows)]
#[path = "projected_command_keys/windows.rs"]
mod windows;

fn records() -> impl Iterator<Item = Value> {
    include_str!("../../commands/tests/fixtures/projected_motion/browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn history_status(state: &EditorState) -> Value {
    json!([
        history::undo_depth(state).unwrap(),
        history::redo_depth(state).unwrap(),
        history::can_undo_selection(state).unwrap(),
        history::can_redo_selection(state).unwrap()
    ])
}

#[test]
fn inventory_names_each_runtime_export_once() {
    let mut rows = records();
    let mut audited = include_str!("../../commands/tests/fixtures/projected_motion/exports.md")
        .lines()
        .filter(|line| line.starts_with("| `"))
        .flat_map(|line| {
            line.split('|')
                .nth(1)
                .unwrap()
                .split(',')
                .map(|s| s.trim().trim_matches('`'))
        })
        .collect::<Vec<_>>();
    audited.sort_unstable();
    assert_eq!(json!(audited), rows.next().unwrap()["exports"]);
    let plain = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    assert_eq!(history_status(&plain), rows.next().unwrap()["plainHistory"]);
}
