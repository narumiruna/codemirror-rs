use std::{
    cell::Cell,
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
};

use codemirror_languages::{
    language::{
        cpp::{CppUnitClockScheduler, CppUnitViewportError, cpp_syntax_utf16},
        go::{
            GoUnitClockScheduler, GoUnitIdleClock, GoUnitIdleStep, GoUnitIdleWork, GoUnitViewport,
            go_syntax_utf16,
        },
        lezer::{ParseError, SyntaxTree},
    },
    language_data::{cpp_language, go_language},
};
use codemirror_state::{
    Transaction,
    utf16::{
        CandidateFilterResult, ChangePermission, ChangeSpec, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, ViewUpdate};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
enum Language {
    Go,
    Cpp,
}

impl Language {
    fn source(self) -> Text {
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let (head, raw, tail, end) = match self {
            Self::Go => (
                units("package p"),
                units("var raw = \"abc line\""),
                units("var n = 1"),
                vec![47, 47, 32, 0xd800, 0xd83d, 0xde00],
            ),
            Self::Cpp => {
                let mut raw = units("const char *raw = R\"tag(");
                raw.extend([0xd800, 0xd83d, 0xde00, 13]);
                raw.extend(units("line)tag\";"));
                (units("int p;"), raw, units("int n = 1;"), vec![])
            }
        };
        let mut lines: Vec<&[u16]> = vec![&head, &raw];
        lines.extend(std::iter::repeat_n(tail.as_slice(), 80));
        lines.push(&end);
        Text::from_lines(&lines).unwrap()
    }

    fn viewport(self, replacement: bool) -> Extension {
        let name = replacement.then_some("replacement");
        match self {
            Self::Go => go_language()
                .configure(None, name)
                .viewport_extension_utf16(),
            Self::Cpp => cpp_language()
                .configure(None, name)
                .viewport_extension_utf16(),
        }
    }

    fn prefix(self, state: &EditorState) -> Option<(usize, usize)> {
        let (covered, complete, tree, text) = match self {
            Self::Go => {
                let s = go_syntax_utf16(state).unwrap()?;
                (
                    s.parsed_to(),
                    s.complete(),
                    s.tree().root().range().end,
                    s.text().clone(),
                )
            }
            Self::Cpp => {
                let s = cpp_syntax_utf16(state).unwrap()?;
                (
                    s.parsed_to(),
                    s.complete(),
                    s.tree().root().range().end,
                    s.text().clone(),
                )
            }
        };
        assert_eq!(&text, state.text());
        assert!(!complete);
        Some((covered, tree))
    }
}

enum Scheduler {
    Go(GoUnitClockScheduler),
    Cpp(CppUnitClockScheduler),
}

impl Scheduler {
    fn new(language: Language, view: &EditorView) -> Self {
        match language {
            Language::Go => Self::Go(GoUnitClockScheduler::new(view).unwrap()),
            Language::Cpp => Self::Cpp(CppUnitClockScheduler::new(view).unwrap()),
        }
    }

    fn update(&mut self, report: &ViewUpdate) {
        match self {
            Self::Go(s) => s.update(report),
            Self::Cpp(s) => s.update(report),
        }
        .unwrap();
    }

    fn ticket(&self) -> Option<GoUnitIdleWork> {
        match self {
            Self::Go(s) => s.idle_work(),
            Self::Cpp(s) => s.idle_work(),
        }
    }

    fn run(
        &mut self,
        view: &mut EditorView,
        ticket: &GoUnitIdleWork,
        rounds: usize,
        clock: GoUnitIdleClock<'_>,
    ) -> Option<GoUnitIdleStep> {
        match self {
            Self::Go(s) => s.run_idle(view, ticket, rounds, clock).unwrap(),
            Self::Cpp(s) => s.run_idle(view, ticket, rounds, clock).unwrap(),
        }
    }
}

fn tokens(tree: &SyntaxTree) -> Value {
    let mut out = Vec::new();
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        let r = node.range();
        if r.start >= 44 {
            continue;
        }
        if matches!(node.name(), "RawString" | "String" | "VarDecl" | ";") {
            out.push(json!([node.name(), r.start, r.end]));
        }
        let children: Vec<_> = node.children().collect();
        pending.extend(children.into_iter().rev());
    }
    json!(out)
}

fn editor(source: &Text, extensions: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(source),
            EditorSelection::single(0, 0),
            extensions,
        )
        .unwrap(),
    )
}

