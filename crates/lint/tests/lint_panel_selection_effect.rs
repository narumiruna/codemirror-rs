//! Replay ordered publications and panel selections from the pinned lint package.

use std::{fmt::Write, sync::Arc};

use codemirror_lint::{
    Diagnostic, LintPanelKeyAction, LintState, Severity, lint_panel_active_mark,
    lint_panel_legacy_key_action, open_lint_panel, select_diagnostic,
    set_shared_diagnostics_effect, set_shared_diagnostics_for,
};
use codemirror_state::{EditorState, StateEffect, Transaction};
use codemirror_view::view::keymap::KeyModifiers;

#[test]
fn accepted_panel_selection_keeps_its_planned_range() {
    let lead = Arc::new(Diagnostic::new(0..1, Severity::Warning, "lead"));
    let target = Arc::new(Diagnostic::new(4..6, Severity::Error, "target"));
    let diagnostics = vec![lead.clone(), target.clone()];
    let mut state = EditorState::new("a b c d e");
    state
        .update(set_shared_diagnostics_for(&state, diagnostics.clone()))
        .unwrap();
    state.update(open_lint_panel(&state).unwrap()).unwrap();
    state
        .update(Transaction::new(state.changes([(2..2, "xx")]).unwrap()))
        .unwrap();
    let select = select_diagnostic(&state, &target).unwrap();
    let publish = set_shared_diagnostics_effect().of(diagnostics);
    let publication_first = |effect: StateEffect| {
        Transaction::default()
            .with_selection(select.selection().unwrap().clone())
            .with_scroll_into_view()
            .with_effects([effect])
            .with_effects(select.effects().iter().cloned())
    };
    let remove = set_shared_diagnostics_effect().of(vec![lead.clone()]);
    let mut output = String::new();
    for (step, transaction) in [
        ("selection only", select.clone()),
        (
            "publication then selection",
            publication_first(publish.clone()),
        ),
        (
            "selection then publication",
            select.clone().with_effects([publish.clone()]),
        ),
        (
            "edit then publish and select",
            Transaction::new(state.changes([(0..0, "z")]).unwrap())
                .with_selection(select.selection().unwrap().clone())
                .with_scroll_into_view()
                .with_effects([publish])
                .with_effects(select.effects().iter().cloned()),
        ),
        ("remove then select", publication_first(remove)),
    ] {
        let scroll = transaction.scroll_into_view();
        let mut result = state.clone();
        result.update(transaction).unwrap();
        let main = result.selection().main();
        let lint = LintState::get(&result).unwrap();
        let selected = lint.selected().unwrap();
        let identity = match selected.diagnostic.message.as_str() {
            "lead" => &lead,
            "target" => &target,
            other => panic!("unexpected row: {other}"),
        };
        assert!(Arc::ptr_eq(&selected.diagnostic, identity));
        let mark = lint_panel_active_mark(&result).unwrap();
        assert_eq!(mark.from..mark.to, selected.range);
        let index = lint
            .panel_diagnostics()
            .iter()
            .position(|row| Arc::ptr_eq(row, identity))
            .map_or(-1, |index| i32::try_from(index).unwrap());
        writeln!(
            output,
            "{step}\t{}..{}\t{}\t{}\t{}..{}\t{index}",
            main.anchor(),
            main.head(),
            u8::from(scroll),
            selected.diagnostic.message,
            selected.range.start,
            selected.range.end
        )
        .unwrap();
        if step == "remove then select" {
            let key = |code| lint_panel_legacy_key_action(&result, code, KeyModifiers::default());
            let movement = key(40);
            let selections = u8::from(matches!(movement, Some(LintPanelKeyAction::Select(_))))
                + u8::from(select_diagnostic(&result, &lead).is_some());
            writeln!(
                output,
                "stale selection input\t{}\t{}\t{selections}",
                u8::from(key(65).is_some()),
                u8::from(movement.is_some()),
            )
            .unwrap();
        }
    }
    assert_eq!(
        output,
        include_str!("fixtures/lint_panel_selection_effect.tsv")
    );
}

#[test]
fn copied_panel_effect_cannot_publish_an_invalid_byte_range() {
    let diagnostic = Arc::new(Diagnostic::new(2..3, Severity::Warning, "target"));
    let mut state = EditorState::new("abcdef");
    state
        .update(set_shared_diagnostics_for(&state, vec![diagnostic.clone()]))
        .unwrap();
    state.update(open_lint_panel(&state).unwrap()).unwrap();
    let selection = select_diagnostic(&state, &diagnostic).unwrap();
    // The accepted edit puts both stored endpoints inside one UTF-8 scalar.
    let change = state.changes([(1..5, "😀")]).unwrap();
    state
        .update(Transaction::new(change).with_effects(selection.effects().iter().cloned()))
        .unwrap();
    assert_eq!(state.text().to_string(), "a😀f");
    assert!(lint_panel_active_mark(&state).is_none());
}

#[test]
fn exact_unit_panel_keeps_the_capture_but_cannot_move_a_missing_row() {
    use codemirror_lint::lint::utf16::batch::{
        Diagnostic,
        panel::{lint_panel_selection, open_lint_panel, select_panel_diagnostic},
        set_diagnostics,
    };
    use codemirror_state::utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Text, TransactionPlan,
    };

    let lead = Arc::new(Diagnostic::new(0..1, Severity::Warning, vec![b'a' as u16]));
    let target = Arc::new(Diagnostic::new(4..6, Severity::Error, vec![0xd800]));
    let state = EditorState::new(
        Text::from_units(&[97, 32, 98, 32, 0xd83e, 0xdd80, 32, 100, 32]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let state = set_diagnostics(&state, vec![lead.clone(), target.clone()])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let state = open_lint_panel(&state)
        .unwrap()
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let changes = ChangeSet::of(
        state.text().len(),
        [Change {
            range: 2..2,
            insert: Text::from_lines(&[&[0xdc00, 120]]).unwrap(),
        }],
    )
    .unwrap();
    let state = TransactionPlan::new(changes).apply(&state).unwrap().state;
    let selection = select_panel_diagnostic(&state, &target).unwrap().unwrap();
    let mut remove_then_select = set_diagnostics(&state, vec![lead.clone()]).unwrap();
    remove_then_select
        .selection
        .clone_from(&selection.selection);
    remove_then_select.effects.extend(selection.effects.clone());
    let result = remove_then_select.apply(&state).unwrap().state;
    let tracked = lint_panel_selection(&result).unwrap().unwrap();
    assert!(Arc::ptr_eq(&tracked.diagnostic, &target));
    assert_eq!(tracked.anchor..tracked.head, 6..8);
    assert_eq!(
        result.selection().main().anchor()..result.selection().main().head(),
        6..8
    );
    assert!(select_panel_diagnostic(&result, &lead).unwrap().is_none());

    let changes = ChangeSet::of(
        state.text().len(),
        [Change {
            range: 0..state.text().len(),
            insert: Text::from_units(&[]).unwrap(),
        }],
    )
    .unwrap();
    let mut erase = TransactionPlan::new(changes);
    erase.effects = selection.effects;
    let erased = erase.apply(&state).unwrap().state;
    assert!(lint_panel_selection(&erased).unwrap().is_none());
}
