use std::{num::NonZeroUsize, sync::Arc};

use codemirror_languages::{
    language::{
        lezer::ParseError,
        lezer_grammar::{
            LezerUnitClockScheduler, LezerUnitIdleClock, LezerUnitViewportError, lezer_syntax_utf16,
        },
    },
    language_data::lezer_language,
};
use codemirror_state::utf16::{
    ChangeSpec, Compartment, EditorSelection, EditorState, TextInput, TransactionChanges,
    TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

#[test]
fn host_receives_strict_error_without_a_dispatch_and_reconfiguration_discards_it() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/lezer_worker_error.json")).unwrap();
    let doc = row["part"]
        .as_str()
        .unwrap()
        .repeat(row["repeat"].as_u64().unwrap() as usize)
        + row["bad"].as_str().unwrap();
    let units: Vec<_> = doc.encode_utf16().collect();
    let at = row["at"].as_u64().unwrap() as usize;
    let slot = Compartment::new();
    let rounds = NonZeroUsize::new(130).unwrap();
    let strict = lezer_language().configure(Some(true), Some("hosted grammar"));
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        slot.of(strict.stock_viewport_extension_utf16(rounds)),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    view.set_viewport(Viewport::new(view.state().text(), 0..3000, []).unwrap())
        .unwrap();
    let worker = LezerUnitClockScheduler::view_worker();
    let before = lezer_syntax_utf16(view.state()).unwrap().unwrap();
    let ticket = worker.pending(&view).unwrap().unwrap();
    let wake = |view: &mut EditorView, ticket: &_| {
        worker.run(
            view,
            ticket,
            usize::MAX,
            LezerUnitIdleClock {
                now_ms: &mut || 1000,
                time_remaining_ms: None,
                input_pending: None,
            },
        )
    };
    let error = wake(&mut view, &ticket).unwrap_err();
    assert!(
        matches!(error, LezerUnitViewportError::Parse(ParseError::UnexpectedToken{offset,..}) if offset==at)
    );
    assert!(Arc::ptr_eq(
        &before,
        &lezer_syntax_utf16(view.state()).unwrap().unwrap()
    ));
    assert!(worker.pending(&view).unwrap().is_none());

    let repair: Vec<_> = "Tail { y }".encode_utf16().collect();
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(lezer_language().stock_viewport_extension_utf16(rounds))],
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: at..units.len(),
            insert: TextInput::Units(&repair),
        }])),
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert!(wake(&mut view, &ticket).unwrap().is_none());
    let work = worker.pending(&view).unwrap().unwrap();
    assert!(wake(&mut view, &work).unwrap().unwrap().published);
    let complete = lezer_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(json!(complete.parsed_to()), row["eof"]);
    let last = complete.tree().root().children().next_back().unwrap();
    assert_eq!(
        json!([last.name(), last.range().start, last.range().end]),
        row["tail"]
    );
}
