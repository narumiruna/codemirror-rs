//! The pinned Java editor uses configured delimiter rows without replacing
//! Java's stock indentation rules, including on recovered blocks.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Compartment, EditorState, Extension, TAB_SIZE, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, get_indentation, java::JavaTop, lezer::CLOSED_BY,
    },
    language_data::{NativeSyntax, attached_language_snapshot, java_language},
};
use serde_json::{Value, json};

#[test]
fn java_indentation_reads_configured_delimiters_after_reconfiguration() {
    for (case, line) in include_str!("fixtures/java_configured_delimiter_indent.jsonl")
        .lines()
        .enumerate()
    {
        let fixture: Value = serde_json::from_str(line).unwrap();
        let top = fixture["top"].as_str().unwrap();
        let stock = java_language().configure(
            Some(match top {
                "Program" => JavaTop::Program,
                "ClassContent" => JavaTop::ClassContent,
                _ => panic!("unknown Java top rule {top}"),
            }),
            fixture["strict"].as_bool(),
            None,
        );
        let configured =
            stock
                .with_node_props(&[CLOSED_BY
                    .add(|row| matches!(row.name(), "(" | "[").then(|| vec!["]".to_owned()]))]);
        let slot = Compartment::new();
        let original = EditorState::with_extensions(
            fixture["source"].as_str().unwrap(),
            Extension::group([
                slot.of(stock.extension()),
                INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
                TAB_SIZE.of(NonZeroUsize::new(4).unwrap()),
            ]),
        )
        .unwrap();
        let mut updated = original.clone();
        updated
            .update(Transaction::default().with_effects([slot.reconfigure(configured.extension())]))
            .unwrap();
        let mut restored = updated.clone();
        restored
            .update(Transaction::default().with_effects([slot.reconfigure(stock.extension())]))
            .unwrap();

        if let Some(expected) = fixture.get("recoveredNodes") {
            for state in [&original, &updated, &restored] {
                let attached = attached_language_snapshot(state).unwrap();
                let NativeSyntax::Java(doc) = attached.syntax() else {
                    panic!("expected attached Java syntax");
                };
                let nodes: Vec<_> = doc
                    .nodes()
                    .map(|node| {
                        let depth =
                            std::iter::successors(node.parent(), |parent| parent.parent()).count();
                        let range = node.range();
                        json!([depth, node.term(), node.name(), range.start, range.end])
                    })
                    .collect();
                assert_eq!(&json!(nodes), expected, "case {case}, {top}, tree");
            }
        }
        let probes: Vec<(usize, String, usize, usize)> =
            serde_json::from_value(fixture["probes"].clone()).unwrap();
        for (at, mode, before, after) in probes {
            let options = IndentOptions {
                simulate_break: (mode != "normal").then_some(at),
                simulate_double_break: mode == "double",
                ..Default::default()
            };
            for (state, stage, expected) in [
                (&original, "stock", before),
                (&updated, "configured", after),
                (&restored, "restored", before),
            ] {
                assert_eq!(
                    get_indentation(state, at, options, None).unwrap(),
                    Some(expected),
                    "case {case}, {top}, {stage}, {mode} at byte {at}"
                );
            }
        }
    }
}
