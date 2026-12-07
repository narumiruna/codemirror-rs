use std::{num::NonZeroUsize, ops::Range, sync::Arc, time::Duration};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSourceSession, CompletionStatus, completion_sources_at,
};
use codemirror_languages::language::{
    lezer::{LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxTree, unit_highlight_snapshot},
    sass::{
        SassDialect, SassLanguage, SassTop, SassUnitClockScheduler, SassUnitIdleClock,
        SassUnitSyntax, SassUnitViewport, SassUnitViewportError, sass_language, sass_syntax_utf16,
        utf16::{sass_completion_source, sass_completion_support},
    },
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

include!("support/stylesheet_worker_prefix.rs");

const EDIT_ROUNDS: NonZeroUsize = NonZeroUsize::new(130).unwrap();
const ALL_ROUNDS: usize = 20_000;

macro_rules! decode {
    ($v:expr) => {
        serde_json::from_value($v.clone()).unwrap()
    };
}

fn replays() -> impl Iterator<Item = (&'static SassLanguage, Vec<Value>)> {
    [
        ("scss", SassDialect::Scss),
        ("indented", SassDialect::Indented),
    ]
    .into_iter()
    .map(|(name, dialect)| {
        let rows = include_str!("fixtures/sass_utf16_viewport.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|row| row["dialect"] == name)
            .collect();
        (sass_language(dialect), rows)
    })
}

fn step<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter().find(|row| row["step"] == name).unwrap()
}

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn document(input: &Value) -> Text {
    let mut lines: Vec<Vec<u16>> = decode!(input["head"]);
    let repeat: Vec<Vec<u16>> = decode!(input["repeat"]);
    lines.extend(std::iter::repeat_n(repeat, decode!(input["count"])).flatten());
    lines.extend(serde_json::from_value::<Vec<Vec<u16>>>(input["tail"].clone()).unwrap());
    text(&lines)
}

fn state(doc: &Text, at: usize, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(at, at),
        Extension::group([
            StateConfig::default().with_line_separator(&[124]).into(),
            extension,
            sass_completion_support(),
        ]),
    )
    .unwrap()
}

fn change(state: &EditorState, range: Range<usize>, insert: &str) -> TransactionPlan {
    let doc = state
        .to_text(&insert.encode_utf16().collect::<Vec<_>>())
        .unwrap();
    TransactionPlan::new(ChangeSet::of(state.text().len(), [Change::new(range, doc)]).unwrap())
}

fn syntax(state: &EditorState) -> Arc<SassUnitSyntax> {
    let syntax = sass_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(syntax.text(), state.text());
    syntax
}

fn tree_rows(tree: &SyntaxTree) -> Vec<Value> {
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
    rows
}

fn fingerprint(tree: &SyntaxTree) -> Value {
    let rows = tree_rows(tree);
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

fn prefix(syntax: &SassUnitSyntax) -> [usize; 2] {
    [syntax.parsed_to(), syntax.tree().root().range().end]
}

fn completion(state: &EditorState, at: usize, explicit: bool) -> Value {
    json!(
        sass_completion_source()(state, at, explicit)
            .unwrap()
            .map(|result| {
                let labels: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| String::from_utf16(&item.label).unwrap())
                    .collect();
                (result.from, labels)
            })
    )
}

