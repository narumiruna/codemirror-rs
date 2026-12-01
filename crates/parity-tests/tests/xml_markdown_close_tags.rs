//! Replay the separately installed XML input handler in Markdown fences.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, SelectionRange,
    Text,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
        markdown_with_parser,
    },
    language_data::{xml_auto_close_tags_extension, xml_language},
    view::{EditorView, input::InputStep, update_listener},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn selection_snapshot(state: &EditorState) -> Value {
    let selection = state.selection();
    let ranges = selection
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([range.anchor(), range.head(), assoc])
        })
        .collect::<Vec<_>>();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn trace(step: &InputStep) -> Value {
    let tr = &step.transaction;
    let changes = tr
        .changes()
        .changes()
        .map(|(range, text)| json!([range.start, range.end, text]))
        .collect::<Vec<_>>();
    json!({"source": step.state.text().as_str(), "selection": selection_snapshot(&step.state),
        "changes": changes, "event": tr.user_event(), "scroll": tr.scroll_into_view()})
}

#[test]
fn xml_tag_handler_closes_tags_in_named_and_quoted_fallback_fences() {
    let parser = MarkdownCodeParser::Xml(xml_language().configure(None, Some("xml-mounted")));
    let named = parser.clone();
    let markdown = markdown_with_parser(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |label| (label == "mx").then(|| named.clone())),
                fallback: Some(parser),
            }),
            ..Default::default()
        },
    );
    let mut failures = Vec::new();
    for line in include_str!("fixtures/xml_markdown_close_tags.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let selection = EditorSelection::new(
            row["initial"]["ranges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|range| SelectionRange::new(byte(&range[0]), byte(&range[1])))
                .collect(),
            byte(&row["initial"]["main"]),
        )
        .unwrap();
        let at = selection.main().head();
        let log = Arc::new(Mutex::new(Vec::new()));
        let observations = Arc::clone(&log);
        let listener = update_listener(move |update| {
            observations
                .lock()
                .unwrap()
                .push(update.input_steps.iter().map(trace).collect::<Vec<_>>());
            Ok(())
        });
        let mut extensions = vec![
            markdown.clone(),
            listener,
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        ];
        if name != "handler-not-installed" {
            extensions.push(xml_auto_close_tags_extension());
        }
        let state = EditorState::create_from_text(
            Text::new(row["source"].as_str().unwrap()),
            Some(selection),
            Extension::group(extensions),
        )
        .unwrap();
        assert_eq!(selection_snapshot(&state), row["initial"], "{name}");
        let typed = row["typed"].as_str().unwrap();
        let mut view = EditorView::new(state);
        view.apply_headless_input(
            at..at,
            typed,
            |state| {
                Ok(state
                    .replace_selection_parsed(typed)?
                    .with_user_event("input.type")
                    .with_scroll_into_view())
            },
            (),
        )
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 1, "{name}: one view update");
        let actual = json!(log[0]);
        if actual != row["steps"] {
            failures.push(format!("{name}: got {actual}, expected {}", row["steps"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
