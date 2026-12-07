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
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree, unit_highlight_snapshot,
        },
        rust::{
            RustParseStep, RustUnitParseJob, RustUnitViewport, RustUnitViewportError,
            rust_syntax_utf16,
        },
        utf16::{
            BracketConfig, IndentContext, foldable, get_indentation, match_brackets,
            syntax_bracket_gap,
        },
    },
    language_data::{NativeLanguage, json_language, rust_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData, Transaction as ByteTransaction,
    utf16::{
        Change, ChangePermission, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, StateField, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

fn records(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/rust_unit_viewport.jsonl")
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

fn finish(job: &mut RustUnitParseJob, upto: usize) -> Result<RustParseStep, ParseError> {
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

fn outcome(step: Result<RustParseStep, ParseError>, upto: usize, len: usize) -> Value {
    match step {
        Ok(step) => {
            let output = step.output.unwrap();
            if !output.complete {
                assert!(step.output_work > 0);
            }
            assert_eq!(output.language(), NativeLanguage::Rust);
            assert_eq!(output.parsed_to, upto);
            assert_eq!(output.complete, upto == len);
            json!({"nodes": rows(&output.tree)})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected parse error: {error}"),
    }
}

#[test]
fn cold_and_resumed_jobs_match_both_pins() {
    for row in records("job") {
        let language = rust_language().configure(row["strict"].as_bool(), Some("exact Rust"));
        let source: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let len = source.len();
        let mut job = language.parse_job_utf16(source.clone());
        let idle = job.advance(0, 0).unwrap();
        assert_eq!((idle.rounds, idle.output_work), (0, 0));
        assert!(idle.output.is_none());
        for stage in row["stages"].as_array().unwrap() {
            let upto = at(&stage[0]);
            let requested = if upto == len { usize::MAX } else { upto };
            let cold = language
                .parse_job_utf16(source.clone())
                .advance(requested, 1024);
            assert_eq!(outcome(cold, upto, len), stage[1], "cold {upto}");
            assert_eq!(
                outcome(finish(&mut job, requested), upto, len),
                stage[1],
                "warm {upto}"
            );
            if upto < len {
                let restage = job.advance(upto, 0).unwrap();
                assert_eq!(restage.rounds, 0);
                assert_eq!(outcome(Ok(restage), upto, len), stage[1]);
            }
        }
        assert!(job.advance(len, 10).unwrap().output.is_none());
    }
}

#[test]
fn eof_jobs_match_the_existing_pinned_recovery_and_error_matrix() {
    for line in include_str!("fixtures/rust_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["units"].is_null() {
            continue;
        }
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let len = units.len();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let language = rust_language().configure(Some(strict), None);
            let mut job = language.parse_job_utf16(units.clone());
            assert_eq!(
                outcome(finish(&mut job, len), len, len),
                row[key],
                "{} {key}",
                row["name"]
            );
            assert!(!job.rebind_unread_tail(units.clone(), 0));
            assert!(job.advance(len, 10).unwrap().output.is_none());
        }
    }
}

#[test]
fn recovery_keeps_the_direct_units_work_limit() {
    let source: Vec<_> = format!("fn early() {{}}\n/* 😀 */\n{}", ")".repeat(10_000))
        .encode_utf16()
        .collect();
    let language = rust_language();
    let error = language.parse_utf16(&source).unwrap_err();
    assert!(matches!(error, ParseError::LimitExceeded { .. }));
    let mut job = language.parse_job_utf16(source.clone());
    let stage = finish(&mut job, 11).unwrap().output.unwrap();
    assert!(!stage.complete);
    assert_eq!(stage.parsed_to, 11);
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

fn empty(state: &EditorState) -> ChangeSet {
    ChangeSet::of(state.text().len(), []).unwrap()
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
        .update(&empty(state), Some(EditorSelection::single(pos, pos)))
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
                // The pin joins adjacent spans that use the same style.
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
        "rows": rust_syntax_utf16(state).unwrap().map_or_else(|| json!([]), |s| rows(s.tree())),
        "fold": foldable(state, line).map(span), "indent": indent, "bracket": bracket, "quotes": quotes,
        "highlights": highlights, "enter": input(insert_newline_and_indent(&select(state, at(&row["gap"]))).unwrap()),
    })
}

fn force(worker: &mut RustUnitViewport, state: &EditorState, upto: usize) -> EditorState {
    worker.force(state, upto, 1024).unwrap().unwrap().state
}

#[test]
fn pinned_services_only_see_adopted_syntax() {
    let row = records("viewport").next().unwrap();
    let language = rust_language();
    let state = editor(&row, language.viewport_extension_utf16());
    assert!(!close_brackets_enabled(&state).unwrap());
    let state = editor(
        &row,
        Extension::group([language.viewport_extension_utf16(), close_brackets()]),
    );
    let len = state.text().len();
    let split = at(&row["split"]);
    let gap = at(&row["gap"]);
    assert_eq!(state.text().to_units()[split], 0xde00);
    assert!(
        state
            .text()
            .to_units()
            .windows(2)
            .any(|pair| pair == [13, 10])
    );
    assert!(state.text().to_units().contains(&0xdc00));
    assert_eq!(snapshot(&state, &row), row["before"]);
    let mut worker = RustUnitViewport::default();
    assert!(!worker.available(&state, split).unwrap());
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
    assert_eq!(staged.text(), state.text());
    assert_eq!(rows(staged.tree()), row["partial"]["rows"]);
    assert!(worker.available(&state, split).unwrap());
    assert!(!worker.available(&state, split + 1).unwrap());
    assert!(!worker.available(&state, len).unwrap());
    assert!(
        !RustUnitViewport::default()
            .available(&state, split)
            .unwrap()
    );
    let selected = select(&state, gap);
    assert_eq!(snapshot(&selected, &row), row["before"]);
    assert!(syntax_bracket_gap(&selected, gap).is_none());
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
        &rust_syntax_utf16(&prefix).unwrap().unwrap()
    ));
    assert_eq!(snapshot(&prefix, &row), row["partial"]);
    assert!(
        RustUnitViewport::default()
            .available(&prefix, split)
            .unwrap()
    );
    assert!(worker.force(&prefix, split, 0).unwrap().is_none());
    assert!(syntax_bracket_gap(&prefix, gap).is_none());
    let closed = force(&mut worker, &prefix, at(&row["closedAt"]));
    assert_eq!(snapshot(&closed, &row), row["closed"]);
    assert_eq!(syntax_bracket_gap(&closed, gap), Some(gap - 1..gap + 1));
    let full = force(&mut worker, &closed, len);
    let complete = rust_syntax_utf16(&full).unwrap().unwrap();
    assert!(complete.complete());
    assert_eq!(complete.parsed_to(), len);
    assert_eq!(snapshot(&full, &row), row["full"]);
    let older = ticket.clone().apply(&full).unwrap().state;
    assert!(Arc::ptr_eq(
        &complete,
        &rust_syntax_utf16(&older).unwrap().unwrap()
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
    assert_eq!(snapshot(&state, &row), row["before"]);
}

#[test]
fn recovered_struct_services_follow_publication_and_unread_tail_rebind() {
    let row = records("struct-services").next().unwrap();
    let language = rust_language();
    let initial = editor(&row, language.viewport_extension_utf16());
    let brace = at(&row["brace"]);
    let check = |state: &EditorState, key: &str| {
        let nodes = rust_syntax_utf16(state)
            .unwrap()
            .map_or_else(|| json!([]), |s| rows(s.tree()));
        let mut fields = Vec::new();
        if let Some(paint) = unit_highlight_snapshot(state).unwrap() {
            for styled in paint.highlights(0..state.text().len()).unwrap() {
                if styled.tags.iter().any(|t| t.name() == "propertyName") {
                    fields.push(span(styled.range));
                }
            }
        }
        let context = IndentContext::new(state, Default::default()).unwrap();
        let indent = get_indentation(&context, state.text().line(3).unwrap().range.start).unwrap();
        let fold = foldable(state, state.text().line(2).unwrap().range).map(span);
        let bracket = match_brackets(state, brace, Assoc::After, BracketConfig::default())
            .unwrap()
            .map(|hit| (span(hit.start), hit.end.map(span), hit.matched));
        assert_eq!(
            json!({"nodes":nodes,"fields":fields,"indent":indent,"fold":fold,"bracket":bracket}),
            row[key],
            "{key}"
        );
    };
    let stop = at(&row["stop"]);
    let mut worker = RustUnitViewport::default();
    assert!(worker.ensure(&initial, stop, 1024).unwrap().1.is_some());
    check(&initial, "empty");
    let prefix = force(&mut worker, &initial, stop);
    check(&prefix, "prefix");
    let tail = at(&row["tail"]);
    let changes = replace(
        &prefix,
        tail..tail + 5,
        &"renamed".encode_utf16().collect::<Vec<_>>(),
    );
    let edited = prefix.update(&changes, None).unwrap().state;
    check(&edited, "empty");
    let restaged = worker
        .ensure(&edited, stop, 0)
        .unwrap()
        .1
        .expect("retained frontier");
    assert_eq!(rows(restaged.tree()), row["prefix"]["nodes"]);
    let edited = force(&mut worker, &edited, edited.text().len());
    check(&edited, "edited");
    let changes = replace(&edited, brace..brace, &[u16::from(b'>')]);
    let repaired = edited.update(&changes, None).unwrap().state;
    let repaired = force(&mut worker, &repaired, repaired.text().len());
    check(&repaired, "repaired");
    check(&prefix, "prefix");
    check(&edited, "edited");
}

#[test]
fn unread_tail_rebind_never_carries_a_ready_tree_or_observed_units() {
    let row = records("viewport").next().unwrap();
    let language = rust_language();
    let state = editor(
        &row,
        Extension::group([language.viewport_extension_utf16(), close_brackets()]),
    );
    let split = at(&row["split"]);
    let mut worker = RustUnitViewport::default();
    let prefix = force(&mut worker, &state, split);
    let old = rust_syntax_utf16(&prefix).unwrap().unwrap();
    let edited = prefix.update(&edit(&prefix, &row), None).unwrap().state;
    assert!(!worker.available(&edited, split).unwrap());
    assert!(worker.publication_plan(&edited).unwrap().is_none());
    let (rounds, restaged) = worker.ensure(&edited, split, 0).unwrap();
    let restaged = restaged.expect("unread edit keeps live rounds");
    assert_eq!(rounds, 0);
    assert!(!Arc::ptr_eq(&old, &restaged));
    assert_eq!(restaged.text(), edited.text());
    assert_eq!(rows(restaged.tree()), row["partial"]["rows"]);
    assert_eq!(
        snapshot(&force(&mut worker, &edited, edited.text().len()), &row),
        row["edited"]
    );

    // A raw string consumes past the split. The external scanner also reads
    // the first unit after the token, when it advances over the last hash.
    let raw = at(&row["rawSplit"]);
    let mut worker = RustUnitViewport::default();
    let staged = worker.ensure(&state, raw, 1024).unwrap().1.unwrap();
    let end = staged.tree().root().range().end;
    assert_eq!(state.text().to_units()[end], u16::from(b';'));
    let after_token = replace(&state, end..end + 1, &[u16::from(b',')]);
    let after_token = state.update(&after_token, None).unwrap().state;
    assert!(worker.ensure(&after_token, raw, 0).unwrap().1.is_none());
    assert!(worker.ensure(&state, raw, 1024).unwrap().1.is_some());
    let read_tail = replace(&state, raw..raw + 1, &[0xde01]);
    let observed = state.update(&read_tail, None).unwrap().state;
    assert!(worker.ensure(&observed, raw, 0).unwrap().1.is_none());

    // Caller-supplied prefixes are verified, even outside a state update.
    let before = state.text().to_units();
    let after = edited.text().to_units();
    let boundary = at(&row["edit"][0]);
    let mut job = language.parse_job_utf16(before.clone());
    let original = finish(&mut job, raw).unwrap().output.unwrap();
    assert!(!job.rebind_unread_tail(observed.text().to_units(), raw));
    assert!(!job.rebind_unread_tail(observed.text().to_units(), boundary));
    assert!(!job.rebind_unread_tail(after[..boundary].to_vec(), boundary));
    assert_eq!(
        rows(&job.advance(raw, 0).unwrap().output.unwrap().tree),
        rows(&original.tree)
    );
    assert!(job.rebind_unread_tail(after, boundary));
    let out = finish(&mut job, edited.text().len())
        .unwrap()
        .output
        .unwrap();
    assert_eq!(rows(&out.tree), row["edited"]["rows"]);
}

#[test]
fn stale_tickets_do_not_cross_revisions_parser_identity_or_mode() {
    let row = records("viewport").next().unwrap();
    let rust = rust_language();
    let slot = Compartment::new();
    let state = editor(
        &row,
        Extension::group([
            slot.of(rust.viewport_extension_utf16()),
            StateConfig::default()
                .with_change_filter(|_, _| ChangePermission::Reject)
                .into(),
        ]),
    );
    let split = at(&row["split"]);
    let mut worker = RustUnitViewport::default();
    worker.ensure(&state, split, 1024).unwrap();
    let ticket = worker.publication_plan(&state).unwrap().unwrap();
    let switch = |state: &EditorState, extension| {
        let mut plan = ticket.clone();
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(state).unwrap().state
    };
    let marker = NodeProp::new();
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "configured")));
    let configured = rust
        .configure(Some(true), Some("configured Rust"))
        .with_node_props(&[
            LANGUAGE_DATA.add(move |node| node.is_top().then(|| Some(alternate.clone()))),
            marker.add(|node| node.is_top().then_some(42)),
        ]);
    let replaced = switch(&state, configured.viewport_extension_utf16());
    let detached = switch(&state, Extension::default());
    let reattached = switch(&detached, rust.viewport_extension_utf16());
    let displaced = switch(&state, json_language().viewport_extension_utf16());
    let direct = switch(&state, rust.utf16_extension());
    let complete = rust_syntax_utf16(&direct).unwrap().unwrap();
    assert!(complete.complete());
    assert_eq!(complete.parsed_to(), state.text().len());
    let viewport_again = switch(&direct, rust.viewport_extension_utf16());
    let same = replace(&state, 0..1, &state.text().to_units()[..1]);
    assert!(!same.is_empty());
    let update = |unfiltered| {
        state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&same)),
                unfiltered,
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let rejected = update(false);
    assert!(worker.available(&rejected, split).unwrap());
    assert!(
        rust_syntax_utf16(&ticket.clone().apply(&rejected).unwrap().state)
            .unwrap()
            .is_some()
    );
    let edited = update(true);
    let independent = editor(&row, rust.viewport_extension_utf16());
    for next in [
        &replaced,
        &detached,
        &reattached,
        &displaced,
        &viewport_again,
        &edited,
        &independent,
    ] {
        assert_eq!(next.text(), state.text());
        assert!(!worker.available(next, split).unwrap());
        assert!(worker.publication_plan(next).unwrap().is_none());
        assert!(
            rust_syntax_utf16(&ticket.clone().apply(next).unwrap().state)
                .unwrap()
                .is_none()
        );
    }
    assert!(worker.available(&state, split).unwrap());
    assert!(
        !rust
            .is_active_at_utf16(&state, split, Assoc::After)
            .unwrap()
    );
    assert!(
        !rust
            .is_active_at_utf16(&replaced, split, Assoc::After)
            .unwrap()
    );
    let regions = rust.find_regions_utf16(&replaced).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0], 0..state.text().len());
    let probe = |state: &EditorState| {
        state
            .language_data_at::<&str>("probe", split, Assoc::After)
            .unwrap()
    };
    assert!(probe(&replaced).is_empty());
    assert!(worker.ensure(&replaced, split, 0).unwrap().1.is_none());
    let full = force(&mut worker, &replaced, replaced.text().len());
    let syntax = rust_syntax_utf16(&full).unwrap().unwrap();
    assert!(syntax.language() == &configured);
    assert_eq!(syntax.language().name(), "configured Rust");
    assert_eq!(syntax.tree().root().prop(&marker), Some(&42));
    assert_eq!(probe(&full), ["configured"]);
}

