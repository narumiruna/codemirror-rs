use std::{
    cell::Cell,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension,
    LINE_SEPARATOR, SelectionRange, Text, Transaction,
    language::{lezer::LrStateExt, yaml::frontmatter_language::YamlFrontmatterLanguage},
    language_data::{NativeLanguage, xml_auto_close_tags_extension, xml_language},
    transaction_filter,
    view::{EditorView, LrViewportExt, Viewport, update_listener},
};
use serde_json::{Value, json};

fn selection(state: &EditorState) -> Value {
    json!(
        state
            .selection()
            .ranges()
            .iter()
            .map(|range| {
                json!([
                    range.anchor(),
                    range.head(),
                    match range.assoc() {
                        None => 0,
                        Some(Assoc::Before) => -1,
                        Some(Assoc::After) => 1,
                    }
                ])
            })
            .collect::<Vec<_>>()
    )
}

fn typed(state: &EditorState, text: &str) -> Transaction {
    state
        .replace_selection(text)
        .unwrap()
        .with_user_event("input.type")
        .with_scroll_into_view()
}

#[test]
fn xml_viewport_tag_input_matches_pinned_headless_transactions() {
    replay(
        include_str!("fixtures/xml_viewport_close_tags.jsonl"),
        false,
    );
}

#[test]
fn frontmatter_xml_tag_input_keeps_the_second_edit_inside_the_body() {
    replay(
        include_str!("fixtures/xml_frontmatter_close_tags.jsonl"),
        true,
    );
}

fn replay(rows: &str, frontmatter: bool) {
    for line in rows.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let before: Vec<[usize; 3]> = serde_json::from_value(row["before"].clone()).unwrap();
        let main: usize = serde_json::from_value(row["main"].clone()).unwrap();
        let ranges = before
            .iter()
            .map(|&[anchor, head, _]| SelectionRange::new(anchor, head))
            .collect();
        let start = EditorSelection::new(ranges, main).unwrap();
        let text = Text::new(row["source"].as_str().unwrap());
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        for configured in [false, true] {
            let parser = match (frontmatter, configured) {
                (false, false) => xml_language().extension(),
                (false, true) => xml_language().viewport_extension(),
                (true, false) => YamlFrontmatterLanguage::new(NativeLanguage::Xml)
                    .state_field(Extension::default())
                    .extension(),
                (true, true) => YamlFrontmatterLanguage::with_xml(
                    xml_language().configure(None, Some("xml-body")),
                )
                .state_field(Extension::default())
                .extension(),
            };
            let steps = Arc::new(Mutex::new(Vec::new()));
            let observed = Arc::clone(&steps);
            let listener = update_listener(move |update| {
                let mut observed = observed.lock().unwrap();
                for step in update.input_steps {
                    let transaction = &step.transaction;
                    observed.push(json!({"event": transaction.user_event(),
                        "edits": transaction.changes().changes().map(|(range, text)| json!([range.start, range.end, text])).collect::<Vec<_>>(),
                        "selection": selection(&step.state),
                    }));
                }
                Ok(())
            });
            let state = EditorState::create_from_text(
                text.clone(),
                Some(start.clone()),
                Extension::group([
                    parser,
                    ALLOW_MULTIPLE_SELECTIONS.of(true),
                    xml_auto_close_tags_extension(),
                    policy.clone(),
                    listener,
                ]),
            )
            .unwrap();
            let mut view = EditorView::<()>::new(state.clone());
            let input = row["typed"].as_str().unwrap();
            let builds = Cell::new(0);
            view.apply_headless_input(
                start.main().range(),
                input,
                |state| {
                    builds.set(builds.get() + 1);
                    Ok(typed(state, input))
                },
                (),
            )
            .unwrap();
            let label = format!(
                "{} {} frontmatter={frontmatter} configured={configured}",
                row["name"], row["separator"]
            );
            assert_eq!(builds.get(), 1, "{label}");
            assert_eq!(view.state().text().as_str(), row["result"], "{label}");
            assert_eq!(json!(&*steps.lock().unwrap()), row["steps"], "{label}");
            assert_eq!(view.state().selection().main_index(), main, "{label}");
            assert_eq!(state.text(), &text);
        }
    }
}

#[test]
fn xml_viewport_tag_input_is_bounded_and_strict_errors_leave_the_default() {
    for (source, strict) in [
        (format!("{}<x", "x".repeat(64 * 1024)), false),
        (format!("{}<x", "<a/>".repeat(6000)), false),
        ("<x".to_owned(), true),
    ] {
        let at = source.len();
        let state = EditorState::create_from_text(
            Text::new(&source),
            Some(EditorSelection::single(at, at)),
            Extension::group([
                xml_language()
                    .configure(Some(strict), None)
                    .viewport_extension(),
                xml_auto_close_tags_extension(),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        view.set_viewport_geometry(
            Viewport::around(view.state().text(), std::iter::once(0..2)).unwrap(),
        )
        .unwrap();
        view.apply_headless_input(at..at, ">", |state| Ok(typed(state, ">")), ())
            .unwrap();
        assert_eq!(view.state().text().as_str(), source + ">");
        assert_eq!(view.state().selection().main().head(), at + 1);
    }
}

#[test]
fn xml_viewport_tag_input_uses_the_accepted_default_without_publishing_a_parse() {
    let filter = transaction_filter(|state, candidate| {
        if candidate.user_event() != Some("input.type") {
            return Ok(candidate);
        }
        // Repair the markup in the accepted default, then let auto-close
        // inspect the accepted bytes rather than the proposed bare `>`.
        let at = state.selection().main().head();
        let text = " note=\"真\">";
        Ok(
            Transaction::new(ChangeSet::single(Change::new(at..at, text))?)
                .with_selection(EditorSelection::single(at + text.len(), at + text.len()))
                .with_user_event("input.type"),
        )
    });
    let recorded = Arc::new(Mutex::new(false));
    let observed = Arc::clone(&recorded);
    let listener = update_listener(move |update| {
        if let [first, _] = update.input_steps {
            let end = first.state.text().len();
            assert!(first.state.xml_syntax_tree(end).is_none());
            *observed.lock().unwrap() = true;
        }
        Ok(())
    });
    let state = EditorState::create_from_text(
        Text::new("<原"),
        Some(EditorSelection::single(4, 4)),
        Extension::group([
            xml_language().viewport_extension(),
            xml_auto_close_tags_extension(),
            filter,
            listener,
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state.clone());
    assert!(
        view.force_lr_parsing(NativeLanguage::Xml, state.text().len(), 1_000)
            .unwrap()
    );
    view.apply_headless_input(4..4, ">", |state| Ok(typed(state, ">")), ())
        .unwrap();
    assert_eq!(view.state().text().as_str(), "<原 note=\"真\"></原>");
    assert!(*recorded.lock().unwrap());
    assert_eq!(state.text().as_str(), "<原");
}
