use super::*;
use crate::language::lezer::SyntaxTree;
use serde_json::{Value, json};

use crate::language::physical_chain;

#[test]
fn disjoint_physical_chain() {
    physical_chain::check("xml", PARSER.raw());
}

fn signature(tree: &SyntaxTree) -> [u32; 2] {
    let mut n = 0;
    let mut hash = 2166136261u32;
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        for w in [
            depth,
            usize::from(node.term()),
            range.start,
            range.end,
            usize::from(node.is_packed()),
        ] {
            hash = (hash ^ w as u32).wrapping_mul(16777619);
        }
        n += 1;
        stack.extend(node.children().rev().map(|c| (depth + 1, c)));
    }
    [n, hash]
}

fn tracked(input: &[u16]) -> XmlUnitParseJob {
    let mut job = XmlUnitParseJob::configured(input.to_vec(), stock_node_types().clone(), false);
    job.track_fragments();
    job
}

fn finish(mut job: XmlUnitParseJob) -> SyntaxTree {
    job.advance(usize::MAX, usize::MAX)
        .unwrap()
        .output
        .unwrap()
        .tree
}

fn shared(new: &SyntaxTree, old: &SyntaxTree) -> usize {
    new.raw()
        .wast_objects()
        .filter(|o| old.raw().wast_objects().any(|p| o.same_object(&p)))
        .count()
}

fn pin() -> Value {
    serde_json::from_str(include_str!(
        "../../../../tests/fixtures/xml_fragment_edits.json"
    ))
    .unwrap()
}

#[test]
fn repeated_edits_keep_only_reachable_xml_objects() {
    let pin = pin();
    let mut input: Vec<u16> = pin["source"].as_str().unwrap().encode_utf16().collect();
    let mut tree = finish(tracked(&input));
    assert_eq!(json!(signature(&tree)), pin["cold"]["named"]);
    for row in pin["rows"].as_array().unwrap() {
        let from = row["from"].as_u64().unwrap() as usize;
        let to = row["to"].as_u64().unwrap() as usize;
        let insert: Vec<_> = row["insert"].as_str().unwrap().encode_utf16().collect();
        let end = from + insert.len();
        let old_len = input.len();
        input.splice(from..to, insert);
        let mut job = tracked(&input);
        assert!(job.use_fragments(
            &tree,
            [(0..from, 0..from), (to..old_len, end..input.len())].into_iter()
        ));
        let next = finish(job);
        assert_eq!(json!(signature(&next)), row["named"], "{row}");
        assert_eq!(json!(shared(&next, &tree)), row["shared"], "{row}");
        tree = next;
    }
    // Force an early close, then make two warm passes. The prefix is from
    // the latest publication and the mapped tail is from before the edit.
    use crate::utf16::{Change, ChangeSet, Text};
    let before = tree;
    let mut stage = None;
    let at = pin["offset"].as_u64().unwrap() as usize;
    let insert = [u16::from(b'Z'); 3];
    let changes = ChangeSet::of(
        input.len(),
        [Change::new(at..at + 1, Text::from_units(&insert).unwrap())],
    )
    .unwrap();
    input.splice(at..at + 1, insert);
    let mut fragments = codemirror_syntax::session::PhysicalFragments::default()
        .add_tree(before.raw())
        .apply_changes(
            changes.desc().gaps(),
            changes.length(),
            changes.new_length(),
        );
    for row in pin["stages"].as_array().unwrap() {
        let mut job = tracked(&input);
        assert!(job.use_physical(&fragments));
        use crate::language::lezer::{PrefixBudget, PrefixClock};
        use std::sync::atomic::{AtomicU64, Ordering};
        let reads = AtomicU64::new(0);
        let quota = row["quota"].as_u64().unwrap();
        let budget = PrefixBudget::Timed(PrefixClock::new(move || {
            if reads.fetch_add(1, Ordering::Relaxed) >= quota {
                21
            } else {
                0
            }
        }));
        let out = job
            .0
            .advance_budget(row["target"].as_u64().unwrap() as usize, &budget)
            .unwrap()
            .unwrap();
        assert_eq!(json!(out.parsed_to), row["through"], "{row}");
        assert_eq!(json!(signature(&out.tree)), row["named"], "{row}");
        assert_eq!(
            json!(shared(&out.tree, stage.as_ref().unwrap_or(&before))),
            row["shared"],
            "{row}"
        );
        assert_eq!(json!(shared(&out.tree, &before)), row["tail"], "{row}");
        fragments = fragments.add_tree(out.tree.raw());
        stage = Some(out.tree);
    }
}

