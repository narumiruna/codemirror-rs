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
        java::{
            JavaTop, JavaUnitClockScheduler, JavaUnitIdleClock, JavaUnitIdleStep, JavaUnitSyntax,
            JavaUnitViewport, JavaUnitViewportError, java_syntax_utf16,
        },
        lezer::{LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxTree},
    },
    language_data::{JavaLanguage, java_language},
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

fn cases() -> impl Iterator<Item = (JavaLanguage, Vec<Value>)> {
    [
        (JavaTop::Program, "Program"),
        (JavaTop::ClassContent, "ClassContent"),
    ]
    .into_iter()
    .map(|(top, name)| {
        let alternate =
            LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
        let language = java_language()
            .configure(Some(top), None, None)
            .with_node_props(&[
                LANGUAGE_DATA.add(move |row| row.is(name).then(|| Some(alternate.clone())))
            ]);
        let rows = include_str!("fixtures/java_stock_viewport.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|row| row["top"] == name)
            .collect();
        (language, rows)
    })
}

fn step<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter().find(|row| row["step"] == name).unwrap()
}

macro_rules! decode {
    ($value:expr) => {
        serde_json::from_value($value.clone()).unwrap()
    };
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn document(input: &Value, long: bool) -> Text {
    let mut lines: Vec<Vec<u16>> = decode!(input["head"]);
    let repeat: Vec<u16> = decode!(input["repeat"]);
    if long {
        lines.extend(std::iter::repeat_n(repeat, decode!(input["count"])));
        lines.push(decode!(input["tail"]));
    } else {
        lines.push(repeat);
    }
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

fn change(state: &EditorState, range: Range<usize>, units: &[u16]) -> TransactionPlan {
    TransactionPlan::new(
        ChangeSet::of(
            state.text().len(),
            [Change::new(range, Text::from_lines(&[units]).unwrap())],
        )
        .unwrap(),
    )
}

fn fingerprint(tree: &SyntaxTree) -> Value {
    let mut stack = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let r = node.range();
        rows.push(json!([depth, node.term(), node.name(), r.start, r.end]));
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

fn syntax(state: &EditorState) -> Arc<JavaUnitSyntax> {
    let syntax = java_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(syntax.text(), state.text());
    syntax
}

fn prefix(syntax: &JavaUnitSyntax) -> [usize; 2] {
    [syntax.parsed_to(), syntax.tree().root().range().end]
}

fn snapshot(state: &EditorState, split: usize) -> Value {
    let syntax = syntax(state);
    json!({
        "prefix": prefix(&syntax),
        "nodes": fingerprint(syntax.tree()),
        "root": syntax.tree().root().name(),
        "data": state.language_data_at::<&str>("probe", split, Assoc::Before).unwrap(),
        "stockActive": java_language().is_active_at_utf16(state, split, Assoc::Before).unwrap(),
        "done": syntax.complete(),
    })
}

fn compare(state: &EditorState, split: usize, expected: &Value) {
    let actual = snapshot(state, split);
    for (field, value) in actual.as_object().unwrap() {
        assert_eq!(value, &expected[field], "{field}: {expected}");
    }
}

fn wake(scheduler: &mut JavaUnitClockScheduler, view: &mut EditorView) -> JavaUnitIdleStep {
    let work = scheduler.idle_work().unwrap();
    scheduler
        .run_idle(
            view,
            &work,
            ALL_ROUNDS,
            JavaUnitIdleClock {
                now_ms: &mut || 4_000_000,
                time_remaining_ms: Some(&mut || 100),
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap()
}

#[test]
fn initial_edited_and_idle_publications() {
    for (language, rows) in cases() {
        let input = step(&rows, "input");
        let doc = document(input, true);
        let split: usize = decode!(input["split"]);
        let late: usize = decode!(input["late"]);
        let end: usize = decode!(input["viewport"]);
        let stock = java_language().configure(Some(language.top()), None, None);
        let installed = editor(&doc, stock.stock_viewport_extension_utf16(EDIT_ROUNDS));
        let pin = step(&rows, "stock facet");
        compare(&installed, split, pin);
        let comments = installed
            .language_data_at::<CommentTokens>("commentTokens", split, Assoc::Before)
            .unwrap();
        assert_eq!(
            json!(
                comments
                    .iter()
                    .map(|tokens| String::from_utf16(tokens.line.as_ref().unwrap()).unwrap())
                    .collect::<Vec<_>>()
            ),
            pin["comments"]
        );
        assert_eq!(
            language.find_regions_utf16(&installed).unwrap(),
            std::iter::once(0..doc.len()).collect::<Vec<_>>()
        );

        let strip = Arc::new(AtomicBool::new(true));
        let pin = step(&rows, "filtered edit");
        let pin_candidate = pin["candidate"].clone();
        let pin_idle = step(&rows, "filtered idle").clone();
        let filters = StateConfig::default().with_candidate_filter({
            let strip = strip.clone();
            move |candidate| {
                let mut plan = candidate.plan().clone();
                if plan.doc_changed() {
                    let proposed = candidate.state()?;
                    assert_eq!(
                        proposed.text().iter_units(split..split + 1)?.next(),
                        Some(0xde02)
                    );
                    compare(proposed, split, &pin_candidate);
                    plan.changes = change(candidate.start(), split..split + 1, &[0xde01]).changes;
                } else if !plan.effects.is_empty() && strip.load(Relaxed) {
                    compare(candidate.state()?, split, &pin_idle);
                    plan.effects.clear();
                } else {
                    return Ok(CandidateFilterResult::Keep);
                }
                Ok(CandidateFilterResult::Replace(plan))
            }
        });
        let start = editor(
            &doc,
            Extension::group([
                language.stock_viewport_extension_utf16(EDIT_ROUNDS),
                filters.into(),
            ]),
        );
        let initial = syntax(&start);
        assert!(initial.language() == &language);
        compare(&start, split, step(&rows, "initial"));
        let line = doc.line(2).unwrap().range;
        assert_eq!(json!([line.start, line.end]), input["line2"]);
        assert_eq!(
            doc.iter_units(split - 1..split + 2)
                .unwrap()
                .collect::<Vec<_>>(),
            [0xd83d, 0xde00, 13]
        );
        assert!(doc.to_lines()[0].contains(&10)); // LF content, not a stored break.

        let mut view = EditorView::new(start.clone());
        view.set_viewport(Viewport::new(&doc, 0..end, std::iter::once(0..end)).unwrap())
            .unwrap();
        let mut clock = JavaUnitClockScheduler::new(&view).unwrap();
        let stale = clock.idle_work().unwrap();
        let proposed = change(view.state(), split..split + 1, &[0xde02]);
        let accepted = view.dispatch(&[proposed.as_spec()]).unwrap();
        let mut lines = doc.to_lines();
        lines[0][split] = 0xde01;
        assert_eq!(view.state().text().to_lines(), lines);
        compare(view.state(), split, step(&rows, "edit timeout"));
        assert_eq!(
            pin["accepted"]["prefix"],
            step(&rows, "edit unexpired")["prefix"]
        );
        assert!(
            clock
                .run_idle(
                    &mut view,
                    &stale,
                    1,
                    JavaUnitIdleClock {
                        now_ms: &mut || panic!("unobserved revision read the clock"),
                        time_remaining_ms: None,
                        input_pending: None,
                    }
                )
                .unwrap()
                .is_none()
        );
        clock.update(&accepted).unwrap();

        let short_prefix = syntax(view.state());
        let blocked = wake(&mut clock, &mut view);
        assert_eq!(blocked.target, end);
        assert!(!blocked.published && blocked.rounds > 0);
        assert!(Arc::ptr_eq(&short_prefix, &syntax(view.state())));
        assert!(clock.idle_work().is_none());
        strip.store(false, Relaxed);
        let selection = view
            .dispatch(&[TransactionSpec {
                selection: Some(&EditorSelection::single(split, split)),
                ..TransactionSpec::default()
            }])
            .unwrap();
        assert!(Arc::ptr_eq(&short_prefix, &syntax(view.state())));
        clock.update(&selection).unwrap();
        assert_eq!(
            wake(&mut clock, &mut view),
            JavaUnitIdleStep {
                target: end,
                rounds: 0,
                published: true
            }
        );
        compare(view.state(), split, step(&rows, "filtered idle"));
        let done = wake(&mut clock, &mut view);
        assert!(done.published && done.rounds > 0);
        assert_eq!(done.target, doc.len());
        compare(view.state(), split, step(&rows, "idle EOF"));
        assert!(clock.idle_work().is_none());
        assert!(Arc::ptr_eq(&initial, &syntax(&start)));

        let full = view.state();
        let before_tail = editor(
            full.text(),
            language.stock_viewport_extension_utf16(EDIT_ROUNDS),
        );
        let tail = change(
            full,
            late..late + 4,
            &"renamed".encode_utf16().collect::<Vec<_>>(),
        );
        let warm = tail.clone().apply(full).unwrap().state;
        let cold = tail.apply(&before_tail).unwrap().state;
        assert_eq!(snapshot(&warm, split), snapshot(&cold, split));
        assert_eq!(prefix(&syntax(&warm)), prefix(&short_prefix));
        let fragments = step(&rows, "fragments");
        assert_eq!(fragments["shared"], true);
        let fresh = JavaUnitViewport::default()
            .ensure(&warm, warm.text().len(), ALL_ROUNDS)
            .unwrap()
            .1
            .unwrap();
        assert_eq!(fingerprint(fresh.tree()), fragments["freshEOF"]);
        let pin_warm: [usize; 2] = decode!(fragments["full"]);
        let pin_bootstrap: [usize; 2] = decode!(fragments["bootstrapOnly"]);
        assert!(pin_warm[0] > pin_bootstrap[0] && pin_bootstrap[0] > short_prefix.parsed_to());
        eprintln!(
            "{:?}: initial pin timeout {} / native {:?}; early edit pin unexpired {} / pin timed {} / native {:?}; tail pin bootstrap {} / pin full {} / native {:?}",
            language.top(),
            step(&rows, "initial timeout")["prefix"],
            prefix(&initial),
            step(&rows, "edit unexpired")["prefix"],
            step(&rows, "edit timeout")["prefix"],
            prefix(&short_prefix),
            fragments["bootstrapOnly"],
            fragments["full"],
            prefix(&syntax(&warm))
        );
    }
}

#[test]
fn private_publications_and_unread_work_are_revision_bound() {
    for (language, rows) in cases() {
        let input = step(&rows, "input");
        let doc = document(input, true);
        let split: usize = decode!(input["split"]);
        let late: usize = decode!(input["late"]);
        let slot = Compartment::new();
        let start = editor(
            &doc,
            slot.of(language.stock_viewport_extension_utf16(EDIT_ROUNDS)),
        );
        let start = change(&start, split..split + 1, &[0xde01])
            .apply(&start)
            .unwrap()
            .state;
        let initial = editor(
            start.text(),
            slot.of(language.stock_viewport_extension_utf16(EDIT_ROUNDS)),
        );
        let old = syntax(&initial);
        let mut worker = JavaUnitViewport::default();
        assert!(worker.available(&initial, 3000).unwrap());
        assert!(!worker.available(&initial, 3001).unwrap()); // Tree ends at 3001.
        let ready = worker
            .ensure(&initial, doc.len(), ALL_ROUNDS)
            .unwrap()
            .1
            .unwrap();
        let pin = step(&rows, "manual");
        assert_eq!(json!(prefix(&ready)[1]), pin["privateLength"]);
        assert_eq!(json!(prefix(&old)[1]), pin["publishedLength"]);
        assert!(worker.available(&initial, doc.len()).unwrap());
        assert!(Arc::ptr_eq(&old, &syntax(&initial)));
        let publication = worker.publication_plan(&initial).unwrap().unwrap();
        let adopted = worker.force(&initial, doc.len(), 0).unwrap().unwrap().state;
        assert!(Arc::ptr_eq(&ready, &syntax(&adopted)));
        assert!(worker.publication_plan(&adopted).unwrap().is_none());

        let unit = initial
            .text()
            .iter_units(split..split + 1)
            .unwrap()
            .next()
            .unwrap();
        let same_text = change(&initial, split..split + 1, &[unit])
            .apply(&initial)
            .unwrap()
            .state;
        assert_eq!(same_text.text(), initial.text());
        let replace = |extension| {
            let mut plan = TransactionPlan::new(ChangeSet::of(doc.len(), []).unwrap());
            plan.effects.push(slot.reconfigure(extension));
            plan.apply(&initial).unwrap().state
        };
        let other = if language.top() == JavaTop::Program {
            JavaTop::ClassContent
        } else {
            JavaTop::Program
        };
        let switched = replace(
            language
                .configure(Some(other), None, None)
                .stock_viewport_extension_utf16(EDIT_ROUNDS),
        );
        assert_eq!(syntax(&switched).language().top(), other);
        for state in [same_text, switched] {
            let before = syntax(&state);
            assert!(!worker.available(&state, doc.len()).unwrap());
            assert!(worker.publication_plan(&state).unwrap().is_none());
            assert!(Arc::ptr_eq(
                &before,
                &syntax(&publication.clone().apply(&state).unwrap().state)
            ));
        }
        for extension in [language.viewport_extension_utf16(), Extension::default()] {
            let state = replace(extension);
            let state = publication.clone().apply(&state).unwrap().state;
            assert!(java_syntax_utf16(&state).unwrap().is_none());
        }
        for (at, unit, retained) in [(late, u16::from(b'T'), 450), (split, 0xde02, 0)] {
            let mut live = JavaUnitViewport::default();
            let (used, pending) = live.ensure(&start, doc.len(), 450).unwrap();
            assert_eq!(used, 450);
            assert!(pending.is_none());
            let next = change(&start, at..at + 1, &[unit])
                .apply(&start)
                .unwrap()
                .state;
            let (warm, reused) = live.ensure(&next, doc.len(), ALL_ROUNDS).unwrap();
            let (cold, fresh) = JavaUnitViewport::default()
                .ensure(&next, doc.len(), ALL_ROUNDS)
                .unwrap();
            assert_eq!(warm + retained, cold);
            assert_eq!(
                fingerprint(reused.unwrap().tree()),
                fingerprint(fresh.unwrap().tree())
            );
        }
    }
}

#[test]
fn strict_viewport_errors_leave_the_original_units_in_state() {
    for (language, rows) in cases() {
        let input = step(&rows, "input");
        let pin = step(&rows, "strict");
        let doc = document(input, false);
        let split: usize = decode!(input["split"]);
        let strict = language.configure(None, Some(true), None);
        let valid = editor(&doc, strict.stock_viewport_extension_utf16(EDIT_ROUNDS));
        compare(&valid, split, &pin["valid"]);
        let at: usize = decode!(pin["badAt"]);
        let unit: u16 = decode!(pin["badUnit"]);
        let offset: usize = decode!(pin["offset"]);
        let bad = change(&valid, at..at, &[unit]);
        let direct = editor(&doc, strict.utf16_extension());
        assert!(
            matches!(bad.clone().apply(&direct), Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: pos, .. }))) if pos == offset)
        );
        let invalid = bad.apply(&valid).unwrap().state;
        assert!(java_syntax_utf16(&invalid).unwrap().is_none());
        assert!(
            invalid
                .language_data_at::<&str>("probe", split, Assoc::Before)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            invalid.text().iter_units(at..at + 1).unwrap().next(),
            Some(unit)
        );
        let installed = editor(
            invalid.text(),
            strict.stock_viewport_extension_utf16(EDIT_ROUNDS),
        );
        assert!(java_syntax_utf16(&installed).unwrap().is_none());
        let mut worker = JavaUnitViewport::default();
        let err = worker
            .ensure(&invalid, invalid.text().len(), ALL_ROUNDS)
            .err()
            .unwrap();
        assert!(
            matches!(err, JavaUnitViewportError::Parse(ParseError::UnexpectedToken { offset: pos, .. }) if pos == offset)
        );
        assert_eq!(
            worker.ensure(&invalid, invalid.text().len(), 0).err(),
            Some(err)
        );
        assert!(worker.publication_plan(&invalid).unwrap().is_none());
        let fixed = change(&invalid, at..at + 1, &[])
            .apply(&invalid)
            .unwrap()
            .state;
        assert_eq!(fixed.text(), &doc);
        compare(&fixed, split, &pin["valid"]);
    }
}