#[test]
fn strict_errors_and_failed_publication_leave_the_old_state_and_ready_tree() {
    let row = records("strict").next().unwrap();
    let strict = rust_language().configure(Some(true), None);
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
    assert!(
        matches!(sync.update(&changes, None), Err(EditError::Configuration(ConfigurationError::StrictSyntax(
        ParseError::UnexpectedToken { offset, .. }
    ))) if offset == at(&row["offset"]))
    );
    let accepted = state.update(&changes, None).unwrap().state;
    assert_eq!(accepted.text(), &changes.apply(state.text()).unwrap());
    assert!(rust_syntax_utf16(&accepted).unwrap().is_none());
    let mut worker = RustUnitViewport::default();
    let cutoff = at(&row["cutoff"]);
    let early = worker.ensure(&accepted, cutoff, 1024).unwrap().1.unwrap();
    assert_eq!(rows(early.tree()), row["early"]["nodes"]);
    let stop = at(&row["stop"]);
    let ready = worker.ensure(&accepted, stop, 1024).unwrap().1.unwrap();
    assert_eq!(rows(ready.tree()), row["prefix"]);
    reject.store(true, Ordering::Relaxed);
    assert!(matches!(
        worker.force(&accepted, stop, 0),
        Err(RustUnitViewportError::State(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        )))
    ));
    assert!(rust_syntax_utf16(&accepted).unwrap().is_none());
    assert!(worker.available(&accepted, stop).unwrap());
    reject.store(false, Ordering::Relaxed);
    let prefix = force(&mut worker, &accepted, stop);
    assert!(Arc::ptr_eq(
        &ready,
        &rust_syntax_utf16(&prefix).unwrap().unwrap()
    ));
    let len = accepted.text().len();
    let error = worker.force(&prefix, len, 1024).err().unwrap();
    assert!(
        matches!(error, RustUnitViewportError::Parse(ParseError::UnexpectedToken { offset, .. }) if offset == at(&row["offset"]))
    );
    assert_eq!(worker.ensure(&accepted, len, 0).err(), Some(error));
    assert!(!worker.available(&prefix, len).unwrap());
    let after_error = force(&mut worker, &accepted, stop);
    assert!(Arc::ptr_eq(
        &ready,
        &rust_syntax_utf16(&after_error).unwrap().unwrap()
    ));
    let start = at(&row["edit"][0]);
    let insert_len = row["edit"][2].as_array().unwrap().len();
    let repair = replace(&prefix, start..start + insert_len, &[]);
    let repaired = prefix.update(&repair, None).unwrap().state;
    assert_eq!(repaired.text(), state.text());
    assert!(!worker.available(&repaired, stop).unwrap());
    let complete = force(&mut worker, &repaired, repaired.text().len());
    assert_eq!(
        rows(rust_syntax_utf16(&complete).unwrap().unwrap().tree()),
        row["repaired"]
    );
    assert!(Arc::ptr_eq(
        &ready,
        &rust_syntax_utf16(&prefix).unwrap().unwrap()
    ));
}
