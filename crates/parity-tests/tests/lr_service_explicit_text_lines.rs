use codemirror_rs::{
    Assoc, CommentTokens, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    language::{fold::foldable_in_state, lezer::select_lr_parent_syntax},
    language_data::{NativeLanguage, go_language},
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

#[test]
fn published_lr_services_use_content_cr_at_a_stored_line_end() {
    let row: Value = serde_json::from_str(include_str!(
        "fixtures/lr_service_explicit_text_lines.jsonl"
    ))
    .unwrap();
    let cursor = row["cursor"].as_u64().unwrap() as usize;
    let state = EditorState::create(
        row["source"].as_str().unwrap(),
        Some(EditorSelection::single(cursor, cursor)),
        Extension::group([
            go_language().viewport_extension(),
            LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    assert!(
        view.force_lr_parsing(NativeLanguage::Go, view.state().text().len(), 20_000)
            .unwrap()
    );
    let state = view.state();
    let line = state.text().line(2).unwrap().range;
    assert_eq!(json!([line.start, line.end]), row["line"]);
    let fold = foldable_in_state(state, line.start, line.end).expect("fold at logical line end");
    assert_eq!(json!([fold.start, fold.end]), row["fold"]);
    let data =
        state.language_data_at::<CommentTokens<'static>>("commentTokens", line.end, Assoc::After);
    assert_eq!(
        json!(data.first().and_then(|tokens| tokens.line)),
        row["lineComment"]
    );
    let selection = select_lr_parent_syntax(state, None)
        .unwrap()
        .and_then(|tr| tr.selection().cloned())
        .expect("parent syntax selection");
    let range = selection.main().range();
    assert_eq!(json!([range.start, range.end]), row["selection"]);
}
