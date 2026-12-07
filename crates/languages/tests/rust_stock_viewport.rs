use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

use codemirror_commands::utf16::CommentTokens;

use codemirror_languages::{
    language::{
        lezer::{LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxTree},
        rust::{
            RustUnitClockScheduler, RustUnitIdleClock, RustUnitIdleStep, RustUnitSyntax,
            RustUnitViewport, rust_syntax_utf16,
        },
        utf16::{BracketConfig, IndentContext, foldable, get_indentation, match_brackets},
    },
    language_data::{RustLanguage, rust_language},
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
    include_str!("fixtures/rust_stock_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["step"] == step)
        .unwrap()
}

macro_rules! decode {
    ($value:expr) => {
        serde_json::from_value($value.clone()).unwrap()
    };
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn document(input: &Value) -> Text {
    let mut lines: Vec<Vec<u16>> = decode!(input["head"]);
    let mut raw: Vec<u16> = decode!(input["rawStart"]);
    raw.extend(std::iter::repeat_n(u16::from(b'z'), decode!(input["fill"])));
    let end: Vec<u16> = decode!(input["rawEnd"]);
    raw.extend(end);
    lines.extend([raw, vec![u16::from(b'}')]]);
    lines.extend(std::iter::repeat_n(
        decode!(input["repeat"]),
        decode!(input["count"]),
    ));
    lines.push(decode!(input["tail"]));
    text(&lines)
}

fn editor(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(&[58, 58]).into(),
            extension,
        ]),
    )
    .unwrap()
}

