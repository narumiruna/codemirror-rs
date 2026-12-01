use std::time::Duration;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language_data::json_language,
    setup::basic_setup,
    view::LrViewportExt,
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

#[test]
fn basic_setup_routes_enter_and_input_indentation_in_a_json_viewport() {
    replay(json_language().viewport_extension().unwrap(), true);
}

#[test]
fn synchronous_json_setup_uses_the_same_line_policy_for_input() {
    replay(json_language().extension(), false);
}

#[test]
fn input_stays_unchanged_when_a_temporary_viewport_parse_hits_its_limits() {
    for rows in [6_000, 24_000] {
        let raw = format!("[\n{}0\n    ", "0,\n".repeat(rows));
        let end = raw.len();
        let mut state =
            EditorState::with_extensions(&raw, json_language().viewport_extension().unwrap())
                .unwrap();
        state
            .set_selection(EditorSelection::single(end, end))
            .unwrap();
        let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let changes = ChangeSet::single(Change::new(end..end, "]")).unwrap();
        setup
            .view_mut()
            .update(
                Transaction::new(changes)
                    .with_user_event("input.type")
                    .with_selection(EditorSelection::single(end + 1, end + 1)),
                (),
                |_| (None, ()),
            )
            .unwrap();
        assert_eq!(setup.view().state().text().as_str(), format!("{raw}]"));
        assert_eq!(setup.view().undo_depth(), 1);
        assert!(setup.view().json_syntax_tree(end + 1).is_none());
    }
}

fn replay(attachment: Extension, viewport: bool) {
    for line in include_str!("fixtures/json_viewport_setup.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let raw = row["raw"].as_str().unwrap();
        let head: usize = serde_json::from_value(row["head"].clone()).unwrap();
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
        let mut state =
            EditorState::with_extensions(raw, Extension::group([policy, attachment.clone()]))
                .unwrap();
        state
            .set_selection(EditorSelection::single(head, head))
            .unwrap();
        let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let start = setup.view().state().clone();
        assert_eq!(setup.view().json_syntax_tree(raw.len()).is_some(), viewport);
        if row["command"] == "enter" {
            assert!(
                setup
                    .key_event_with(
                        KeyEvent::new("Enter", KeyModifiers::default()),
                        Duration::ZERO,
                        (),
                        Default::default()
                    )
                    .unwrap()
                    .key
                    .handled,
                "{name}"
            );
        } else {
            let insert = row["insert"].as_str().unwrap();
            let changes = ChangeSet::single(Change::new(head..head, insert)).unwrap();
            let end = head + insert.len();
            let transaction = Transaction::new(changes)
                .with_selection(EditorSelection::single(end, end))
                .with_user_event(row["command"].as_str().unwrap());
            setup
                .view_mut()
                .update(transaction, (), |_| (None, ()))
                .unwrap();
        }
        let state = setup.view().state();
        assert_eq!(json!(state.text().as_str()), row["output"], "{name}");
        assert_eq!(
            json!(state.selection().main().head()),
            row["selection"],
            "{name}"
        );
        assert_eq!(setup.view().undo_depth(), 1, "{name}");
        assert_eq!(setup.view_mut().undo(), Some(()), "{name}");
        assert_eq!(setup.view().state().text(), start.text(), "{name}");
    }
}