fn fixed(now_ms: &mut dyn FnMut() -> u64) -> GoUnitIdleClock<'_> {
    GoUnitIdleClock {
        now_ms,
        time_remaining_ms: None,
        input_pending: None,
    }
}

fn wake(scheduler: &mut Scheduler, view: &mut EditorView, row: &Value) -> Option<GoUnitIdleStep> {
    let name = row["name"].as_str().unwrap();
    let start = row["now"].as_u64().unwrap();
    let costs = row["costs"].as_array().unwrap();
    let cost = |i| costs.get(i).and_then(Value::as_u64).unwrap_or(0);
    let deadline = row["deadline"].as_u64();
    let pending_at = row["pendingAt"].as_u64();
    let has_input = row["mode"] == "input";
    let elapsed = Cell::new(0);
    let (mut reads, mut deadline_reads, mut checks) = (0_usize, 0, 0);
    let mut remaining = || {
        deadline_reads += 1;
        deadline.unwrap()
    };
    let mut input = || {
        elapsed.set(elapsed.get() + cost(checks));
        checks += 1;
        Some(checks as u64) == pending_at
    };
    let ticket = scheduler
        .ticket()
        .unwrap_or_else(|| panic!("no ticket: {name}"));
    let step = scheduler.run(
        view,
        &ticket,
        32,
        GoUnitIdleClock {
            now_ms: &mut || {
                if !has_input && let Some(i) = reads.checked_sub(2) {
                    elapsed.set(elapsed.get() + cost(i));
                }
                reads += 1;
                start + elapsed.get()
            },
            time_remaining_ms: deadline.map(|_| &mut remaining as &mut dyn FnMut() -> u64),
            input_pending: has_input.then_some(&mut input as &mut dyn FnMut() -> bool),
        },
    );
    assert_eq!(json!(deadline_reads), row["deadlineReads"], "{name}");
    assert_eq!(json!(checks), row["inputChecks"], "{name}");
    assert_eq!(json!(step.map(|s| s.target)), row["target"], "{name}");
    assert_eq!(json!(step.map_or(0, |s| s.rounds)), row["rounds"], "{name}");
    let rejected = name == "token-exhaustion" && row["hookCalls"] == 1;
    // The pin can finish while handling the filtered dispatch. Native can
    // still have a wake because the accepted view lacks coverage.
    assert_eq!(
        scheduler.ticket().is_some(),
        rejected || row["queued"] == true,
        "{name}"
    );
    assert_eq!(
        elapsed.get(),
        row["elapsed"].as_u64().unwrap() - 7 * row["closeRounds"].as_u64().unwrap(),
        "{name}"
    );
    assert_eq!(
        scheduler.run(
            view,
            &ticket,
            32,
            fixed(&mut || panic!("stale ticket: {name}"))
        ),
        None
    );
    step
}

