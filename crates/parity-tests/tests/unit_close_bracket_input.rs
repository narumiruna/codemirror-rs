use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    Precedence, Transaction,
    utf16::{
        CandidateFilterResult, EditorSelection, EditorState, Extension, SelectionRange,
        StateConfig, Text, TextInput,
        close_brackets::{CloseBracketData, close_bracket_data, close_brackets},
        view::{EditorView, InputHandling, input_handler},
    },
};
use serde_json::{Value, json};

fn units(value: &Value) -> Vec<u16> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_u64().unwrap().try_into().unwrap())
        .collect()
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn position(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn ordinary_input_runs_stock_pairing_before_the_default() {
    for row in include_str!("fixtures/unit_close_bracket_input.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let options = &row["options"];
        let filters = Arc::new(AtomicUsize::new(0));
        let extenders = Arc::new(AtomicUsize::new(0));
        let config = StateConfig::new(&[], true)
            .with_read_only(options["readOnly"].as_bool() == Some(true))
            .with_candidate_filter({
                let filters = filters.clone();
                move |_| {
                    filters.fetch_add(1, Ordering::Relaxed);
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_optional_candidate_extender({
                let extenders = extenders.clone();
                move |_| {
                    extenders.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                }
            });
        let mut ext = vec![config.into(), close_brackets()];
        if options["consume"].as_bool() == Some(true) {
            ext.push(
                input_handler(|_| Ok(InputHandling::Consume)).with_precedence(Precedence::High),
            );
        }
        if let Some(brackets) = options["brackets"]
            .as_array()
            .map(|b| b.iter().map(units).collect())
            .or_else(|| (options["disabled"].as_bool() == Some(true)).then(Vec::new))
        {
            let data = Arc::new(CloseBracketData {
                brackets: Some(brackets),
                ..Default::default()
            });
            ext.push(close_bracket_data(move |_, _| Some(data.clone())));
        }
        let doc = text(
            &row["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(units)
                .collect::<Vec<_>>(),
        );
        let ranges = row["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| SelectionRange::new(position(&r[0]), position(&r[1])))
            .collect();
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Text(&doc),
                EditorSelection::new(ranges, 0).unwrap(),
                Extension::group(ext),
            )
            .unwrap(),
        );
        for (insert, expected) in row["inserts"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["steps"].as_array().unwrap())
        {
            let main = view.state().selection().main();
            let from = options["from"]
                .as_u64()
                .map_or(main.from(), |p| p.try_into().unwrap());
            let to = options["to"]
                .as_u64()
                .map_or(main.to(), |p| p.try_into().unwrap());
            let update = view
                .apply_input(from..to, &text(&[units(insert)]), None)
                .unwrap();
            let event = update
                .as_ref()
                .and_then(|u| u.transactions().first())
                .and_then(|step| {
                    step.transaction()
                        .annotation(Transaction::user_event_annotation())
                });
            let actual = json!({
                "lines": view.state().text().to_lines(),
                "ranges": view.state().selection().ranges().iter().map(|r| [r.anchor(), r.head()]).collect::<Vec<_>>(),
                "event": event,
                "filters": filters.load(Ordering::Relaxed),
                "extenders": extenders.load(Ordering::Relaxed),
            });
            assert_eq!(&actual, expected, "{} (input {insert})", row["name"]);
        }
    }
}
