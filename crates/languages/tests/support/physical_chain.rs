use codemirror_state::utf16::{Change, ChangeSet, Text};
use codemirror_syntax::{
    Parser, SyntaxTree,
    session::{PhysicalFragments, RecoveringSession},
};
use serde_json::{Value, json};
use std::ops::Range;

pub fn check(lang: &str, parser: &'static Parser) {
    let mut fragments = PhysicalFragments::default();
    replay(
        lang,
        false,
        |input, changes, ranges, target| {
            if !changes.desc().is_empty() {
                fragments = fragments.apply_changes(
                    changes.desc().gaps(),
                    changes.length(),
                    changes.new_length(),
                );
            }
            let mut session =
                RecoveringSession::new_lr_unit_ranges(parser, input.to_units(), ranges, false)
                    .unwrap();
            session.track_fragment_objects();
            assert_eq!(
                session.use_physical_fragments(&fragments),
                !fragments.is_empty()
            );
            let (tree, complete) = session.advance(target, usize::MAX).unwrap().output.unwrap();
            fragments = fragments.add_tree(&tree);
            if complete {
                // Same units, different token stream. A full-source mapping must
                // not accidentally import the host-only range into syntax.
                let full = 0..input.len();
                let mut other = RecoveringSession::new_lr_unit_ranges(
                    parser,
                    input.to_units(),
                    std::slice::from_ref(&full),
                    false,
                )
                .unwrap();
                assert!(!other.use_physical_fragments(&fragments));

                // Replacing an excluded unit does not change the token stream.
                let mut host = input.to_units();
                host[ranges[0].end] ^= 1;
                let mut same =
                    RecoveringSession::new_lr_unit_ranges(parser, host, ranges, false).unwrap();
                assert!(same.use_physical_fragments(&fragments));
                let (warm, _) = same
                    .advance(input.len(), usize::MAX)
                    .unwrap()
                    .output
                    .unwrap();
                assert!(
                    warm.wast_objects()
                        .any(|a| tree.wast_objects().any(|b| a.same_object(&b)))
                );
            }
            tree
        },
        |tree| tree,
    );
}

pub fn replay<T>(
    lang: &str,
    attached: bool,
    mut run: impl FnMut(&Text, &ChangeSet, &[Range<usize>], usize) -> T,
    raw: impl Fn(&T) -> &SyntaxTree,
) {
    let pin = include_str!("../fixtures/physical_fragment_chain.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|row| row["lang"] == lang && row["attached"] == attached)
        .unwrap();
    let number = |v: &Value| v.as_u64().unwrap() as usize;
    let form = pin["form"].as_str().unwrap();
    let mut doc = form.repeat(22000usize.div_ceil(form.len()));
    if lang == "xml" {
        let root = "r".repeat(number(&pin["rootLength"]));
        doc = format!("<{root}>{doc}</{root}><bad attr=></bad>");
    }
    let seam = doc.find(form).unwrap() + 45 * form.len();
    doc.insert_str(seam, pin["host"].as_str().unwrap());
    let mut input = Text::from_units(&doc.encode_utf16().collect::<Vec<_>>()).unwrap();
    let mut history = Vec::new();
    for (step, row) in pin["rows"].as_array().unwrap().iter().enumerate() {
        let edits = row["edits"].as_array().unwrap().iter().map(|e| {
            let start = number(&e[0]);
            Change::new(
                start..start + number(&e[1]),
                Text::from_units(&e[2].as_str().unwrap().encode_utf16().collect::<Vec<_>>())
                    .unwrap(),
            )
        });
        let changes = ChangeSet::of(input.len(), edits).unwrap();
        input = changes.apply(&input).unwrap();
        let ranges = row["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| number(&r[0])..number(&r[1]))
            .collect::<Vec<_>>();
        let target = row["target"].as_u64().map_or(input.len(), |n| n as usize);
        let result = run(&input, &changes, &ranges, target);
        let tree = raw(&result);
        let mut todo = vec![(0, tree.root())];
        let mut errors = Vec::new();
        let mut named = [0u32, 2166136261];
        while let Some((depth, n)) = todo.pop() {
            named[0] += 1;
            for w in [
                depth,
                usize::from(n.term()),
                n.range().start,
                n.range().end,
                usize::from(n.is_packed()),
            ] {
                named[1] = (named[1] ^ w as u32).wrapping_mul(16777619);
            }
            if n.is_error() {
                errors.push([n.range().start, n.range().end]);
            }
            todo.extend(n.children().rev().map(|c| (depth + 1, c)));
        }
        assert_eq!(
            json!(named),
            row["named"],
            "{lang} step {step} named ranges"
        );
        assert_eq!(json!(errors), row["errors"], "{lang} step {step} recovery");
        let objects = tree.wast_objects().collect::<Vec<_>>();
        let physical = objects
            .iter()
            .map(|o| {
                json!([
                    o.depth(),
                    o.term().map_or(-1, i32::from),
                    o.range().start,
                    o.range().end,
                    o.lookahead()
                ])
            })
            .collect::<Vec<_>>();
        assert_eq!(
            json!(physical),
            row["physical"],
            "{lang} step {step} layout"
        );
        for (k, old) in history.iter().enumerate() {
            let mut shared = Vec::new();
            for (i, o) in objects.iter().enumerate() {
                if let Some(j) = raw(old).wast_objects().position(|p| p.same_object(o)) {
                    shared.push([i, j]);
                }
            }
            assert_eq!(
                json!(shared),
                row["shares"][k],
                "{lang} step {step}, donor {k}"
            );
        }
        history.push(result);
    }
}
