use std::sync::{Arc, LazyLock};

use super::*;
use crate::{SyntaxNode, parse::Work};

static PARSER: LazyLock<Parser> = LazyLock::new(Parser::stock_json);
const CUT: usize = 3000;

fn input() -> Vec<u16> {
    let mut units: Vec<_> = format!(
        "[0,{}0,{{\"k\":\"{}\"}},0",
        " ".repeat(25),
        "a".repeat(1017)
    )
    .encode_utf16()
    .collect();
    units.resize(4093, 32);
    units.extend([44, 48, 93]);
    units
}

fn object(tree: &SyntaxTree) -> SyntaxNode<'_> {
    tree.root()
        .children()
        .next()
        .unwrap()
        .children()
        .find(|n| n.name() == "Object")
        .unwrap()
}

fn staged(step: Advance) -> SyntaxTree {
    let (tree, false) = step.output.unwrap() else {
        panic!("expected stage")
    };
    tree
}

fn live_state(job: &RecoveringSession) -> (usize, usize, usize, bool, usize) {
    let parse = job.live.as_ref().unwrap();
    let read = parse.tokens.reads.as_ref().unwrap().get();
    (
        parse.tree.node_count(),
        parse.cold_json.as_ref().unwrap().records.len(),
        read.end,
        read.eof,
        parse.json_capture.as_ref().unwrap().closures.len(),
    )
}

#[test]
fn ordinary_closure_is_live_and_optional_after_staged_output() {
    let units = input();
    let mut distinct = Parser::stock_json();
    distinct.names = Arc::clone(&PARSER.names);
    for strict in [false, true] {
        let mut job = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        let early = staged(job.advance(30, 8192).unwrap());
        // Only the opening shift is live. Closing this fork creates an
        // Object in the output, not an ordinary closure in the live capture.
        assert_eq!(object(&early).range(), 30..31);
        assert_eq!(live_state(&job).4, 0);
        assert!(!early.has_incremental_state());

        let tree = staged(job.advance(CUT, 8192).unwrap());
        assert_eq!(object(&tree).range(), 30..1055);
        assert!(object(&tree).matches_staged_json_closure(&PARSER, strict, &units, 30));
        assert!(tree.belongs_to(&distinct));
        assert!(!object(&tree).matches_staged_json_closure(&distinct, strict, &units, 30));
        let parse = job.live.as_ref().unwrap();
        let [claim] = parse.json_capture.as_ref().unwrap().closures.as_slice() else {
            panic!("expected a recorded closure");
        };
        let progress = claim.progress.unwrap();
        println!(
            "closure strict={strict} span={:?} read_end={} entry={} exit={} work={} {progress:?}",
            claim.span, claim.read_end, claim.entry, claim.exit, claim.work
        );
        assert_eq!(claim.span, 30..1055);
        assert_eq!(claim.read_end, 1056);
        assert_eq!((claim.entry, claim.exit), (18, 4));
        assert_eq!(claim.work, if strict { 1121 } else { 1111 });
        assert_eq!(progress.strict, strict);
        assert_eq!(
            (
                progress.entry_depth,
                progress.peak_depth,
                progress.closing_depth
            ),
            (5, 9, 8)
        );
        assert_eq!(
            (progress.max_steps_at_position, progress.exit_idle),
            (5, 527)
        );
        let live = live_state(&job);
        let frontier = job.frontier();
        let prefix = job.prefix.as_ref().map(|prefix| prefix.cutoff());
        let parse = job.live.as_mut().unwrap();
        let capture = parse.json_capture.take();
        let saved = parse.work.clone();
        let (_, mandatory) = parse.stage().unwrap();
        parse.json_capture = capture;

        // One unit less than mandatory output rolls back the fork. With
        // exact mandatory Work the output still publishes, without a proof.
        job.live.as_mut().unwrap().work = Work::for_test(mandatory - 1);
        let short = job.frontier();
        assert!(matches!(
            job.advance(CUT, 0),
            Err(ParseError::LimitExceeded { .. })
        ));
        assert_eq!(job.frontier(), short);
        assert_eq!(live_state(&job), live);
        assert_eq!(job.prefix.as_ref().map(|prefix| prefix.cutoff()), prefix);
        job.live.as_mut().unwrap().work = Work::for_test(mandatory);
        let without = staged(job.advance(CUT, 0).unwrap());
        assert_eq!(object(&without).range(), object(&tree).range());
        assert!(!without.has_incremental_state());
        job.live.as_mut().unwrap().work = saved;
        assert_eq!(job.frontier(), frontier);
        let mut retry = staged(job.advance(CUT, 0).unwrap());
        assert!(object(&retry).matches_staged_json_closure(&PARSER, strict, &units, 30));
        assert_eq!(live_state(&job), live);
        assert_eq!(job.frontier(), frontier);
        assert!(!early.has_incremental_state());
        retry.project_glr_ranges(|pos| pos + 1);
        assert!(!retry.has_incremental_state());
        assert_eq!(object(&retry).range(), 31..1056);
        assert_eq!(object(&tree).range(), 30..1055);
    }
}

