use std::num::NonZeroUsize;

use codemirror_languages::{
    language::{
        json::UNIT_INDENT,
        utf16::{INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, get_indentation},
    },
    language_data::json_language,
};
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, StateConfig, TextInput, TransactionSpec,
};
use serde_json::Value;

#[test]
fn reconfigured_delimiter_indentation_matches_the_pinned_json_language() {
    for case in include_str!("fixtures/json_unit_indent_fallback.jsonl").lines() {
        let row: Value = serde_json::from_str(case).unwrap();
        let name = row["name"].as_str().unwrap();
        let kind = row["kind"].as_str().unwrap().to_owned();
        let doc: Vec<_> = row["doc"].as_str().unwrap().encode_utf16().collect();
        let slot = Compartment::new();
        let stock = json_language();
        let fallback = stock
            .with_node_props(&[UNIT_INDENT.add(move |node| (node.name() == kind).then_some(None))]);
        let start = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                slot.of(stock.utf16_extension()),
                INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
                StateConfig::default()
                    .with_tab_size(NonZeroUsize::new(4).unwrap())
                    .into(),
            ]),
        )
        .unwrap();
        let reconfigure = |state: &EditorState, extension| {
            state
                .resolve_transaction(&[TransactionSpec {
                    effects: &[slot.reconfigure(extension)],
                    ..TransactionSpec::default()
                }])
                .unwrap()
                .apply(state)
                .unwrap()
                .state
        };
        let configured = reconfigure(&start, fallback.utf16_extension());
        let restored = reconfigure(&configured, stock.utf16_extension());
        let queries: Vec<(usize, Option<usize>, bool, Option<usize>)> =
            serde_json::from_value(row["queries"].clone()).unwrap();
        for (phase, state, key) in [
            ("stock", &start, "stockColumns"),
            ("reconfigured", &configured, "fallbackColumns"),
            ("restored", &restored, "stockColumns"),
        ] {
            assert_eq!(state.text().to_units(), doc, "{name}: {phase}");
            let expected: Vec<Option<usize>> = serde_json::from_value(row[key].clone()).unwrap();
            assert_eq!(queries.len(), expected.len());
            for (&(position, simulate_break, simulate_double_break, override_zero), expected) in
                queries.iter().zip(expected)
            {
                let indentation_override = |at| if at == 0 { override_zero } else { None };
                let context = IndentContext::new(
                    state,
                    IndentOptions {
                        simulate_break,
                        simulate_double_break,
                        override_indentation: Some(&indentation_override),
                    },
                )
                .unwrap();
                assert_eq!(
                    get_indentation(&context, position).unwrap(),
                    expected,
                    "{name}: {phase}, at {position}, break {simulate_break:?} (double: {simulate_double_break}), override {override_zero:?}"
                );
            }
        }
    }
}
