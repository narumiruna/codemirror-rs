use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

use codemirror_languages::{
    language::{
        lezer::{ParseError, SyntaxTree},
        utf16::{BracketConfig, IndentContext, foldable, get_indentation, match_brackets},
        wast::{
            UNIT_SUBLANGUAGES, WastDataFacet, WastSublanguageMode, WastUnitClockScheduler,
            WastUnitIdleClock, WastUnitIdleStep, WastUnitSublanguage, WastUnitSyntax,
            WastUnitViewport, WastUnitViewportError, wast_syntax_utf16,
        },
    },
    language_data::{WastLanguage, wast_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, Text, TextInput, TransactionPlan, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

const EDIT_ROUNDS: NonZeroUsize = NonZeroUsize::new(130).unwrap();
const ALL_ROUNDS: usize = 20_000;

fn fixture(step: &str) -> Value {
    include_str!("fixtures/wast_stock_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["step"] == step)
        .unwrap()
}

macro_rules! decode {
    ($value:expr) => {
        serde_json::from_value($value.clone()).unwrap()
    };
    (@ $ty:ty, $value:expr) => {
        serde_json::from_value::<$ty>($value.clone()).unwrap()
    };
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn prologue(input: &Value) -> Vec<Vec<u16>> {
    let mut lines: Vec<Vec<u16>> = decode!(input["head"]);
    let mut block: Vec<u16> = decode!(input["blockStart"]);
    let astral_at: usize = decode!(input["astralAt"]);
    let fill: usize = decode!(input["fill"]);
    block.extend(std::iter::repeat_n(u16::from(b'z'), astral_at));
    block.extend([0xd83d, 0xde00]);
    block.extend(std::iter::repeat_n(u16::from(b'z'), fill - astral_at - 2));
    block.extend(decode!(@ Vec<u16>, input["blockEnd"]));
    lines.push(block);
    lines
}

fn document(input: &Value) -> Text {
    let mut lines = prologue(input);
    lines.extend(std::iter::repeat_n(
        decode!(input["repeat"]),
        decode!(input["count"]),
    ));
    lines.push(decode!(input["tail"]));
    text(&lines)
}

fn configured() -> WastLanguage {
    let sub = WastDataFacet::new(Some(LanguageData::default().with("scope", "string")));
    let rule = WastUnitSublanguage::new(WastSublanguageMode::Extend, sub, |node, _| {
        node.name() == "String"
    });
    wast_language().with_node_props(&[
        UNIT_SUBLANGUAGES.add(move |row| row.is_top().then(|| vec![rule.clone()]))
    ])
}

fn editor(doc: &Text, head: usize, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(head, head),
        Extension::group([
            StateConfig::default().with_line_separator(&[58, 58]).into(),
            extension,
            wast_language().utf16_data(LanguageData::default().with("scope", "base")),
        ]),
    )
    .unwrap()
}

fn rows(tree: &SyntaxTree) -> Vec<Value> {
    let mut stack = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let r = node.range();
        rows.push(json!([depth, node.term(), node.name(), r.start, r.end]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn fingerprint(tree: &SyntaxTree) -> Value {
    let rows = rows(tree);
    let hash = serde_json::to_vec(&rows)
        .unwrap()
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    json!([rows.len(), format!("{hash:016x}")])
}

fn syntax(state: &EditorState) -> Arc<WastUnitSyntax> {
    wast_syntax_utf16(state).unwrap().unwrap()
}

fn prefix(syntax: &WastUnitSyntax) -> [usize; 2] {
    [syntax.parsed_to(), syntax.tree().root().range().end]
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn snapshot(state: &EditorState, input: &Value) -> Value {
    let syntax = syntax(state);
    assert_eq!(syntax.text(), state.text());
    let [from, to] = decode!(input["body"]);
    let head = decode!(input["headAt"]);
    let bracket = match_brackets(state, from, Assoc::After, BracketConfig::default())
        .unwrap()
        .map(|hit| (span(hit.start), hit.end.map(span), hit.matched));
    let data = [Assoc::Before, Assoc::After]
        .map(|side| state.language_data_at::<&str>("scope", head, side).unwrap());
    json!({
        "prefix": prefix(&syntax),
        "nodes": fingerprint(syntax.tree()),
        "done": syntax.complete(),
        "data": data,
        "indent": get_indentation(&IndentContext::new(state, Default::default()).unwrap(), decode!(input["indentAt"])).unwrap(),
        "fold": foldable(state, from..to).map(span),
        "bracket": bracket,
    })
}

fn expect_snapshot(state: &EditorState, input: &Value, step: &str) {
    let mut expected = fixture(step);
    expected.as_object_mut().unwrap().remove("step");
    assert_eq!(snapshot(state, input), expected, "{step}");
}

fn change(range: Range<usize>, units: &[u16]) -> Change {
    Change::new(range, Text::from_lines(&[units]).unwrap())
}

fn plan(state: &EditorState, changes: impl IntoIterator<Item = Change>) -> TransactionPlan {
    TransactionPlan::new(ChangeSet::of(state.text().len(), changes).unwrap())
}

fn unit_at(state: &EditorState, at: usize) -> u16 {
    state.text().iter_units(at..at + 1).unwrap().next().unwrap()
}

fn view(state: EditorState, end: usize) -> EditorView {
    let mut view = EditorView::new(state);
    view.set_viewport(Viewport::new(view.state().text(), 0..end, std::iter::once(0..end)).unwrap())
        .unwrap();
    view
}

fn wake(clock: &mut WastUnitClockScheduler, view: &mut EditorView) -> WastUnitIdleStep {
    clock
        .run_idle(
            view,
            &clock.idle_work().unwrap(),
            ALL_ROUNDS,
            WastUnitIdleClock {
                now_ms: &mut || 4_000_000,
                time_remaining_ms: Some(&mut || 100),
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap()
}

#[test]
fn stock_bootstrap_uses_exact_units_and_published_services() {
    let input = fixture("input");
    let doc = document(&input);
    let language = configured();
    let head = decode!(input["headAt"]);
    let state = editor(
        &doc,
        head,
        language.stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let initial = syntax(&state);
    assert_eq!(initial.text(), &doc);
    assert!(initial.language() == &language);
    assert!(!initial.tree().has_incremental_state());
    assert!(std::ptr::eq(
        initial.tree().root().node_type().unwrap(),
        language.node_types().find(|row| row.is_top()).unwrap()
    ));
    assert_eq!(state.text().to_units(), doc.to_units());
    assert!(state.text().line(6).unwrap().range.contains(&3000));
    assert_eq!(unit_at(&state, 3000), 0xde00);
    expect_snapshot(&state, &input, "initial");
    assert_eq!(
        json!(
            rows(initial.tree())
                .into_iter()
                .filter(|row| matches!(
                    row[2].as_str(),
                    Some("BlockComment" | "String" | "LineComment" | "Type")
                ))
                .collect::<Vec<_>>()
        ),
        fixture("token rows")["rows"]
    );
    let manual = editor(&doc, head, language.viewport_extension_utf16());
    assert!(wast_syntax_utf16(&manual).unwrap().is_none());
    expect_snapshot(
        &editor(&doc, head, language.utf16_extension()),
        &input,
        "idle EOF",
    );
    let worker = WastUnitViewport::default();
    assert!(worker.available(&state, 3000).unwrap());
    assert!(!worker.available(&state, 3001).unwrap());
    assert!(fixture("initial timeout")["prefix"][0].as_u64().unwrap() < 3000);

    let split: usize = decode!(input["split"]);
    let small = editor(
        &doc,
        head,
        language.stock_viewport_extension_utf16(NonZeroUsize::MIN),
    );
    let one = plan(&small, [change(split..split + 1, &[0xde01])])
        .apply(&small)
        .unwrap()
        .state;
    let mut job = language.parse_job_utf16(one.text().to_units());
    let one = syntax(&one);
    let pin = fixture("first stopping token");
    assert_eq!(prefix(&one), [13, 14]);
    assert!(!one.complete());
    let step = job.advance(13, 1).unwrap();
    let mut stopped = language.parse_job_utf16(doc.to_units());
    let cut = pin["prefix"][0].as_u64().unwrap() as usize;
    let first = stopped.advance(cut, 1).unwrap().output.unwrap();
    assert_eq!(
        json!([first.parsed_to, first.tree.root().range().end]),
        pin["prefix"]
    );
    assert_eq!(fingerprint(&first.tree), pin["nodes"]);
    assert_eq!(step.rounds, 1);
    assert_eq!(rows(one.tree()), rows(&step.output.unwrap().tree));
}

#[test]
fn filters_recompute_the_accepted_prefix_and_idle_retries_only_on_update() {
    let input = fixture("input");
    let doc = document(&input);
    let split: usize = decode!(input["split"]);
    let type_at: usize = decode!(input["typeAt"]);
    let visible = decode!(input["viewport"]);
    let strip = Arc::new(AtomicBool::new(true));
    let filters = StateConfig::default().with_candidate_filter({
        let strip = strip.clone();
        let input = input.clone();
        move |candidate| {
            let mut replacement = candidate.plan().clone();
            if replacement.doc_changed() {
                let proposed = candidate.state()?;
                assert_eq!(unit_at(proposed, split), 0xde02);
                assert_eq!(unit_at(proposed, type_at + 2), u16::from(b'z'));
                let got = snapshot(proposed, &input);
                assert_eq!(got, fixture("equal edit cutoff")["candidate"], "candidate");
                replacement.changes =
                    plan(candidate.start(), [change(split..split + 1, &[0xde01])]).changes;
            } else if !replacement.effects.is_empty() && strip.load(Relaxed) {
                expect_snapshot(candidate.state()?, &input, "filtered idle");
                replacement.effects.clear();
            } else {
                return Ok(CandidateFilterResult::Keep);
            }
            Ok(CandidateFilterResult::Replace(replacement))
        }
    });
    let start = editor(
        &doc,
        decode!(input["headAt"]),
        Extension::group([
            configured().stock_viewport_extension_utf16(EDIT_ROUNDS),
            filters.into(),
        ]),
    );
    let before = syntax(&start);
    let mut view = view(start.clone(), visible);
    let mut clock = WastUnitClockScheduler::new(&view).unwrap();
    let stale = clock.idle_work().unwrap();
    let proposal = plan(
        &start,
        [
            change(split..split + 1, &[0xde02]),
            change(type_at..type_at + 3, &[105, 51, 122]),
        ],
    );
    let accepted = view.dispatch(&[proposal.as_spec()]).unwrap();
    assert_eq!(unit_at(view.state(), split), 0xde01);
    assert_eq!(unit_at(view.state(), type_at + 2), u16::from(b'2'));
    assert_eq!(
        snapshot(view.state(), &input),
        fixture("equal edit cutoff")["accepted"],
        "accepted"
    );
    assert!(
        clock
            .run_idle(
                &mut view,
                &stale,
                1,
                WastUnitIdleClock {
                    now_ms: &mut || panic!("unobserved revision read the clock"),
                    time_remaining_ms: None,
                    input_pending: None,
                }
            )
            .unwrap()
            .is_none()
    );
    clock.update(&accepted).unwrap();
    let short = syntax(view.state());
    let blocked = wake(&mut clock, &mut view);
    assert_eq!(blocked.target, visible);
    assert!(!blocked.published && blocked.rounds > 0);
    assert!(Arc::ptr_eq(&short, &syntax(view.state())));
    assert!(clock.idle_work().is_none());

    strip.store(false, Relaxed);
    let selection = view
        .dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(split, split)),
            ..TransactionSpec::default()
        }])
        .unwrap();
    clock.update(&selection).unwrap();
    assert_eq!(
        wake(&mut clock, &mut view),
        WastUnitIdleStep {
            target: visible,
            rounds: 0,
            published: true
        }
    );
    expect_snapshot(view.state(), &input, "filtered idle");
    let done = wake(&mut clock, &mut view);
    assert_eq!(done.target, doc.len());
    assert!(done.published && done.rounds > 0);
    expect_snapshot(view.state(), &input, "idle EOF");
    assert!(clock.idle_work().is_none());
    assert!(Arc::ptr_eq(&before, &syntax(&start)));
}

#[test]
fn an_unserved_scroll_sets_the_mapped_edit_target_without_publishing() {
    let input = fixture("input");
    let pin = fixture("mapped edits");
    let doc = document(&input);
    let state = editor(
        &doc,
        decode!(input["headAt"]),
        configured().stock_viewport_extension_utf16(NonZeroUsize::new(ALL_ROUNDS).unwrap()),
    );
    let retained = syntax(&state);
    let late: usize = decode!(input["late"]);
    let tail = change(late..late + 4, &[114, 101, 110, 97, 109, 101, 100]);
    let edit = |state: &EditorState, ch| plan(state, [ch]).apply(state).unwrap().state;
    assert_eq!(
        snapshot(&edit(&state, tail.clone()), &input),
        pin["initialEdit"]
    );
    let mut view = EditorView::new(state.clone());
    let visible = decode!(input["viewport"]);
    view.set_viewport(Viewport::new(&doc, 0..visible, []).unwrap())
        .unwrap();
    assert!(Arc::ptr_eq(&retained, &syntax(view.state())));
    assert_eq!(
        snapshot(&edit(view.state(), tail), &input),
        pin["reportedEdit"]
    );
    assert_eq!(
        snapshot(
            &edit(view.state(), change(2200..2200, &[120, 121, 122])),
            &input
        ),
        pin["shiftedEdit"]
    );
    assert!(Arc::ptr_eq(&retained, &syntax(&state)));
}

#[test]
fn clock_input_pressure_pool_exhaustion_and_refill() {
    let input = fixture("input");
    let doc = document(&input);
    let state = editor(
        &doc,
        decode!(input["headAt"]),
        configured().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let before = syntax(&state);
    let visible = decode!(input["viewport"]);
    let mut view = view(state, visible);
    let mut clock = WastUnitClockScheduler::new(&view).unwrap();
    let mut checks = 0;
    let step = clock
        .run_idle(
            &mut view,
            &clock.idle_work().unwrap(),
            ALL_ROUNDS,
            WastUnitIdleClock {
                now_ms: &mut || 4_000_000,
                time_remaining_ms: Some(&mut || {
                    panic!("idle deadline used with input-pending signal")
                }),
                input_pending: Some(&mut || {
                    checks += 1;
                    true
                }),
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(checks, 1);
    assert_eq!(
        step,
        WastUnitIdleStep {
            target: visible,
            rounds: 1,
            published: false
        }
    );
    assert!(Arc::ptr_eq(&before, &syntax(view.state())));

    let mut reads = 0;
    let step = clock
        .run_idle(
            &mut view,
            &clock.idle_work().unwrap(),
            EDIT_ROUNDS.get() - 1,
            WastUnitIdleClock {
                now_ms: &mut || {
                    reads += 1;
                    if reads > 130 { 4_003_000 } else { 4_000_000 }
                },
                time_remaining_ms: Some(&mut || 100),
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        step,
        WastUnitIdleStep {
            target: visible,
            rounds: 129,
            published: true
        }
    );
    expect_snapshot(view.state(), &input, "equal exhausted cutoff");
    let staged = syntax(view.state());
    assert_ne!(json!(prefix(&staged)), fixture("exhausted")["prefix"]);
    assert!(
        clock
            .run_idle(
                &mut view,
                &clock.idle_work().unwrap(),
                ALL_ROUNDS,
                WastUnitIdleClock {
                    now_ms: &mut || 4_003_000,
                    time_remaining_ms: None,
                    input_pending: None,
                }
            )
            .unwrap()
            .is_none()
    );
    assert!(Arc::ptr_eq(&staged, &syntax(view.state())));
    assert!(clock.idle_work().is_none());

    let focused = view.set_focus(true).unwrap().unwrap();
    clock.update(&focused).unwrap();
    let step = clock
        .run_idle(
            &mut view,
            &clock.idle_work().unwrap(),
            ALL_ROUNDS,
            WastUnitIdleClock {
                now_ms: &mut || 4_030_001,
                time_remaining_ms: None,
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(step.target, visible);
    assert!(step.published && step.rounds > 0);
    expect_snapshot(view.state(), &input, "filtered idle");
}

#[test]
fn idle_parse_ahead_stops_then_follows_new_geometry() {
    let input = fixture("input");
    let pin = fixture("parse ahead");
    let mut lines = document(&input).to_lines();
    let mut block = vec![40, 59];
    block.extend(std::iter::repeat_n(
        u16::from(b'z'),
        decode!(pin["longFill"]),
    ));
    block.extend([59, 41]);
    lines.push(block);
    let doc = text(&lines);
    let visible: usize = decode!(input["viewport"]);
    let state = editor(
        &doc,
        decode!(input["headAt"]),
        configured().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let mut view = view(state, visible);
    let mut clock = WastUnitClockScheduler::new(&view).unwrap();
    let step = wake(&mut clock, &mut view);
    assert_eq!(step.target, visible);
    assert!(step.published && step.rounds > 0);
    assert_eq!(snapshot(view.state(), &input), pin["visible"]);
    let step = wake(&mut clock, &mut view);
    assert_eq!(step.target, visible + 100_000);
    assert!(step.published && step.rounds > 0);
    assert_eq!(snapshot(view.state(), &input), pin["ahead"]);
    assert!(clock.idle_work().is_none());

    let near: usize = decode!(pin["near"]);
    let interval = near - 20..near;
    let moved = view
        .set_viewport(Viewport::new(&doc, interval.clone(), std::iter::once(interval)).unwrap())
        .unwrap()
        .unwrap();
    clock.update(&moved).unwrap();
    let step = wake(&mut clock, &mut view);
    assert_eq!(step.target, doc.len());
    assert!(step.published && step.rounds > 0);
    assert_eq!(snapshot(view.state(), &input), pin["done"]);
    assert!(clock.idle_work().is_none());
}

#[test]
fn live_rebind_checks_token_reads_and_the_failed_comment_eof() {
    let input = fixture("input");
    let doc = document(&input);
    let language = configured();
    let extension = language.stock_viewport_extension_utf16(NonZeroUsize::MIN);
    let start = editor(&doc, decode!(input["headAt"]), extension.clone());
    let late: usize = decode!(input["late"]);
    let pin = fixture("rebind EOF");
    for (key, edit, saved) in [
        (
            "late",
            change(late..late + 4, &[114, 101, 110, 97, 109, 101, 100]),
            // The transaction stops at mapped coverage. Only the live worker
            // can resume the 130 private rounds beyond that publication.
            130,
        ),
        ("seen", change(3001..3002, &[u16::from(b'x')]), 0),
    ] {
        let mut live = WastUnitViewport::default();
        let (used, pending) = live.ensure(&start, doc.len(), 130).unwrap();
        assert!(pending.is_none());
        assert_eq!(used, 130);
        let next = plan(&start, [edit]).apply(&start).unwrap().state;
        let len = next.text().len();
        let (warm, reused) = live.ensure(&next, len, ALL_ROUNDS).unwrap();
        let (cold, fresh) = WastUnitViewport::default()
            .ensure(&next, len, ALL_ROUNDS)
            .unwrap();
        assert_eq!(warm + saved, cold, "{key}");
        assert_eq!(fingerprint(reused.unwrap().tree()), pin[key]);
        assert_eq!(fingerprint(fresh.unwrap().tree()), pin[key]);
    }

    // Restoring a checkpoint must retain the failed-string scanner's
    // specialization, but never reuse old misses from a different tail.
    let mut lines = doc.to_lines();
    lines.push([u16::from(b'"'), u16::from(b'\\')].repeat(2048));
    let long = editor(&text(&lines), 0, extension.clone());
    let mut worker = WastUnitViewport::default();
    let (_, out) = worker.ensure(&long, long.text().len(), ALL_ROUNDS).unwrap();
    assert_eq!(
        fingerprint(out.unwrap().tree()),
        fixture("resumed string miss")["eof"]
    );

    let memo = fixture("memo");
    let failed: Vec<u16> = decode!(memo["units"]);
    let suffix: Vec<u16> = decode!(memo["suffix"]);
    let mut repaired = failed.clone();
    repaired.extend_from_slice(&suffix);
    let full = editor(&text(&[failed]), 0, extension.clone());
    assert_eq!(fingerprint(syntax(&full).tree()), memo["failed"]);
    let good = editor(&text(&[repaired]), 0, extension);
    // A one-round edit leaves room for private work on the failed comment.
    let end = full.text().len();
    let bad = plan(&good, [change(end..good.text().len(), &[])])
        .apply(&good)
        .unwrap()
        .state;
    let mut live = WastUnitViewport::default();
    let (used, pending) = live.ensure(&bad, end, 1).unwrap();
    assert_eq!(used, 1);
    assert!(pending.is_none());
    // Edit strictly before old EOF. A simple frontier check would allow
    // this edit, but the first failed comment scan already observed EOF.
    let mut insert = vec![unit_at(&bad, end - 1)];
    insert.extend(suffix);
    let next = plan(&bad, [change(end - 1..end, &insert)])
        .apply(&bad)
        .unwrap()
        .state;
    let (warm, repaired) = live.ensure(&next, next.text().len(), ALL_ROUNDS).unwrap();
    let (cold, _) = WastUnitViewport::default()
        .ensure(&next, next.text().len(), ALL_ROUNDS)
        .unwrap();
    assert_eq!(warm, cold);
    assert_eq!(fingerprint(repaired.unwrap().tree()), memo["repaired"]);
}

#[test]
fn private_publication_cannot_cross_revision_mode_or_parser_changes() {
    let input = fixture("input");
    let doc = document(&input);
    let language = configured();
    let slot = Compartment::new();
    let start = editor(
        &doc,
        decode!(input["headAt"]),
        slot.of(language.stock_viewport_extension_utf16(EDIT_ROUNDS)),
    );
    let before = syntax(&start);
    let mut worker = WastUnitViewport::default();
    assert!(
        worker
            .ensure(&start, doc.len(), ALL_ROUNDS)
            .unwrap()
            .1
            .is_some()
    );
    assert!(Arc::ptr_eq(&before, &syntax(&start)));
    let ticket = worker.publication_plan(&start).unwrap().unwrap();
    expect_snapshot(
        &ticket.clone().apply(&start).unwrap().state,
        &input,
        "idle EOF",
    );
    let replace = |extension| {
        let mut tr = plan(&start, []);
        tr.effects.push(slot.reconfigure(extension));
        tr.apply(&start).unwrap().state
    };
    let split = decode!(@ usize, input["split"]);
    let same = plan(
        &start,
        [change(split..split + 1, &[unit_at(&start, split)])],
    )
    .apply(&start)
    .unwrap()
    .state;
    assert_eq!(same.text(), &doc);
    let other = language.configure(None, Some("other WAST"));
    let replaced = replace(other.stock_viewport_extension_utf16(EDIT_ROUNDS));
    assert!(syntax(&replaced).language() == &other);
    for state in [
        same,
        replaced,
        replace(language.stock_viewport_extension_utf16(NonZeroUsize::MIN)),
    ] {
        let before = syntax(&state);
        assert!(!worker.available(&state, doc.len()).unwrap());
        assert!(worker.publication_plan(&state).unwrap().is_none());
        assert!(Arc::ptr_eq(
            &before,
            &syntax(&ticket.clone().apply(&state).unwrap().state)
        ));
    }
    for ext in [language.viewport_extension_utf16(), Extension::default()] {
        let state = ticket.clone().apply(&replace(ext)).unwrap().state;
        assert!(wast_syntax_utf16(&state).unwrap().is_none());
    }
}

#[test]
fn idle_and_staged_recovery_publish_the_pinned_long_string_misses() {
    for (label, head, repeats) in [
        ("long string miss", String::new(), 2048),
        (
            "nested errors then string miss",
            "(@".repeat(664) + " ",
            1056,
        ),
    ] {
        let pin = fixture(label);
        let source = head + &"\"\\".repeat(repeats);
        let units: Vec<_> = source.encode_utf16().collect();
        let doc = text(std::slice::from_ref(&units));
        let language = wast_language();
        let mut job = language.parse_job_utf16(units.clone());
        let stage = job.advance(3000, ALL_ROUNDS).unwrap().output.unwrap();
        assert!(!stage.complete);
        assert_eq!(fingerprint(&stage.tree), pin["at3000"], "{label}");
        let end = job.advance(doc.len(), ALL_ROUNDS).unwrap().output.unwrap();
        assert!(end.complete);
        assert_eq!(fingerprint(&end.tree), pin["eof"], "{label}");

        let extension =
            language.stock_viewport_extension_utf16(NonZeroUsize::new(ALL_ROUNDS).unwrap());
        let original = editor(&text(&[vec![40, 41]]), 0, extension.clone());
        let edited = plan(&original, [change(0..2, &units)])
            .apply(&original)
            .unwrap()
            .state;
        for (state, expected) in [(editor(&doc, 0, extension), "cold"), (edited, "edited")] {
            assert_eq!(state.text(), &doc);
            let before = syntax(&state);
            assert_eq!(
                fingerprint(before.tree()),
                pin[expected],
                "{label}: {expected}"
            );
            let mut view = view(state, doc.len());
            let mut clock = WastUnitClockScheduler::new(&view).unwrap();
            if !before.complete() {
                assert!(wake(&mut clock, &mut view).published);
            }
            assert!(syntax(view.state()).complete());
            assert_eq!(fingerprint(syntax(view.state()).tree()), pin["eof"]);
            assert_eq!(fingerprint(before.tree()), pin[expected]);
            assert!(clock.idle_work().is_none());
            let repair = plan(view.state(), [change(0..doc.len(), &[40, 41])]);
            let update = view.dispatch(&[repair.as_spec()]).unwrap();
            clock.update(&update).unwrap();
            assert!(syntax(view.state()).complete());
        }
    }
}

#[test]
fn strict_stock_edit_rejection_is_limited_to_the_state_pass() {
    let input = fixture("input");
    let pin = fixture("strict");
    let doc = text(&prologue(&input));
    let language = configured().configure(Some(true), None);
    let extension = language.stock_viewport_extension_utf16(EDIT_ROUNDS);
    let head = decode!(input["headAt"]);
    let start = editor(&doc, head, extension.clone());
    assert_eq!(snapshot(&start, &input), pin["valid"]);
    let at: usize = decode!(pin["badAt"]);
    let offset: usize = decode!(pin["offset"]);
    let direct = editor(&doc, head, language.utf16_extension());
    let edit = plan(&start, [change(at..at, &[41])]);
    assert!(
        matches!(edit.clone().apply(&direct), Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: n, .. }))) if n == offset)
    );
    let before = syntax(&start);
    let mut view = EditorView::new(start.clone());
    assert!(
        matches!(view.dispatch(&[edit.as_spec()]), Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: n, .. }))) if n == offset)
    );
    assert!(view.state().same_snapshot(&start));
    assert!(Arc::ptr_eq(&before, &syntax(view.state())));

    let small = editor(
        &doc,
        head,
        language.stock_viewport_extension_utf16(NonZeroUsize::MIN),
    );
    let bad = edit.apply(&small).unwrap().state;
    assert_eq!(unit_at(&bad, at), 41);
    let before = syntax(&bad);
    let mut worker = WastUnitViewport::default();
    let eof = bad.text().len();
    let err = worker.ensure(&bad, eof, ALL_ROUNDS).err().unwrap();
    assert!(
        matches!(err, WastUnitViewportError::Parse(ParseError::UnexpectedToken {offset: n, ..}) if n == offset)
    );
    assert_eq!(worker.ensure(&bad, eof, 0).err(), Some(err));
    assert!(worker.publication_plan(&bad).unwrap().is_none());
    assert!(Arc::ptr_eq(&before, &syntax(&bad)));
    let repaired = plan(&bad, [change(at..at + 1, &[])])
        .apply(&bad)
        .unwrap()
        .state;
    let repaired = worker
        .force(&repaired, doc.len(), ALL_ROUNDS)
        .unwrap()
        .unwrap()
        .state;
    assert_eq!(repaired.text(), &doc);
    assert!(syntax(&repaired).complete());
    assert_eq!(rows(syntax(&repaired).tree()), rows(syntax(&direct).tree()));
}