#[test]
fn uncertain_live_branches_do_not_publish_closure_evidence() {
    let units = input();
    for strict in [false, true] {
        let mut job = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        let old = staged(job.advance(CUT, 8192).unwrap());
        assert!(old.has_incremental_state());

        // Stock JSON does not naturally fork on this input. Feed staging
        // the same reached branch twice to exercise the multi-branch gate.
        let parse = job.live.as_mut().unwrap();
        let fork = parse.pending[0].fork(&parse.work.clone()).unwrap();
        parse.pending.push_back(fork);
        let ambiguous = staged(job.advance(CUT, 0).unwrap());
        assert_eq!(object(&ambiguous).range(), 30..1055);
        assert!(!ambiguous.has_incremental_state());
        job.live.as_mut().unwrap().pending.pop_back();

        let mut after = units.clone();
        after[4094] = 49;
        assert!(job.rebind_unread_unit_tail(after.clone(), 4094));
        let warm = staged(job.advance(CUT, 0).unwrap());
        assert_eq!(object(&warm).range(), 30..1055);
        assert!(!warm.has_incremental_state());
        assert!(object(&old).matches_staged_json_closure(&PARSER, strict, &after, 30));
    }
    let mut invalid = units;
    invalid[1056] = u16::from(b'?'); // Repair after the Object has closed.
    let mut job = RecoveringSession::new_json_units(&PARSER, invalid, false);
    let recovered = staged(job.advance(CUT, 8192).unwrap());
    assert_eq!(object(&recovered).range(), 30..1055);
    assert!(!recovered.has_incremental_state());
    let parse = job.live.as_ref().unwrap();
    assert!(parse.split && parse.json_capture.is_none() && parse.tokens.reads.is_some());
}

#[test]
fn first_staged_object_transition_matches_the_pin_tape_and_is_atomic() {
    staged_object_transition(0);
}

#[test]
fn buffer_width_staged_object_transition_is_atomic() {
    staged_object_transition(1);
}

#[test]
fn narrow_staged_object_transition_is_atomic() {
    staged_object_transition(2);
}

fn shortened_input(shrink: usize) -> Vec<u16> {
    let mut units = input();
    units.drain(36..36 + shrink);
    units.splice(
        4093 - shrink..4093 - shrink,
        std::iter::repeat_n(32, shrink),
    );
    units
}

