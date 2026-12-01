use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    setup::{basic_setup, minimal_setup},
    view::keymap::KeyPlatform,
};
use serde_json::{Value, json};

#[test]
fn preset_history_matches_pinned_default_and_custom_policies() {
    for line in include_str!("fixtures/setup_history.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let depth = row["depth"].as_u64().map(|n| usize::try_from(n).unwrap());
        let delay = row["delay"].as_u64();
        let extension = depth.map_or_else(Extension::default, |depth| {
            EditorState::history_config(Some(depth), delay)
        });
        let state = EditorState::with_extensions("", extension).unwrap();
        let mut editor = match row["preset"].as_str().unwrap() {
            "basic" => basic_setup(state, KeyPlatform::Linux).unwrap(),
            "minimal" => minimal_setup(state, KeyPlatform::Linux),
            _ => unreachable!(),
        };
        let view = editor.view_mut();
        let history_steps = row["historySteps"].as_array().unwrap();
        for (i, time) in row["times"].as_array().unwrap().iter().enumerate() {
            let from = view.state().text().len();
            let tr = Transaction::new(ChangeSet::single(Change::new(from..from, "x")).unwrap())
                .with_selection(EditorSelection::single(from + 1, from + 1))
                .with_user_event("input.type")
                .with_time(time.as_u64().unwrap());
            view.update(tr, (), |_| (None, ())).unwrap();
            if let Some(probe) = history_steps.iter().find(|step| step[0] == i + 1) {
                assert_eq!(
                    json!(view.undo_depth()),
                    probe[1],
                    "{} edit {}",
                    row["mode"],
                    i + 1
                );
            }
        }
        for step in row["replay"].as_array().unwrap() {
            let action = step[0].as_str().unwrap();
            let accepted = match action {
                "undo" => view.undo().is_some(),
                "redo" => view.redo().is_some(),
                _ => unreachable!(),
            };
            assert_eq!(
                json!([
                    action,
                    accepted,
                    view.state().text().len(),
                    view.state().selection().main().head(),
                    view.undo_depth(),
                    view.redo_depth()
                ]),
                *step,
                "{}",
                row["mode"]
            );
        }
    }
}
