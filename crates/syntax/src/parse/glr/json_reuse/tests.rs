use std::borrow::Cow;

use codemirror_state::{Change, ChangeSet, Text};

use super::*;
use crate::{SyntaxNode, parse::TrialFrames};

fn example(shift: bool) -> (String, String, codemirror_state::ChangeDesc) {
    example_with_payload(1500, shift)
}

fn example_with_payload(len: usize, shift: bool) -> (String, String, codemirror_state::ChangeDesc) {
    let before = format!(
        "[0,20,21,{}{{\"m\":\"{}\",}}{},22,23,{}0]",
        " ".repeat(64),
        "a".repeat(len),
        " ".repeat(64),
        " ".repeat(3940 - len - usize::from(shift)),
    );
    let changes = ChangeSet::new(vec![
        Change::new(1..2, if shift { "] " } else { "]" }),
        Change::new(before.len() - 2..before.len() - 1, "[0]"),
    ])
    .unwrap();
    let mut after = Text::new(&before);
    changes.apply_to(&mut after).unwrap();
    assert_eq!(after.len(), MIN_LIVE_UNITS);
    let desc = changes.desc(before.len()).unwrap();
    (before, after.as_str().to_owned(), desc)
}

fn object(tree: &SyntaxTree) -> SyntaxNode<'_> {
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        if node.term() == OBJECT {
            return node;
        }
        pending.extend(node.children());
    }
    panic!("missing Object")
}

fn revision<'a>(
    old: &'a SyntaxTree,
    before: Source<'a>,
    after: &Source<'_>,
    desc: &codemirror_state::ChangeDesc,
) -> Revision<'a> {
    Revision::new(
        old,
        before,
        after.len(),
        (desc.length(), desc.new_length()),
        desc.changed_range_groups(),
    )
    .unwrap()
}

fn at_candidate<'a>(
    parser: &'a Parser,
    old: &'a SyntaxTree,
    before: Source<'a>,
    after: Source<'a>,
    desc: &codemirror_state::ChangeDesc,
) -> Glr<'a, 'a> {
    let edit = revision(old, before, &after, desc);
    let mut parse = Glr::with_source(parser, after, GlrMode::JsonRecovering);
    parse.enable_json_capture();
    parse.json_reuse = edit.select(parser, parse.tokens.input_source(), &parse.work);
    let start = parse.json_reuse.as_ref().unwrap().selection.span.start;
    while parse.cursor.byte < start {
        assert!(parse.round().unwrap().is_none());
    }
    assert_eq!(parse.cursor.byte, start);
    parse
}