fn staged_object_transition(shrink: usize) {
    use super::staged_json::WARM_TAPE;

    let units = shortened_input(shrink);
    let end = 1056 - shrink;
    let mut after = units.clone();
    after.splice(1..2, [32, 49]);
    after[4095] = 49;
    for strict in [false, true] {
        let mut old_job = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        let mut old = staged(old_job.advance(CUT, 8192).unwrap());
        assert!(old.has_staged_json_fragment());
        let fragment = TreeFragment {
            tree: &old,
            old_range: 2..3001,
            new_range: 3..3002,
        };
        let at_open = |after: Vec<u16>| {
            let mut job = RecoveringSession::new_json_units(&PARSER, after, strict);
            // Advance exactly to the round at the opening, without shifting it.
            while job.position() != Some(31) {
                assert!(job.advance(31, 1).unwrap().output.is_none());
            }
            job
        };
        let mut job = at_open(after.clone());
        let before = live_state(&job);
        let frontier = job.frontier().unwrap();
        WARM_TAPE.set(Some(Vec::new()));
        let step = job
            .advance_with_staged_json(31, 1, Some(&fragment))
            .unwrap();
        assert_eq!(step.rounds, 1);
        let cost = step.output_work;
        assert!(cost > 2 * (1026 - shrink));
        assert_eq!(job.frontier(), Some((31, true, frontier.2 - cost)));
        assert_eq!(live_state(&job), before);
        assert!(job.prefix.is_none());
        let warm = staged(step);
        assert_eq!(warm.root().range(), 0..end);
        assert_eq!(object(&warm).range(), 31..end);
        assert!(object(&warm).shares_record(object(&old)));
        assert_eq!(object(&old).range(), 30..end - 1);
        let tape_end = end as isize;
        assert!(!warm.has_incremental_state());
        let tape = WARM_TAPE.take().unwrap();
        assert_eq!(
            tape,
            [
                [15, 0, 1, 4],
                [5, 2, 3, 4],
                [13, 3, 4, 4],
                [5, 29, 30, 4],
                [13, 30, 31, 4],
                [0, 31, tape_end, -1],
                [18, 3, tape_end, 20],
                [0, tape_end, tape_end, 4],
                [16, 0, tape_end, 36],
            ]
        );
        println!("strict={strict} charged={cost} warm tape={tape:?}");
        // A later cutoff can proceed natively without inheriting the private
        // transition or treating the warm tree as a complete checkpoint.
        let (final_tree, done) = job.advance(after.len(), 8192).unwrap().output.unwrap();
        assert!(done);
        assert_eq!(final_tree.root().range(), 0..after.len());
        assert!(!object(&final_tree).shares_record(object(&warm)));

        let cold = |job: &mut RecoveringSession, fragment: &TreeFragment<'_>| {
            let cold = staged(job.advance_with_staged_json(31, 1, Some(fragment)).unwrap());
            assert_eq!(cold.root().range(), 0..32);
            assert!(!object(&cold).shares_record(object(&old)));
        };
        for at in [40, end] {
            // Interior and the first unit *after* the Object.
            let mut changed = after.clone();
            changed[at] = 32;
            cold(&mut at_open(changed), &fragment);
        }
        // Keep the source, but move the open cut too close to the Object.
        let touched = TreeFragment {
            old_range: 28..3001,
            new_range: 29..3002,
            ..fragment
        };
        cold(&mut at_open(after.clone()), &touched);

        let mut job = at_open(after.clone());
        let parse = job.live.as_mut().unwrap();
        let frame = parse.pending[0].stack.frames.last_mut().unwrap();
        assert_eq!(frame.state, 18);
        let actual = frame.state;
        frame.state = 0;
        assert!(parse.try_staged_json(31, &fragment).is_none());
        assert_eq!(parse.pending[0].stack.state(), 0);
        parse.pending[0].stack.frames.last_mut().unwrap().state = actual;
        parse.split = true; // Prior fork, even if the live frontier deduplicated to one.
        assert!(parse.try_staged_json(31, &fragment).is_none());
        parse.split = false;
        let last = parse
            .cold_json
            .as_mut()
            .unwrap()
            .records
            .last_mut()
            .unwrap();
        let original = *last;
        last.start = 28; // Invalid: this comma now overlaps the preceding Number.
        assert!(parse.try_staged_json(31, &fragment).is_none());
        *parse
            .cold_json
            .as_mut()
            .unwrap()
            .records
            .last_mut()
            .unwrap() = original;

        // All checks and the staged close fit, but the last publication
        // write does not. Restore the native arena and spend the failed work.
        let short = 2 * (cost - 1);
        parse.work = Work::for_test(short);
        assert!(parse.try_staged_json(31, &fragment).is_none());
        assert_eq!(live_state(&job), before);
        assert_eq!(job.frontier(), Some((31, true, cost - 1)));
        job.live.as_mut().unwrap().work = Work::for_test(2 * cost);
        assert!(
            job.live
                .as_mut()
                .unwrap()
                .try_staged_json(31, &fragment)
                .is_some()
        );

        // Projection cannot mutate records while another tree shares them.
        let rejected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            old.project_glr_ranges(|pos| pos + 1);
        }));
        assert!(rejected.is_err());
        assert!(old.has_staged_json_fragment());
        assert!(object(&warm).shares_record(object(&old)));
        drop(warm);
        old.project_glr_ranges(|pos| pos + 1);
        assert!(!old.has_incremental_state());
        assert_eq!(object(&old).range(), 31..end);
    }
}

