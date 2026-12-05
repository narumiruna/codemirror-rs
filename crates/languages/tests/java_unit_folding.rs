use std::sync::{Arc, Mutex};

use codemirror_languages::{
    language::{
        java::{JavaTop, class_content_parser, java_syntax_utf16, parse_raw_utf16, parser},
        lezer::{FOLD, LrUnitFold, UNIT_FOLD},
        utf16::foldable,
    },
    language_data::{java_language, json_language},
};
use codemirror_state::utf16::{
    ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence, Text, TextInput,
    TransactionPlan,
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = (JavaTop, Value)> {
    include_str!("fixtures/java_unit_folding.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let top = match row["top"].as_str().unwrap() {
                "Program" => JavaTop::Program,
                "ClassContent" => JavaTop::ClassContent,
                name => panic!("unexpected Java top: {name}"),
            };
            (top, row)
        })
}

fn target(name: &str) -> bool {
    matches!(name, "Block" | "BlockComment")
}

#[test]
fn unit_fold_keys_follow_pinned_rows_without_changing_byte_or_bare_parsers() {
    for (top, row) in cases().filter(|(_, row)| row["name"] == "nested") {
        let stock = java_language().configure(Some(top), None, None);
        let removed =
            stock.with_node_props(&[UNIT_FOLD.add(|row| target(row.name()).then_some(None))]);
        let expected: Vec<u16> = serde_json::from_value(row["terms"].clone()).unwrap();
        let units = "/* x */".encode_utf16().collect::<Vec<_>>();
        let bare_units = parse_raw_utf16(top, &units, true).unwrap();
        let bare_bytes = match top {
            JavaTop::Program => parser(),
            JavaTop::ClassContent => class_content_parser(),
        }
        .parse("/* x */")
        .unwrap();
        for bare in [bare_units, bare_bytes] {
            assert!(bare.configured_node_types().is_none());
            let comment = bare.root().children().next().unwrap();
            assert_eq!(comment.name(), "BlockComment");
            assert!(comment.prop(&UNIT_FOLD).is_none() && comment.prop(&FOLD).is_none());
        }
        let tree = stock.parse_utf16(&units).unwrap();
        let types = tree.configured_node_types().unwrap();
        let mut unit_terms = Vec::new();
        let mut byte_terms = Vec::new();
        for (old, new) in stock.node_types().zip(removed.node_types()) {
            assert!(std::ptr::eq(old, types.get(old.term()).unwrap()));
            match (old.prop(&FOLD), new.prop(&FOLD)) {
                (Some(Some(old_fold)), Some(Some(new_fold))) => {
                    assert!(Arc::ptr_eq(old_fold, new_fold));
                    byte_terms.push(old.term());
                }
                (None, None) => (),
                _ => panic!("changed byte fold on {}", old.name()),
            }
            if old.prop(&UNIT_FOLD).is_some_and(Option::is_some) {
                unit_terms.push(old.term());
            }
            if target(new.name()) {
                assert!(new.prop(&UNIT_FOLD).is_some_and(Option::is_none));
            }
        }
        assert_eq!(byte_terms, expected, "{top:?}: byte fold terms");
        assert_eq!(unit_terms, expected, "{top:?}: unit fold terms");
    }
}

#[test]
fn synchronous_java_folds_match_real_codemirror() {
    for (top, row) in cases() {
        let stock = java_language().configure(Some(top), None, None);
        let poison: LrUnitFold = Arc::new(|_, _| panic!("superseded fold rule ran"));
        let base = stock.with_node_props(&[
            UNIT_FOLD.add(move |row| target(row.name()).then(|| Some(poison.clone())))
        ]);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let replacement: LrUnitFold = Arc::new({
            let calls = calls.clone();
            move |node, state| {
                let range = node.range();
                calls.lock().unwrap().push(json!([
                    node.name(),
                    range.start,
                    range.end,
                    state.selection().main().head(),
                ]));
                let units = state.text().slice_units(range.clone(), &[10]).unwrap();
                let pair = units
                    .windows(2)
                    .rposition(|window| window == [0xd83d, 0xde00] || window == [0xd83e, 0xdd80])?;
                Some(range.start + 1..range.start + pair + 1)
            }
        });
        let replaced = base.with_node_props(&[
            UNIT_FOLD.add(move |row| target(row.name()).then(|| Some(replacement.clone())))
        ]);
        let removed =
            base.with_node_props(&[UNIT_FOLD.add(|row| target(row.name()).then_some(None))]);
        let (stock_ext, replaced_ext, removed_ext) = (
            stock.utf16_extension(),
            replaced.utf16_extension(),
            removed.utf16_extension(),
        );
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let slot = Compartment::new();
        let original = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            slot.of(stock_ext.clone()),
        )
        .unwrap();
        let install = |state: &EditorState, extensions: [Extension; 2]| {
            let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
            plan.effects
                .push(slot.reconfigure(Extension::group(extensions)));
            plan.apply(state).unwrap().state
        };
        let configured = install(&original, [replaced_ext.clone(), stock_ext.clone()]);
        let at: usize = serde_json::from_value(row["at"].clone()).unwrap();
        let mut plan = TransactionPlan::new(ChangeSet::of(configured.text().len(), []).unwrap());
        plan.selection = Some(EditorSelection::single(at, at));
        let selected = plan.apply(&configured).unwrap().state;
        let snapshot = java_syntax_utf16(&configured).unwrap().unwrap();
        assert!(Arc::ptr_eq(
            &snapshot,
            &java_syntax_utf16(&selected).unwrap().unwrap()
        ));
        let unset = install(&selected, [removed_ext, replaced_ext.clone()]);
        let shadowed = install(&selected, [stock_ext, replaced_ext.clone()]);
        let other = install(
            &selected,
            [
                replaced_ext,
                json_language()
                    .utf16_extension()
                    .with_precedence(Precedence::High),
            ],
        );
        let queries: Vec<[usize; 2]> = serde_json::from_value(row["queries"].clone()).unwrap();
        for (step, state, winner) in [
            ("stock", &original, Some(&stock)),
            ("configured", &configured, Some(&replaced)),
            ("selected", &selected, Some(&replaced)),
            ("removed", &unset, Some(&removed)),
            ("shadowed", &shadowed, Some(&stock)),
            ("other", &other, None),
            ("retained", &selected, Some(&replaced)),
            ("original", &original, Some(&stock)),
        ] {
            let syntax = java_syntax_utf16(state).unwrap();
            let label = format!("{top:?} {}: {step}", row["name"]);
            assert!(
                syntax.as_ref().map(|s| s.language()) == winner,
                "{label}: active Java"
            );
            let spans: Vec<_> = queries
                .iter()
                .map(|&[from, to]| foldable(state, from..to).map(|range| [range.start, range.end]))
                .collect();
            assert_eq!(json!(spans), row[step][0], "{label}: folds");
            assert_eq!(
                json!(std::mem::take(&mut *calls.lock().unwrap())),
                row[step][1],
                "{label}: callbacks"
            );
        }
    }
}
