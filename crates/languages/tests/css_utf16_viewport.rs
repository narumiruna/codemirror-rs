use std::{
    num::NonZeroUsize,
    ops::Range,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSourceSession, CompletionStatus, completion_sources_at,
};
use codemirror_languages::{
    language::{
        TagModifier,
        css::{
            CssTop, CssUnitClockScheduler, CssUnitIdleClock, CssUnitIdleStep, CssUnitSyntax,
            CssUnitViewport, CssUnitViewportError, css_language, css_syntax_utf16,
            utf16::{css_completion_source, css_completion_support},
        },
        json::json_syntax_utf16,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree,
            select_lr_parent_syntax_utf16, unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::json_language,
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, ChangeSpec, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

include!("support/stylesheet_worker_prefix.rs");

const EDIT_ROUNDS: NonZeroUsize = NonZeroUsize::new(130).unwrap();

macro_rules! value {
    ($value:expr $(, $ty:ty)?) => {
        serde_json::from_value$(::<$ty>)?($value.clone()).unwrap()
    };
}

fn fixture() -> Vec<Value> {
    include_str!("fixtures/css_utf16_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn row<'a>(rows: &'a [Value], step: &str) -> &'a Value {
    rows.iter().find(|row| row["step"] == step).unwrap()
}

fn lines(input: &Value) -> Vec<Vec<u16>> {
    let mut lines: Vec<Vec<u16>> = value!(input["head"]);
    lines.extend(std::iter::repeat_n(
        value!(input["repeat"], Vec<u16>),
        value!(input["count"]),
    ));
    lines.extend(value!(input["tail"], Vec<Vec<u16>>));
    lines
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn tree_rows(tree: &SyntaxTree, marker: &NodeProp<i32>) -> Vec<Value> {
    let mut stack = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            node.range().start,
            node.range().end,
            node.prop(marker)
        ]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn fingerprint(tree: &SyntaxTree) -> Value {
    let rows = tree_rows(tree, &NodeProp::new());
    let hash = serde_json::to_vec(&rows)
        .unwrap()
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    json!([rows.len(), format!("{hash:016x}")])
}

fn state(doc: &Text, at: usize, ext: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(at, at),
        Extension::group([
            StateConfig::default().with_line_separator(&[124]).into(),
            ext,
        ]),
    )
    .unwrap()
}

fn syntax(state: &EditorState) -> Arc<CssUnitSyntax> {
    let syntax = css_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(syntax.text(), state.text());
    let types = syntax.tree().configured_node_types().unwrap();
    for node in syntax.language().node_types() {
        assert!(ptr::eq(node, types.get(node.term()).unwrap()));
    }
    syntax
}

fn compare_tree(syntax: &CssUnitSyntax, expected: &Value) {
    let step = &expected["step"];
    assert_eq!(json!(syntax.parsed_to()), expected["cutoff"], "{step}");
    assert_eq!(
        json!(syntax.tree().root().range().end),
        expected["length"],
        "{step}"
    );
    assert_eq!(json!(syntax.complete()), expected["complete"], "{step}");
    assert_eq!(fingerprint(syntax.tree()), expected["nodes"], "{step}");
}

fn compare_services(state: &EditorState, input: &Value, expected: &Value) {
    let step = &expected["step"];
    let actual_probes = value!(input["completionAt"], [usize; 2]).map(|at| {
        let selected = state
            .update_specs(&[], Some(EditorSelection::single(at, at)))
            .unwrap()
            .state;
        let parent = select_lr_parent_syntax_utf16(&selected)
            .unwrap()
            .map(|plan| {
                let selection = plan.selection.unwrap();
                [selection.main().from(), selection.main().to()]
            });
        let completion = css_completion_source()(state, at, true)
            .unwrap()
            .map(|result| {
                json!([
                    result.from,
                    result
                        .options
                        .iter()
                        .map(|item| &item.label)
                        .collect::<Vec<_>>()
                ])
            });
        json!({"parent": parent, "completion": completion})
    });
    assert_eq!(json!(actual_probes), expected["probes"], "{step}");
    assert_eq!(
        json!(
            value!(input["completionAt"], [usize; 2])
                .map(|at| completion_sources_at(state, at).unwrap().len())
        ),
        expected["sources"],
        "{step}"
    );
    assert_eq!(
        json!(
            value!(input["foldLines"], [usize; 2]).map(|line| foldable(
                state,
                state.text().line(line).unwrap().range
            )
            .map(span))
        ),
        expected["folds"],
        "{step}"
    );
    let ctx = IndentContext::new(state, IndentOptions::default()).unwrap();
    assert_eq!(
        json!(value!(input["indentLines"], [usize; 2]).map(|line| {
            get_indentation(&ctx, state.text().line(line).unwrap().range.start).unwrap()
        })),
        expected["indents"],
        "{step}"
    );
    let [head, tail] = value!(input["bracketsAt"], [usize; 2]);
    let stock = BracketConfig::default();
    let bracket = |at, side, config| {
        match_brackets(state, at, side, config)
            .unwrap()
            .map(|m| (span(m.start), m.end.map(span), m.matched))
    };
    let brackets = [
        bracket(head, Assoc::After, stock),
        bracket(tail, Assoc::After, stock),
        bracket(state.text().len(), Assoc::Before, stock),
        bracket(
            tail,
            Assoc::After,
            BracketConfig {
                max_scan_distance: 1,
                ..stock
            },
        ),
    ];
    assert_eq!(json!(brackets), expected["brackets"], "{step}");
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    let highlights = value!(input["highlightRanges"], [[usize; 2]; 2]).map(|[from, to]| {
        let mut runs: Vec<(usize, usize, String)> = Vec::new();
        for s in snapshot.highlights(from..to).unwrap() {
            let tags = s
                .tags
                .iter()
                .map(|tag| match tag.modifiers() {
                    [] => tag.name(),
                    [TagModifier::Constant] if tag.name() == "className" => "className.constant",
                    _ => panic!("unexpected CSS tag {tag:?}"),
                })
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(last) = runs.last_mut()
                && last.1 == s.range.start
                && last.2 == tags
            {
                last.1 = s.range.end;
            } else {
                runs.push((s.range.start, s.range.end, tags));
            }
        }
        runs
    });
    assert_eq!(json!(highlights), expected["highlights"], "{step}");
}

fn wake(scheduler: &mut CssUnitClockScheduler, view: &mut EditorView) -> CssUnitIdleStep {
    let work = scheduler.idle_work().unwrap();
    let mut now = || 4_000_000;
    let mut remaining = || 100;
    scheduler
        .run_idle(
            view,
            &work,
            10_000,
            CssUnitIdleClock {
                now_ms: &mut now,
                time_remaining_ms: Some(&mut remaining),
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap()
}

fn edit(view: &mut EditorView, change: &Value) -> codemirror_view::view::utf16::ViewUpdate {
    let (from, to, insert): (usize, usize, Vec<u16>) = value!(change);
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: from..to,
            insert: TextInput::Units(&insert),
        }])),
        ..Default::default()
    }])
    .unwrap()
}