#[test]
fn narrow_then_wide_staged_object_transition_is_atomic() {
    use super::staged_json::WARM_TAPE;
    use crate::tree::json_recovery::PACK_WORK;

    let mut units = shortened_input(2);
    let extra: Vec<_> = format!(",{{\"k\":\"{}\"}},0", "a".repeat(1017))
        .encode_utf16()
        .collect();
    units[1055..1055 + extra.len()].copy_from_slice(&extra);
    let mut after = units.clone();
    after.splice(1..2, [32, 49]);
    after[4095] = 49;
    for strict in [false, true] {
        let mut seed = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        let old = staged(seed.advance(CUT, 8192).unwrap());
        let fragment = TreeFragment {
            tree: &old,
            old_range: 2..3001,
            new_range: 3..3002,
        };
        let at_open = |input: Vec<u16>| {
            let mut job = RecoveringSession::new_json_units(&PARSER, input, strict);
            while job.position() != Some(1057) {
                assert!(job.advance(1057, 1).unwrap().output.is_none());
            }
            job
        };
        let mut job = at_open(after.clone());
        let before = live_state(&job);
        let frontier = job.frontier().unwrap();
        WARM_TAPE.set(Some(Vec::new()));
        let step = job
            .advance_with_staged_json(1057, 1, Some(&fragment))
            .unwrap();
        assert_eq!(step.rounds, 1);
        let cost = step.output_work;
        assert!(cost > 2 * (1024 + 1026) && cost <= PACK_WORK);
        assert_eq!(job.frontier(), Some((1057, true, frontier.2 - cost)));
        assert_eq!(live_state(&job), before);
        assert!(job.prefix.is_none());
        let warm = staged(step);
        assert_eq!(warm.root().range(), 0..2082);
        let objects = |tree: &SyntaxTree| {
            tree.root()
                .children()
                .next()
                .unwrap()
                .children()
                .filter(|n| n.name() == "Object")
                .map(|n| n.range())
                .collect::<Vec<_>>()
        };
        assert_eq!(objects(&warm), [31..1054, 1057..2082]);
        let tape = WARM_TAPE.take().unwrap();
        assert_eq!(
            tape,
            [
                [15, 0, 1, 4],
                [5, 2, 3, 4],
                [13, 3, 4, 4],
                [5, 29, 30, 4],
                [13, 30, 31, 4],
                [0, 31, 1054, -1],
                [18, 3, 1054, 20],
                [13, 1054, 1055, 4],
                [5, 1055, 1056, 4],
                [18, 3, 1056, 32],
                [13, 1056, 1057, 4],
                [1, 1057, 2082, -1],
                [18, 3, 2082, 44],
                [0, 2082, 2082, 4],
                [16, 0, 2082, 60],
            ]
        );
        println!("pair strict={strict} charged={cost} warm tape={tape:?}");

        // The earlier closure is required, not just the cutoff Object.
        for (index, unit) in [(40, b'b'), (1066, b'b'), (2082, b' ')] {
            let mut stale = after.clone();
            stale[index] = u16::from(unit);
            let mut stale_job = at_open(stale);
            let step = staged(
                stale_job
                    .advance_with_staged_json(1057, 1, Some(&fragment))
                    .unwrap(),
            );
            assert_eq!(step.root().range(), 0..1058);
        }
        let live = job.live.as_mut().unwrap();
        live.work = Work::for_test(2 * (cost - 1));
        assert!(live.try_staged_json(1057, &fragment).is_none());
        assert_eq!(job.frontier(), Some((1057, true, cost - 1)));
        assert_eq!(live_state(&job), before);
        let live = job.live.as_mut().unwrap();
        live.work = Work::for_test(2 * cost);
        assert!(live.try_staged_json(1057, &fragment).is_some());
    }
}

