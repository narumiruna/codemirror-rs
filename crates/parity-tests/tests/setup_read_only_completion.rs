use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, READ_ONLY, Text,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStatus, SourceId,
        SourceResult,
    },
    setup::{SetupCompletion, SetupEditor, SetupKeyContext, basic_setup},
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

fn press(
    editor: &mut SetupEditor<()>,
    session: &mut CompletionSession,
    key: &str,
    control: bool,
    now: Duration,
) -> bool {
    editor
        .key_event_with(
            KeyEvent::new(
                key,
                KeyModifiers {
                    control,
                    ..KeyModifiers::default()
                },
            ),
            now,
            (),
            SetupKeyContext {
                completion: Some(SetupCompletion {
                    session,
                    visible_options: 2,
                }),
                ..SetupKeyContext::default()
            },
        )
        .unwrap()
        .key
        .handled
}

fn status(session: &CompletionSession) -> Option<&'static str> {
    match session.status() {
        CompletionStatus::Inactive => None,
        CompletionStatus::Pending => Some("pending"),
        CompletionStatus::Active => Some("active"),
    }
}

#[test]
fn explicit_completion_can_be_browsed_but_not_accepted_in_read_only_basic_setup() {
    for line in include_str!("fixtures/setup_read_only_completion.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let read_only = expected["readOnly"].as_bool().unwrap();
        let state = EditorState::create_from_text(
            Text::new("al"),
            Some(EditorSelection::single(2, 2)),
            READ_ONLY.of(read_only),
        )
        .unwrap();
        let mut editor = basic_setup(state, KeyPlatform::Linux).unwrap();
        let mut session = CompletionSession::new(
            editor.view().state(),
            CompletionConfig {
                interaction_delay: Duration::ZERO,
                ..CompletionConfig::default()
            },
            [SourceId(1)],
        );

        let start = press(&mut editor, &mut session, " ", true, Duration::ZERO);
        assert_eq!(
            json!([start, status(&session)]),
            expected["start"],
            "Ctrl+Space (read_only={read_only})"
        );
        let due = session.deadline().unwrap();
        let [query] = session.take_queries(due).try_into().unwrap();
        assert_eq!(json!(query.explicit), expected["explicit"]);
        assert!(
            session
                .finish_query(
                    &query,
                    Some(SourceResult::new(
                        0,
                        vec![CompletionItem::new("alpha"), CompletionItem::new("alpine")],
                    )),
                    due,
                )
                .unwrap()
        );
        let options: Vec<_> = session
            .options()
            .unwrap()
            .into_iter()
            .map(|option| &option.item.label)
            .collect();
        assert_eq!(json!(options), expected["options"]);
        let next = press(&mut editor, &mut session, "ArrowDown", false, due);
        let selected = session.selected_completion().unwrap();
        assert_eq!(
            json!([next, selected.map(|option| &option.item.label)]),
            expected["next"]
        );
        let accept = press(&mut editor, &mut session, "Enter", false, due);
        assert_eq!(json!(accept), expected["accept"]);
        if read_only {
            let escape = press(&mut editor, &mut session, "Escape", false, due);
            assert_eq!(json!([escape, status(&session)]), expected["escape"]);
        }
        let view = editor.view();
        assert_eq!(json!(view.state().text().as_str()), expected["doc"]);
        assert_eq!(
            json!(view.state().selection().main().head()),
            expected["head"]
        );
        assert_eq!(json!(view.undo_depth()), expected["undoDepth"]);
    }
}