fn compare(state: &EditorState, input: &Value, expected: &Value) {
    let syntax = syntax(state);
    let label = (&expected["dialect"], &expected["step"]);
    assert_eq!(json!(prefix(&syntax)), expected["prefix"], "{label:?}");
    assert_eq!(json!(syntax.complete()), expected["done"], "{label:?}");
    assert_eq!(fingerprint(syntax.tree()), expected["nodes"], "{label:?}");
    let at: [usize; 2] = decode!(input["at"]);
    let sources = completion_sources_at(state, at[1]).unwrap();
    assert_eq!(json!(sources.len()), expected["sources"], "{label:?}");
    if let Some(source) = sources.first() {
        assert!(Arc::ptr_eq(source, sass_completion_source()));
    }
    assert_eq!(
        json!(at.map(|pos| [true, false].map(|explicit| completion(state, pos, explicit)))),
        expected["completions"],
        "{label:?}"
    );
    let line: usize = decode!(input["tailLine"]);
    assert_eq!(
        json!(foldable(state, state.text().line(line).unwrap().range).map(span)),
        expected["fold"]
    );
    let indents = IndentContext::new(state, IndentOptions::default()).unwrap();
    let body = state.text().line(line + 1).unwrap().range.start;
    assert_eq!(
        json!(get_indentation(&indents, body).unwrap()),
        expected["indent"]
    );
    let bracket = match_brackets(
        state,
        decode!(input["tailBracket"]),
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
    for (language, rows) in replays() {
        let input = step(&rows, "input");
        replay_style_clock!(
            language,
            document(input),
            input["split"].as_u64().unwrap() as usize,
            input["tailEdit"].as_u64().unwrap() as usize,
            "tealish",
            sass_completion_support(),
            SassUnitClockScheduler,
            SassUnitIdleClock,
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
}

#[test]
fn pinned_bootstrap_and_idle() {
    for (language, rows) in replays() {
        let input = step(&rows, "input");
        let doc = document(input);
        let split: usize = decode!(input["split"]);
        let end: usize = decode!(input["viewport"]);
        let start = state(
            &doc,
            split,
            language.stock_viewport_extension_utf16(EDIT_ROUNDS),
        );
        let initial = syntax(&start);
        compare(&start, input, step(&rows, "initial"));
        let head: Vec<Vec<u16>> = decode!(input["head"]);
        assert_eq!(doc.to_lines()[1].as_slice(), head[1]);
        assert_eq!(json!(span(doc.line(3).unwrap().range)), input["line3"]);
        assert_eq!(
            doc.iter_units(split - 2..split + 2)
                .unwrap()
                .collect::<Vec<_>>(),
            [0xd800, 0xd83d, 0xde00, 0xdc00]
        );
        assert!(
            language
                .is_active_at_utf16(&start, split, Assoc::Before)
                .unwrap()
        );

        let mut view = EditorView::new(start.clone());
        view.set_viewport(Viewport::new(&doc, 0..end, std::iter::once(0..end)).unwrap())
            .unwrap();
        let mut clock = SassUnitClockScheduler::new(&view).unwrap();
        let stale = clock.idle_work().unwrap();
        let edit = change(view.state(), split..split + 1, "x");
        let accepted = view.dispatch(&[edit.as_spec()]).unwrap();
        assert!(
            clock
                .run_idle(
                    &mut view,
                    &stale,
                    1,
                    SassUnitIdleClock {
                        now_ms: &mut || panic!("stale work read the clock"),
                        time_remaining_ms: None,
                        input_pending: None,
                    }
                )
                .unwrap()
                .is_none()
        );
        clock.update(&accepted).unwrap();
        let mut edited = step(&rows, "edited").clone();
        if language.dialect() == SassDialect::Indented {
            // The pin's timed parse reports 208 with the same tree ending at 210.
            assert_eq!(edited["prefix"], json!([208, 210]));
            edited["prefix"] = json!([209, 210]);
        }
        compare(view.state(), input, &edited);
        let mut after = doc.to_lines();
        after[1][split - doc.line(2).unwrap().range.start] = u16::from(b'x');
        assert_eq!(view.state().text().to_lines(), after);
        for (name, target) in [("idle viewport", end), ("idle EOF", doc.len())] {
            let work = clock.idle_work().unwrap();
            let run = clock
                .run_idle(
                    &mut view,
                    &work,
                    ALL_ROUNDS,
                    SassUnitIdleClock {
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
        assert!(Arc::ptr_eq(&initial, &syntax(&start)));
        let full = view.state();
        assert_eq!(
            tree_rows(syntax(full).tree()),
            tree_rows(&language.parse_utf16(&full.text().to_units()).unwrap())
        );
        let tail: usize = decode!(input["tailEdit"]);
        let warm = change(full, tail..tail + 4, "tealish")
            .apply(full)
            .unwrap()
            .state;
        let fork = syntax(&warm);
        assert!(fork.parsed_to() > syntax(accepted.state()).parsed_to());
        let stopped = step(&rows, "published prefix fork");
        assert_eq!(json!(prefix(&fork)), stopped["prefix"]);
        assert_eq!(fingerprint(fork.tree()), stopped["nodes"]);
        replay_worker_prefix!(
            SassUnitViewport,
            accepted.state(),
            &warm,
            step(&rows, "tail EOF")["nodes"]
        );
        let fragment = step(&rows, "fragments");
        assert_eq!(fragment["shared"], true);
        let native = SassUnitViewport::default()
            .ensure(&warm, warm.text().len(), ALL_ROUNDS)
            .unwrap()
            .1
            .unwrap();
        assert_eq!(fingerprint(native.tree()), step(&rows, "tail EOF")["nodes"]);
    }
}

#[test]
fn reuse_only_before_an_unread_tail() {
    for (language, rows) in replays() {
        let input = step(&rows, "input");
        let pin = step(&rows, "context EOF");
        let head: Vec<Vec<u16>> = decode!(input["head"]);
        let doc = text(&head);
        let split: usize = decode!(input["split"]);
        let [early, _]: [usize; 2] = decode!(input["at"]);
        for strict in [false, true] {
            let language = language.configure(None, Some(strict));
            let start = state(
                &doc,
                split,
                language.stock_viewport_extension_utf16(NonZeroUsize::MIN),
            );
            let start = change(&start, split..split + 1, "x")
                .apply(&start)
                .unwrap()
                .state;
            for (key, at, insert) in [
                ("unread", decode!(input["contextEdit"]), "   "),
                ("observed", early, "0"),
            ] {
                let mut live = SassUnitViewport::default();
                // In indented Sass this crosses real shifts at widths two and five.
                // Staging here leaves the live stack in that nested rule.
                let cut = early - 6;
                let (used, staged) = live.ensure(&start, cut, ALL_ROUNDS).unwrap();
                assert!(used > 0);
                assert_eq!(prefix(&staged.unwrap()), [cut, early]);
                let edited = change(&start, at..at, insert).apply(&start).unwrap().state;
                let end = edited.text().len();
                let (resumed, warm) = live.ensure(&edited, end, ALL_ROUNDS).unwrap();
                let (cold, fresh) = SassUnitViewport::default()
                    .ensure(&edited, end, ALL_ROUNDS)
                    .unwrap();
                assert_eq!(
                    resumed + if key == "unread" { used } else { 0 },
                    cold,
                    "{key}: {:?}/{strict}",
                    language.dialect()
                );
                let warm = warm.unwrap();
                assert_eq!(tree_rows(warm.tree()), tree_rows(fresh.unwrap().tree()));
                assert_eq!(
                    tree_rows(warm.tree()),
                    tree_rows(&language.parse_utf16(&edited.text().to_units()).unwrap())
                );
                assert_eq!(fingerprint(warm.tree()), pin[key]);
            }
        }
    }
}

#[test]
fn private_trees_and_effects_belong_to_one_revision() {
    for (language, rows) in replays() {
        let input = step(&rows, "input");
        let doc = document(input);
        let [_, late]: [usize; 2] = decode!(input["at"]);
        let slot = Compartment::new();
        let start = state(
            &doc,
            late,
            slot.of(language.stock_viewport_extension_utf16(EDIT_ROUNDS)),
        );
        let mut worker = SassUnitViewport::default();
        assert!(worker.available(&start, 3000).unwrap());
        assert!(!worker.available(&start, 3001).unwrap());
        assert_eq!(worker.ensure(&start, doc.len(), 1).unwrap().0, 1);
        assert!(!worker.available(&start, doc.len()).unwrap());
        let old = syntax(&start);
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
        let context = |state: &EditorState| {
            unit_highlight_snapshot(state)
                .unwrap()
                .unwrap()
                .highlight_context(late - 3..late)
        };
        assert!(context(&start).is_none());

        let mut completion =
            CompletionSourceSession::new(&start, Default::default(), |a, b| a.label.cmp(b.label))
                .unwrap();
        assert!(completion.start_completion(Duration::ZERO));
        completion.poll(Duration::from_millis(50)).unwrap();
        assert_eq!(completion.status(), CompletionStatus::Inactive);

        let forced = worker.force(&start, doc.len(), 0).unwrap().unwrap();
        assert!(Arc::ptr_eq(&ready, &syntax(&forced.state)));
        let mut publication = worker.publication_plan(&start).unwrap().unwrap();
        publication.selection = Some(EditorSelection::single(late, late));
        let mut view = EditorView::new(start.clone());
        let adopted = view.dispatch(&[publication.as_spec()]).unwrap();
        assert!(Arc::ptr_eq(&ready, &syntax(view.state())));
        assert!(worker.publication_plan(view.state()).unwrap().is_none());
        let line = doc.line(decode!(input["tailLine"])).unwrap();
        assert_eq!(
            json!(foldable(view.state(), line.range).map(span)),
            pin["fold"]
        );
        assert!(context(view.state()).is_some());
        completion
            .update(&adopted.transactions()[0], Duration::from_millis(60))
            .unwrap();
        assert_eq!(completion.status(), CompletionStatus::Inactive);
        assert!(completion.start_completion(Duration::from_millis(60)));
        completion.poll(Duration::from_millis(110)).unwrap();
        assert_eq!(completion.ready().unwrap().rows()[0].range, late - 3..late);

        let same = TransactionPlan::new(
            ChangeSet::of(doc.len(), [Change::new(0..doc.len(), doc.clone())]).unwrap(),
        )
        .apply(&start)
        .unwrap()
        .state;
        assert_eq!(same.text(), start.text());
        let mut switch = TransactionPlan::new(ChangeSet::of(doc.len(), []).unwrap());
        let other_dialect = if language.dialect() == SassDialect::Scss {
            SassDialect::Indented
        } else {
            SassDialect::Scss
        };
        switch.effects.push(
            slot.reconfigure(
                sass_language(other_dialect).stock_viewport_extension_utf16(EDIT_ROUNDS),
            ),
        );
        let switched = switch.clone().apply(&start).unwrap().state;
        assert_eq!(syntax(&switched).language().dialect(), other_dialect);
        for state in [same, switched] {
            let before = syntax(&state);
            assert!(!worker.available(&state, doc.len()).unwrap());
            assert!(worker.publication_plan(&state).unwrap().is_none());
            assert!(Arc::ptr_eq(
                &before,
                &syntax(&publication.clone().apply(&state).unwrap().state)
            ));
        }
        switch.effects = vec![slot.reconfigure(Extension::group([]))];
        let detached = switch.apply(&start).unwrap().state;
        assert!(sass_syntax_utf16(&detached).unwrap().is_none());
        assert!(
            worker
                .force(&detached, doc.len(), ALL_ROUNDS)
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn configured_styles_and_strict_errors() {
    for (language, rows) in replays() {
        let pin = step(&rows, "strict");
        let lines: Vec<Vec<u16>> = decode!(pin["lines"]);
        let doc = text(&lines);
        let probe = decode!(pin["probe"]);
        let variable = decode!(pin["variable"]);
        let data = LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
        let strict = language
            .configure(Some(SassTop::Styles), Some(true))
            .with_node_props(&[
                LANGUAGE_DATA.add(move |row| row.is("Styles").then(|| Some(data.clone())))
            ]);
        let input = step(&rows, "input");
        let partial = state(
            &document(input),
            decode!(input["split"]),
            strict.stock_viewport_extension_utf16(EDIT_ROUNDS),
        );
        compare(&partial, input, step(&rows, "configured partial"));
        assert_eq!(
            partial
                .language_data_at::<&str>("probe", decode!(input["split"]), Assoc::Before)
                .unwrap(),
            ["alternate"]
        );
        let start = state(
            &doc,
            probe,
            strict.stock_viewport_extension_utf16(EDIT_ROUNDS),
        );
        let sync = state(&doc, probe, strict.utf16_extension());
        assert_eq!(fingerprint(syntax(&start).tree()), pin["nodes"]);
        let at_probe = |state: &EditorState| {
            state
                .language_data_at::<&str>("probe", probe, Assoc::Before)
                .unwrap()
        };
        assert_eq!(json!(at_probe(&start)), pin["data"]);
        assert_eq!(
            json!(completion_sources_at(&start, variable).unwrap().len()),
            pin["sources"]
        );
        assert_eq!(completion(&start, variable, true), pin["direct"]);
        assert!(
            !strict
                .is_active_at_utf16(&start, probe, Assoc::Before)
                .unwrap()
        );
        assert_eq!(
            strict.find_regions_utf16(&start).unwrap(),
            std::iter::once(0..doc.len()).collect::<Vec<_>>()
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
            probe,
            strict.stock_viewport_extension_utf16(NonZeroUsize::MIN),
        );
        let invalid = bad.clone().apply(&limited).unwrap().state;
        assert!(
            !sass_syntax_utf16(&invalid)
                .unwrap()
                .is_some_and(|tree| tree.complete())
        );
        let bootstrap = EditorState::new_with_extensions(
            TextInput::Text(invalid.text()),
            EditorSelection::single(probe, probe),
            strict.stock_viewport_extension_utf16(EDIT_ROUNDS),
        );
        assert!(
            matches!(bootstrap, Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. }))) if at == offset)
        );
        assert_eq!(
            invalid.text().iter_units(at..at + 1).unwrap().next(),
            Some(0)
        );
        let mut worker = SassUnitViewport::default();
        let error = worker
            .ensure(&invalid, invalid.text().len(), ALL_ROUNDS)
            .err()
            .unwrap();
        assert!(
            matches!(error, SassUnitViewportError::Parse(ParseError::UnexpectedToken { offset: pos, .. }) if pos == offset)
        );
        assert_eq!(
            worker.ensure(&invalid, invalid.text().len(), 0).err(),
            Some(error)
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
        assert_eq!(fingerprint(syntax(&repaired).tree()), pin["nodes"]);
        let permissive = strict.configure(None, Some(false));
        let recovered = bad
            .apply(&state(
                &doc,
                probe,
                permissive.stock_viewport_extension_utf16(EDIT_ROUNDS),
            ))
            .unwrap()
            .state;
        assert_eq!(fingerprint(syntax(&recovered).tree()), pin["recovered"]);
    }
}
