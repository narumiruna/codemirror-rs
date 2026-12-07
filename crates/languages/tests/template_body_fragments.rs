use std::sync::{Arc, Mutex, OnceLock};

use codemirror_languages::{
    language::{
        UnitMountParser, jinja::jinja_language, liquid::liquid_language, php::php_language,
    },
    language_data::yaml_language,
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Text, TextInput, TransactionPlan,
};
use serde_json::{Value, json};

#[test]
fn disjoint_body_fragments_match_the_pin() {
    for line in include_str!("fixtures/template_body_fragments.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc: Vec<_> = row["doc"].as_str().unwrap().encode_utf16().collect();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let extension = || {
            let calls = calls.clone();
            let original = OnceLock::<(
                Arc<codemirror_languages::language::lezer::SyntaxTree>,
                usize,
                Vec<u16>,
            )>::new();
            let parse = UnitMountParser::new_with_fragments(move |s, r, f| {
                for part in f {
                    let (tree, origin, units) = original.get().unwrap();
                    assert!(Arc::ptr_eq(tree, part.tree));
                    assert_eq!(
                        units[origin + part.old_range.start..origin + part.old_range.end],
                        s[part.new_range.clone()]
                    );
                }
                calls.lock().unwrap().push(json!([
                    r.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>(),
                    f.iter()
                        .map(|f| json!([
                            f.old_range.start,
                            f.old_range.end,
                            f.new_range.start,
                            f.new_range.end,
                            f.open_start,
                            f.open_end
                        ]))
                        .collect::<Vec<_>>()
                ]));
                let tree = Arc::new(yaml_language().parse_utf16_ranges(s, r)?);
                original.get_or_init(|| (tree.clone(), r[0].start, s.to_vec()));
                Ok(tree)
            });
            match row["kind"].as_str().unwrap() {
                "jinja" => jinja_language().with_base_parser(parse).utf16_extension(),
                "liquid" => liquid_language().with_base_parser(parse).utf16_extension(),
                _ => php_language().with_base_parser(parse).utf16_extension(),
            }
        };
        let slot = Compartment::new();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            slot.of(extension()),
        )
        .unwrap();
        assert_eq!(calls.lock().unwrap().pop().unwrap()[1], json!([]));
        let insert: Vec<_> = row["insert"].as_str().unwrap().encode_utf16().collect();
        let change = ChangeSet::of(
            doc.len(),
            [Change::new(
                row["from"].as_u64().unwrap() as usize..row["to"].as_u64().unwrap() as usize,
                Text::from_units(&insert).unwrap(),
            )],
        )
        .unwrap();
        state.update(&change, None).unwrap();
        assert_eq!(
            calls.lock().unwrap().pop().unwrap(),
            json!([row["ranges"], row["fragments"]]),
            "{row}"
        );
        let mut plan = TransactionPlan::new(change);
        plan.effects.push(slot.reconfigure(extension()));
        plan.apply(&state).unwrap();
        assert_eq!(
            calls.lock().unwrap().pop().unwrap(),
            json!([row["ranges"], []])
        );
    }
}