fn replay(language: Language, fixture: &str, stock: bool) {
    let extension = |replacement| {
        if !stock {
            return language.viewport(replacement);
        }
        let now = std::sync::atomic::AtomicU64::new(0);
        go_language()
            .configure(None, replacement.then_some("replacement"))
            .timed_viewport_extension_utf16(move || now.fetch_add(21, Relaxed))
    };
    let dispatches = Arc::new(AtomicUsize::new(0));
    let source = language.source();
    let slot = Compartment::new();
    let reject_publication = Arc::new(AtomicBool::new(false));
    let hook_calls = Arc::new(AtomicUsize::new(0));
    let hooks = StateConfig::default()
        .with_change_filter(|state, plan| {
            if plan.changes.desc().new_length() > state.text().len() {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        })
        .with_candidate_filter({
            let reject_publication = reject_publication.clone();
            let hook_calls = hook_calls.clone();
            let dispatches = dispatches.clone();
            move |candidate| {
                let mut plan = candidate.plan().clone();
                if !plan.effects.is_empty() {
                    dispatches.fetch_add(1, Relaxed);
                }
                if plan.selection.as_ref() == Some(&EditorSelection::single(2, 2)) {
                    plan.selection = None;
                } else if !plan.effects.is_empty() && reject_publication.load(Relaxed) {
                    hook_calls.fetch_add(1, Relaxed);
                    assert!(!plan.doc_changed());
                    assert_eq!(
                        plan.annotation(Transaction::add_to_history_annotation()),
                        None
                    );
                    let stage = cpp_syntax_utf16(candidate.state()?)?.unwrap();
                    assert_eq!(
                        (stage.parsed_to(), stage.tree().root().range().end),
                        (45, 46)
                    );
                    assert!(!stage.complete());
                    assert_eq!(tokens(stage.tree()), json!([["RawString", 25, 44]]));
                    plan.effects.clear();
                } else {
                    return Ok(CandidateFilterResult::Keep);
                }
                Ok(CandidateFilterResult::Replace(plan))
            }
        });
    let create = || {
        let view = editor(
            &source,
            Extension::group([slot.of(extension(false)), hooks.clone().into()]),
        );
        let scheduler = Scheduler::new(language, &view);
        (view, scheduler)
    };
    let (mut view, mut scheduler) = create();
    let go = matches!(language, Language::Go);
    let mut coverage = None;
    let edit_at = match language {
        Language::Go => 14,
        Language::Cpp => 19,
    };
    for line in fixture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if name == "input-interrupt" {
            (view, scheduler) = create();
            coverage = None;
        }
        if let Some(report) = view.set_focus(row["focused"].as_bool().unwrap()).unwrap() {
            scheduler.update(&report);
        }
        let selection = match name {
            "blurred-selection" | "hook-selection" => Some(1),
            "filtered-selection" => Some(2),
            "focused-selection" => Some(3),
            "focused-edit-and-selection" => Some(4),
            _ => None,
        }
        .map(|pos| EditorSelection::single(pos, pos));
        let changes = match name {
            "filtered-edit" => Some([ChangeSpec {
                range: 0..0,
                insert: TextInput::Units(&[32]),
            }]),
            "focused-edit-and-selection" => Some([ChangeSpec {
                range: edit_at..edit_at + 1,
                insert: TextInput::Units(&[120]),
            }]),
            "focused-edit-only" => Some([ChangeSpec {
                range: edit_at + 1..edit_at + 2,
                insert: TextInput::Units(&[121]),
            }]),
            _ => None,
        };
        if selection.is_some() || changes.is_some() {
            let before = view.state().clone();
            let pending = scheduler.ticket();
            let report = view
                .dispatch(&[TransactionSpec {
                    selection: selection.as_ref(),
                    changes: changes.as_ref().map(|c| TransactionChanges::Specs(c)),
                    ..Default::default()
                }])
                .unwrap();
            assert_eq!(json!(report.doc_changed()), row["changed"], "{name}");
            assert_eq!(json!(report.selection_set()), row["selected"], "{name}");
            if let Some(accepted) = row["accepted"].as_str() {
                assert!(before.text() != view.state().text());
                assert_eq!(
                    view.state().text().to_units()[edit_at..edit_at + 3],
                    accepted.encode_utf16().collect::<Vec<_>>()
                );
                coverage = None;
                if !stock {
                    assert!(language.prefix(view.state()).is_none());
                }
                if let Some(ticket) = pending {
                    assert_eq!(
                        scheduler.run(
                            &mut view,
                            &ticket,
                            32,
                            fixed(&mut || panic!("unobserved edit"))
                        ),
                        None
                    );
                }
            }
            scheduler.update(&report);
        }
        let extension = match name {
            "replacement-blocked" => Some(extension(true)),
            "detached" => Some(Extension::default()),
            "reattached-blurred" => Some(extension(false)),
            _ => None,
        };
        if let Some(extension) = extension {
            coverage = None;
            let report = view
                .dispatch(&[TransactionSpec {
                    effects: &[slot.reconfigure(extension)],
                    ..Default::default()
                }])
                .unwrap();
            scheduler.update(&report);
        }
        let reject = name == "token-exhaustion" && !go;
        reject_publication.store(reject, Relaxed);
        dispatches.store(0, Relaxed);
        let step = row["now"]
            .is_number()
            .then(|| wake(&mut scheduler, &mut view, &row))
            .flatten();
        if stock {
            let expected = row["coverage"]
                .as_u64()
                .map(|at| (at as usize, row["treeEnd"].as_u64().unwrap() as usize));
            assert_eq!(language.prefix(view.state()), expected, "{name}");
            if let Some(n) = row["publications"].as_u64() {
                assert_eq!(
                    dispatches.load(Relaxed) as u64,
                    n,
                    "{name} worker dispatches"
                );
            }
            if name == "token-exhaustion" {
                let syntax = go_syntax_utf16(view.state()).unwrap().unwrap();
                assert_eq!(tokens(syntax.tree()), row["tokens"]);
            }
            continue;
        }
        let staged = match name {
            "mount" => {
                // The pin runs a timed state prefix at mount. This replay uses
                // the cold native attachment, not the fixed-round stock prefix.
                assert_eq!(row["coverage"], if go { 7 } else { 3 });
                None
            }
            "exhaustion" => {
                let frontier = if go { 14 } else { 12 };
                assert_eq!(row["closeAt"], frontier);
                assert_eq!(row["closeRounds"], 2);
                assert!(row["frontier"].is_null());
                Some((frontier - 1, frontier))
            }
            "selection-spends-bonus" => {
                // Native resumes live work; the pin restarted after closing.
                assert_eq!(row["coverage"], if go { 14 } else { 12 });
                assert_eq!(row["frontier"], if go { 9 } else { 5 });
                Some(if go { (18, 19) } else { (17, 18) })
            }
            "spend-last-ms" | "expired-blurred-exhaustion" => {
                assert_eq!(row["coverage"], if go { 9 } else { 5 });
                Some(if go { (8, 9) } else { (4, 5) })
            }
            "edit-spends-bonus" => Some(if go { (13, 14) } else { (11, 12) }),
            "token-exhaustion" if go => {
                // Both trees contain the whole string. Coverage is not the
                // string's end or the root end. The pin closes at parsedPos;
                // native stages strictly before it and keeps the token context.
                assert_eq!(row["closeAt"], 30);
                assert_eq!(row["coverage"], 30);
                assert_eq!(row["treeEnd"], 31);
                let syntax = go_syntax_utf16(view.state()).unwrap().unwrap();
                assert_eq!(tokens(syntax.tree()), row["tokens"]);
                let reader = GoUnitViewport::default();
                assert!(reader.available(view.state(), 29).unwrap());
                assert!(!reader.available(view.state(), 30).unwrap());
                Some((29, 30))
            }
            "token-exhaustion" => {
                assert_eq!(row["closeAt"], 46);
                assert_eq!(row["publications"], 0);
                assert_eq!(json!(hook_calls.load(Relaxed)), row["hookCalls"]);
                // The pin's state field reacts to its mutated parse context
                // even with the effect removed. Native keeps the stage private.
                assert_eq!(row["coverage"], view.state().text().len());
                assert_eq!(row["treeEnd"], row["coverage"]);
                assert_eq!(row["tokens"], json!([["RawString", 25, 44]]));
                let ticket = scheduler.ticket().unwrap();
                let mut reads = 0;
                assert_eq!(
                    scheduler.run(
                        &mut view,
                        &ticket,
                        32,
                        fixed(&mut || {
                            reads += 1;
                            4300
                        })
                    ),
                    None
                );
                assert_eq!(reads, 1);
                assert!(scheduler.ticket().is_none());
                None
            }
            "hook-selection" => {
                assert_eq!(row["queued"], false);
                let ticket = scheduler.ticket().unwrap();
                let retry = scheduler
                    .run(
                        &mut view,
                        &ticket,
                        0,
                        GoUnitIdleClock {
                            now_ms: &mut || 4400,
                            time_remaining_ms: Some(&mut || panic!("retry must not start a slice")),
                            input_pending: None,
                        },
                    )
                    .unwrap();
                assert_eq!((retry.target, retry.rounds, retry.published), (45, 0, true));
                let syntax = cpp_syntax_utf16(view.state()).unwrap().unwrap();
                assert_eq!(tokens(syntax.tree()), json!([["RawString", 25, 44]]));
                coverage = Some((45, 46));
                None
            }
            _ => None,
        };
        assert_eq!(
            step.is_some_and(|s| s.published),
            staged.is_some(),
            "{name}"
        );
        coverage = staged.or(coverage);
        assert_eq!(language.prefix(view.state()), coverage, "{name}");
    }
    if go && !stock {
        // A new accepted focus and unread-tail edit spend the bonus without
        // restarting at the start of the file. Keep the live semicolon context
        // after staging inside the string, and finish on exact edited units.
        scheduler.update(&view.set_focus(true).unwrap().unwrap());
        let end = view.state().text().len();
        let edit = view
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: end - 1..end,
                    insert: TextInput::Units(&[0xdc00]),
                }])),
                ..Default::default()
            }])
            .unwrap();
        assert!(edit.doc_changed());
        scheduler.update(&edit);
        let ticket = scheduler.ticket().unwrap();
        let edited = view.state().text().to_units();
        assert_eq!(edited[end - 3..], [0xd800, 0xd83d, 0xdc00]);
        let cold = go_language()
            .parse_job_utf16(edited)
            .advance(end, 1024)
            .unwrap();
        assert!(cold.output.unwrap().complete);
        let finished = scheduler
            .run(&mut view, &ticket, cold.rounds - 1, fixed(&mut || 4400))
            .unwrap();
        assert!(finished.published);
        assert!(finished.rounds < cold.rounds);
        let syntax = go_syntax_utf16(view.state()).unwrap().unwrap();
        assert_eq!((syntax.parsed_to(), syntax.complete()), (end, true));
        assert_eq!(syntax.text(), view.state().text());
    }
}

