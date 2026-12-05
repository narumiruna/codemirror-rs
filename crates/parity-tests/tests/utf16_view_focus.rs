use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditError, Precedence,
    utf16::{
        CandidateFilterResult, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput,
        view::{ANNOUNCE, EditorView, focus_change_effect, focus_change_transaction},
    },
};
use serde_json::{Value, json};

fn state(extensions: Extension) -> EditorState {
    let text = Text::from_json(r#"["\ud800x"]"#).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(1, 1),
        extensions,
    )
    .unwrap()
}

#[test]
fn focus_proposals_and_reports_preserve_pinned_order_and_exact_units() {
    for line in include_str!("fixtures/utf16_view_focus.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let no_effect = name == "no-provider-effect";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let provider = |label: &'static str, gain: bool, message: Vec<u16>| {
            let calls = calls.clone();
            focus_change_effect(move |state, focused| {
                calls.lock().unwrap().push(json!([
                    label,
                    focused,
                    state.slice_doc(0..1).unwrap(),
                    state.selection().main().head()
                ]));
                (!no_effect && focused == gain).then(|| ANNOUNCE.of(message.clone()))
            })
        };
        let extensions = Extension::group([
            provider("default", true, [108, 97, 116, 101, 0xdc00].into()),
            provider("high", false, [0xd800, 101, 97, 114, 108, 121].into())
                .with_precedence(Precedence::High),
            if name == "filtered-effect" {
                StateConfig::default()
                    .with_candidate_filter(|_| Ok(CandidateFilterResult::Specs(vec![])))
                    .into()
            } else {
                Extension::default()
            },
        ]);
        let start = state(extensions);
        let focused = row["focused"].as_bool().unwrap();
        assert!(
            focus_change_transaction(&start, focused, focused)
                .unwrap()
                .is_none()
        );
        assert!(calls.lock().unwrap().is_empty());

        let prepared = focus_change_transaction(&start, !focused, focused).unwrap();
        assert_eq!(json!(prepared.is_some()), row["transaction"], "{name}");
        assert_eq!(
            json!(std::mem::take(&mut *calls.lock().unwrap())),
            row["calls"],
            "{name}"
        );
        if let Some(prepared) = prepared {
            let mut view = EditorView::new(start.clone());
            let report = view.dispatch_prepared(prepared).unwrap();
            assert_eq!(json!(report.focus_changed()), row["marker"], "{name}");
            assert!(!report.focused());
            assert_eq!(json!(report.doc_changed()), row["docChanged"], "{name}");
            assert_eq!(json!(report.selection_set()), row["selectionSet"], "{name}");
            assert_eq!(
                json!(report.announcements().collect::<Vec<_>>()),
                row["messages"],
                "{name}"
            );
        }

        let mut view = EditorView::new(start);
        if !focused {
            view.set_focus(true).unwrap().unwrap();
            calls.lock().unwrap().clear();
        }
        let before = view.state().clone();
        let report = view.set_focus(focused).unwrap().unwrap();
        assert_eq!(view.focused(), focused);
        assert_eq!(report.focused(), focused);
        assert!(report.focus_changed());
        assert!(before.same_snapshot(report.start_state()));
        assert_eq!(
            report.transactions().len(),
            usize::from(row["transaction"] == true)
        );
        assert_eq!(
            json!(report.announcements().collect::<Vec<_>>()),
            row["messages"],
            "{name}"
        );
        assert_eq!(
            json!(std::mem::take(&mut *calls.lock().unwrap())),
            row["calls"],
            "{name}"
        );
        assert!(view.set_focus(focused).unwrap().is_none());
        assert!(calls.lock().unwrap().is_empty());
    }
}

#[test]
fn a_failed_focus_transaction_does_not_change_view_focus() {
    let start = state(Extension::group([
        focus_change_effect(|_, _| Some(ANNOUNCE.of(vec![0xd800]))),
        StateConfig::default()
            .with_candidate_filter(|_| Err(EditError::InvalidRange))
            .into(),
    ]));
    let mut view = EditorView::new(start.clone());
    assert!(matches!(view.set_focus(true), Err(EditError::InvalidRange)));
    assert!(!view.focused());
    assert!(view.state().same_snapshot(&start));
}
