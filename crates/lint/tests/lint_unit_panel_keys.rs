//! Use the Chromium raw-key transcript for the lossless panel as well.
use std::sync::{Arc, Mutex};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{Action, Diagnostic, panel::*, set_diagnostics},
};
use codemirror_state::utf16::{ChangeSet, EditorSelection, EditorState, Text, TransactionPlan};
use codemirror_view::view::keymap::KeyModifiers;

#[test]
fn legacy_keys_in_the_unit_panel_match_the_pinned_list() {
    let doc = "é aa bb";
    let units = doc.encode_utf16().collect::<Vec<_>>();
    let initial = EditorState::new(
        Text::from_units(&units).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    for line in include_str!("fixtures/lint_panel_keycodes.tsv").lines() {
        let [label, _, code, modifier, expected]: [_; 5] =
            line.splitn(5, '\t').collect::<Vec<_>>().try_into().unwrap();
        let called = Arc::new(Mutex::new(None));
        let mut first = Diagnostic::new(2..4, Severity::Warning, "first".encode_utf16().collect());
        first
            .actions
            .push(Action::new("Fix".encode_utf16().collect(), {
                let called = called.clone();
                move |state, r| {
                    *called.lock().unwrap() = Some(r);
                    Ok(TransactionPlan::new(ChangeSet::of(state.text().len(), [])?))
                }
            }));
        let second = Diagnostic::new(5..7, Severity::Warning, "second".encode_utf16().collect());
        let state = set_diagnostics(&initial, vec![Arc::new(first), Arc::new(second)])
            .unwrap()
            .apply(&initial)
            .unwrap()
            .state;
        let mut state = open_lint_panel(&state)
            .unwrap()
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        let action = lint_panel_legacy_key_action(
            &state,
            code.parse().unwrap(),
            KeyModifiers {
                control: modifier == "control",
                shift: modifier == "shift",
                ..Default::default()
            },
        )
        .unwrap();
        let handled = u8::from(action.is_some());
        let mut focus = "panel";
        let plan = match action {
            Some(PanelKeyAction::Select(plan)) => Some(plan),
            Some(PanelKeyAction::FocusEditor) => {
                focus = "editor";
                None
            }
            Some(PanelKeyAction::CloseAndFocusEditor(plan)) => {
                focus = "editor";
                Some(plan)
            }
            Some(a @ PanelKeyAction::RunAction { .. }) => a.plan_action(&state).unwrap(),
            Some(PanelKeyAction::Keep) | None => None,
        };
        if let Some(plan) = plan {
            state = plan.apply(&state).unwrap().state;
        }
        let selected = lint_panel_selection(&state).unwrap().map_or_else(
            || "-".into(),
            |row| String::from_utf16(&row.diagnostic.message).unwrap(),
        );
        // This existing transcript reports the original document's byte offsets.
        let byte = |n| String::from_utf16(&units[..n]).unwrap().len();
        let range = called.lock().unwrap().take().map_or_else(
            || "-".into(),
            |r| format!("{}..{}", byte(r.start), byte(r.end)),
        );
        assert_eq!(
            format!("{handled}\t{focus}\t{selected}\t{range}"),
            expected,
            "{label}"
        );
    }
}

#[test]
fn assign_keys_without_decoding_or_case_folding_non_ascii_units() {
    let mut row = Diagnostic::new(0..0, Severity::Info, vec![]);
    for name in [vec![0xd800, 0x0141, 65], vec![97, 66], vec![65, 98, 0xdfff]] {
        row.actions.push(Action::new(name, |_, _| unreachable!()));
    }
    assert_eq!(
        lint_panel_action_keys(&row).collect::<Vec<_>>(),
        [Some('A'), Some('B'), None]
    );
}