fn dispatch_ready(
    view: &mut EditorView,
    worker: &CssUnitViewport,
) -> codemirror_view::view::utf16::ViewUpdate {
    let plan = worker.publication_plan(view.state()).unwrap().unwrap();
    view.dispatch(&[plan.as_spec()]).unwrap()
}

include!("support/stylesheet_clock.rs");

#[test]
fn timed_view_owned_publications() {
    let rows = fixture();
    let input = &rows[1];
    replay_style_clock!(
        css_language(),
        text(&lines(input)),
        input["headChange"][0].as_u64().unwrap() as usize,
        input["tailChange"][0].as_u64().unwrap() as usize,
        "teal",
        css_completion_support(),
        CssUnitClockScheduler,
        CssUnitIdleClock,
        |name: &str, s: &EditorState| {
            let key = match name {
                "timeout" => "timed out initial",
                "cold" => "cold tail edit",
                "warm" => "warm tail edit",
                other => other,
            };
            compare_tree(&syntax(s), row(&rows, key));
        }
    );
}

#[test]
fn stock_bootstrap_edit_and_real_idle_publications() {
    let rows = fixture();
    let input = &rows[1];
    let lines = lines(input);
    let doc = text(&lines);
    let [_, late] = value!(input["completionAt"], [usize; 2]);
    let end: usize = value!(input["viewport"]["to"]);
    let (from, to, insert): (usize, usize, Vec<u16>) = value!(input["headChange"]);
    let filter = StateConfig::default().with_candidate_filter(move |candidate| {
        if !candidate
            .new_doc()?
            .iter_units(from..to)?
            .eq([u16::from(b'y')])
        {
            return Ok(CandidateFilterResult::Keep);
        }
        let mut accepted = candidate.plan().clone();
        accepted.changes = ChangeSet::of(
            candidate.start().text().len(),
            [Change::new(from..to, candidate.start().to_text(&insert)?)],
        )?;
        Ok(CandidateFilterResult::Replace(accepted))
    });
    let retained = state(
        &doc,
        late,
        Extension::group([
            css_language().stock_viewport_extension_utf16(EDIT_ROUNDS),
            css_completion_support(),
            filter.into(),
        ]),
    );
    let initial = syntax(&retained);
    let mut view = EditorView::new(retained.clone());
    view.set_viewport(Viewport::new(&doc, 0..end, [0..20, 30..40]).unwrap())
        .unwrap();
    let mut scheduler = CssUnitClockScheduler::new(&view).unwrap();
    let pinned = row(&rows, "initial");
    compare_tree(&initial, pinned);
    assert_eq!(row(&rows, "timed out initial")["cutoff"], 183);
    assert_eq!(initial.parsed_to(), 3000); // Native bootstrap is not clocked.
    compare_services(&retained, input, pinned);
    assert_eq!(retained.text().to_lines(), lines);
    let worker = CssUnitViewport::default();
    assert!(worker.available(&retained, 3000).unwrap());
    assert!(!worker.available(&retained, 3001).unwrap()); // Root includes the overrun.
    let highlighter = unit_highlight_snapshot(&retained).unwrap().unwrap();
    assert!(highlighter.highlight_context(3000..3001).is_some());
    assert!(highlighter.highlight_context(3001..3002).is_none());

    // The filter substitutes the oracle's `x` for the proposed `y`.
    scheduler
        .update(&edit(&mut view, &json!([from, to, [u16::from(b'y')]])))
        .unwrap();
    let before_idle = view.state().clone();
    let edited = syntax(view.state());
    let mut expected = lines.clone();
    expected[0][4] = u16::from(b'x');
    assert_eq!(view.state().text().to_lines(), expected);
    compare_tree(&edited, row(&rows, "edited"));
    assert_eq!(row(&rows, "unexpired edit")["cutoff"], 3000);
    assert_eq!(edited.parsed_to(), 182); // A coincident cutoff only for the timed edit.
    compare_services(view.state(), input, row(&rows, "edited"));
    for (step, target) in [("idle viewport", end), ("idle EOF", doc.len())] {
        let run = wake(&mut scheduler, &mut view);
        assert!(run.published && run.rounds <= 10_000);
        assert_eq!(run.target, target);
        let pinned = row(&rows, step);
        compare_tree(&syntax(view.state()), pinned);
        compare_services(view.state(), input, pinned);
    }
    assert!(scheduler.idle_work().is_none());
    assert_eq!(view.state().text().to_lines(), expected);
    scheduler
        .update(&edit(&mut view, &input["tailChange"]))
        .unwrap();
    let warm = syntax(view.state());
    assert!(warm.parsed_to() > edited.parsed_to());
    compare_tree(&warm, row(&rows, "published prefix fork"));
    replay_worker_prefix!(
        CssUnitViewport,
        &before_idle,
        view.state(),
        row(&rows, "warm idle EOF")["nodes"]
    );
    assert_eq!(row(&rows, "cold tail edit")["cutoff"], 1078);
    assert_eq!(row(&rows, "warm tail edit")["cutoff"], 7647);
    assert!(wake(&mut scheduler, &mut view).published);
    assert!(wake(&mut scheduler, &mut view).published);
    compare_tree(&syntax(view.state()), row(&rows, "warm idle EOF"));
    assert!(Arc::ptr_eq(&initial, &syntax(&retained)));
}

