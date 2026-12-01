use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    language::lezer::{CLOSED_BY, LrStateExt},
    language_data::lezer_language,
    setup::{SetupEditor, basic_setup},
    view::{
        LrViewportExt,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
    },
};
use serde_json::Value;

fn number(row: &Value, key: &str) -> usize {
    usize::try_from(row[key].as_u64().unwrap()).unwrap()
}

fn enter(editor: &mut SetupEditor<()>) {
    let (event, _) = editor
        .key_event(
            KeyEvent::new("Enter", KeyModifiers::default()),
            Duration::ZERO,
            (),
        )
        .unwrap();
    assert!(event.handled);
}

#[test]
fn enter_uses_the_completed_lezer_viewport_after_an_edit() {
    let rows = include_str!("fixtures/lezer_completed_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    for row in rows {
        let closed_by = row["closedBy"].as_bool().unwrap();
        let prefix = "Padding { \"x\" }\n".repeat(number(&row, "prefixCount"));
        let source = format!("{prefix}{}", row["tail"].as_str().unwrap());
        let language = lezer_language();
        let language = if closed_by {
            language.clone()
        } else {
            language.with_node_props(&[CLOSED_BY.add(|node| node.is("{").then(Vec::new))])
        };
        let state =
            EditorState::with_extensions(&source, language.viewport_extension().unwrap()).unwrap();
        let mut editor = basic_setup(state, KeyPlatform::Linux).unwrap();
        let view = editor.view_mut();
        assert!(view.force_lezer_parsing(source.len(), 16_000).unwrap());
        let original = view.lezer_syntax_tree(source.len()).unwrap();
        assert!(original.complete);
        let retained = view.state().clone();
        let at = number(&row, "editAt");
        view.update(
            Transaction::new(ChangeSet::single(Change::new(at..at, " ")).unwrap())
                .with_selection(EditorSelection::single(at + 1, at + 1)),
            (),
            |_| (None, ()),
        )
        .unwrap();
        let end = view.state().text().len();
        assert!(view.force_lezer_parsing(end, 16_000).unwrap());
        assert!(view.lezer_syntax_tree(end).unwrap().complete);

        enter(&mut editor);
        let state = editor.view().state();
        assert_eq!(
            &state.text().as_str()[prefix.len()..],
            row["after"].as_str().unwrap(),
            "closedBy={closed_by}"
        );
        assert_eq!(
            state.selection().main().head(),
            number(&row, "head"),
            "closedBy={closed_by}"
        );
        assert_eq!(retained.text().as_str(), source);
        assert!(Arc::ptr_eq(
            &original,
            &retained.lezer_syntax_tree(source.len()).unwrap()
        ));
    }
}

#[test]
fn enter_does_not_use_a_lezer_closer_outside_published_coverage() {
    let source = format!(
        "//{}\n@top Main {{  }}\n{}",
        "p".repeat(2984),
        "Padding { \"x\" }\n".repeat(500)
    );
    let closer = source.find('}').unwrap();
    assert_eq!(closer, 3000);
    let mut state =
        EditorState::with_extensions(&source, lezer_language().viewport_extension().unwrap())
            .unwrap();
    state
        .update(
            Transaction::default().with_selection(EditorSelection::single(closer - 1, closer - 1)),
        )
        .unwrap();
    let mut editor = basic_setup(state, KeyPlatform::Linux).unwrap();
    let view = editor.view_mut();
    let first = view.lezer_syntax_tree(closer).unwrap();
    assert_eq!(first.parsed_to, closer);
    // The closer is in the overrun tree, but its end is not covered.
    assert_eq!(first.tree.root().range().end, closer + 1);
    let stage = view
        .ensure_lezer_syntax_tree(source.len(), 16_000)
        .unwrap()
        .unwrap();
    assert!(stage.complete);
    assert!(Arc::ptr_eq(
        &first,
        &view.lezer_syntax_tree(closer).unwrap()
    ));

    enter(&mut editor);
    let updated = editor.view().state().text().as_str();
    assert_eq!(updated.lines().count(), source.lines().count() + 1);
}