#[test]
fn ordinary_transition_keeps_live_state_and_shares_every_winning_record() {
    let parser = Parser::stock_json();
    for (len, shift) in [(1500, false), (1500, true), (1000, false)] {
        let (a, b, desc) = example_with_payload(len, shift);
        let a_units: Vec<_> = a.encode_utf16().collect();
        let b_units: Vec<_> = b.encode_utf16().collect();
        for (old, before, after) in [
            (
                parser.parse_incremental_json_recovering(&a, &[]).unwrap(),
                Source::Bytes(Cow::Borrowed(&a)),
                Source::Bytes(Cow::Borrowed(&b)),
            ),
            (
                parser.parse_json_units(&a_units, false).unwrap(),
                Source::Units(Cow::Borrowed(&a_units)),
                Source::Units(Cow::Borrowed(&b_units)),
            ),
        ] {
            let mut parse = at_candidate(&parser, &old, before, after, &desc);
            let selected = &parse.json_reuse.as_ref().unwrap().selection;
            let end = selected.span.end;
            let read_end = selected.read_end;
            assert_eq!(end, 82 + len + usize::from(shift));
            assert_eq!(read_end, end + 1);
            // Observed units plus the opening iteration's unit.
            assert_eq!(selected.work, len + 149);
            let cost = selected.work + 2 * selected.records.len() + 3;
            let before_work = parse.work.remaining();
            let live = parse.pending.front().unwrap();
            let old_frames = live.stack.frames.len();
            let old_roots = live.stack.roots;
            let old_records = live.records;
            let reads = parse.tokens.reads.as_ref().unwrap().get();
            assert_eq!(
                (
                    parse.pending.len(),
                    parse.advanced.len(),
                    parse.recovery_distance
                ),
                (1, 0, 0)
            );
            assert_eq!(
                (live.stack.state(), live.score, live.lookahead),
                (0, -570, 0)
            );
            assert!(parse.round().unwrap().is_none());
            let live = parse.pending.front().unwrap();
            assert_eq!(
                (live.stack.state(), live.score, live.lookahead),
                (4, -570, 0)
            );
            assert_eq!(parse.recovery_distance, 0);
            assert_eq!(
                (live.stack.pos, live.stack.reduce_pos, parse.cursor.byte),
                (end, end, end)
            );
            assert_eq!(
                (live.stack.frames.len(), live.stack.roots.len, live.records),
                (old_frames + 1, old_roots.len + 1, old_records + 1)
            );
            assert!(live.stack.frames.last().unwrap().output_base == old_roots);
            assert_eq!(
                live.idle.remaining(),
                parser.progress_budget(old_frames + 1).remaining()
            );
            assert!(before_work - parse.work.remaining() > cost);
            let current_reads = parse.tokens.reads.as_ref().unwrap().get();
            assert_eq!(
                (current_reads.end, current_reads.eof),
                (reads.end, reads.eof)
            );
            let winner = parse.drive().unwrap();
            assert!(winner.reused_json_recovery());
            // A sub-buffer graft shares records, but does not seed another graft.
            assert_eq!(winner.has_json_recovery_candidate(), len == 1500);
            let mut pending = vec![(object(&old), object(&winner))];
            let mut count = 0;
            while let Some((a, b)) = pending.pop() {
                count += 1;
                assert!(a.shares_record(b));
                let d = usize::from(shift);
                assert_eq!(b.range(), a.range().start + d..a.range().end + d);
                assert_eq!(a.children().len(), b.children().len());
                pending.extend(a.children().zip(b.children()));
            }
            assert_eq!(count, 9);
        }
    }
}

#[test]
fn transition_declines_limit_state_trial_and_competitor_cases() {
    let parser = Parser::stock_json();
    let (a, b, desc) = example(false);
    let old = parser.parse_incremental_json_recovering(&a, &[]).unwrap();
    let prepare = || {
        at_candidate(
            &parser,
            &old,
            Source::Bytes(Cow::Borrowed(&a)),
            Source::Bytes(Cow::Borrowed(&b)),
            &desc,
        )
    };
    for check in ["depth", "work", "goto", "trial"] {
        let mut parse = prepare();
        let branch = parse.pending.front_mut().unwrap();
        match check {
            "depth" => branch
                .stack
                .frames
                .resize(MAX_STACK_DEPTH, *branch.stack.frames.last().unwrap()),
            "work" => parse.work = Work::new(1),
            "goto" => branch.stack.frames.last_mut().unwrap().state = 2,
            "trial" => {
                branch.stack.trial_frames = Some(TrialFrames {
                    start: 0,
                    saved: Vec::new(),
                })
            }
            _ => unreachable!(),
        }
        let roots = branch.stack.roots;
        let count = parse.tree.node_count();
        let mut recovery = Recovery {
            parser: &parser,
            work: &parse.work,
            tree: &mut parse.tree,
            tokens: &mut parse.tokens,
            large_reductions: parse.large_reductions.as_mut(),
        };
        assert!(
            !recovery.reuse_json(
                branch,
                parse.json_reuse.as_ref().unwrap(),
                parse.json_capture.as_deref_mut().unwrap()
            ),
            "{check}"
        );
        assert!(branch.stack.roots == roots);
        assert_eq!(parse.tree.node_count(), count);
        if check == "work" {
            assert_eq!(parse.work.remaining(), 1);
        }
    }
    let mut parse = prepare();
    let branch = parse.pending.front_mut().unwrap();
    branch.idle = Work::new(0);
    assert!(matches!(
        parse.round(),
        Err(ParseError::LimitExceeded { offset: 73 })
    ));
    assert!(parse.json_capture.as_ref().unwrap().reused.is_none());
    let mut parse = prepare();
    parse.recovery_distance = 1;
    assert!(parse.round().unwrap().is_none());
    assert!(parse.json_capture.as_ref().unwrap().reused.is_none());
    let mut parse = prepare();
    let mut ahead = parse.pending.front().unwrap().clone();
    ahead.stack.pos += 1;
    parse.pending.push_back(ahead);
    assert!(parse.round().unwrap().is_none());
    assert!(parse.json_capture.as_ref().unwrap().reused.is_none());
}