#[test]
fn publication_uses_accepted_filters_and_does_not_open_completion() {
    let rows = fixture();
    let input = &rows[1];
    let doc = text(&lines(input));
    let [_, at] = value!(input["completionAt"], [usize; 2]);
    let strip = Arc::new(AtomicBool::new(true));
    let assert_candidate = StateConfig::default().with_candidate_filter({
        let strip = strip.clone();
        move |candidate| {
            let proposed = candidate.state()?;
            if candidate.start().text() == proposed.text()
                && !candidate.plan().effects.is_empty()
                && strip.swap(false, Ordering::Relaxed)
            {
                assert!(syntax(proposed).complete());
                return Ok(CandidateFilterResult::Replace(TransactionPlan::new(
                    ChangeSet::of(proposed.text().len(), [])?,
                )));
            }
            Ok(CandidateFilterResult::Keep)
        }
    });
    let mut view = EditorView::new(state(
        &doc,
        at,
        Extension::group([
            css_language().stock_viewport_extension_utf16(EDIT_ROUNDS),
            css_completion_support(),
            assert_candidate.into(),
        ]),
    ));
    let mut worker = CssUnitViewport::default();
    let mut session = CompletionSourceSession::new(view.state(), Default::default(), |a, b| {
        a.label.cmp(b.label)
    })
    .unwrap();
    assert!(session.start_completion(Duration::ZERO));
    assert_eq!(session.status(), CompletionStatus::Pending);
    assert!(session.poll(Duration::from_millis(50)).unwrap());
    assert_eq!(session.status(), CompletionStatus::Inactive); // Source installed, tail not published.
    assert!(
        worker
            .ensure(view.state(), doc.len(), 1)
            .unwrap()
            .1
            .is_none()
    );
    assert!(!worker.available(view.state(), doc.len()).unwrap());
    let (_, ready) = worker.ensure(view.state(), doc.len(), 10_000).unwrap();
    assert!(ready.unwrap().complete());
    assert!(worker.available(view.state(), doc.len()).unwrap());
    let stale = worker.publication_plan(view.state()).unwrap().unwrap();
    assert!(!syntax(view.state()).complete());
    assert!(
        css_completion_source()(view.state(), at, true)
            .unwrap()
            .is_none()
    );
    let stopped = dispatch_ready(&mut view, &worker);
    session
        .update(&stopped.transactions()[0], Duration::from_millis(60))
        .unwrap();
    assert!(!syntax(view.state()).complete());
    let published = dispatch_ready(&mut view, &worker);
    assert!(syntax(view.state()).complete());
    session
        .update(&published.transactions()[0], Duration::from_millis(70))
        .unwrap();
    assert_eq!(session.status(), CompletionStatus::Inactive); // Publication is not a completion trigger.
    assert!(session.start_completion(Duration::from_millis(70)));
    assert!(session.poll(Duration::from_millis(120)).unwrap());
    let ready = session.ready().unwrap();
    assert_eq!(ready.rows().len(), 2);
    assert_eq!(ready.rows()[0].range, at - 3..at);
    assert_eq!(
        ready.rows()[0].item.label,
        "--late".encode_utf16().collect::<Vec<_>>()
    );

    let same_text = view
        .state()
        .update_specs(
            &[ChangeSpec {
                range: 0..doc.len(),
                insert: TextInput::Text(&doc),
            }],
            None,
        )
        .unwrap()
        .state;
    assert_eq!(same_text.text(), &doc);
    let prefix = syntax(&same_text);
    assert!(!prefix.complete());
    assert!(worker.publication_plan(&same_text).unwrap().is_none());
    let replayed = stale.apply(&same_text).unwrap().state;
    assert!(Arc::ptr_eq(&prefix, &syntax(&replayed)));
}