#[test]
fn pinned_go_worker_clock() {
    replay(
        Language::Go,
        include_str!("fixtures/go_idle_clock.jsonl"),
        false,
    );
}

#[test]
fn installed_go_worker_matches_every_publication_and_pinned_tree_extent() {
    replay(
        Language::Go,
        include_str!("fixtures/go_idle_clock.jsonl"),
        true,
    );
}

#[test]
fn pinned_cpp_worker_clock() {
    replay(
        Language::Cpp,
        include_str!("fixtures/cpp_idle_clock.jsonl"),
        false,
    );
}

#[test]
fn exhaustion_needs_live_work_and_more_than_the_stock_coverage() {
    for language in [Language::Go, Language::Cpp] {
        let (head, line, stock) = match language {
            Language::Go => (
                "package p\n",
                "var n = 1234\n",
                go_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
            ),
            Language::Cpp => (
                "int p;\n",
                "int n = 1234;\n",
                cpp_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
            ),
        };
        let doc = Text::from_units(
            &(head.to_owned() + &line.repeat(300))
                .encode_utf16()
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for rounds in [0, 1] {
            let mut view = editor(
                &doc,
                if rounds == 0 {
                    language.viewport(false)
                } else {
                    stock.clone()
                },
            );
            let mut scheduler = Scheduler::new(language, &view);
            let previous = view.state().clone();
            if rounds == 0 {
                // Warm the live job without staging. A zero-round wake can
                // charge host time but must not publish on exhaustion.
                let ticket = scheduler.ticket().unwrap();
                let warm = scheduler
                    .run(&mut view, &ticket, 6, fixed(&mut || 0))
                    .unwrap();
                assert_eq!((warm.rounds, warm.published), (6, false));
            } else {
                assert_eq!(language.prefix(view.state()).unwrap().0, 3000);
            }
            let ticket = scheduler.ticket().unwrap();
            let mut reads = 0;
            let step = scheduler
                .run(
                    &mut view,
                    &ticket,
                    rounds,
                    fixed(&mut || {
                        reads += 1;
                        if reads <= 2 { 0 } else { 3000 }
                    }),
                )
                .unwrap();
            assert_eq!((step.rounds, step.published), (rounds, false));
            assert!(previous.same_snapshot(view.state()));
            let ticket = scheduler.ticket().unwrap();
            assert_eq!(
                scheduler.run(&mut view, &ticket, 8, fixed(&mut || 3000)),
                None
            );
        }
    }
}

#[test]
fn cpp_clock_wake_keeps_the_direct_unit_recovery_cap() {
    let units: Vec<_> = ("int f() {}\n/* 😀 */\n".to_owned() + &"@".repeat(10_000))
        .encode_utf16()
        .collect();
    let language = cpp_language();
    let limit = language.parse_utf16(&units).unwrap_err();
    assert!(matches!(limit, ParseError::LimitExceeded { .. }));
    let text = Text::from_units(&units).unwrap();
    let mut view = editor(&text, language.viewport_extension_utf16());
    let mut scheduler = CppUnitClockScheduler::new(&view).unwrap();
    assert_eq!(
        scheduler.run_idle(
            &mut view,
            &scheduler.idle_work().unwrap(),
            20_000,
            fixed(&mut || 0)
        ),
        Err(CppUnitViewportError::Parse(limit))
    );
    assert!(cpp_syntax_utf16(view.state()).unwrap().is_none());
}
