use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use codemirror_autocomplete::brackets::utf16::{
    close_brackets, close_brackets_enabled, insert_bracket,
};
use codemirror_commands::utf16::insert_newline_and_indent;
use codemirror_languages::{
    language::{
        TagModifier,
        cpp::{
            CppParseStep, CppUnitParseJob, CppUnitViewport, CppUnitViewportError, cpp_syntax_utf16,
        },
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree, unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, foldable, get_indentation, match_brackets,
            syntax_bracket_gap,
        },
    },
    language_data::{NativeLanguage, cpp_language, json_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData, Transaction as ByteTransaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        StateField, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn records(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/cpp_unit_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().unwrap().iter()
}

fn rows(tree: &SyntaxTree) -> Value {
    assert!(!tree.has_incremental_state());
    let mut entries = Vec::new();
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        entries.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error()
        ]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(entries)
}

fn finish(job: &mut CppUnitParseJob, upto: usize) -> Result<CppParseStep, ParseError> {
    for _ in 0..1024 {
        let step = job.advance(upto, 1)?;
        assert!(step.rounds <= 1);
        if step.output.is_some() {
            return Ok(step);
        }
        assert_eq!((step.rounds, step.output_work), (1, 0));
    }
    panic!("did not reach cutoff {upto}");
}

fn outcome(result: Result<CppParseStep, ParseError>, upto: usize, len: usize) -> Value {
    match result {
        Ok(step) => {
            let out = step.output.unwrap();
            if !out.complete {
                assert!(step.output_work > 0);
            }
            assert_eq!(out.language(), NativeLanguage::Cpp);
            assert_eq!(out.parsed_to, upto);
            assert_eq!(out.complete, upto == len);
            json!({"nodes": rows(&out.tree)})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected parse error: {error}"),
    }
}

#[test]
fn cold_and_resumed_jobs_match_direct_pinned_cutoffs() {
    for row in records("job") {
        let language = cpp_language().configure(row["strict"].as_bool(), None);
        let source: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let len = source.len();
        let mut job = language.parse_job_utf16(source.clone());
        let idle = job.advance(0, 0).unwrap();
        assert_eq!((idle.rounds, idle.output_work), (0, 0));
        assert!(idle.output.is_none());
        for stage in values(&row["stages"]) {
            let upto = at(&stage[0]);
            let requested = if upto == len { usize::MAX } else { upto };
            let cold = language
                .parse_job_utf16(source.clone())
                .advance(requested, 1024);
            assert_eq!(
                outcome(cold, upto, len),
                stage[1],
                "cold {}:{upto}",
                row["name"]
            );
            assert_eq!(
                outcome(finish(&mut job, requested), upto, len),
                stage[1],
                "warm {}:{upto}",
                row["name"]
            );
            if upto < len && stage[1].get("nodes").is_some() {
                let restaged = job.advance(upto, 0).unwrap();
                assert_eq!(restaged.rounds, 0);
                assert_eq!(outcome(Ok(restaged), upto, len), stage[1]);
            }
        }
        assert!(!job.rebind_unread_tail(source, 0));
        assert!(job.advance(len, 10).unwrap().output.is_none());
    }
}

#[test]
fn recovery_keeps_the_direct_unit_work_limit() {
    let source: Vec<_> = format!("int f() {{}}\n/* 😀 */\n{}", "@".repeat(10_000))
        .encode_utf16()
        .collect();
    let language = cpp_language();
    let error = language.parse_utf16(&source).unwrap_err();
    assert!(matches!(error, ParseError::LimitExceeded { .. }));
    let mut job = language.parse_job_utf16(source.clone());
    let staged = finish(&mut job, 9).unwrap().output.unwrap();
    assert_eq!(staged.parsed_to, 9);
    assert!(!staged.complete);
    assert_eq!(job.advance(source.len(), 20_000).unwrap_err(), error);
    assert!(job.advance(source.len(), 1).unwrap().output.is_none());
}

fn editor(row: &Value, extension: Extension) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(&[58, 58]).into(),
            extension,
        ]),
    )
    .unwrap()
}

fn replace(state: &EditorState, range: Range<usize>, units: &[u16]) -> ChangeSet {
    ChangeSet::of(
        state.text().len(),
        [Change::new(range, Text::from_lines(&[units]).unwrap())],
    )
    .unwrap()
}

fn edit(state: &EditorState, row: &Value) -> ChangeSet {
    let (from, to, units): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    replace(state, from..to, &units)
}