#[test]
fn stale_revision_or_configuration_cannot_replay() {
    let parser = Parser::stock_json();
    let (a, b, desc) = example(false);
    let a_units: Vec<_> = a.encode_utf16().collect();
    let b_units: Vec<_> = b.encode_utf16().collect();
    let old_bytes = parser.parse_incremental_json_recovering(&a, &[]).unwrap();
    let old_units = parser.parse_json_units(&a_units, false).unwrap();
    for (is_before, index, replacement) in [
        (true, 1, "x"),
        (false, 0, "x"),
        (false, 1582, "x"),
        (false, 4096, "x"),
        // A CR in an edited edge must not slip past the exact gap check.
        (false, 1, "\r"),
        (false, 4094, "\r"),
    ] {
        // Old input changed outside the dependency slice, or new input
        // changed in the prefix, exact read extent, or suffix of the revision.
        // The edited edges must also retain the supported line policy.
        let mut stale = if is_before { a.clone() } else { b.clone() };
        stale.replace_range(index..index + 1, replacement);
        let (a, b) = if is_before {
            (stale.as_str(), b.as_str())
        } else {
            (a.as_str(), stale.as_str())
        };
        let a_units: Vec<_> = a.encode_utf16().collect();
        let b_units: Vec<_> = b.encode_utf16().collect();
        for (old, before, after) in [
            (
                &old_bytes,
                Source::Bytes(Cow::Borrowed(a)),
                Source::Bytes(Cow::Borrowed(b)),
            ),
            (
                &old_units,
                Source::Units(Cow::Borrowed(&a_units)),
                Source::Units(Cow::Borrowed(&b_units)),
            ),
        ] {
            assert!(
                revision(old, before, &after, &desc)
                    .select(&parser, &after, &Work::new(65_536))
                    .is_none()
            );
        }
    }
    let before = Source::Bytes(Cow::Borrowed(&a));
    let after = Source::Bytes(Cow::Borrowed(&b));
    assert!(
        revision(&old_bytes, before, &after, &desc)
            .select(&Parser::stock_json(), &after, &Work::new(65_536))
            .is_none()
    );
    use codemirror_state::utf16 as units;
    let text = |s: &str| units::Text::from_lines(&[&s.encode_utf16().collect::<Vec<_>>()]).unwrap();
    let changes = units::ChangeSet::of(
        a_units.len(),
        [
            units::Change::new(1..2, text("]")),
            units::Change::new(a_units.len() - 2..a_units.len() - 1, text("[0]")),
        ],
    )
    .unwrap();
    let strict = parser.parse_json_units(&b_units, true).unwrap_err();
    assert_eq!(
        parser
            .parse_json_unit_attachment_revision(
                b_units,
                true,
                &[],
                (&old_units, &a_units, changes.desc())
            )
            .unwrap_err(),
        strict
    );
}

#[test]
fn discarded_transition_does_not_publish_node_identity_or_proof() {
    let parser = Parser::stock_json();
    let (a, b, desc) = example(false);
    let old = parser.parse_incremental_json_recovering(&a, &[]).unwrap();
    let mut parse = at_candidate(
        &parser,
        &old,
        Source::Bytes(Cow::Borrowed(&a)),
        Source::Bytes(Cow::Borrowed(&b)),
        &desc,
    );
    let without_object = parse.pending.front().unwrap().stack.roots;
    assert!(parse.round().unwrap().is_none());
    assert!(parse.json_capture.as_ref().unwrap().reused.is_some());
    // Send a distinct output list to the same compaction used for a winner.
    parse.cursor.byte = b.len();
    let (tree, _) = parse.finish(without_object).unwrap();
    assert!(!tree.reused_json_recovery());
    assert!(!tree.has_incremental_state());
}
