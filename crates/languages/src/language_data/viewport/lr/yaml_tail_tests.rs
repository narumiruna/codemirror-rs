use crate::{Change, ChangeSet, EditorState, Transaction, language_data::yaml_language};

use super::{
    EditorView, LrViewportExt, NativeLanguage, ParseError, tests::replay_unread_tail, worker,
};

#[test]
fn yaml_retains_untouched_live_context_after_a_tail_edit() {
    replay_unread_tail(
        NativeLanguage::Yaml,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/yaml_viewport_tail_edit.jsonl"
        )),
        |strict| {
            yaml_language()
                .configure(Some(strict), None)
                .viewport_extension()
        },
    );
}

#[test]
fn yaml_rebind_rejects_an_edit_to_tokenizer_lookahead() {
    let source = "longName: before\nother: after\n";
    let extension = yaml_language().viewport_extension();
    let view = EditorView::<()>::new(EditorState::with_extensions(source, extension).unwrap());
    let config = worker(&view, NativeLanguage::Yaml).unwrap().config();
    let text = view.state().text();
    let mut job = config.viewport_job(text.clone());
    let step = job.advance_viewport(text.len(), 1).unwrap();
    assert!(step.output.is_none());
    let frontier = job.in_flight_progress().unwrap();
    let try_edit = |job: &mut _, old: &str, new: &str| {
        let from = source.find(old).unwrap();
        let changes = ChangeSet::single(Change::new(from..from + old.len(), new)).unwrap();
        let desc = changes.desc(text.len()).unwrap();
        let mut draft = text.clone();
        changes.apply_to(&mut draft).unwrap();
        assert!(from > frontier);
        config.rebind_viewport_job(job, &draft, &desc)
    };
    // The block-map tokenizer reads the separator after the colon to decide
    // whether to produce a map-start token, before the key has been shifted.
    assert!(!try_edit(&mut job, " ", "  "));
    assert_eq!(job.in_flight_progress(), Some(frontier));
    assert!(try_edit(&mut job, "after", "later"));
}

#[test]
fn yaml_tail_edit_cannot_bypass_the_existing_parse_size_limit() {
    let source = format!("root:\n{}tail: before\n", "  - keep\n".repeat(600));
    let state = EditorState::with_extensions(source, yaml_language().viewport_extension()).unwrap();
    let mut view = EditorView::<()>::new(state);
    assert!(view.yaml_syntax_tree(0).is_some());
    let len = view.state().text().len();
    let edit = ChangeSet::single(Change::new(len..len, " ".repeat(1 << 20))).unwrap();
    view.update(Transaction::new(edit), (), |_| (None, ()))
        .unwrap();
    assert!(view.state().text().len() > 1 << 20);
    assert_eq!(
        view.yaml_parse_error(),
        Some(ParseError::LimitExceeded { offset: 0 })
    );
    assert!(view.yaml_syntax_tree(0).is_none());
}
