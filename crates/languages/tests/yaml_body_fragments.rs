use std::sync::{Arc, Mutex, OnceLock};

use codemirror_languages::{
    language::yaml::frontmatter_language::utf16::{
        YamlUnitFrontmatter, YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
    },
    language_data::json_language,
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Text, TextInput, TransactionPlan,
};
use serde_json::{Value, json};

#[test]
fn body_parser_receives_pinned_edit_fragments_and_can_reuse_a_complete_tree() {
    for line in include_str!("fixtures/yaml_body_fragments.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source: Vec<u16> = serde_json::from_value(row["source"].clone()).unwrap();
        let calls = Arc::new(Mutex::new(vec![]));
        let record = calls.clone();
        let retained = Arc::new(OnceLock::<Arc<YamlUnitFrontmatter>>::new());
        let previous = retained.clone();
        let input = source.clone();
        let lang = YamlUnitFrontmatterLanguage::new_with_fragments(move |s, ranges, fragments| {
            for f in fragments {
                let body = previous.get().unwrap().body.as_ref().unwrap();
                assert!(Arc::ptr_eq(f.tree, &body.tree));
                let origin = body.range.start;
                assert_eq!(
                    input[origin + f.old_range.start..origin + f.old_range.end],
                    s[f.new_range.clone()]
                );
            }
            record.lock().unwrap().push(json!({
                "ranges": ranges.iter().map(|r| [r.start,r.end]).collect::<Vec<_>>(),
                "fragments": fragments.iter().map(|f| json!([f.old_range.start, f.old_range.end,
                    f.new_range.start,f.new_range.end,f.open_start,f.open_end])).collect::<Vec<_>>()
            }));
            // This parser uses only the body. No header or external configuration
            // can change the result for an unchanged complete body.
            if let [f] = fragments
                && f.old_range == f.tree.root().range()
                && ranges == std::slice::from_ref(&f.new_range)
            {
                return Ok(f.tree.clone());
            }
            json_language().parse_utf16_ranges(s, ranges).map(Arc::new)
        });
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            lang.extension(),
        )
        .unwrap();
        let old = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(calls.lock().unwrap().pop().unwrap()["fragments"], json!([]));
        let edits: Vec<(usize, usize, Vec<u16>)> =
            serde_json::from_value(row["edits"].clone()).unwrap();
        retained.set(old.clone()).unwrap();
        let changes = ChangeSet::of(
            source.len(),
            edits
                .into_iter()
                .map(|(a, b, insert)| Change::new(a..b, Text::from_units(&insert).unwrap())),
        )
        .unwrap();
        let next = state.update(&changes, None).unwrap().state;
        assert_eq!(
            json!(*calls.lock().unwrap()),
            row["calls"],
            "{}",
            row["edits"]
        );
        let syntax = yaml_frontmatter_syntax_utf16(&next).unwrap().unwrap();
        assert_eq!(
            Arc::ptr_eq(
                &old.body.as_ref().unwrap().tree,
                &syntax.body.as_ref().unwrap().tree
            ),
            row["calls"][0]["fragments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| {
                    f[0] == 0
                        && f[1] == old.body.as_ref().unwrap().range.len()
                        && json!([f[2], f[3]]) == row["calls"][0]["ranges"][0]
                })
        );
    }
}

#[test]
fn reconfiguration_does_not_pass_fragments_to_another_parser() {
    let source: Vec<_> = "---\nkey: a\n---\n{}".encode_utf16().collect();
    let cold = || {
        YamlUnitFrontmatterLanguage::new_with_fragments(|s, r, fragments| {
            assert!(fragments.is_empty());
            json_language().parse_utf16_ranges(s, r).map(Arc::new)
        })
    };
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&source),
        EditorSelection::single(0, 0),
        slot.of(cold().extension()),
    )
    .unwrap();
    let mut plan = TransactionPlan::new(
        ChangeSet::of(
            source.len(),
            [Change::new(9..10, state.to_text(&[98]).unwrap())],
        )
        .unwrap(),
    );
    plan.effects.push(slot.reconfigure(cold().extension()));
    let next = plan.apply(&state).unwrap().state;
    assert!(!Arc::ptr_eq(
        &yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap(),
        &yaml_frontmatter_syntax_utf16(&next).unwrap().unwrap()
    ));
}
