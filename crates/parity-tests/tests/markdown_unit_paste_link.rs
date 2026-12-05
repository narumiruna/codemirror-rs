use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    language::markdown::{
        MarkdownConfig, MarkdownSyntaxSource, MarkdownUnitSyntax, markdown_utf16_extension,
        markdown_utf16_with_config, paste_url_as_link_utf16,
    },
    utf16::{
        EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionFilterResult,
    },
    view::utf16::{ClipboardLinewiseMemory, clipboard_input_filter, plan_clipboard_paste},
};
use serde_json::{Value, json};

#[test]
fn paste_link_keeps_exact_current_units_and_stored_breaks() {
    for line in include_str!("fixtures/markdown_unit_paste_link.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let [anchor, head]: [usize; 2] = serde_json::from_value(row["selection"].clone()).unwrap();
        let separator: Vec<u16> = row.get("separator").map_or_else(Vec::new, |value| {
            serde_json::from_value(value.clone()).unwrap()
        });
        let config = StateConfig::default().with_line_separator(&separator);
        let selection = EditorSelection::single(anchor, head);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            selection.clone(),
            config.clone().into(),
        )
        .unwrap();
        let syntax = MarkdownUnitSyntax::parse(MarkdownSyntaxSource::Stored(doc.clone())).unwrap();
        let clipboard: Vec<u16> = serde_json::from_value(row["clipboard"].clone()).unwrap();
        let result = paste_url_as_link_utf16(&syntax, &state, &clipboard).unwrap();
        let actual = result.map_or(Value::Null, |plan| {
            let applied = plan.apply(&state).unwrap();
            let main = applied.state.selection().main();
            json!({"lines": applied.state.text().to_lines(), "selection": [main.anchor(), main.head()], "scroll": applied.scroll_into_view, "event": applied.is_user_event("input.paste")})
        });
        let name = &row["name"];
        assert_eq!(actual, row["result"], "{name}");

        let input_filters = Arc::new(AtomicUsize::new(0));
        let hooks = Arc::new(AtomicUsize::new(0));
        let filtered: Vec<u16> = serde_json::from_value(row["filtered"].clone()).unwrap();
        let filter = clipboard_input_filter({
            let input_filters = input_filters.clone();
            move |_, _| {
                input_filters.fetch_add(1, Ordering::Relaxed);
                filtered.clone()
            }
        });
        let config = config.with_transaction_filter({
            let hooks = hooks.clone();
            move |_, plan| {
                assert!(plan.is_user_event("input.paste"));
                hooks.fetch_add(1, Ordering::Relaxed);
                Ok(TransactionFilterResult::Transaction(plan))
            }
        });
        let bundle = if row["disabled"] == true {
            markdown_utf16_with_config(MarkdownConfig {
                paste_url_as_link: false,
                ..Default::default()
            })
        } else {
            markdown_utf16_extension()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            selection,
            Extension::group([bundle, config.into(), filter]),
        )
        .unwrap();
        let plan = plan_clipboard_paste(&state, &clipboard, &ClipboardLinewiseMemory::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            json!(input_filters.load(Ordering::Relaxed)),
            row["filterCalls"],
            "{name}"
        );
        assert_eq!(hooks.load(Ordering::Relaxed), 0, "{name}");
        let applied = state
            .prepare_transaction(&[plan.as_spec()])
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(hooks.load(Ordering::Relaxed), 1, "{name}");
        let main = applied.state.selection().main();
        let actual = json!({"lines": applied.state.text().to_lines(), "selection": [main.anchor(), main.head()],
            "scroll": applied.scroll_into_view, "event": applied.is_user_event("input.paste")});
        assert_eq!(actual, row["installed"], "{name}");
    }
}
