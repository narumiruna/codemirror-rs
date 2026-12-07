use codemirror_autocomplete::autocomplete::brackets::CloseBracketSyntax;
use codemirror_languages::{
    language::{
        json::{JsonUnitSyntax, JsonUnitViewport, json_syntax_utf16},
        lezer::SyntaxTree,
    },
    language_data::json_language,
};
use codemirror_state::{
    Assoc,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Text, TextInput, TransactionChanges,
        TransactionSpec,
    },
};
use codemirror_syntax::session::PhysicalFragments;
use serde_json::{Value, json};
use std::collections::HashMap;

fn mix(h: &mut u32, n: usize) {
    *h = (*h ^ n as u32).wrapping_mul(16777619);
}

fn check(tree: &SyntaxTree, old: Option<&SyntaxTree>, expected: &Value, shift: usize) {
    let mut prior = HashMap::<_, Vec<_>>::new();
    for obj in old.into_iter().flat_map(|t| t.raw().wast_objects()) {
        let r = obj.range();
        prior
            .entry((obj.term(), r.start + shift, r.end + shift))
            .or_default()
            .push(obj);
    }
    let mut shares = 0;
    let mut physical = 2166136261;
    for obj in tree.raw().wast_objects() {
        let r = obj.range();
        let term = obj.term();
        shares += usize::from(
            prior
                .get(&(term, r.start, r.end))
                .is_some_and(|objs| objs.iter().any(|a| a.same_object(&obj))),
        );
        for n in [term.map_or(usize::MAX, usize::from), r.start, r.len()] {
            mix(&mut physical, n);
        }
        for word in obj.words().iter().flatten() {
            mix(&mut physical, usize::from(*word));
        }
    }
    assert_eq!(json!(physical), expected["physical"], "physical layout");
    assert_eq!(json!(shares), expected["shares"], "shared objects");
    let mut leaves = Vec::new();
    let (mut count, mut hash) = (0, 2166136261);
    let fault = tree
        .try_visit(|n| {
            let r = n.range();
            for v in [
                usize::from(n.term()),
                r.start,
                r.end,
                usize::from(n.is_packed()),
            ] {
                mix(&mut hash, v);
            }
            count += 1;
            if !matches!(n.name(), "JsonText" | "Array" | "[" | "]") {
                leaves.push(json!([n.name(), r.start, r.end]));
            }
        })
        .err()
        .map(|e| json!([e.term, e.range.start, e.range.end]));
    for (value, key) in [
        (json!(fault), "fault"),
        (json!(count), "count"),
        (json!(hash), "hash"),
        (json!(leaves), "leaves"),
    ] {
        assert_eq!(value, expected[key], "{key}");
    }
}
fn check_lookup(tree: &JsonUnitSyntax, expected: &Value) {
    let mut names = Vec::new();
    let mut stack = vec![tree.tree().root()];
    while let Some(n) = stack.pop() {
        names.push(n.name());
        stack.extend(n.children().rev());
    }
    for q in expected["look"].as_array().unwrap() {
        let at = q[0].as_u64().unwrap() as usize;
        let id = tree.resolve(at, Some(Assoc::After)).unwrap();
        let r = tree.range(id);
        assert_eq!(json!([at, names[id], r.start, r.end]), *q);
    }
}
fn publish(s: EditorState) -> EditorState {
    JsonUnitViewport::default()
        .force(&s, s.text().len(), usize::MAX)
        .unwrap()
        .map_or(s, |tr| tr.state)
}
#[test]
fn deep_flat_words_match_the_pin_before_and_after_reuse() {
    let rows: Vec<Value> = include_str!("fixtures/json_flat_words.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let (pairs, remainder) = rows.as_chunks::<2>();
    assert!(
        remainder.is_empty(),
        "expected one row per parse before and after the edit"
    );
    for pair in pairs {
        let key = pair[0]["key"].as_str().unwrap();
        let (d, inner) = match key {
            "unknown" | "shifted" => (
                2502,
                "[[0".to_owned() + &" ".repeat(1100) + "]" + &" ".repeat(1100) + "]",
            ),
            "space" => (2503, "0".to_owned() + &" ".repeat(1100)),
            _ => (
                2503,
                "\"".to_owned() + &"x".repeat(key.parse::<usize>().unwrap() - 2) + "\"",
            ),
        };
        let doc = " ".repeat(if key == "shifted" { 65536 - 3605 } else { 0 })
            + &"[".repeat(d)
            + &inner
            + &"]".repeat(d);
        let units: Vec<_> = doc.encode_utf16().collect();
        let mut state = publish(
            EditorState::new_with_extensions(
                TextInput::Units(&units),
                EditorSelection::single(0, 0),
                json_language().timed_viewport_extension_utf16(|| 0),
            )
            .unwrap(),
        );
        let (mut prior_direct, mut prior_state) = (None, None::<std::sync::Arc<JsonUnitSyntax>>);
        let mut fragments = PhysicalFragments::default();
        for row in pair {
            let shift = row["shift"].as_u64().unwrap() as usize;
            if shift > 0 {
                let cs = ChangeSet::of(
                    state.text().len(),
                    [Change::new(
                        0..0,
                        Text::from_units(&vec![32; shift]).unwrap(),
                    )],
                )
                .unwrap();
                fragments = fragments.apply_changes(cs.desc().gaps(), cs.length(), cs.new_length());
                state = publish(
                    state
                        .prepare_transaction(&[TransactionSpec {
                            changes: Some(TransactionChanges::Prepared(&cs)),
                            ..Default::default()
                        }])
                        .unwrap()
                        .apply()
                        .unwrap()
                        .state,
                );
            }
            let mut job = json_language().parse_job_utf16(state.text());
            job.use_fragments(&fragments);
            let direct = job
                .advance(usize::MAX, usize::MAX)
                .unwrap()
                .output
                .unwrap()
                .tree;
            check(&direct, prior_direct.as_ref(), &row["direct"], shift);
            let installed = json_syntax_utf16(&state).unwrap().unwrap();
            check(
                installed.tree(),
                prior_state.as_ref().map(|s| s.tree()),
                &row["installed"],
                shift,
            );
            check_lookup(&installed, &row["installed"]);
            fragments = fragments.add_tree(direct.raw());
            prior_direct = Some(direct);
            prior_state = Some(installed);
        }
    }
}
