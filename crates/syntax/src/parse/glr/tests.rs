use super::{
    EDITOR_FRONTIER, EDITOR_MAX_BRANCHES, Glr, GlrMode, ParseError, Parser, SyntaxTree, TokenCache,
    TreeBuilder, Work,
};
use crate::{ExternalOptions, ExternalTokenizer, Tables, Tokenizer, external::Source, tree::Roots};

use super::{ActionLimit, FrameComparison, ReductionGotos, Stack};

const SOURCE: &str = "xxxxxy";

// The first token shifts to each of `branches` distinct states. Only one
// state can scan the second token. All shifts leave the branch score at zero.
fn fork_parser(branches: u16, second: u16, reads: usize) -> Parser {
    let mut states = vec![0, 2, 0, 1, 0, 0];
    let mut actions = vec![u16::MAX, 0];
    for target in 1..=branches {
        actions.extend([2, target, 0]);
    }
    actions.extend([u16::MAX, 0]);
    let rest = actions.len() as u32;
    actions.extend([3, branches + 1, 0, u16::MAX, 0]);
    for _ in 0..branches {
        states.extend([0, rest, 0, 1, 0, 0]);
    }
    states.extend([2, 0, 0, 0, 0, 0]);
    Parser {
        tables: Tables {
            states,
            state_data: actions,
            goto: vec![0],
            token_data: vec![],
        },
        names: ["⚠", "Main", "First", "Second"]
            .into_iter()
            .map(Box::from)
            .collect(),
        top_rule: [0, 1],
        eof: 4,
        max_term: 4,
        tokenizers: Box::new([Tokenizer::External(ExternalTokenizer::new(
            ExternalOptions {
                contextual: true,
                ..ExternalOptions::default()
            },
            move |input, stack| {
                if stack.state() == 0 {
                    input.advance(5)?;
                    return Ok(Some(input.token(2)));
                }
                for _ in 0..reads {
                    input.peek(0)?;
                }
                if stack.state() == second && input.peek(0)? == Some(u16::from(b'y')) {
                    input.advance(1)?;
                    return Ok(Some(input.token(3)));
                }
                Ok(None)
            },
        ))]),
        precedence: Box::new([]),
        specializers: Box::new([]),
        dynamic_precedence: Box::new([]),
        context_tracker: None,
        transitions: None,
        prune_recovery_frontier: false,
        go_glr_profile: false,
        xml_recovery_profile: false,
        cpp_recovery_profile: false,
        packed_unit_output: false,
        forward_unit_fragments: false,
        fragment_lookbehind: crate::grammar::FragmentLookbehind::None,
        lezer_recovery_stages: false,
        buffer_length: crate::tree::cold::BUFFER,
        json_recovery_id: None,
    }
}

#[test]
fn cpp_round_budget_charges_discarded_stack_copies() {
    let parser = fork_parser(1, 1, 0).with_cpp_recovery();
    let parse = Glr::new(&parser, SOURCE.into(), GlrMode::Recovering);
    let branch = &parse.pending[0];
    let cost = 1 + branch.stack.frames.fork_cost();
    let local = Work::new(cost);
    drop(branch.round_fork(&parse.work, Some(&local)).unwrap());
    assert!(matches!(
        branch.round_fork(&parse.work, Some(&local)),
        Err(ParseError::LimitExceeded { offset: 0 })
    ));
    assert!(parse.work.remaining() > cost);
}

#[test]
fn warm_single_action_checks_work_and_branch_capacity_and_uses_current_end() {
    let mut parser = fork_parser(1, 1, 0).with_pruned_recovery();
    parser.tables.state_data = vec![u16::MAX, 0, 2, 1, 0, 3, 2, 0, u16::MAX, 0];
    let mut parse = Glr::new(&parser, SOURCE.into(), GlrMode::EditorStrict);
    let state = parser.tables.state(0).unwrap();
    let mut stack = Stack::new(&parser);
    let mut found = Vec::new();
    // Cold: tokenizer slot, cursor advance, memo probe, and two table entries.
    // Warm: slot, advance, probe, and one replay. Zero capacity still fails.
    for (pos, capacity, units, succeeds) in [
        (0, 1, 5, true),
        (1, 1, 2, false),
        (1, 1, 3, false),
        (1, 0, 4, false),
        (1, 1, 4, true),
    ] {
        stack.pos = pos;
        let work = Work::new(units);
        let result = parse.tokens.actions(
            &stack.view(&parser, &work),
            state,
            ActionLimit::Split(capacity),
            &mut found,
        );
        if succeeds {
            assert_eq!(result.unwrap().main.unwrap().end, pos + 5);
            let &[(action, token)] = found.as_slice() else {
                panic!("expected a single action");
            };
            assert_eq!((action.raw(), token.term, token.end), (1, 2, pos + 5));
            assert_eq!(work.remaining(), 0);
        } else {
            assert_eq!(
                result.err(),
                Some(ParseError::LimitExceeded { offset: pos })
            );
            assert!(found.is_empty());
        }
    }
}