fn configured() -> RustLanguage {
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
    rust_language().with_node_props(&[
        LANGUAGE_DATA.add(move |row| row.is("SourceFile").then(|| Some(alternate.clone())))
    ])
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

fn prefix(syntax: &RustUnitSyntax) -> [usize; 2] {
    [syntax.parsed_to(), syntax.tree().root().range().end]
}

fn span(r: Range<usize>) -> [usize; 2] {
    [r.start, r.end]
}

fn syntax(state: &EditorState) -> Arc<RustUnitSyntax> {
    rust_syntax_utf16(state).unwrap().unwrap()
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

fn wake(clock: &mut RustUnitClockScheduler, view: &mut EditorView) -> RustUnitIdleStep {
    let work = clock.idle_work().unwrap();
    clock
        .run_idle(
            view,
            &work,
            ALL_ROUNDS,
            RustUnitIdleClock {
                now_ms: &mut || 4_000_000,
                time_remaining_ms: Some(&mut || 100),
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap()
}

fn snapshot(state: &EditorState, input: &Value) -> Value {
    let Some(syntax) = rust_syntax_utf16(state).unwrap() else {
        return Value::Null;
    };
    assert_eq!(syntax.text(), state.text());
    let split = decode!(input["split"]);
    let [from, to] = decode!(input["body"]);
    let bracket = match_brackets(
        state,
        decode!(input["bracketAt"]),
        Assoc::After,
        BracketConfig::default(),
    )
    .unwrap()
    .map(|hit| (span(hit.start), hit.end.map(span), hit.matched));
    json!({
        "prefix": prefix(&syntax),
        "nodes": fingerprint(syntax.tree()),
        "root": syntax.tree().root().name(),
        "data": state.language_data_at::<&str>("probe", split, Assoc::Before).unwrap(),
        "stockActive": rust_language().is_active_at_utf16(state, split, Assoc::Before).unwrap(),
        "done": syntax.complete(),
        "indent": get_indentation(&IndentContext::new(state, Default::default()).unwrap(), decode!(input["indentAt"])).unwrap(),
        "fold": foldable(state, from..to).map(span),
        "bracket": bracket,
    })
}

fn compare(state: &EditorState, input: &Value, expected: &Value) {
    let actual = snapshot(state, input);
    for (field, value) in expected.as_object().unwrap() {
        if !matches!(field.as_str(), "step" | "comments") {
            assert_eq!(&actual[field], value, "{field}: {expected}");
        }
    }
}

#[test]
fn bootstrap_publishes_exact_rust_prefix() {
    let input = fixture("input");
    let doc = document(&input);
    let state = editor(
        &doc,
        configured().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    compare(&state, &input, &fixture("initial"));
    assert_eq!(json!(span(doc.line(2).unwrap().range)), input["line2"]);
    assert!(doc.to_lines()[0].contains(&10)); // LF content, not a stored break.
    let syntax = rust_syntax_utf16(&state).unwrap().unwrap();
    let exact: Vec<_> = rows(syntax.tree())
        .into_iter()
        .filter(|row| {
            matches!(
                row[2].as_str().unwrap(),
                "TypeParamList"
                    | "TypeParameter"
                    | "|"
                    | "LogicOp"
                    | "Float"
                    | "RawString"
                    | "BlockComment"
            )
        })
        .collect();
    assert_eq!(json!(exact), fixture("contextual rows")["rows"]);

    let stock = editor(
        &doc,
        rust_language().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let expected = fixture("stock facet");
    compare(&stock, &input, &expected);
    let comments = stock
        .language_data_at::<CommentTokens>("commentTokens", decode!(input["split"]), Assoc::Before)
        .unwrap();
    assert_eq!(
        json!(
            comments
                .iter()
                .map(|tokens| String::from_utf16(tokens.line.as_ref().unwrap()).unwrap())
                .collect::<Vec<_>>()
        ),
        expected["comments"]
    );
    assert_eq!(
        rust_language().find_regions_utf16(&stock).unwrap(),
        Vec::from_iter(std::iter::once(0..doc.len()))
    );
}

#[test]
fn contextual_ampersands_keep_the_parser_stack_distinction() {
    let pin = fixture("contextual EOF");
    let units: Vec<u16> = decode!(pin["units"]);
    let doc = text(&[units]);
    let state = editor(
        &doc,
        configured().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let syntax = syntax(&state);
    assert!(syntax.complete());
    assert_eq!(syntax.parsed_to(), doc.len());
    assert_eq!(json!(rows(syntax.tree())), pin["rows"]);
}

#[test]
fn published_rust_fragments_keep_the_physical_trees_and_buffers_selected_by_the_pin() {
    let input = fixture("input");
    let doc = document(&input);
    for extension in [
        configured().stock_viewport_extension_utf16(NonZeroUsize::new(ALL_ROUNDS).unwrap()),
        configured().timed_viewport_extension_utf16(|| 0),
    ] {
        let mut state = editor(&doc, extension);
        let mut worker = RustUnitViewport::default();
        let mut old: Option<Arc<RustUnitSyntax>> = None;
        for step in ["initial", "EOF", "rename", "shift", "open", "restore"] {
            match step {
                "EOF" => {
                    state = worker
                        .force(&state, state.text().len(), ALL_ROUNDS)
                        .unwrap()
                        .unwrap()
                        .state
                }
                "rename" | "shift" | "open" | "restore" => {
                    let shift = "// hello🦀\n";
                    let body: usize = decode!(input["body"][0]);
                    let header = body + shift.encode_utf16().count() + 10;
                    let (at, len, insert) = match step {
                        "rename" => (decode!(input["late"]), 4, "renamed"),
                        "shift" => (0, 0, shift),
                        "open" => (header, 1, ""),
                        "restore" => (header, 0, ">"),
                        _ => unreachable!(),
                    };
                    state = plan(
                        &state,
                        [change(
                            at..at + len,
                            &insert.encode_utf16().collect::<Vec<_>>(),
                        )],
                    )
                    .apply(&state)
                    .unwrap()
                    .state;
                }
                _ => (),
            }
            let out = syntax(&state);
            let pin = fixture(&format!("physical {step}"));
            assert_eq!(json!(prefix(&out)), pin["prefix"], "{step} coverage");
            assert_eq!(fingerprint(out.tree()), pin["named"], "{step} names");
            let before = old
                .iter()
                .flat_map(|s| s.tree().raw().wast_objects())
                .collect::<Vec<_>>();
            let mut shared = Vec::new();
            let mut shapes = Vec::new();
            for (i, obj) in out.tree().raw().wast_objects().enumerate() {
                let term = obj.term().map_or(-1, i32::from);
                let hash = if term < 0 {
                    obj.words().iter().flatten().fold(2166136261u32, |h, &w| {
                        (h ^ u32::from(w)).wrapping_mul(16777619)
                    })
                } else {
                    0
                };
                shapes.push(json!([
                    obj.depth(),
                    term,
                    obj.range().start,
                    obj.range().end,
                    hash
                ]));
                if let Some(j) = before.iter().position(|p| obj.same_object(p)) {
                    shared.push([i, j]);
                }
            }
            assert_eq!(
                json!(shapes),
                pin["shapes"],
                "{step} Trees and TreeBuffer words"
            );
            assert_eq!(json!(shared), pin["shared"], "{step} identity");
            old = Some(out);
        }
    }
}

#[test]
fn accepted_edit_and_idle_publications_use_the_view_filters() {
    let input = fixture("input");
    let doc = document(&input);
    let split = decode!(input["split"]);
    let op = decode!(input["op"]);
    let end = decode!(input["viewport"]);
    let strip = Arc::new(AtomicBool::new(true));
    let pin_idle = fixture("filtered idle");
    let filters = StateConfig::default().with_candidate_filter({
        let strip = strip.clone();
        let input = input.clone();
        let expected = fixture("edit quota cutoff");
        move |candidate| {
            let mut replacement = candidate.plan().clone();
            if replacement.doc_changed() {
                let proposed = candidate.state()?;
                assert_eq!(
                    (unit_at(proposed, split), unit_at(proposed, op)),
                    (0xde02, u16::from(b'|'))
                );
                compare(proposed, &input, &expected["candidate"]);
                replacement.changes =
                    plan(candidate.start(), [change(split..split + 1, &[0xde01])]).changes;
            } else if !replacement.effects.is_empty() && strip.load(Relaxed) {
                compare(candidate.state()?, &input, &pin_idle);
                replacement.effects.clear();
            } else {
                return Ok(CandidateFilterResult::Keep);
            }
            Ok(CandidateFilterResult::Replace(replacement))
        }
    });
    let language = configured();
    let start = editor(
        &doc,
        Extension::group([
            language.stock_viewport_extension_utf16(EDIT_ROUNDS),
            filters.into(),
        ]),
    );
    let initial = syntax(&start);
    let mut view = EditorView::new(start.clone());
    view.set_viewport(Viewport::new(&doc, 0..end, std::iter::once(0..end)).unwrap())
        .unwrap();
    let mut clock = RustUnitClockScheduler::new(&view).unwrap();
    let stale = clock.idle_work().unwrap();
    let proposal = plan(
        &start,
        [
            change(split..split + 1, &[0xde02]),
            change(op..op + 2, &[124, 124]),
        ],
    );
    let accepted = view.dispatch(&[proposal.as_spec()]).unwrap();
    assert_eq!(
        (unit_at(view.state(), split), unit_at(view.state(), op)),
        (0xde01, u16::from(b'&'))
    );
    compare(view.state(), &input, &fixture("edit timeout"));
    assert!(
        clock
            .run_idle(
                &mut view,
                &stale,
                1,
                RustUnitIdleClock {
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
    assert_eq!(blocked.target, end);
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
    assert!(Arc::ptr_eq(&short, &syntax(view.state())));
    clock.update(&selection).unwrap();
    assert_eq!(
        wake(&mut clock, &mut view),
        RustUnitIdleStep {
            target: end,
            rounds: 0,
            published: true
        }
    );
    compare(view.state(), &input, &fixture("filtered idle"));
    let done = wake(&mut clock, &mut view);
    assert!(done.published && done.rounds > 0);
    assert_eq!(done.target, doc.len());
    compare(view.state(), &input, &fixture("idle EOF"));
    assert!(clock.idle_work().is_none());
    assert!(Arc::ptr_eq(&initial, &syntax(&start)));

    let late = decode!(input["late"]);
    let full = view.state();
    let boot = editor(
        full.text(),
        language.stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let tail = plan(
        full,
        [change(late..late + 4, &[114, 101, 110, 97, 109, 101, 100])],
    );
    let warm = tail.clone().apply(full).unwrap().state;
    // The pin reports the whole document as visible on this second context
    // before editing it. A headless bootstrap still targets only its prefix.
    let headless = tail.clone().apply(&boot).unwrap().state;
    assert_eq!(prefix(&syntax(&headless)), prefix(&syntax(&boot)));
    let mut boot_view = EditorView::new(boot);
    let visible = 0..full.text().len();
    boot_view
        .set_viewport(Viewport::new(full.text(), 0..3000, []).unwrap())
        .unwrap();
    let geometry = boot_view
        .set_viewport(
            Viewport::new(full.text(), visible.clone(), std::iter::once(visible)).unwrap(),
        )
        .unwrap()
        .unwrap();
    let mut scheduler = RustUnitClockScheduler::new(&boot_view).unwrap();
    scheduler.update(&geometry).unwrap();
    let cold = tail.apply(boot_view.state()).unwrap().state;
    let fragments = fixture("fragments");
    assert_eq!(json!(prefix(&syntax(&cold))), fragments["bootstrap"]);
    assert_eq!(json!(prefix(&syntax(&warm))), fragments["full"]);
    assert!(syntax(&warm).tree().raw().wast_objects().any(|o| {
        syntax(full)
            .tree()
            .raw()
            .wast_objects()
            .any(|p| p.same_object(&o))
    }));
    let eof = RustUnitViewport::default()
        .ensure(&warm, warm.text().len(), ALL_ROUNDS)
        .unwrap()
        .1
        .unwrap();
    assert_eq!(fingerprint(eof.tree()), fragments["freshEOF"]);
    eprintln!(
        "bootstrap timeout pin {} / native {:?}; filtered edit pin {} / native {:?}; tail pin bootstrap {} / pin full {} / native {:?}",
        fixture("initial timeout")["prefix"],
        prefix(&initial),
        fixture("filtered edit")["accepted"]["prefix"],
        prefix(&short),
        fragments["bootstrap"],
        fragments["full"],
        prefix(&syntax(&warm)),
    );
}

#[test]
fn idle_parse_ahead_stops_then_follows_new_geometry() {
    let input = fixture("input");
    let pin = fixture("parse ahead");
    let mut lines = document(&input).to_lines();
    let mut raw: Vec<u16> = decode!(pin["start"]);
    raw.extend(std::iter::repeat_n(u16::from(b'z'), decode!(pin["fill"])));
    let end: Vec<u16> = decode!(pin["end"]);
    raw.extend(end);
    lines.push(raw);
    let doc = text(&lines);
    let start = editor(
        &doc,
        configured().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let mut view = EditorView::new(start);
    let visible = decode!(input["viewport"]);
    view.set_viewport(Viewport::new(&doc, 0..visible, std::iter::once(0..visible)).unwrap())
        .unwrap();
    let worker = RustUnitClockScheduler::view_worker();
    let deliver = |view: &mut EditorView| {
        let ticket = worker.pending(view).unwrap().unwrap();
        worker
            .run(
                view,
                &ticket,
                ALL_ROUNDS,
                RustUnitIdleClock {
                    now_ms: &mut || 4_000_000,
                    time_remaining_ms: Some(&mut || 100),
                    input_pending: None,
                },
            )
            .unwrap()
    };
    let step = deliver(&mut view).unwrap();
    assert!(step.published && step.rounds > 0);
    assert_eq!(step.target, visible);
    compare(view.state(), &input, &pin["visible"]);
    let step = deliver(&mut view).unwrap();
    assert!(step.published && step.rounds > 0);
    assert_eq!(step.target, visible + 100_000);
    compare(view.state(), &input, &pin["ahead"]);
    assert!(worker.pending(&view).unwrap().is_none());
    let ahead = syntax(view.state());
    view.set_focus(true).unwrap();
    assert_eq!(
        json!(worker.pending(&view).unwrap().is_some()),
        pin["focusWake"]
    );
    assert!(deliver(&mut view).is_none());
    assert!(Arc::ptr_eq(&ahead, &syntax(view.state())));

    let near: usize = decode!(pin["nearEOF"]);
    assert_eq!(near, doc.len() - 1);
    let interval = near - 20..near;
    view.set_viewport(Viewport::new(&doc, interval.clone(), std::iter::once(interval)).unwrap())
        .unwrap();
    let step = deliver(&mut view).unwrap();
    assert!(step.published && step.rounds > 0);
    assert_eq!(step.target, doc.len());
    compare(view.state(), &input, &pin["done"]);
    assert!(worker.pending(&view).unwrap().is_none());
    let edit = plan(view.state(), [change(doc.len()..doc.len(), &[32])]);
    view.dispatch(&[edit.as_spec()]).unwrap();
    assert!(syntax(view.state()).complete());
    let doc = view.state().text().clone();
    let reset = plan(view.state(), [Change::new(0..doc.len(), doc.clone())]);
    view.dispatch(&[reset.as_spec()]).unwrap();
    let stale = worker.pending(&view).unwrap().unwrap();
    view.set_state(editor(&doc, configured().viewport_extension_utf16()));
    assert!(worker.pending(&view).unwrap().is_none());
    assert!(
        worker
            .run(
                &mut view,
                &stale,
                ALL_ROUNDS,
                RustUnitIdleClock {
                    now_ms: &mut || panic!("detached wake sampled time"),
                    time_remaining_ms: None,
                    input_pending: None,
                }
            )
            .unwrap()
            .is_none()
    );
}

#[test]
fn input_pressure_yields_and_pool_exhaustion_stages_behind_the_frontier() {
    let input = fixture("input");
    let doc = document(&input);
    let start = editor(
        &doc,
        configured().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    let before = syntax(&start);
    let visible = decode!(input["viewport"]);
    let mut view = EditorView::new(start);
    view.set_viewport(Viewport::new(&doc, 0..visible, std::iter::once(0..visible)).unwrap())
        .unwrap();
    let mut clock = RustUnitClockScheduler::new(&view).unwrap();
    let mut checks = 0;
    let step = clock
        .run_idle(
            &mut view,
            &clock.idle_work().unwrap(),
            ALL_ROUNDS,
            RustUnitIdleClock {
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
        RustUnitIdleStep {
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
            129,
            RustUnitIdleClock {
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
        RustUnitIdleStep {
            target: visible,
            rounds: 129,
            published: true
        }
    );
    let staged = syntax(view.state());
    compare(view.state(), &input, &fixture("edit timeout"));
    eprintln!(
        "exhausted pool pin {} / native {:?}",
        fixture("exhausted")["prefix"],
        prefix(&staged)
    );
    assert!(
        clock
            .run_idle(
                &mut view,
                &clock.idle_work().unwrap(),
                ALL_ROUNDS,
                RustUnitIdleClock {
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
            RustUnitIdleClock {
                now_ms: &mut || 4_030_001,
                time_remaining_ms: None,
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap();
    assert!(step.published && step.rounds > 0);
    assert_eq!(step.target, visible);
    compare(view.state(), &input, &fixture("filtered idle"));
}

#[test]
fn private_stages_and_live_work_stay_revision_bound() {
    let input = fixture("input");
    let doc = document(&input);
    let language = configured();
    let slot = Compartment::new();
    let start = editor(
        &doc,
        slot.of(language.stock_viewport_extension_utf16(EDIT_ROUNDS)),
    );
    let start_tree = syntax(&start);
    assert!(start_tree.language() == &language);
    let len = doc.len();
    let mut worker = RustUnitViewport::default();
    assert!(worker.available(&start, 3000).unwrap());
    assert!(!worker.available(&start, 3001).unwrap()); // The raw literal extends past coverage.
    let split = decode!(input["split"]);
    let ready = worker.ensure(&start, len, ALL_ROUNDS).unwrap().1.unwrap();
    let private = fixture("private");
    assert_eq!(json!(prefix(&ready)[1]), private["ready"]);
    assert_eq!(json!(prefix(&start_tree)[1]), private["published"]);
    assert!(worker.available(&start, len).unwrap());
    assert!(Arc::ptr_eq(&start_tree, &syntax(&start)));
    let publication = worker.publication_plan(&start).unwrap().unwrap();
    let adopted = worker.force(&start, len, 0).unwrap().unwrap().state;
    assert!(Arc::ptr_eq(&ready, &syntax(&adopted)));
    assert!(worker.publication_plan(&adopted).unwrap().is_none());

    let same_text = plan(
        &start,
        [change(split..split + 1, &[unit_at(&start, split)])],
    )
    .apply(&start)
    .unwrap()
    .state;
    assert_eq!(same_text.text(), start.text());
    let replace = |extension| {
        let mut plan = plan(&start, []);
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(&start).unwrap().state
    };
    let other = language.configure(None, Some("other Rust"));
    let switched = replace(other.stock_viewport_extension_utf16(EDIT_ROUNDS));
    assert!(syntax(&switched).language() == &other);
    let quota_change = replace(language.stock_viewport_extension_utf16(NonZeroUsize::MIN));
    for state in [same_text, switched, quota_change] {
        let before = syntax(&state);
        assert!(!worker.available(&state, len).unwrap());
        assert!(worker.publication_plan(&state).unwrap().is_none());
        let after = publication.clone().apply(&state).unwrap().state;
        assert!(Arc::ptr_eq(&before, &syntax(&after)));
    }
    for extension in [language.viewport_extension_utf16(), Extension::default()] {
        let state = replace(extension);
        let state = publication.clone().apply(&state).unwrap().state;
        assert!(rust_syntax_utf16(&state).unwrap().is_none());
    }

    for (at, unit) in [(decode!(input["late"]), u16::from(b'T')), (split, 0xde02)] {
        let mut live = RustUnitViewport::default();
        let (used, pending) = live.ensure(&start, len, 450).unwrap();
        assert_eq!(used, 450);
        assert!(pending.is_none());
        let next = plan(&start, [change(at..at + 1, &[unit])])
            .apply(&start)
            .unwrap()
            .state;
        let (warm, reused) = live.ensure(&next, len, ALL_ROUNDS).unwrap();
        let (cold, fresh) = RustUnitViewport::default()
            .ensure(&next, len, ALL_ROUNDS)
            .unwrap();
        // Unconsumed fragment placements refer to the prior revision. Both
        // workers must restart from the accepted revision's published objects.
        assert_eq!(warm, cold);
        assert_eq!(
            fingerprint(reused.unwrap().tree()),
            fingerprint(fresh.unwrap().tree())
        );
    }
}

#[test]
fn strict_stock_edit_rejection_preserves_the_published_tree() {
    let input = fixture("input");
    let pin = fixture("strict");
    let lines: Vec<Vec<u16>> = decode!(pin["lines"]);
    let doc = text(&lines);
    let strict = configured().configure(Some(true), None);
    let valid = editor(&doc, strict.stock_viewport_extension_utf16(EDIT_ROUNDS));
    compare(&valid, &input, &pin["valid"]);
    let at = decode!(pin["badAt"]);
    let unit = decode!(pin["badUnit"]);
    let offset: usize = decode!(pin["offset"]);
    let bad = plan(&valid, [change(at..at, &[unit])]);
    let before = syntax(&valid);
    let mut view = EditorView::new(valid.clone());
    assert!(
        matches!(view.dispatch(&[bad.as_spec()]), Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: pos, .. }))) if pos == offset)
    );
    assert!(view.state().same_snapshot(&valid));
    assert!(Arc::ptr_eq(&before, &syntax(view.state())));
}