fn select(state: &EditorState, pos: usize) -> EditorState {
    state
        .update(
            &ChangeSet::of(state.text().len(), []).unwrap(),
            Some(EditorSelection::single(pos, pos)),
        )
        .unwrap()
        .state
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn input(plan: Option<TransactionPlan>) -> Value {
    plan.map_or(Value::Null, |p| {
        let changes: Value = serde_json::from_str(&p.changes.to_json()).unwrap();
        json!([changes, p.selection.unwrap().main().head()])
    })
}

fn snapshot(state: &EditorState, row: &Value) -> Value {
    let line = state.text().line(2).unwrap().range;
    let context = IndentContext::new(state, Default::default()).unwrap();
    let indent: Vec<_> = values(&row["probes"])
        .map(at)
        .map(|pos| get_indentation(&context, pos).unwrap())
        .collect();
    let quotes: Vec<_> = values(&row["quoteProbes"])
        .map(at)
        .map(|pos| input(insert_bracket(&select(state, pos), &[34]).unwrap()))
        .collect();
    let bracket = match_brackets(
        state,
        at(&row["bracket"]),
        Assoc::After,
        BracketConfig::default(),
    )
    .unwrap()
    .map(|hit| (span(hit.start), hit.end.map(span), hit.matched));
    let mut highlights: Vec<(usize, usize, &str)> = Vec::new();
    if let Some(snapshot) = unit_highlight_snapshot(state).unwrap() {
        for styled in snapshot.highlights(0..state.text().len()).unwrap() {
            let name = styled.tags.iter().find_map(|tag| match tag.name() {
                "blockComment" => Some("blockComment"),
                "string" if tag.modifiers().contains(&TagModifier::Special) => {
                    Some("special string")
                }
                "string" => Some("string"),
                _ => None,
            });
            if let Some(name) = name {
                if let Some((_, end, _)) = highlights
                    .last_mut()
                    .filter(|(_, end, style)| *end == styled.range.start && *style == name)
                {
                    *end = styled.range.end;
                } else {
                    highlights.push((styled.range.start, styled.range.end, name));
                }
            }
        }
    }
    json!({
        "rows": cpp_syntax_utf16(state).unwrap().map_or_else(|| json!([]), |s| rows(s.tree())),
        "fold": foldable(state, line).map(span), "indent": indent, "bracket": bracket, "quotes": quotes,
        "highlights": highlights, "enter": input(insert_newline_and_indent(&select(state, at(&row["gap"]))).unwrap()),
    })
}

fn force(worker: &mut CppUnitViewport, state: &EditorState, upto: usize) -> EditorState {
    worker.force(state, upto, 1024).unwrap().unwrap().state
}

#[test]
fn pinned_editor_services_see_only_published_trees() {
    let row = records("editor").next().unwrap();
    let cpp = cpp_language();
    let viewport = cpp.viewport_extension_utf16();
    assert!(!close_brackets_enabled(&editor(&row, viewport.clone())).unwrap());
    let state = editor(&row, Extension::group([viewport, close_brackets()]));
    let len = state.text().len();
    let split = at(&row["split"]);
    let gap = at(&row["gap"]);
    assert_eq!(state.text().to_units()[split], 0xde00);
    assert_eq!(snapshot(&state, &row), row["before"]);

    let mut worker = CppUnitViewport::default();
    let (rounds, out) = worker.ensure(&state, len + 1, 100).unwrap();
    assert_eq!(rounds, 0);
    assert!(out.is_none());
    assert!(worker.ensure(&state, len, 1).unwrap().1.is_none());
    let staged = (0..128)
        .find_map(|_| {
            let (rounds, out) = worker.ensure(&state, split, 1).unwrap();
            assert!(rounds <= 1);
            out
        })
        .expect("smaller cutoff reached");
    assert_eq!(staged.parsed_to(), split);
    assert!(!staged.complete());
    assert!(staged.tree().root().range().end > split);
    assert!(worker.available(&state, split).unwrap());
    assert!(!worker.available(&state, split + 1).unwrap());
    assert!(!CppUnitViewport::default().available(&state, split).unwrap());
    assert_eq!(snapshot(&state, &row), row["before"]);

    let selected = select(&state, gap);
    let mut ticket = worker.publication_plan(&selected).unwrap().unwrap();
    assert_eq!(
        ticket.annotations[0].get(ByteTransaction::add_to_history_annotation()),
        Some(&false)
    );
    ticket.selection = Some(EditorSelection::single(split, split));
    let prefix = ticket.clone().apply(&selected).unwrap().state;
    assert_eq!(prefix.selection().main().head(), split);
    assert!(Arc::ptr_eq(
        &staged,
        &cpp_syntax_utf16(&prefix).unwrap().unwrap()
    ));
    assert_eq!(snapshot(&prefix, &row), row["partial"]);
    assert!(
        CppUnitViewport::default()
            .available(&prefix, split)
            .unwrap()
    );
    assert!(worker.force(&prefix, split, 0).unwrap().is_none());
    assert!(syntax_bracket_gap(&prefix, gap).is_none());

    let closed = force(&mut worker, &prefix, at(&row["closedAt"]));
    assert_eq!(snapshot(&closed, &row), row["closed"]);
    assert_eq!(syntax_bracket_gap(&closed, gap), Some(gap - 1..gap + 1));
    let full = force(&mut worker, &closed, len);
    let complete = cpp_syntax_utf16(&full).unwrap().unwrap();
    assert!(complete.complete());
    assert_eq!(complete.parsed_to(), len);
    assert_eq!(snapshot(&full, &row), row["full"]);
    let older = ticket.clone().apply(&full).unwrap().state;
    assert!(Arc::ptr_eq(
        &complete,
        &cpp_syntax_utf16(&older).unwrap().unwrap()
    ));

    let mut plan = TransactionPlan::new(edit(&full, &row));
    plan.effects = ticket.effects;
    let changed = plan.apply(&full).unwrap().state;
    assert_eq!(snapshot(&changed, &row), row["accepted"]);
    assert!(!worker.available(&changed, split).unwrap());
    assert!(
        worker.ensure(&changed, split, 0).unwrap().1.is_none(),
        "completed jobs cannot rebind"
    );
    assert_eq!(
        snapshot(&force(&mut worker, &changed, changed.text().len()), &row),
        row["edited"]
    );
    assert_eq!(snapshot(&prefix, &row), row["partial"]);
}

#[test]
fn a_tail_edit_can_keep_only_unread_live_work() {
    let row = records("editor").next().unwrap();
    let state = editor(&row, cpp_language().viewport_extension_utf16());
    let split = at(&row["split"]);
    let mut worker = CppUnitViewport::default();
    let prefix = force(&mut worker, &state, split);
    let previous = cpp_syntax_utf16(&prefix).unwrap().unwrap();
    let changed = prefix.update(&edit(&prefix, &row), None).unwrap().state;
    assert!(!worker.available(&changed, split).unwrap());
    assert!(worker.publication_plan(&changed).unwrap().is_none());
    let (rounds, ready) = worker.ensure(&changed, split, 0).unwrap();
    let ready = ready.expect("unread edit keeps live work");
    assert_eq!(rounds, 0);
    assert_eq!(ready.text(), changed.text());
    assert!(!Arc::ptr_eq(&previous, &ready));
    assert_eq!(rows(ready.tree()), row["partial"]["rows"]);
    let last = changed.text().len();
    assert_eq!(
        rows(
            cpp_syntax_utf16(&force(&mut worker, &changed, last))
                .unwrap()
                .unwrap()
                .tree()
        ),
        row["edited"]["rows"]
    );

    // The external raw string scanner reads beyond a cutoff inside its token.
    let source = state.text().to_units();
    let (raw, _) = source
        .windows(3)
        .enumerate()
        .find(|(_, units)| *units == [0xd83d, 0xde00, 0xdc00])
        .unwrap();
    let mut worker = CppUnitViewport::default();
    let raw_stage = worker.ensure(&state, raw + 1, 1024).unwrap().1.unwrap();
    assert!(raw_stage.tree().root().range().end > raw + 2);
    let changes = replace(&state, raw + 2..raw + 3, &[0xdc01]);
    let observed = state.update(&changes, None).unwrap().state;
    assert!(worker.ensure(&observed, raw + 1, 0).unwrap().1.is_none());
}

#[test]
fn tickets_do_not_cross_revisions_or_parser_modes() {
    let row = records("editor").next().unwrap();
    let cpp = cpp_language();
    let slot = Compartment::new();
    let state = editor(&row, slot.of(cpp.viewport_extension_utf16()));
    let split = at(&row["split"]);
    let mut worker = CppUnitViewport::default();
    worker.ensure(&state, split, 1024).unwrap();
    let ticket = worker.publication_plan(&state).unwrap().unwrap();
    let switch = |state: &EditorState, extension| {
        let mut plan = ticket.clone();
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(state).unwrap().state
    };
    let marker = NodeProp::new();
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "configured")));
    let configured = cpp
        .configure(None, Some("configured C++"))
        .with_node_props(&[
            LANGUAGE_DATA.add(move |node| node.is_top().then(|| Some(alternate.clone()))),
            marker.add(|node| node.is_top().then_some(42)),
        ]);
    let replaced = switch(&state, configured.viewport_extension_utf16());
    let detached = switch(&state, Extension::default());
    let displaced = switch(&state, json_language().viewport_extension_utf16());
    let direct = switch(&state, cpp.utf16_extension());
    assert!(cpp_syntax_utf16(&direct).unwrap().unwrap().complete());
    let same = replace(&state, 0..1, &state.text().to_units()[..1]);
    assert!(!same.is_empty());
    let edited = state.update(&same, None).unwrap().state;
    for next in [
        replaced.clone(),
        detached.clone(),
        displaced,
        edited,
        switch(&detached, cpp.viewport_extension_utf16()),
        switch(&direct, cpp.viewport_extension_utf16()),
        editor(&row, cpp.viewport_extension_utf16()),
    ] {
        assert_eq!(next.text(), state.text());
        assert!(!worker.available(&next, split).unwrap());
        assert!(worker.publication_plan(&next).unwrap().is_none());
        assert!(
            cpp_syntax_utf16(&ticket.clone().apply(&next).unwrap().state)
                .unwrap()
                .is_none()
        );
    }
    assert!(
        !cpp.is_active_at_utf16(&replaced, split, Assoc::After)
            .unwrap()
    );
    let regions = cpp.find_regions_utf16(&replaced).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0], 0..state.text().len());
    let probe = |state: &EditorState| {
        state
            .language_data_at::<&str>("probe", split, Assoc::After)
            .unwrap()
    };
    assert!(probe(&replaced).is_empty());
    let published = force(&mut worker, &replaced, split);
    let syntax = cpp_syntax_utf16(&published).unwrap().unwrap();
    assert!(syntax.language() == &configured);
    assert_eq!(syntax.tree().root().prop(&marker), Some(&42));
    assert_eq!(probe(&published), ["configured"]);
}