#[test]
fn single_action_memo_rejects_multiple_matches_and_other_in_skip_list() {
    let end = u16::MAX;
    for (skip, expected, units) in [
        (&[2, 2, 0, end, 0][..], &[1, 2][..], 6),
        (&[2, 1, 0, end, 0][..], &[1][..], 6),
        (&[end, 2, 2, 0][..], &[1][..], 5),
    ] {
        let mut parser = fork_parser(1, 1, 0);
        parser.tables.state_data = vec![end, 0, 2, 1, 0, end, 0];
        parser.tables.states[2] = parser.tables.state_data.len() as u32;
        parser.tables.state_data.extend_from_slice(skip);
        let state = parser.tables.state(0).unwrap();
        let stack = Stack::new(&parser);
        let mut tokens = TokenCache::new(SOURCE, &parser, false);
        tokens.memoize_indexed_single_actions();
        let mut found = Vec::new();
        // Repeated scans must cost the same, even if deduplication or ignoring
        // Other leaves only one candidate.
        for _ in 0..2 {
            let work = Work::new(units);
            tokens
                .actions(
                    &stack.view(&parser, &work),
                    state,
                    ActionLimit::Split(2),
                    &mut found,
                )
                .unwrap();
            assert!(
                found
                    .iter()
                    .map(|(action, _)| action.raw())
                    .eq(expected.iter().copied())
            );
            assert_eq!(work.remaining(), 0);
        }
    }
}

#[test]
fn indexed_single_actions_keep_alternating_keys_and_check_collisions() {
    let mut parser = fork_parser(1, 1, 0).with_pruned_recovery();
    let end = u16::MAX;
    parser.tables.state_data = vec![end, 0, 2, 1, 0, 3, 2, 0, end, 0];
    let other = parser.tables.state_data.len() as u32;
    parser.tables.state_data.extend([2, 2, 0, 3, 1, 0, end, 0]);
    // Same slot as offset 2, but a different exact key and action.
    let collision = 2 + 64;
    parser.tables.state_data.resize(collision as usize, 0);
    parser.tables.state_data.extend([2, 2, 0, 3, 1, 0, end, 0]);
    let stack = Stack::new(&parser);
    let mut parse = Glr::new(&parser, SOURCE.into(), GlrMode::Recovering);
    let mut state = parser.tables.state(0).unwrap();
    let mut found = Vec::new();
    for (offset, units, expected) in [
        (2, 5, Ok(1)),
        (other, 5, Ok(2)),
        (2, 4, Ok(1)),
        (other, 4, Ok(2)),
        (collision, 4, Err(ParseError::LimitExceeded { offset: 0 })),
        (collision, 5, Ok(2)),
        (collision, 4, Ok(2)),
        (2, 5, Ok(1)),
    ] {
        state.actions_offset = offset;
        let work = Work::new(units);
        let result = parse
            .tokens
            .actions(
                &stack.view(&parser, &work),
                state,
                ActionLimit::Split(1),
                &mut found,
            )
            .map(|_| found[0].0.raw());
        assert_eq!(result, expected);
        if result.is_ok() {
            assert_eq!(work.remaining(), 0);
        }
    }
}

