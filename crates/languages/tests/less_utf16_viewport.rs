use std::{num::NonZeroUsize, ops::Range, sync::Arc, time::Duration};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSourceSession, CompletionStatus, completion_sources_at,
};
use codemirror_languages::{
    language::{
        json::json_syntax_utf16,
        less::{
            LessUnitClockScheduler, LessUnitIdleClock, LessUnitSyntax, LessUnitViewport,
            LessUnitViewportError, less_language, less_syntax_utf16,
            utf16::{less_completion_source, less_completion_support},
        },
        lezer::{LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxTree, unit_highlight_snapshot},
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::json_language,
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

include!("support/stylesheet_worker_prefix.rs");

const EDIT_ROUNDS: NonZeroUsize = NonZeroUsize::new(130).unwrap();
const ALL_ROUNDS: usize = 10_000;

fn fixture() -> Vec<Value> {
    include_str!("fixtures/less_utf16_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn step<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter().find(|row| row["step"] == name).unwrap()
}

macro_rules! decode {
    ($v:expr) => {
        serde_json::from_value($v.clone()).unwrap()
    };
}

fn document(input: &Value) -> Text {
    let mut lines: Vec<Vec<u16>> = decode!(input["head"]);
    lines.extend(std::iter::repeat_n(
        decode!(input["repeat"]),
        decode!(input["count"]),
    ));
    lines.extend(serde_json::from_value::<Vec<Vec<u16>>>(input["tail"].clone()).unwrap());
    text(&lines)
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &Text, at: usize, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(at, at),
        Extension::group([
            StateConfig::default().with_line_separator(&[124]).into(),
            extension,
        ]),
    )
    .unwrap()
}

fn viewport() -> Extension {
    less_language().stock_viewport_extension_utf16(EDIT_ROUNDS)
}

fn change(state: &EditorState, range: Range<usize>, insert: &str) -> TransactionPlan {
    let doc = state
        .to_text(&insert.encode_utf16().collect::<Vec<_>>())
        .unwrap();
    TransactionPlan::new(ChangeSet::of(state.text().len(), [Change::new(range, doc)]).unwrap())
}

fn syntax(state: &EditorState) -> Arc<LessUnitSyntax> {
    let syntax = less_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(syntax.text(), state.text());
    syntax
}

fn fingerprint(tree: &SyntaxTree) -> Value {
    let mut stack = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    let hash = serde_json::to_vec(&rows)
        .unwrap()
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    json!([rows.len(), format!("{hash:016x}")])
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn prefix(syntax: &LessUnitSyntax) -> [usize; 2] {
    [syntax.parsed_to(), syntax.tree().root().range().end]
}

fn compare(state: &EditorState, input: &Value, expected: &Value) {
    let syntax = syntax(state);
    let name = &expected["step"];
    assert_eq!(json!(prefix(&syntax)), expected["prefix"], "{name}");
    assert_eq!(json!(syntax.complete()), expected["done"], "{name}");
    assert_eq!(fingerprint(syntax.tree()), expected["nodes"], "{name}");
    let [early, late]: [usize; 2] = decode!(input["at"]);
    let sources = completion_sources_at(state, late).unwrap();
    assert_eq!(json!(sources.len()), expected["sources"]);
    assert!(Arc::ptr_eq(&sources[0], less_completion_source()));
    let completions = [early, late].map(|at| {
        [true, false].map(|explicit| {
            sources[0](state, at, explicit).unwrap().map(|result| {
                let labels: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| String::from_utf16(&item.label).unwrap())
                    .collect();
                (result.from, labels)
            })
        })
    });
    assert_eq!(json!(completions), expected["completions"], "{name}");
    let line: usize = decode!(input["tailLine"]);
    let range = state.text().line(line).unwrap().range;
    assert_eq!(json!(foldable(state, range).map(span)), expected["fold"]);
    let indents = IndentContext::new(state, IndentOptions::default()).unwrap();
    assert_eq!(
        json!(get_indentation(&indents, state.text().line(line + 1).unwrap().range.start).unwrap()),
        expected["indent"]
    );
    let bracket = match_brackets(
        state,
        decode!(input["tailBrace"]),
        Assoc::After,
        BracketConfig::default(),
    )
    .unwrap();
    assert_eq!(
        json!(bracket.filter(|m| m.matched).and_then(|m| m.end).map(span)),
        expected["bracket"]
    );
}

include!("support/stylesheet_clock.rs");

#[test]
fn timed_view_owned_publications() {
    let rows = fixture();
    let input = &rows[1];
    replay_style_clock!(
        less_language(),
        document(input),
        input["split"].as_u64().unwrap() as usize,
        input["tailEdit"].as_u64().unwrap() as usize,
        "teal",
        less_completion_support(),
        LessUnitClockScheduler,
        LessUnitIdleClock,
        |name: &str, s: &EditorState| {
            let expected = match name {
                "timeout" => &step(&rows, "initial timeout")["prefix"],
                "cold" | "warm" => &step(&rows, "fragments")[name],
                other => &step(&rows, other)["prefix"],
            };
            assert_eq!(json!(prefix(&syntax(s))), *expected, "{name}");
            if !matches!(name, "cold" | "warm" | "timeout" | "unexpired edit") {
                assert_eq!(fingerprint(syntax(s).tree()), step(&rows, name)["nodes"]);
            }
        }
    );
}

#[test]
fn pinned_bootstrap_edit_and_idle() {
    let rows = fixture();
    let input = &rows[1];
    let doc = document(input);
    let split: usize = decode!(input["split"]);
    let end: usize = decode!(input["viewport"]);
    let filter = StateConfig::default().with_candidate_filter(move |candidate| {
        if !candidate
            .new_doc()?
            .iter_units(split..split + 1)?
            .eq([u16::from(b'y')])
        {
            return Ok(CandidateFilterResult::Keep);
        }
        let proposed = syntax(candidate.state()?);
        assert_eq!(
            proposed.text().iter_units(split..split + 1)?.next(),
            Some(u16::from(b'y'))
        );
        assert_eq!(proposed.parsed_to(), 179);
        let mut accepted = candidate.plan().clone();
        accepted.changes = change(candidate.start(), split..split + 1, "x").changes;
        Ok(CandidateFilterResult::Replace(accepted))
    });
    let retained = state(
        &doc,
        split,
        Extension::group([viewport(), less_completion_support(), filter.into()]),
    );
    let initial = syntax(&retained);
    compare(&retained, input, step(&rows, "initial"));
    assert_eq!(
        doc.to_lines()[0].as_slice(),
        &*serde_json::from_value::<Vec<u16>>(input["head"][0].clone()).unwrap()
    );
    assert_eq!(doc.line(2).unwrap().range, 20..28);
    assert_eq!(
        doc.iter_units(2..6).unwrap().collect::<Vec<_>>(),
        [0xd800, 0xd83d, 0xde00, 0xdc00]
    );
    assert!(
        less_language()
            .is_active_at_utf16(&retained, split, Assoc::Before)
            .unwrap()
    );
    let manual = LessUnitViewport::default();
    assert!(manual.available(&retained, 3000).unwrap());
    assert!(!manual.available(&retained, 3001).unwrap());

    let mut view = EditorView::new(retained.clone());
    view.set_viewport(Viewport::new(&doc, 0..end, [0..20, 30..end]).unwrap())
        .unwrap();
    let mut clock = LessUnitClockScheduler::new(&view).unwrap();
    let stale_wake = clock.idle_work().unwrap();
    let edit = change(view.state(), split..split + 1, "y");
    let accepted = view.dispatch(&[edit.as_spec()]).unwrap();
    assert!(
        clock
            .run_idle(
                &mut view,
                &stale_wake,
                1,
                LessUnitIdleClock {
                    now_ms: &mut || panic!("unobserved edit read the clock"),
                    time_remaining_ms: None,
                    input_pending: None,
                }
            )
            .unwrap()
            .is_none()
    );
    clock.update(&accepted).unwrap();
    compare(view.state(), input, step(&rows, "edited"));
    let mut after = doc.to_lines();
    after[0][split] = u16::from(b'x');
    assert_eq!(view.state().text().to_lines(), after);
    for (name, target) in [("idle viewport", end), ("idle EOF", doc.len())] {
        let ticket = clock.idle_work().unwrap();
        let run = clock
            .run_idle(
                &mut view,
                &ticket,
                ALL_ROUNDS,
                LessUnitIdleClock {
                    now_ms: &mut || 4_000_000,
                    time_remaining_ms: Some(&mut || 100),
                    input_pending: None,
                },
            )
            .unwrap()
            .unwrap();
        assert!(run.published && (1..=ALL_ROUNDS).contains(&run.rounds));
        assert_eq!(run.target, target);
        compare(view.state(), input, step(&rows, name));
    }
    assert!(clock.idle_work().is_none());
    assert!(Arc::ptr_eq(&initial, &syntax(&retained)));
    let tail: usize = decode!(input["tailEdit"]);
    let warm = change(view.state(), tail..tail + 4, "teal")
        .apply(view.state())
        .unwrap();
    let fork = syntax(&warm.state);
    assert!(fork.parsed_to() > syntax(accepted.state()).parsed_to());
    let stopped = step(&rows, "published prefix fork");
    assert_eq!(json!(prefix(&fork)), stopped["prefix"]);
    assert_eq!(fingerprint(fork.tree()), stopped["nodes"]);
    replay_worker_prefix!(
        LessUnitViewport,
        accepted.state(),
        &warm.state,
        step(&rows, "idle EOF")["nodes"]
    );
    let pin = step(&rows, "fragments");
    assert_eq!(pin["shared"], true);
    eprintln!(
        "Less cutoffs: pin timed initial {}, unexpired edit {}, warm/cold tail {}/{}; native initial {:?}, candidate/accepted {:?}, warm tail {:?}",
        step(&rows, "initial timeout")["prefix"],
        step(&rows, "unexpired edit")["prefix"],
        pin["warm"],
        pin["cold"],
        prefix(&initial),
        prefix(&syntax(accepted.state())),
        prefix(&syntax(&warm.state))
    );
}

#[test]
fn private_trees_and_effects_belong_to_one_revision() {
    let rows = fixture();
    let input = &rows[1];
    let doc = document(input);
    let [early, late]: [usize; 2] = decode!(input["at"]);
    let slot = Compartment::new();
    let start = state(
        &doc,
        late,
        Extension::group([slot.of(viewport()), less_completion_support()]),
    );
    let old = syntax(&start);
    let mut worker = LessUnitViewport::default();
    assert_eq!(worker.ensure(&start, doc.len(), 1).unwrap().0, 1);
    assert!(!worker.available(&start, doc.len()).unwrap());
    let ready = worker
        .ensure(&start, doc.len(), ALL_ROUNDS)
        .unwrap()
        .1
        .unwrap();
    let pin = step(&rows, "manual");
    assert_eq!(json!(prefix(&ready)[1]), pin["privateLength"]);
    assert_eq!(json!(prefix(&old)[1]), pin["publishedLength"]);
    assert!(worker.available(&start, doc.len()).unwrap());
    assert!(Arc::ptr_eq(&old, &syntax(&start)));
    compare(&start, input, step(&rows, "initial"));
    let highlighter = unit_highlight_snapshot(&start).unwrap().unwrap();
    assert!(highlighter.highlight_context(late - 3..late).is_none());
    let mut completion =
        CompletionSourceSession::new(&start, Default::default(), |a, b| a.label.cmp(b.label))
            .unwrap();
    assert!(completion.start_completion(Duration::ZERO));
    completion.poll(Duration::from_millis(50)).unwrap();
    assert_eq!(completion.status(), CompletionStatus::Inactive);

    let mut publication = worker.publication_plan(&start).unwrap().unwrap();
    let adopted = worker.force(&start, doc.len(), 0).unwrap().unwrap();
    assert!(Arc::ptr_eq(&ready, &syntax(&adopted.state)));
    let line = adopted
        .state
        .text()
        .line(decode!(input["tailLine"]))
        .unwrap();
    assert_eq!(
        json!(foldable(&adopted.state, line.range).map(span)),
        pin["fold"]
    );
    assert!(
        unit_highlight_snapshot(&adopted.state)
            .unwrap()
            .unwrap()
            .highlight_context(late - 3..late)
            .is_some()
    );
    let mut view = EditorView::new(start.clone());
    let update = view.dispatch(&[publication.as_spec()]).unwrap();
    completion
        .update(&update.transactions()[0], Duration::from_millis(60))
        .unwrap();
    assert_eq!(completion.status(), CompletionStatus::Inactive);
    assert!(completion.start_completion(Duration::from_millis(60)));
    completion.poll(Duration::from_millis(110)).unwrap();
    assert_eq!(completion.ready().unwrap().rows()[0].range, late - 3..late);
    assert!(completion.close_completion());
    // A real typing event in the next published prefix triggers automatic completion.
    let at = early - 4;
    let mut typed = change(view.state(), at..at, "a");
    typed.selection = Some(EditorSelection::single(at + 1, at + 1));
    let update = view
        .dispatch(&[TransactionSpec {
            user_event: Some("input.type"),
            ..typed.as_spec()
        }])
        .unwrap();
    completion
        .update(&update.transactions()[0], Duration::from_millis(120))
        .unwrap();
    assert_eq!(completion.status(), CompletionStatus::Pending);
    completion.poll(Duration::from_millis(220)).unwrap();
    assert_eq!(
        completion.ready().unwrap().rows()[0].range,
        early - 6..at + 1
    );

    publication.selection = Some(EditorSelection::single(late - 1, late - 1));
    assert!(Arc::ptr_eq(
        &ready,
        &syntax(&publication.clone().apply(&start).unwrap().state)
    ));
    assert!(worker.publication_plan(&adopted.state).unwrap().is_none());

    let same_text = TransactionPlan::new(
        ChangeSet::of(doc.len(), [Change::new(0..doc.len(), doc.clone())]).unwrap(),
    )
    .apply(&start)
    .unwrap()
    .state;
    assert_eq!(same_text.text(), start.text());
    let mut replace = TransactionPlan::new(ChangeSet::of(doc.len(), []).unwrap());
    replace.effects.push(
        slot.reconfigure(
            less_language()
                .configure(false)
                .stock_viewport_extension_utf16(EDIT_ROUNDS),
        ),
    );
    for newer in [same_text, replace.apply(&start).unwrap().state] {
        let before = syntax(&newer);
        assert!(!worker.available(&newer, doc.len()).unwrap());
        assert!(worker.publication_plan(&newer).unwrap().is_none());
        assert!(Arc::ptr_eq(
            &before,
            &syntax(&publication.clone().apply(&newer).unwrap().state)
        ));
    }

    // Read tracking allows only an adjacent edit strictly beyond the live work.
    let tail: usize = decode!(input["tailEdit"]);
    let split: usize = decode!(input["split"]);
    for (edit, insert, retained) in [(tail..tail + 4, "teal", 450), (split..split + 1, "x", 0)] {
        let mut live = LessUnitViewport::default();
        assert_eq!(live.ensure(&start, doc.len(), 450).unwrap().0, 450);
        let next = change(&start, edit, insert).apply(&start).unwrap().state;
        let (used, actual) = live.ensure(&next, doc.len(), ALL_ROUNDS).unwrap();
        let (cold, expected) = LessUnitViewport::default()
            .ensure(&next, doc.len(), ALL_ROUNDS)
            .unwrap();
        assert_eq!(used + retained, cold);
        assert_eq!(
            fingerprint(actual.unwrap().tree()),
            fingerprint(expected.unwrap().tree())
        );
    }
}

#[test]
fn configured_facet_and_strict_errors_at_the_live_frontier() {
    let rows = fixture();
    let pin = step(&rows, "strict");
    let lines: Vec<Vec<u16>> = decode!(pin["lines"]);
    let doc = text(&lines);
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
    let strict =
        less_language()
            .configure(true)
            .with_node_props(&[LANGUAGE_DATA
                .add(move |node| node.is("StyleSheet").then(|| Some(alternate.clone())))]);
    let slot = Compartment::new();
    let start = state(
        &doc,
        3,
        Extension::group([
            slot.of(strict.stock_viewport_extension_utf16(EDIT_ROUNDS)),
            less_completion_support(),
        ]),
    );
    let sync = state(&doc, 3, strict.utf16_extension());
    assert_eq!(fingerprint(syntax(&start).tree()), pin["nodes"]);
    assert_eq!(
        json!(
            start
                .language_data_at::<&str>("probe", 3, Assoc::Before)
                .unwrap()
        ),
        pin["probe"]
    );
    assert_eq!(
        json!(completion_sources_at(&start, 3).unwrap().len()),
        pin["sources"]
    );
    assert!(!strict.is_active_at_utf16(&start, 3, Assoc::Before).unwrap());
    assert_eq!(
        strict.find_regions_utf16(&start).unwrap(),
        vec![0..doc.len()]
    );
    let at: usize = decode!(pin["badAt"]);
    let offset: usize = decode!(pin["offset"]);
    let bad = change(&start, at..at, "\0");
    assert!(
        matches!(bad.clone().apply(&sync), Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: pos, .. }))) if pos == offset)
    );
    assert!(
        matches!(bad.clone().apply(&start), Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: pos, .. }))) if pos == offset)
    );
    let limited = state(
        &doc,
        3,
        slot.of(strict.stock_viewport_extension_utf16(NonZeroUsize::MIN)),
    );
    let invalid = bad.clone().apply(&limited).unwrap().state;
    assert!(
        !less_syntax_utf16(&invalid)
            .unwrap()
            .is_some_and(|tree| tree.complete())
    );
    let bootstrap = EditorState::new_with_extensions(
        TextInput::Text(invalid.text()),
        EditorSelection::single(3, 3),
        strict.stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    assert!(
        matches!(bootstrap, Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. }))) if at == offset)
    );
    assert_eq!(invalid.text().len(), doc.len() + 1);
    assert_eq!(
        invalid.text().iter_units(at..at + 1).unwrap().next(),
        Some(0)
    );
    assert_eq!(
        strict.find_regions_utf16(&invalid).unwrap(),
        vec![0..doc.len() + 1]
    );
    let mut worker = LessUnitViewport::default();
    assert!(!worker.available(&sync, doc.len()).unwrap());
    let error = worker
        .ensure(&invalid, invalid.text().len(), ALL_ROUNDS)
        .err()
        .unwrap();
    assert!(
        matches!(error, LessUnitViewportError::Parse(ParseError::UnexpectedToken { offset: pos, .. }) if pos == offset)
    );
    assert_eq!(
        worker
            .ensure(&invalid, invalid.text().len(), 0)
            .err()
            .unwrap(),
        error
    );
    assert!(worker.publication_plan(&invalid).unwrap().is_none());
    let repaired = change(&invalid, at..at + 1, "")
        .apply(&invalid)
        .unwrap()
        .state;
    let repaired = worker
        .force(&repaired, doc.len(), ALL_ROUNDS)
        .unwrap()
        .unwrap()
        .state;
    assert!(syntax(&repaired).complete());
    assert_eq!(fingerprint(syntax(&repaired).tree()), pin["nodes"]);
    let recovered = bad.apply(&state(&doc, 3, viewport())).unwrap().state;
    assert!(syntax(&recovered).complete());
    assert_eq!(fingerprint(syntax(&recovered).tree()), pin["recovered"]);

    let mut switch = TransactionPlan::new(ChangeSet::of(doc.len(), []).unwrap());
    switch.effects.push(slot.reconfigure(Extension::group([
        json_language().utf16_extension(),
        viewport(),
    ])));
    let other = switch.apply(&repaired).unwrap().state;
    assert!(json_syntax_utf16(&other).unwrap().is_some());
    assert!(less_syntax_utf16(&other).unwrap().is_none());
    assert!(strict.find_regions_utf16(&other).unwrap().is_empty());
    assert!(
        LessUnitClockScheduler::new(&EditorView::new(other))
            .unwrap()
            .idle_work()
            .is_none()
    );
}