#[test]
fn strict_worker_errors_preserve_published_prefix_and_allow_repair() {
    let row = records("strict").next().unwrap();
    let strict = cpp_language().configure(Some(true), None);
    let reject = Arc::new(AtomicBool::new(false));
    let guard = StateField::new(|_| Ok(()), {
        let reject = reject.clone();
        move |_, _| {
            if reject.load(Ordering::Relaxed) {
                Err(ConfigurationError::InvalidFieldData)
            } else {
                Ok(())
            }
        }
    });
    let state = editor(
        &row,
        Extension::group([strict.viewport_extension_utf16(), (&guard).into()]),
    );
    let sync = editor(&row, strict.utf16_extension());
    let changes = edit(&state, &row);
    let offset = at(&row["offset"]);
    assert!(
        matches!(sync.update(&changes, None), Err(EditError::Configuration(
        ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: pos, .. }))) if pos == offset)
    );
    let accepted = state.update(&changes, None).unwrap().state;
    assert!(cpp_syntax_utf16(&accepted).unwrap().is_none());
    let stop = at(&row["stop"]);
    let mut worker = CppUnitViewport::default();
    let ready = worker.ensure(&accepted, stop, 1024).unwrap().1.unwrap();
    reject.store(true, Ordering::Relaxed);
    assert!(matches!(
        worker.force(&accepted, stop, 0),
        Err(CppUnitViewportError::State(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        )))
    ));
    assert!(cpp_syntax_utf16(&accepted).unwrap().is_none());
    reject.store(false, Ordering::Relaxed);
    let prefix = worker.force(&accepted, stop, 0).unwrap().unwrap().state;
    let published = cpp_syntax_utf16(&prefix).unwrap().unwrap();
    assert!(Arc::ptr_eq(&ready, &published));
    assert_eq!(rows(published.tree()), row["prefix"]);
    let len = prefix.text().len();
    let error = worker.force(&prefix, len, 1024).err().unwrap();
    assert!(
        matches!(error, CppUnitViewportError::Parse(ParseError::UnexpectedToken { offset: pos, .. }) if pos == offset)
    );
    assert_eq!(worker.ensure(&prefix, len, 0).err(), Some(error));
    assert!(worker.available(&prefix, stop).unwrap());
    assert!(!worker.available(&prefix, len).unwrap());
    assert!(worker.force(&prefix, stop, 0).unwrap().is_none());
    let removed = row["edit"][2].as_array().unwrap().len();
    let repair = replace(&prefix, offset..offset + removed, &[]);
    let repaired = prefix.update(&repair, None).unwrap().state;
    assert_eq!(repaired.text(), state.text());
    assert!(cpp_syntax_utf16(&repaired).unwrap().is_none());
    let complete = force(&mut worker, &repaired, repaired.text().len());
    assert_eq!(
        rows(cpp_syntax_utf16(&complete).unwrap().unwrap().tree()),
        row["repaired"]
    );
    assert!(Arc::ptr_eq(
        &published,
        &cpp_syntax_utf16(&prefix).unwrap().unwrap()
    ));
}