#[test]
fn strict_reduction_goto_cache_checks_keys_and_meters_hits_and_misses() {
    let mut parser = fork_parser(32, 1, 0);
    // Term 1 has two strict goto groups: source 0 takes target 1, and
    // source 32 takes target 2. Both keys map to the same cache slot.
    parser.tables.goto = vec![2, 1, 3, 2, 1, 0, 3, 2, 32];
    let mut tokens = TokenCache::new(SOURCE, &parser, false);
    tokens.reduction_gotos = Some(ReductionGotos::new(false));
    let mut lookup =
        |state, units| parser.reduction_goto(state, 1, 5, &Work::new(units), &mut tokens);
    let exhausted = Err(ParseError::LimitExceeded { offset: 5 });
    assert_eq!(lookup(0, 3), exhausted);
    assert_eq!(lookup(0, 4), Ok(Some(1)));
    assert_eq!(lookup(0, 0), exhausted);
    assert_eq!(lookup(0, 1), Ok(Some(1)));
    assert_eq!(lookup(32, 6), exhausted);
    assert_eq!(lookup(0, 1), Ok(Some(1)));
    assert_eq!(lookup(32, 7), Ok(Some(2)));
    assert_eq!(lookup(32, 1), Ok(Some(2)));
    assert_eq!(lookup(0, 1), exhausted);
    assert_eq!(lookup(0, 4), Ok(Some(1)));
    assert_eq!(parser.tables.goto(1, 1, true), Some(2));
    assert_eq!(lookup(1, 7), Ok(None));
    assert_eq!(lookup(1, 1), exhausted);
}

#[test]
fn deferred_reductions_charge_for_retained_children_and_discard_dead_lists() {
    let parser = fork_parser(1, 1, 0);
    for (budget, succeeds) in [(12, false), (13, true)] {
        let mut tree = TreeBuilder::for_glr(true, parser.names.len());
        let base = Roots::default();
        let mut roots = base;
        for at in 0..3 {
            tree.leaf(&mut roots, 2, at..at + 1);
        }
        let mut discarded = roots;
        let work = Work::new(2);
        tree.reduce(&mut discarded, base, 3, 0..3, 3, &work)
            .unwrap();
        tree.reduce(&mut roots, base, 3, 0..3, 3, &work).unwrap();
        assert_eq!(work.remaining(), 0);

        // Six records including a discarded parent and the top node;
        // four retained edges; only the selected three-child list is copied.
        let work = Work::new(budget);
        let result = tree.finish_glr(&parser, roots, 3, &work, &mut []);
        if succeeds {
            let tree = result.unwrap();
            let node = tree.root().children().next().unwrap();
            assert_eq!(node.term(), 3);
            assert_eq!(
                node.children().map(|n| n.range()).collect::<Vec<_>>(),
                [0..1, 1..2, 2..3]
            );
            assert_eq!(work.remaining(), 0);
        } else {
            assert_eq!(result.unwrap_err(), ParseError::LimitExceeded { offset: 3 });
        }
    }
}

#[test]
fn stage_charges_only_reachable_records_and_restores_the_live_arena() {
    let parser = fork_parser(1, 1, 0);
    let mut tree = TreeBuilder::for_glr(true, 0);
    let mut roots = Roots::default();
    tree.leaf(&mut roots, 2, 0..1);
    let mut discarded = roots;
    for _ in 0..10_000 {
        tree.leaf(&mut discarded, 3, 1..2);
    }

    // One root-list entry, two node visits, one visited edge, two copies
    // and one copied edge. No charge or allocation for discarded records.
    for budget in [6, 7] {
        let work = Work::new(budget);
        let staged = tree.with_staged_output(&parser, 1, &work, &mut [None, None], |_, _| {
            Ok((roots, None))
        });
        assert_eq!(tree.node_count(), 10_001);
        if budget == 6 {
            assert_eq!(staged.unwrap_err(), ParseError::LimitExceeded { offset: 1 });
        } else {
            let staged = staged.unwrap();
            assert_eq!(work.remaining(), 0);
            let mut children = staged.root().children();
            assert_eq!(children.next().unwrap().range(), 0..1);
            assert!(children.next().is_none());
        }
    }
    tree.leaf(&mut roots, 3, 1..2);
    let full = tree
        .finish_glr(&parser, roots, 2, &Work::new(20_000), &mut [])
        .unwrap();
    assert_eq!(full.root().children().count(), 2);
}