#[test]
fn staged_json_does_not_expand_below_the_next_width() {
    let units = shortened_input(3);
    for strict in [false, true] {
        let mut seed = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        let old = staged(seed.advance(CUT, 8192).unwrap());
        assert_eq!(object(&old).range(), 30..1052);
        assert!(!old.has_incremental_state());
    }
}

#[test]
fn a_buffer_width_read_proof_cannot_authorize_sharing_a_packed_object() {
    for shrink in [1, 2] {
        packed_object_read_proof(shrink);
    }
}

fn packed_object_read_proof(shrink: usize) {
    let end = 1055 - shrink;
    let mut units = shortened_input(shrink);
    units[1..30].fill(32); // The Object is the first array value.
    let mut after = units.clone();
    after.insert(1, 32);
    after[4095] = 49;
    for strict in [false, true] {
        let mut old_job = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        let mut old = staged(old_job.advance(CUT, 8192).unwrap());
        let candidate = object(&old);
        assert_eq!(candidate.range(), 30..end);
        assert!(candidate.matches_staged_json_closure(&PARSER, strict, &after, 31));
        assert!(
            old_job
                .live
                .as_ref()
                .unwrap()
                .json_capture
                .as_ref()
                .unwrap()
                .tape_objects[shrink - 1]
                .is_some()
        );
        assert!(!old.has_staged_json_fragment());
        let fragment = TreeFragment {
            tree: &old,
            old_range: 2..3001,
            new_range: 3..3002,
        };
        let mut job = RecoveringSession::new_json_units(&PARSER, after.clone(), strict);
        let new = staged(
            job.advance_with_staged_json(31, 128, Some(&fragment))
                .unwrap(),
        );
        assert_eq!(new.root().range(), 0..32);
        assert!(!object(&new).shares_record(candidate));
        old.project_glr_ranges(|pos| pos + 1);
        assert!(!old.has_incremental_state());
        assert_eq!(object(&old).range(), 31..end + 1);
    }
}

#[test]
fn packed_stage_does_not_inherit_the_native_record_claim() {
    use super::super::cold_json::STAGED_ROWS;

    let mut units = input();
    units[1058] = u16::from(b']');
    for strict in [false, true] {
        let mut job = RecoveringSession::new_json_units(&PARSER, units.clone(), strict);
        STAGED_ROWS.set(Some(Vec::new()));
        let tree = staged(job.advance(1058, 8192).unwrap());
        let tape = STAGED_ROWS.take().unwrap();
        assert_eq!(object(&tree).range(), 30..1055);
        assert_eq!(live_state(&job).4, 1);
        assert!(
            crate::tree::json_cold::build(&PARSER, [&tape, &[]], 1059, &Work::for_test(100_000))
                .unwrap()
                .is_some()
        );
        assert!(!tree.has_incremental_state());
    }
}
