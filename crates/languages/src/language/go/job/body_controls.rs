use super::{GoBodyFragments, PARSER, RecoveringSession};
use std::ops::Range;

type Gap = (Range<usize>, Range<usize>);
fn run(
    source: &[u16],
    strict: bool,
    seed: Option<&GoBodyFragments>,
    gaps: &[Gap],
) -> (codemirror_syntax::SyntaxTree, usize, GoBodyFragments) {
    let mut session = RecoveringSession::new_go_units(PARSER.raw(), source.to_vec(), strict);
    session.track_go_bodies(seed, gaps.iter().cloned());
    let step = session.advance(source.len(), usize::MAX).unwrap();
    let (tree, complete) = step.output.unwrap();
    assert!(complete);
    (tree, step.rounds, session.go_body_fragments())
}
fn body(tree: &codemirror_syntax::SyntaxTree) -> codemirror_syntax::SyntaxNode<'_> {
    let function = tree
        .root()
        .children()
        .find(|n| n.name() == "FunctionDecl")
        .unwrap();
    function.children().find(|n| n.name() == "Block").unwrap()
}
#[test]
fn a_new_job_selects_repeats_from_partial_and_complete_editions() {
    use serde_json::{Value, json};
    let rows: Vec<Value> = include_str!("../../../../tests/fixtures/go_mixed_editions.jsonl")
        .lines()
        .map(|r| serde_json::from_str(r).unwrap())
        .collect();
    for family in rows.chunk_by(|a, b| a["name"] == b["name"]) {
        let first = &family[0];
        let mut doc = first["head"].as_str().unwrap().to_owned()
            + &first["form"]
                .as_str()
                .unwrap()
                .repeat(first["count"].as_u64().unwrap() as usize);
        // Raw byte and unit APIs must publish the same winning recovery tree,
        // including packed-node flags, without first installing a fragment cursor.
        let language = crate::language_data::go_language();
        for tree in [
            language.parse(&doc).unwrap(),
            language
                .parse_utf16(&doc.encode_utf16().collect::<Vec<_>>())
                .unwrap(),
        ] {
            let mut todo = vec![(0u32, tree.root())];
            let (mut count, mut hash) = (0, 2166136261u32);
            while let Some((depth, n)) = todo.pop() {
                count += 1;
                let r = n.range();
                for word in [
                    depth,
                    u32::from(n.term()),
                    r.start as u32,
                    r.end as u32,
                    u32::from(n.is_packed()),
                ] {
                    hash = (hash ^ word).wrapping_mul(16777619);
                }
                todo.extend(n.children().rev().map(|c| (depth + 1, c)));
            }
            assert_eq!(json!([count, hash]), first["named"]);
        }
        let mut seed = GoBodyFragments::default();
        let mut prior: Vec<codemirror_syntax::SyntaxTree> = Vec::new();
        for r in family {
            if let Some(edit) = r["change"].as_array() {
                let a = edit[0].as_u64().unwrap() as usize;
                let b = edit[1].as_u64().unwrap() as usize;
                let insert = edit[2].as_str().unwrap();
                let old_len = doc.len();
                doc.replace_range(a..b, insert);
                seed = seed.apply_changes(
                    doc.len(),
                    [(0..a, 0..a), (b..old_len, a + insert.len()..doc.len())].into_iter(),
                );
            }
            let mut job =
                RecoveringSession::new_go_units(PARSER.raw(), doc.encode_utf16().collect(), false);
            job.track_go_fragments(&seed);
            let target = r["target"].as_u64().map_or(doc.len(), |p| p as usize);
            let step = job.advance(target, usize::MAX).unwrap();
            let tree = step.output.unwrap().0;
            let mut hash = 2166136261u32;
            let objects: Vec<_> = tree.wast_objects().collect();
            for o in &objects {
                let span = o.range();
                for x in [
                    o.depth() as u32,
                    o.term().map_or(u32::MAX, u32::from),
                    span.start as u32,
                    span.end as u32,
                    o.lookahead() as u32,
                ]
                .into_iter()
                .chain(o.words().iter().flatten().map(|&w| u32::from(w)))
                {
                    hash = (hash ^ x).wrapping_mul(16777619);
                }
            }
            assert_eq!(
                json!([objects.len(), hash]),
                r["physical"],
                "target {target}"
            );
            for (generation, old) in prior.iter().enumerate() {
                let shared: Vec<_> = objects
                    .iter()
                    .enumerate()
                    .filter_map(|(i, o)| {
                        old.wast_objects()
                            .position(|p| p.same_object(o))
                            .map(|j| [i, j])
                    })
                    .collect();
                assert_eq!(
                    json!(shared),
                    r["shares"][generation],
                    "target {target}, donor {generation}"
                );
            }
            // At a cutoff the pin calls advance once more to close the tree.
            // The native private close does not consume a live position round.
            assert_eq!(
                json!(step.rounds + usize::from(target < doc.len())),
                r["rounds"],
                "target {target}"
            );
            seed = job.go_body_fragments();
            prior.push(tree);
        }
    }
}

#[test]
fn rejected_go_fragment_inputs_take_cold_rounds_and_share_no_records() {
    let doc = format!(
        "package p\nvar lead = 1\nfunc first() {{\n// {}\nprintln(1)\n}}\nvar tail = 3\n",
        "x".repeat(4300)
    );
    let input: Vec<_> = doc.encode_utf16().collect();
    let len = input.len();
    let (old, _, seed) = run(&input, false, None, &[]);
    assert!(!seed.is_empty());
    let span = body(&old).range();
    let all = (0..len, 0..len);
    let (warm, live, _) = run(&input, false, Some(&seed), std::slice::from_ref(&all));
    let (_, cold, _) = run(&input, false, None, &[]);
    assert!(live < cold);
    assert!(body(&old).shares_record(body(&warm)));
    let mut changed = input.clone();
    changed[span.start + 22] = u16::from(b'Z');
    for (source, strict, gap) in [
        (&input, true, all.clone()), // same parser tables, different recovery mode
        (&changed, false, all),      // forged gap that includes changed units
        (&input, false, (0..span.end + 1, 0..span.end + 1)), // closer inside right cut
        (&input, false, (span.start - 1..len, span.start - 1..len)), // opener inside left cut
    ] {
        let (rejected, rounds, _) = run(source, strict, Some(&seed), std::slice::from_ref(&gap));
        let (_, control, _) = run(source, strict, None, &[]);
        assert_eq!(rounds, control);
        assert!(!body(&old).shares_record(body(&rejected)));
    }
}