#[test]
fn deferred_repeat_is_metered_and_flattened_in_staged_and_final_output() {
    let parser = fork_parser(1, 1, 0);
    let repeat = parser.eof;
    let mut tree = TreeBuilder::for_wast_recovery(repeat);
    let base = Roots::default();
    let mut roots = base;
    for at in 0..32 {
        tree.leaf(&mut roots, 2, at..at + 1);
    }
    let check = |tree: SyntaxTree| {
        assert!(
            tree.root()
                .children()
                .map(|node| node.range())
                .eq((0..32).map(|at| at..at + 1))
        );
    };
    for budget in [135, 136, 136] {
        let work = Work::new(budget);
        let result = tree.with_staged_output(&parser, 32, &work, &mut [None, None], |tree, _| {
            let mut staged = roots;
            tree.reduce(&mut staged, base, repeat, 0..32, 32, &work)?;
            Ok((staged, None))
        });
        assert_eq!(tree.node_count(), 32);
        if budget == 135 {
            assert_eq!(
                result.unwrap_err(),
                ParseError::LimitExceeded { offset: 32 }
            );
        } else {
            check(result.unwrap());
            assert_eq!(work.remaining(), 0);
        }
    }
    tree.reduce(&mut roots, base, repeat, 0..32, 32, &Work::new(1))
        .unwrap();
    let work = Work::new(69);
    check(tree.finish_glr(&parser, roots, 32, &work, &mut []).unwrap());
    assert_eq!(work.remaining(), 0);
}

#[test]
fn deferred_reduction_preserves_the_prefix_and_leaves_trailing_records_outside() {
    let parser = fork_parser(1, 1, 0);
    let mut tree = TreeBuilder::for_glr(true, parser.names.len());
    let mut roots = Roots::default();
    tree.leaf(&mut roots, 2, 0..1);
    let outer = roots;
    tree.leaf(&mut roots, 2, 1..2);
    let inner = roots;
    tree.error(&mut roots, inner.len, 2..3, None);
    tree.error(&mut roots, inner.len, 3..4, None);
    tree.error(&mut roots, inner.len, 4..4, None);
    tree.leaf(&mut roots, 2, 4..5);
    assert_eq!(
        tree.reduce(&mut roots, inner, 3, 2..4, 5, &Work::new(1)),
        Err(ParseError::LimitExceeded { offset: 5 }),
    );
    tree.reduce(&mut roots, inner, 3, 2..4, 5, &Work::new(2))
        .unwrap();
    tree.reduce(&mut roots, outer, 3, 1..5, 5, &Work::new(1))
        .unwrap();

    let tree = tree
        .finish_glr(&parser, roots, 5, &Work::new(100), &mut [])
        .unwrap();
    let mut children = tree.root().children();
    assert_eq!(children.next().unwrap().range(), 0..1);
    let outer = children.next().unwrap();
    assert_eq!(outer.range(), 1..5);
    let children: Vec<_> = outer.children().collect();
    assert_eq!(
        children
            .iter()
            .map(|n| (n.term(), n.range()))
            .collect::<Vec<_>>(),
        [(2, 1..2), (3, 2..4), (2, 4..5)]
    );
    let error = children[1].children().next().unwrap();
    assert!(error.is_error());
    assert_eq!(error.range(), 2..4);
}

#[test]
fn json_capture_includes_speculative_reads_and_drops_partial_output() {
    let parser = Parser::stock_json();
    let source = format!(
        "[0,20,21,{}{{\"m\":\"{}\",}}{},22,23,0",
        " ".repeat(64),
        "a".repeat(1500),
        " ".repeat(64),
    );
    let mut parse = Glr::new(&parser, source.as_str().into(), GlrMode::JsonRecovering);
    parse.enable_json_capture();
    while parse.cursor.byte < 1582 {
        assert!(parse.round().unwrap().is_none());
    }
    let reads = parse.tokens.reads.as_ref().unwrap().get();
    assert_eq!(reads.end, 1583);
    assert!(!reads.eof);
    assert_eq!(parse.pending.front().unwrap().lookahead, 0);

    // Scan ahead on a disposable stack using the shared cache and work.
    // Nothing from this stack enters the frontier or contributes nodes.
    let mut speculative = Stack::new(&parser);
    speculative.pos = 1583;
    parse
        .tokens
        .actions(
            &speculative.view(&parser, &parse.work),
            parser.tables.state(0).unwrap(),
            ActionLimit::Split(super::MAX_BRANCHES),
            &mut Vec::new(),
        )
        .unwrap();
    assert!(parse.round().unwrap().is_none());
    assert_eq!(
        parse.json_capture.as_ref().unwrap().closures[0].read_end,
        1585
    );
    let roots = loop {
        if let Some(roots) = parse.round().unwrap() {
            break roots;
        }
    };
    // The opening array has no ']' and this parse only finishes by EOF repair.
    assert!(parse.json_capture.is_none());
    let (tree, _) = parse.finish(roots).unwrap();
    assert_eq!(tree.root().range(), 0..source.len());
}