#[test]
fn a_live_rebind_preserves_verified_donors_but_rejects_a_changed_future_donor() {
    // Only the extent of the donated syntax changes. Both new sessions have
    // run just one round and neither tokenizer has reached the late edit.
    let input: Vec<u16> = "<a/>\n".repeat(2400).encode_utf16().collect();
    let mut seed = tracked(&input);
    let prefix = seed.advance(4000, usize::MAX).unwrap().output.unwrap().tree;
    let full = finish(seed);
    let at = input.len() - 400;
    let mut changed = input.clone();
    changed[at] = u16::from(b')');
    let expected = finish(tracked(&changed));
    for (donor, can_rebind) in [(&prefix, true), (&full, false)] {
        let mut job = tracked(&input);
        let covered = 0..donor.root().range().end;
        assert!(job.use_fragments(donor, std::iter::once((covered.clone(), covered))));
        assert!(job.advance(input.len(), 1).unwrap().output.is_none());
        assert_eq!(job.rebind_unread_tail(changed.clone(), at), can_rebind);
        let out = finish(job);
        let names = |tree: &SyntaxTree| {
            let mut rows = Vec::new();
            let mut stack = vec![(0, tree.root())];
            while let Some((depth, node)) = stack.pop() {
                rows.push((depth, node.term(), node.range()));
                stack.extend(node.children().rev().map(|n| (depth + 1, n)));
            }
            rows
        };
        assert_ne!(names(&expected), names(&full));
        assert_eq!(
            names(&out),
            names(if can_rebind { &expected } else { &full })
        );
        assert!(shared(&out, donor) > 0);
    }
}

#[test]
fn refuse_stale_short_and_foreign_xml_fragments() {
    let mut units: Vec<u16> = pin()["source"].as_str().unwrap().encode_utf16().collect();
    let old = finish(tracked(&units));
    let full = 0..units.len();
    let ahead = &pin()["ahead"];
    let at = ahead["at"].as_u64().unwrap() as usize;
    let original = units[at];
    units[at] = u16::from(b'z');
    let mut job = tracked(&units);
    let suffix = at + 1..units.len();
    assert!(job.use_fragments(&old, [(0..at, 0..at), (suffix.clone(), suffix)].into_iter()));
    let next = finish(job);
    assert_eq!(json!(signature(&next)), ahead["named"]);
    assert_eq!(json!(shared(&next, &old)), ahead["shared"]);
    units[at] = original;
    units[3500] ^= 1;
    let mut job = tracked(&units);
    assert!(!job.use_fragments(&old, std::iter::once((full.clone(), full.clone()))));
    assert!(!job.use_fragments(&old, std::iter::once((0..32, 0..32))));
    assert_eq!(shared(&finish(job), &old), 0);

    // Identical tables and exact units are not evidence of parser identity.
    static OTHER: std::sync::LazyLock<super::super::super::lezer::Parser> =
        std::sync::LazyLock::new(super::super::tables::parser);
    units[3500] ^= 1;
    let mut other = RecoveringSession::new_lr_units(OTHER.raw(), units, false);
    other.track_fragment_objects();
    assert!(!other.use_object_fragments(old.raw(), std::iter::once((full.clone(), full))));
}
