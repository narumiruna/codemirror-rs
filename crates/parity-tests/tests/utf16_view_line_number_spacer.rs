use std::{
    ops::RangeInclusive,
    sync::{Arc, Mutex},
};

use codemirror_rs::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, TextInput, TransactionChanges,
    TransactionSpec,
    view::{
        EditorView,
        line_numbers::{
            LineNumberConfig, line_number_projection, line_number_projection_for_view,
            line_number_spacer, line_numbers,
        },
    },
};
use serde_json::{Value, json};

fn select(view: &mut EditorView, head: usize) {
    let selection = EditorSelection::single(head, head);
    view.dispatch(&[TransactionSpec {
        selection: Some(&selection),
        ..Default::default()
    }])
    .unwrap();
}

fn reconfigure(view: &mut EditorView, extension: Extension) {
    view.dispatch(&[TransactionSpec {
        effects: &[extension.reconfigure()],
        ..Default::default()
    }])
    .unwrap();
}

#[test]
fn view_samples_line_number_spacer_only_at_pinned_updates() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let numbers = |tag: &'static str| {
        let calls = calls.clone();
        line_numbers(LineNumberConfig {
            format_number: Some(Arc::new(move |number, state| {
                let head = state.selection().main().head();
                if number > state.text().line_count() {
                    calls.lock().unwrap().push(json!([tag, number, head]));
                }
                format!("{tag}:{number}:{head}").encode_utf16().collect()
            })),
        })
    };
    let first = numbers("a");
    let state = EditorState::new_with_extensions(
        TextInput::Units(&"first\nsecond".encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        first.clone(),
    )
    .unwrap();
    let mut view = EditorView::new(state.clone());
    let mut expected = include_str!("fixtures/view_line_number_spacer.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let empty = RangeInclusive::new(2, 1);
    let mut record = |step, view: &EditorView| {
        let observed = std::mem::take(&mut *calls.lock().unwrap());
        let sample = line_number_projection_for_view(view, empty.clone())
            .unwrap()
            .map(|p| p.spacer);
        assert_eq!(sample.as_deref(), line_number_spacer(view));
        let spacer = sample.map(|sample| String::from_utf16(&sample).unwrap());
        assert_eq!(
            json!({"step":step,"calls":observed,"spacer":spacer}),
            expected.next().unwrap()
        );
        assert!(
            calls.lock().unwrap().is_empty(),
            "read called the formatter"
        );
    };

    record("initial", &view);
    record("read again", &view);
    select(&mut view, 3);
    record("selection", &view);
    let len = view.state().text().len();
    let lines = view
        .state()
        .to_text(&"\nx".repeat(8).encode_utf16().collect::<Vec<_>>())
        .unwrap();
    let changes = ChangeSet::of(len, [Change::new(len..len, lines)]).unwrap();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&changes)),
        ..Default::default()
    }])
    .unwrap();
    record("ten lines", &view);
    view.dispatch(&[TransactionSpec::default()]).unwrap();
    record("empty transaction", &view);
    reconfigure(&mut view, numbers("b"));
    record("replace formatter", &view);
    reconfigure(&mut view, Extension::default());
    record("remove", &view);
    reconfigure(&mut view, first);
    record("reinstall", &view);
    view.set_state(state.clone());
    record("replace state", &view);
    let second = EditorView::new(state);
    record("second view", &second);
    select(&mut view, 2);
    record("first view changed", &view);
    record("second view unchanged", &second);
    assert!(expected.next().is_none());

    let selection = EditorSelection::single(99, 99);
    view.dispatch(&[TransactionSpec {
        selection: Some(&selection),
        ..Default::default()
    }])
    .unwrap_err();
    let rows = line_number_projection_for_view(&view, 1..=1)
        .unwrap()
        .unwrap();
    assert_eq!(String::from_utf16(&rows.spacer).unwrap(), "a:9:2");
    let content = rows.rows[0].markers[0].content.as_deref().unwrap();
    assert_eq!(String::from_utf16(content).unwrap(), "a:1:2");
    assert!(calls.lock().unwrap().is_empty());
    assert!(
        line_number_projection(view.state(), empty)
            .unwrap()
            .is_some()
    );
    assert_eq!(*calls.lock().unwrap(), vec![json!(["a", 9, 2])]);
}