#[test]
fn json_proof_rejects_speculative_eof_even_when_the_parse_accepts() {
    let parser = Parser::stock_json();
    let source = format!("[{{\"m\":\"{}\",}} ]", "a".repeat(1500));
    let mut parse = Glr::new(&parser, source.as_str().into(), GlrMode::JsonRecovering);
    parse.enable_json_capture();
    // Observe EOF speculatively before the normal close. The read extent is
    // still below MAX_READ, and ordinary parsing will accept the same input.
    assert!(parse.tokens.at_eof(source.len()));
    let roots = loop {
        if let Some(roots) = parse.round().unwrap() {
            break roots;
        }
    };
    assert!(parse.json_capture.as_ref().unwrap().closures.is_empty());
    let (tree, _) = parse.finish(roots).unwrap();
    assert_eq!(tree.root().range(), 0..source.len());
}

#[test]
fn compaction_drops_losing_closure_even_with_identical_winning_children() {
    use crate::tree::json_recovery::{CLOSE, Closure, OBJECT, OPEN};

    let parser = Parser::stock_json();
    let mut output = TreeBuilder::for_glr(true, parser.names.len());
    let prefix = Roots::default();
    let mut children = prefix;
    let open = output.node_count();
    output.leaf(&mut children, OPEN, 0..1);
    output.error(&mut children, prefix.len, 1024..1024, None);
    let close = output.node_count();
    output.leaf(&mut children, CLOSE, 1024..1025);

    let work = Work::new(128);
    let mut reduce = || {
        let id = output.node_count();
        let mut roots = children;
        output
            .reduce(&mut roots, prefix, OBJECT, 0..1025, 1025, &work)
            .unwrap();
        (id, roots)
    };
    let (loser, _) = reduce();
    let (winner, roots) = reduce();
    let mut closures = [loser, winner].map(|node| Closure {
        node: Some(node),
        open: Some(open),
        close: Some(close),
        span: 0..1025,
        read_end: 1026,
        entry: 0,
        exit: 4,
        work: 1,
        progress: None,
    });
    let tree = output
        .finish_glr(&parser, roots, 1026, &work, &mut closures)
        .unwrap();
    assert!(closures[0].node.is_none());
    assert_ne!(closures[1].node, Some(winner));
    let object = tree.node_record(closures[1].node.unwrap()).unwrap();
    assert!(object.shares_record(tree.root().children().next().unwrap()));
    assert_eq!(object.range(), 0..1025);
}

#[test]
fn stage_does_not_transfer_a_claim_to_an_identical_object_record() {
    use crate::tree::json_recovery::{CLOSE, Closure, OBJECT, OPEN, Progress, Projection};

    let parser = Parser::stock_json();
    let mut tree = TreeBuilder::for_glr(false, 0);
    let prefix = Roots::default();
    let mut children = prefix;
    let open = tree.node_count();
    tree.leaf(&mut children, OPEN, 0..1);
    let close = tree.node_count();
    tree.leaf(&mut children, CLOSE, 1024..1025);
    let source = Source::Units(vec![32; 1026].into());
    let work = Work::new(10_000);
    let mut claim = Closure {
        node: Some(tree.node_count()),
        open: Some(open),
        close: Some(close),
        span: 0..1025,
        read_end: 1026,
        entry: 0,
        exit: 4,
        work: 1026,
        progress: Some(Progress {
            term: 9,
            strict: true,
            entry_depth: 1,
            peak_depth: 3,
            closing_depth: 3,
            max_steps_at_position: 1,
            exit_idle: 1,
        }),
    };
    let mut discarded = children;
    tree.reduce(&mut discarded, prefix, OBJECT, 0..1025, 1025, &work)
        .unwrap();
    let mut winner = children;
    let id = tree.node_count();
    tree.reduce(&mut winner, prefix, OBJECT, 0..1025, 1025, &work)
        .unwrap();

    let stage = |tree: &mut TreeBuilder, claim: &Closure| {
        let mut projections = [Projection::new(claim, &source), None];
        let mut output = tree
            .with_staged_output(&parser, 1026, &work, &mut projections, |_, _| {
                Ok((winner, None))
            })
            .unwrap();
        projections[0]
            .take()
            .unwrap()
            .retain(&mut output, &parser, &work);
        output
    };
    assert!(!stage(&mut tree, &claim).has_incremental_state());
    claim.node = Some(id);
    assert!(stage(&mut tree, &claim).has_incremental_state());
}