#[test]
fn live_job_reuses_only_a_verified_unread_tail() {
    let rows = fixture();
    let input = &rows[1];
    let doc = text(&lines(input));
    let original = state(
        &doc,
        0,
        css_language().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    for (key, reused) in [("tailChange", 450), ("headChange", 0)] {
        let mut worker = CssUnitViewport::default();
        let (used, ready) = worker.ensure(&original, doc.len(), 450).unwrap();
        assert_eq!(used, 450);
        assert!(ready.is_none());
        let mut view = EditorView::new(original.clone());
        edit(&mut view, &input[key]);
        let (continued, ready) = worker.ensure(view.state(), doc.len(), 10_000).unwrap();
        let (cold, expected) = CssUnitViewport::default()
            .ensure(view.state(), doc.len(), 10_000)
            .unwrap();
        assert_eq!(continued + reused, cold, "{key}");
        assert_eq!(
            fingerprint(ready.unwrap().tree()),
            fingerprint(expected.unwrap().tree())
        );
        let forced = worker.force(view.state(), doc.len(), 0).unwrap().unwrap();
        assert!(syntax(&forced.state).complete());
        assert!(!syntax(view.state()).complete());
    }
}

#[test]
fn configured_styles_and_strict_errors_at_the_live_frontier() {
    let rows = fixture();
    let expected = row(&rows, "configured styles");
    let doc = text(&value!(expected["lines"], Vec<Vec<u16>>));
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
    let marker = NodeProp::new();
    let styles = css_language()
        .configure(Some(CssTop::Styles), Some(true))
        .with_node_props(&[
            marker.add(|node| match node.name() {
                "Styles" => Some(7),
                "ColorLiteral" => Some(8),
                _ => None,
            }),
            LANGUAGE_DATA.add(move |node| node.is("Styles").then(|| Some(alternate.clone()))),
        ]);
    let slot = Compartment::new();
    let viewport = styles.stock_viewport_extension_utf16(EDIT_ROUNDS);
    let configured = state(
        &doc,
        0,
        Extension::group([
            slot.of(viewport.clone()),
            css_completion_support(),
            StateConfig::default()
                .with_candidate_filter(|candidate| {
                    candidate.state()?;
                    Ok(CandidateFilterResult::Keep)
                })
                .into(),
        ]),
    );
    let manual = state(&doc, 0, styles.utf16_extension());
    let initial = syntax(&configured);
    assert!(initial.complete());
    assert_eq!(json!(tree_rows(initial.tree(), &marker)), expected["nodes"]);
    assert_eq!(
        tree_rows(initial.tree(), &marker),
        tree_rows(syntax(&manual).tree(), &marker)
    );
    assert_eq!(
        json!(
            configured
                .language_data_at::<&str>("probe", 1, Assoc::Before)
                .unwrap()
        ),
        expected["probe"]
    );
    assert_eq!(
        json!(completion_sources_at(&configured, 1).unwrap().len()),
        expected["sources"]
    );
    assert!(
        !css_language()
            .is_active_at_utf16(&configured, 4, Assoc::After)
            .unwrap()
    );
    let mut worker = CssUnitViewport::default();
    assert_eq!(worker.ensure(&manual, doc.len(), 10).unwrap().0, 0);
    assert!(!worker.available(&manual, doc.len()).unwrap());
    let append = &[ChangeSpec {
        range: doc.len()..doc.len(),
        insert: TextInput::Units(&[91]),
    }];
    let offset: usize = value!(expected["strictError"]);
    assert!(matches!(manual.update_specs(append, None).unwrap_err(),
        EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. })) if at == offset));
    assert!(matches!(configured.update_specs(append, None).unwrap_err(),
        EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. })) if at == offset));
    let limited = state(
        &doc,
        0,
        slot.of(styles.stock_viewport_extension_utf16(NonZeroUsize::MIN)),
    );
    let invalid = limited
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(append)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let bootstrap = EditorState::new_with_extensions(
        TextInput::Text(invalid.text()),
        EditorSelection::single(0, 0),
        viewport.clone(),
    );
    assert!(
        matches!(bootstrap, Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. }))) if at == offset)
    );
    assert_eq!(invalid.text().len(), doc.len() + 1);
    assert!(
        !css_syntax_utf16(&invalid)
            .unwrap()
            .is_some_and(|tree| tree.complete())
    );
    assert_eq!(
        css_language().find_regions_utf16(&invalid).unwrap(),
        vec![0..invalid.text().len()]
    );
    assert!(
        matches!(worker.ensure(&invalid, invalid.text().len(), 1_000),
        Err(CssUnitViewportError::Parse(ParseError::UnexpectedToken { offset: at, .. })) if at == offset)
    );
    assert!(worker.publication_plan(&invalid).unwrap().is_none());
    let repaired = invalid
        .update_specs(
            &[ChangeSpec {
                range: doc.len()..invalid.text().len(),
                insert: TextInput::Units(&[]),
            }],
            None,
        )
        .unwrap()
        .state;
    assert_eq!(repaired.text(), &doc);
    let repaired = worker
        .force(&repaired, doc.len(), 1_000)
        .unwrap()
        .unwrap()
        .state;
    assert_eq!(
        json!(tree_rows(syntax(&repaired).tree(), &marker)),
        expected["nodes"]
    );
    let json = json_language().utf16_extension();
    let switch = |state: &EditorState, extension| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let other = switch(&invalid, Extension::group([json.clone(), viewport.clone()]));
    assert!(json_syntax_utf16(&other).unwrap().is_some());
    assert!(css_syntax_utf16(&other).unwrap().is_none());
    assert_eq!(
        worker.ensure(&other, other.text().len(), 1_000).unwrap().0,
        0
    );
    let restored = switch(&configured, Extension::group([viewport, json]));
    assert!(Arc::ptr_eq(&initial, &syntax(&restored)));
    let replaced = switch(
        &restored,
        css_language().stock_viewport_extension_utf16(EDIT_ROUNDS),
    );
    assert_eq!(syntax(&replaced).tree().root().name(), "StyleSheet");
    assert!(!Arc::ptr_eq(&initial, &syntax(&replaced)));
}
