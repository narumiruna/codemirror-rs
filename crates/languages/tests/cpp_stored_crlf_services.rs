use codemirror_autocomplete::brackets::{close_brackets, insert_bracket};
use codemirror_languages::{
    language::{HighlightTag, fold::foldable_in_state, lezer::style_tags},
    language_data::{
        NativeLanguage, attached_language_snapshot, cpp_language, viewport::LrViewportExt,
    },
};
use codemirror_state::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    Transaction,
};
use codemirror_view::EditorView;
use serde_json::{Value, json};

fn fixture(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/cpp_stored_crlf_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn open(row: &Value, extension: Extension) -> EditorState {
    let source = row["source"].as_str().unwrap();
    let (text, policy) = if row["stored"].as_bool().unwrap() {
        (
            Text::from_lines(&source.split('\n').collect::<Vec<_>>()),
            LINE_SEPARATOR.of("\n".into()),
        )
    } else {
        (Text::new(source), Extension::default())
    };
    EditorState::create_from_text(text, None, Extension::group([policy, extension])).unwrap()
}

fn full_parse(view: &mut EditorView<()>, viewport: bool) {
    if viewport {
        let end = view.state().text().len();
        assert!(
            view.force_lr_parsing(NativeLanguage::Cpp, end, 10_000)
                .unwrap()
        );
    }
}

fn edit(range: std::ops::Range<usize>, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap())
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn check_first_fold(state: &EditorState, expected: &Value, label: &str) {
    let line = state.text().line(1).unwrap().range;
    let fold = foldable_in_state(state, line.start, line.end).map(|range| [range.start, range.end]);
    assert_eq!(json!(fold), *expected, "{label}");
}

#[test]
fn cpp_open_comment_folds_count_recorded_crlf_endings() {
    for row in fixture("fold") {
        let at = byte(&row["at"]);
        for viewport in [false, true] {
            let language = cpp_language();
            let extension = if viewport {
                language.viewport_extension()
            } else {
                language.extension()
            };
            let mut view = EditorView::<()>::new(open(&row, extension));
            full_parse(&mut view, viewport);
            let retained = view.state().clone();
            let label = format!(
                "stored={}, viewport={viewport}, tail={:?}",
                row["stored"],
                retained.text().line(2).unwrap().text
            );
            check_first_fold(&retained, &row["before"], &label);
            view.update(edit(at..at + 2, ""), (), |_| (None, ()))
                .unwrap();
            full_parse(&mut view, viewport);
            check_first_fold(view.state(), &row["after"], &label);
            view.update(edit(at..at, "*/"), (), |_| (None, ())).unwrap();
            full_parse(&mut view, viewport);
            assert_eq!(view.state().text(), retained.text());
            check_first_fold(view.state(), &row["before"], &label);
            check_first_fold(&retained, &row["before"], &label);
        }
    }
}

fn paint(state: &EditorState) -> Value {
    let doc = attached_language_snapshot(state).unwrap();
    let spans: Vec<_> = doc
        .highlights(0..state.text().len())
        .unwrap()
        .into_iter()
        .filter_map(|span| {
            let label = span
                .tags
                .iter()
                .find(|tag| matches!(tag.name(), "lineComment" | "keyword" | "tagName"))?;
            Some(json!([span.range.start, span.range.end, label.name()]))
        })
        .collect();
    json!(spans)
}

#[test]
fn cpp_configured_paint_keeps_rows_at_stored_line_ends() {
    for row in fixture("paint") {
        let stock = cpp_language();
        let configured = stock.with_node_props(&[style_tags([
            ("LineComment", vec![HighlightTag::new("keyword")]),
            ("Identifier", vec![HighlightTag::new("tagName")]),
        ])
        .unwrap()]);
        let slot = Compartment::new();
        let mut state = open(&row, slot.of(configured.extension()));
        let retained = state.clone();
        let at = byte(&row["at"]);
        assert_eq!(state.text().line(1).unwrap().range.end, at);
        assert_eq!(paint(&state), row["before"], "stored={}", row["stored"]);
        state
            .update(edit(at..at, row["insert"].as_str().unwrap()))
            .unwrap();
        assert_eq!(paint(&state), row["after"]);
        state
            .update(Transaction::default().with_effects([slot.reconfigure(stock.extension())]))
            .unwrap();
        assert_eq!(paint(&state), row["reset"]);
        assert_eq!(paint(&retained), row["before"]);
    }
}

#[test]
fn cpp_viewport_quote_input_uses_syntax_at_stored_line_ends() {
    for row in fixture("quote") {
        for viewport in [false, true] {
            let language = cpp_language();
            let extension = if viewport {
                language.viewport_extension()
            } else {
                language.extension()
            };
            let state = open(&row, Extension::group([extension, close_brackets()]));
            let mut view = EditorView::<()>::new(state);
            full_parse(&mut view, viewport);
            for check in row["cases"].as_array().unwrap() {
                let at = byte(&check[0]);
                view.set_selection(EditorSelection::single(at, at)).unwrap();
                let changes = insert_bracket(view.state(), "\"")
                    .unwrap()
                    .map(|transaction| {
                        transaction
                            .changes()
                            .changes()
                            .map(|(range, insert)| json!([range.start, range.end, insert]))
                            .collect::<Vec<_>>()
                    });
                assert_eq!(
                    json!(changes),
                    check[1],
                    "stored={}, viewport={viewport}, at={at}",
                    row["stored"]
                );
            }
        }
    }
}