#[test]
fn json_proof_output_cannot_poison_the_shared_work_budget() {
    let parser = Parser::stock_json();
    let source = format!("[{{\"m\":\"{}\",}} ]", "a".repeat(1500));
    let run = |capture, budget| -> (Glr<'_, '_>, Roots) {
        let mut parse = Glr::new(&parser, source.as_str().into(), GlrMode::JsonRecovering);
        parse.work = Work::new(budget);
        if capture {
            parse.enable_json_capture();
        }
        loop {
            if let Some(roots) = parse.round().unwrap() {
                return (parse, roots);
            }
        }
    };
    let budget = 10_000;
    let (uncaptured, roots) = run(false, budget);
    let before_finish = uncaptured.work.remaining();
    let (_, materialization) = uncaptured.finish(roots).unwrap();
    // Leave exactly the parse and mandatory output work, with none to
    // remap and copy the proof. No new limits may fail this parse.
    let (captured, roots) = run(true, budget - before_finish + materialization);
    assert_eq!(captured.json_capture.as_ref().unwrap().closures.len(), 1);
    let (_, spent) = captured.finish(roots).unwrap();
    assert_eq!(spent, materialization);
}

#[test]
fn json_pack_requires_zero_winning_lookahead_even_without_a_barrier() {
    let parser = Parser::stock_json();
    let source = format!(
        "[0,20,21,{}{{\"m\":\"{}\",}}{},22,23,{}0]",
        " ".repeat(64),
        "a".repeat(1500),
        " ".repeat(64),
        " ".repeat(2440),
    );
    let mut next = source.clone();
    next.replace_range(4093..4094, "[0]");
    next.replace_range(1..2, "]");
    let before = Source::Bytes(source.as_str().into());
    let after = Source::Bytes(next.as_str().into());
    for lookahead in [0, source.len()] {
        let mut parse = Glr::new(&parser, source.as_str().into(), GlrMode::JsonRecovering);
        parse.enable_json_capture();
        let roots = loop {
            if parse.cursor.byte == source.len() {
                for branch in &mut parse.pending {
                    // The scalar survives even if a barrier was sunk by a reduction.
                    branch.lookahead = lookahead;
                }
            }
            if let Some(roots) = parse.round().unwrap() {
                break roots;
            }
        };
        let proof = parse.json_capture.as_ref().unwrap();
        assert_eq!(proof.closures.len(), 1);
        assert_eq!(proof.pack_eligible, lookahead == 0);
        let (tree, _) = parse.finish(roots).unwrap();
        assert_eq!(
            tree.select_json_recovery(
                &parser,
                &before,
                &after,
                (2..4093, 2..4093),
                &Work::new(32_768),
            )
            .is_some(),
            lookahead == 0,
        );
    }
}

#[test]
fn pruned_glr_keeps_tied_branches_in_order_after_a_shift() {
    let frontier = EDITOR_FRONTIER as u16;
    assert!(
        fork_parser(frontier + 1, frontier, 0)
            .parse_glr_pruned(SOURCE)
            .is_ok()
    );
    let later = fork_parser(frontier + 1, frontier + 1, 0);
    assert!(later.parse_glr(SOURCE).is_ok());
    assert!(matches!(
        later.parse_glr_pruned(SOURCE),
        Err(ParseError::UnexpectedToken { offset: 5, .. })
    ));
}

#[test]
fn recovery_frontier_keeps_earlier_ties_without_changing_strict_glr() {
    let frontier = EDITOR_FRONTIER as u16;
    let parser = fork_parser(frontier + 1, frontier + 1, 0).with_pruned_recovery();
    let mut recovery = Glr::new(&parser, SOURCE.into(), GlrMode::Recovering);
    assert!(recovery.round().unwrap().is_none());
    assert!(
        recovery
            .pending
            .iter()
            .map(|b| b.stack.state())
            .eq(1..=frontier)
    );
    assert!(parser.parse_glr(SOURCE).is_ok());
}

#[test]
fn go_glr_checks_transient_branches_before_pruning() {
    let cap = EDITOR_MAX_BRANCHES as u16;
    // Only one fork will accept. A single round can still create all 48
    // branches before the normal cap reduces the frontier to 12.
    let at_cap = fork_parser(cap, 1, 0).with_go_glr_profile();
    let over_cap = fork_parser(cap + 1, 1, 0).with_go_glr_profile();
    for mode in [GlrMode::Strict, GlrMode::EditorStrict, GlrMode::Recovering] {
        let mut parse = Glr::new(&at_cap, SOURCE.into(), mode);
        assert!(parse.round().unwrap().is_none());
        assert_eq!(parse.pending.len(), EDITOR_FRONTIER);
        assert!(parse.drive().is_ok());
        assert_eq!(
            over_cap.run_glr(SOURCE, mode).unwrap_err(),
            ParseError::LimitExceeded { offset: 0 }
        );
    }
}

#[test]
fn base_first_stack_comparison_meters_through_the_first_difference() {
    let parser = fork_parser(2, 1, 0).with_pruned_recovery();
    let mut parse = Glr::new(&parser, SOURCE.into(), GlrMode::EditorStrict);
    let mut a = parse.pending.pop_front().unwrap();
    for _ in 0..64 {
        a.stack.push(1, 0);
    }
    let mut b = a.clone();
    b.stack.frames[1].state = 2;
    let equivalent = |b: &super::Branch, budget, starts| {
        a.equivalent(b, 0, &Work::new(budget), starts, FrameComparison::BaseFirst)
    };
    assert_eq!(
        equivalent(&b, 2, false),
        Err(ParseError::LimitExceeded { offset: 0 })
    );
    assert_eq!(equivalent(&b, 3, false), Ok(false));
    b.stack.frames[1].state = 1;
    b.stack.frames[1].start = 1;
    assert_eq!(equivalent(&b, 3, true), Ok(false));
    assert_eq!(
        equivalent(&b, 65, false),
        Err(ParseError::LimitExceeded { offset: 0 })
    );
    assert_eq!(equivalent(&b, 66, false), Ok(true));
}

#[test]
fn go_state_hash_only_filters_candidates_for_exact_comparison() {
    let parser = fork_parser(2, 1, 0).with_go_glr_profile();
    let mut parse = Glr::new(&parser, SOURCE.into(), GlrMode::EditorStrict);
    let mut a = parse.pending.pop_front().unwrap();
    let mut b = a.clone();
    a.stack.push(1, 0);
    b.stack.push(2, 0);
    for _ in 0..64 {
        a.stack.push(1, 0);
        b.stack.push(1, 0);
    }
    let equal = |b: &super::Branch, budget| {
        a.equivalent(b, 0, &Work::new(budget), true, FrameComparison::TopFirst)
    };
    assert_eq!(equal(&b, 1), Ok(false));
    // Force a collision. The differing state must still reject the branch.
    b.stack.frames.last_mut().unwrap().prefix_hash = a.stack.frames.last().unwrap().prefix_hash;
    assert_eq!(equal(&b, 1), Err(ParseError::LimitExceeded { offset: 0 }));
    assert_eq!(equal(&b, 67), Ok(false));
    let mut b = a.clone();
    b.stack.frames[1].start = 1;
    assert_eq!(equal(&b, 67), Ok(false));
    assert_eq!(equal(&a, 67), Ok(true));
}

#[test]
fn pruned_glr_bounds_live_forks_and_shares_work() {
    let cap = EDITOR_MAX_BRANCHES as u16;
    assert!(fork_parser(cap, 1, 0).parse_glr_pruned(SOURCE).is_ok());
    assert_eq!(
        fork_parser(cap + 1, 1, 0)
            .parse_glr_pruned(SOURCE)
            .unwrap_err(),
        ParseError::LimitExceeded { offset: 0 }
    );
    assert!(fork_parser(1, 1, 800).parse_glr_pruned(SOURCE).is_ok());
    assert_eq!(
        fork_parser(12, 1, 800)
            .parse_glr_pruned(SOURCE)
            .unwrap_err(),
        ParseError::LimitExceeded { offset: 5 }
    );
}
