use std::sync::Arc;

use codemirror_autocomplete::autocomplete::brackets::utf16::{
    close_brackets_enabled, insert_bracket,
};
use codemirror_commands::utf16::{
    CommentMode, CommentStyle, CommentTokens, comment_with_language_data, insert_newline_and_indent,
};
use codemirror_language::utf16::{
    IndentContext, IndentOptions, foldable, get_indentation, syntax_bracket_gap,
};
use codemirror_languages::{
    language::{
        java::{JavaTop, JavaUnitViewport, JavaUnitViewportError, java_syntax_utf16},
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree},
    },
    language_data::{java_language, lezer_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData, Transaction as ByteTransaction,
    utf16::{
        Change, ChangePermission, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, Text, TextInput, TransactionChanges, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn fixtures(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_unit_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn top(row: &Value) -> JavaTop {
    match row["top"].as_str().unwrap() {
        "Program" => JavaTop::Program,
        "ClassContent" => JavaTop::ClassContent,
        name => panic!("unexpected top {name}"),
    }
}

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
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

fn select(state: &EditorState, pos: usize) -> EditorState {
    state
        .update(&empty(state), Some(EditorSelection::single(pos, pos)))
        .unwrap()
        .state
}

fn edit(state: &EditorState, row: &Value) -> ChangeSet {
    let (from, to, units): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    replace(state, from..to, &units)
}

fn replace(state: &EditorState, range: std::ops::Range<usize>, units: &[u16]) -> ChangeSet {
    ChangeSet::of(
        state.text().len(),
        [Change::new(range, Text::from_lines(&[units]).unwrap())],
    )
    .unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let r = node.range();
        rows.push(json!([depth, node.term(), node.name(), r.start, r.end]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn input(plan: Option<TransactionPlan>) -> Value {
    plan.map_or(Value::Null, |p| {
        let changes: Value = serde_json::from_str(&p.changes.to_json()).unwrap();
        json!([changes, p.selection.unwrap().main().head()])
    })
}

fn snapshot(state: &EditorState, row: &Value) -> Value {
    let syntax = java_syntax_utf16(state).unwrap();
    let line = state.text().line(number(&row["foldLine"])).unwrap().range;
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    let indent = row["probes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pos| get_indentation(&context, number(pos)).unwrap())
        .collect::<Vec<_>>();
    let quotes = row["quoteProbes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pos| input(insert_bracket(&select(state, number(pos)), &[34]).unwrap()))
        .collect::<Vec<_>>();
    json!({
        "rows": syntax.map_or_else(|| json!([]), |s| rows(s.tree())),
        "fold": foldable(state, line).map(|r| [r.start, r.end]),
        "indent": indent,
        "quotes": quotes,
        "enter": input(insert_newline_and_indent(&select(state, number(&row["gap"]))).unwrap()),
    })
}

fn force(worker: &mut JavaUnitViewport, state: &EditorState, upto: usize) -> EditorState {
    worker.force(state, upto, 1000).unwrap().unwrap().state
}

#[test]
fn pinned_java_services_only_see_adopted_syntax() {
    for row in fixtures("syntax") {
        let language = java_language().configure(Some(top(&row)), None, None);
        let slot = Compartment::new();
        let state = editor(&row, slot.of(language.viewport_extension_utf16()));
        let len = state.text().len();
        let split = number(&row["split"]);
        let gap = number(&row["gap"]);
        assert_eq!(state.text().to_units()[split], 0xde00);
        assert!(
            state
                .text()
                .to_units()
                .windows(2)
                .any(|units| units == [13, 10])
        );
        assert!(state.text().to_units().contains(&0xd800));
        assert!(!close_brackets_enabled(&state).unwrap());
        assert_eq!(snapshot(&state, &row), row["before"]);
        assert!(syntax_bracket_gap(&state, gap).is_none());
        let mut worker = JavaUnitViewport::default();
        assert!(!worker.available(&state, split).unwrap());
        let (rounds, out) = worker.ensure(&state, len + 1, 100).unwrap();
        assert_eq!(rounds, 0);
        assert!(out.is_none());
        assert!(worker.ensure(&state, len, 1).unwrap().1.is_none());
        let staged = (0..100)
            .find_map(|_| {
                let (rounds, out) = worker.ensure(&state, split, 1).unwrap();
                assert!(rounds <= 1);
                out
            })
            .expect("split cutoff reached");
        assert_eq!(staged.parsed_to(), split);
        assert!(!staged.complete());
        assert!(staged.tree().root().range().end > split);
        assert_eq!(staged.text(), state.text());
        assert_eq!(rows(staged.tree()), row["partial"]["rows"]);
        assert!(worker.available(&state, split).unwrap());
        assert!(!worker.available(&state, split + 1).unwrap());
        assert!(!worker.available(&state, len).unwrap());
        assert!(
            !JavaUnitViewport::default()
                .available(&state, split)
                .unwrap()
        );
        // Even selection updates must not pick up private work implicitly.
        let selected = select(&state, gap);
        assert_eq!(snapshot(&selected, &row), row["before"]);
        let mut ticket = worker.publication_plan(&selected).unwrap().unwrap();
        assert_eq!(
            ticket.annotations[0].get(ByteTransaction::add_to_history_annotation()),
            Some(&false)
        );
        ticket.selection = Some(EditorSelection::single(split, split));
        let prefix = ticket.clone().apply(&selected).unwrap().state;
        let published = java_syntax_utf16(&prefix).unwrap().unwrap();
        assert!(Arc::ptr_eq(&staged, &published));
        assert_eq!(prefix.selection().main().head(), split);
        assert_eq!(snapshot(&prefix, &row), row["partial"]);
        assert!(
            JavaUnitViewport::default()
                .available(&prefix, split)
                .unwrap()
        );
        assert!(worker.force(&prefix, split, 0).unwrap().is_none());
        assert!(syntax_bracket_gap(&prefix, gap).is_none());

        let closed = force(&mut worker, &prefix, number(&row["closedAt"]));
        assert_eq!(snapshot(&closed, &row), row["closed"]);
        assert_eq!(syntax_bracket_gap(&closed, gap), Some(gap - 1..gap + 1));
        assert_eq!(snapshot(&prefix, &row), row["partial"]);
        let full = force(&mut worker, &closed, len);
        let complete = java_syntax_utf16(&full).unwrap().unwrap();
        assert!(complete.complete());
        assert_eq!(complete.parsed_to(), len);
        assert_eq!(snapshot(&full, &row), row["full"]);
        let unchanged = ticket.clone().apply(&full).unwrap().state;
        assert!(Arc::ptr_eq(
            &complete,
            &java_syntax_utf16(&unchanged).unwrap().unwrap()
        ));

        let mut plan = TransactionPlan::new(edit(&full, &row));
        plan.effects = ticket.effects;
        let accepted = plan.apply(&full).unwrap().state;
        assert_eq!(snapshot(&accepted, &row), row["accepted"]);
        assert!(!worker.available(&accepted, split).unwrap());
        let edited = force(&mut worker, &accepted, accepted.text().len());
        assert_eq!(snapshot(&edited, &row), row["edited"]);
        let mut detach = TransactionPlan::new(empty(&edited));
        detach.effects.push(slot.reconfigure(Extension::default()));
        let detached = detach.apply(&edited).unwrap().state;
        assert_eq!(snapshot(&detached, &row), row["accepted"]);
        assert!(worker.force(&detached, split, 100).unwrap().is_none());
        assert_eq!(snapshot(&state, &row), row["before"]);
    }
}

#[test]
fn root_data_and_comment_command_require_publication() {
    for line in include_str!("fixtures/java_unit_viewport_data.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let stock = java_language().configure(Some(top(&row)), None, None);
        let custom = row["custom"].as_bool().unwrap();
        let active = if custom {
            let alternate = LanguageFacet::new(Some(
                LanguageData::default().with("probe", "alternate").with(
                    "commentTokens",
                    CommentTokens {
                        line: Some("//:".encode_utf16().collect()),
                        block: None,
                    },
                ),
            ));
            let top = stock.top().term();
            stock.with_node_props(&[LANGUAGE_DATA
                .add(move |node| (node.term() == top).then(|| Some(alternate.clone())))])
        } else {
            stock.clone()
        };
        let at = number(&row["at"]);
        let split = number(&row["split"]);
        let make_state = |extension| {
            select(
                &editor(
                    &row,
                    Extension::group([
                        extension,
                        stock.utf16_data(LanguageData::default().with("probe", "stock")),
                    ]),
                ),
                at,
            )
        };
        let compare = |state: &EditorState, phase: &str| {
            let points = [0, at, state.text().len()];
            let regions = stock.find_regions_utf16(state).unwrap();
            let commented =
                comment_with_language_data(state, CommentMode::Toggle, CommentStyle::PreferLine)
                    .unwrap()
                    .map(|plan| {
                        let doc = plan.changes.apply(state.text()).unwrap();
                        (1..=doc.line_count())
                            .map(|n| doc.line(n).unwrap().text.to_units())
                            .collect::<Vec<_>>()
                    });
            for side in [Assoc::Before, Assoc::After] {
                let present = points.map(|p| stock.is_active_at_utf16(state, p, side).unwrap());
                let probe =
                    points.map(|p| state.language_data_at::<&str>("probe", p, side).unwrap());
                let triggers = points.map(|p| {
                    state
                        .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", p, side)
                        .unwrap()
                        .into_iter()
                        .map(|rule| rule(&[32, 32, 125]))
                        .collect::<Vec<_>>()
                });
                assert_eq!(
                    json!({
                        "regions": regions.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>(),
                        "present": present,
                        "probe": probe,
                        "triggers": triggers,
                        "commented": commented,
                    }),
                    row[phase],
                    "{:?}, custom={custom}, {phase}, {side:?}",
                    top(&row),
                );
            }
        };
        let state = make_state(active.viewport_extension_utf16());
        let mut worker = JavaUnitViewport::default();
        compare(&state, "before");
        let staged = worker.ensure(&state, split, 1000).unwrap().1.unwrap();
        assert!(staged.tree().root().range().end < at);
        assert!(java_syntax_utf16(&state).unwrap().is_none());
        compare(&state, "privateStage");
        let prefix = force(&mut worker, &state, split);
        compare(&prefix, "partial");
        compare(&make_state(active.utf16_extension()), "partial");
        let edit_at = number(&row["editAt"]);
        let edited = prefix
            .update(&replace(&prefix, edit_at..edit_at + 1, &[49]), None)
            .unwrap()
            .state;
        compare(&edited, "cleared");
        compare(&force(&mut worker, &edited, edited.text().len()), "full");
        compare(&state, "before");
        compare(&prefix, "partial");
    }
}

#[test]
fn only_verified_unread_tails_keep_live_work() {
    for row in fixtures("syntax") {
        let language = java_language().configure(Some(top(&row)), None, None);
        let state = editor(&row, language.viewport_extension_utf16());
        let split = number(&row["split"]);
        let mut worker = JavaUnitViewport::default();
        let prefix = force(&mut worker, &state, split);
        let old = java_syntax_utf16(&prefix).unwrap().unwrap();
        let edited = prefix.update(&edit(&prefix, &row), None).unwrap().state;
        assert!(java_syntax_utf16(&edited).unwrap().is_none());
        assert!(!worker.available(&edited, split).unwrap());
        assert!(worker.publication_plan(&edited).unwrap().is_none());
        let (rounds, ready) = worker.ensure(&edited, split, 0).unwrap();
        let restaged = ready.expect("verified rebind uses zero live rounds");
        assert_eq!(rounds, 0);
        assert!(!Arc::ptr_eq(&old, &restaged));
        assert_eq!(rows(restaged.tree()), row["partial"]["rows"]);
        assert_eq!(restaged.text(), edited.text());
        let completed = force(&mut worker, &edited, edited.text().len());
        assert_eq!(snapshot(&completed, &row), row["edited"]);

        // The low surrogate is outside coverage, but the tokenizer saw it.
        let mut worker = JavaUnitViewport::default();
        worker.ensure(&state, split, 100).unwrap();
        let observed = replace(&state, split..split + 1, &[0xde01]);
        let observed = state.update(&observed, None).unwrap().state;
        assert!(worker.ensure(&observed, split, 0).unwrap().1.is_none());
    }
}

#[test]
fn equal_text_accepts_only_tickets_for_the_same_revision_and_parser() {
    for row in fixtures("syntax") {
        let stock = java_language().configure(Some(top(&row)), None, None);
        let slot = Compartment::new();
        let state = editor(
            &row,
            Extension::group([
                slot.of(stock.viewport_extension_utf16()),
                StateConfig::default()
                    .with_change_filter(|_, _| ChangePermission::Reject)
                    .into(),
            ]),
        );
        let split = number(&row["split"]);
        let mut worker = JavaUnitViewport::default();
        worker.ensure(&state, split, 100).unwrap();
        let ticket = worker.publication_plan(&state).unwrap().unwrap();
        let switch = |state: &EditorState, extension| {
            let mut plan = ticket.clone();
            plan.effects.push(slot.reconfigure(extension));
            plan.apply(state).unwrap().state
        };
        let marker = NodeProp::new();
        let root = LanguageFacet::new(Some(LanguageData::default().with("probe", "custom Java")));
        let top = row["top"].as_str().unwrap().to_owned();
        let configured = stock.with_node_props(&[
            LANGUAGE_DATA.add(move |r| (r.name() == top).then(|| Some(root.clone()))),
            marker.add(|r| r.is_top().then_some(42)),
        ]);
        let replaced = switch(&state, configured.viewport_extension_utf16());
        let detached = switch(&state, Extension::default());
        let reattached = switch(&detached, stock.viewport_extension_utf16());
        let displaced = switch(&state, lezer_language().viewport_extension_utf16());
        let synchronous = switch(&state, stock.utf16_extension());
        let syntax = java_syntax_utf16(&synchronous).unwrap().unwrap();
        assert!(syntax.complete());
        assert_eq!(syntax.parsed_to(), state.text().len());
        let viewport_again = switch(&synchronous, stock.viewport_extension_utf16());
        let same = replace(&state, 0..1, &state.text().to_units()[..1]);
        assert!(!same.is_empty());
        let rejected = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&same)),
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        assert!(worker.available(&rejected, split).unwrap());
        assert!(
            java_syntax_utf16(&ticket.clone().apply(&rejected).unwrap().state)
                .unwrap()
                .is_some()
        );
        let edited = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&same)),
                unfiltered: true,
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        let independent = editor(&row, stock.viewport_extension_utf16());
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
            let ignored = ticket.clone().apply(next).unwrap().state;
            assert!(java_syntax_utf16(&ignored).unwrap().is_none());
        }
        assert!(worker.available(&state, split).unwrap());
        assert!(
            replaced
                .language_data_at::<&str>("probe", split, Assoc::After)
                .unwrap()
                .is_empty()
        );
        assert!(
            !stock
                .is_active_at_utf16(&replaced, split, Assoc::After)
                .unwrap()
        );
        let regions = stock.find_regions_utf16(&replaced).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0], 0..state.text().len());
        assert!(worker.ensure(&replaced, split, 0).unwrap().1.is_none());
        let full = force(&mut worker, &replaced, replaced.text().len());
        let syntax = java_syntax_utf16(&full).unwrap().unwrap();
        assert!(syntax.language() == &configured);
        assert_eq!(syntax.tree().root().prop(&marker), Some(&42));
        assert_eq!(
            full.language_data_at::<&str>("probe", split, Assoc::After)
                .unwrap(),
            ["custom Java"]
        );
    }
}

#[test]
fn strict_live_failure_does_not_reject_edits_or_discard_ready_syntax() {
    for row in fixtures("strict") {
        let strict = java_language().configure(Some(top(&row)), Some(true), None);
        let state = editor(&row, strict.viewport_extension_utf16());
        let sync = editor(&row, strict.utf16_extension());
        let changes = edit(&state, &row);
        assert!(matches!(
            sync.update(&changes, None),
            Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                _
            )))
        ));
        let accepted = state.update(&changes, None).unwrap().state;
        assert_eq!(accepted.text(), &changes.apply(state.text()).unwrap());
        assert!(java_syntax_utf16(&accepted).unwrap().is_none());
        let mut worker = JavaUnitViewport::default();
        let cutoff = number(&row["cutoff"]);
        let early = worker.ensure(&accepted, cutoff, 100).unwrap().1.unwrap();
        assert_eq!(rows(early.tree()), row["cutoffRows"]);
        let stop = number(&row["stop"]);
        let prefix = force(&mut worker, &accepted, stop);
        let syntax = java_syntax_utf16(&prefix).unwrap().unwrap();
        assert_eq!(rows(syntax.tree()), row["staged"]);
        let len = accepted.text().len();
        let error = worker.force(&prefix, len, 100).err().unwrap();
        assert!(
            matches!(error, JavaUnitViewportError::Parse(ParseError::UnexpectedToken { offset, .. }) if offset == number(&row["offset"]))
        );
        assert_eq!(worker.ensure(&accepted, len, 0).err(), Some(error));
        assert!(!worker.available(&prefix, len).unwrap());
        assert!(worker.available(&accepted, stop).unwrap());
        assert!(java_syntax_utf16(&accepted).unwrap().is_none());
        assert!(Arc::ptr_eq(
            &syntax,
            &java_syntax_utf16(&prefix).unwrap().unwrap()
        ));
        let after_error = worker
            .publication_plan(&accepted)
            .unwrap()
            .unwrap()
            .apply(&accepted)
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(
            &syntax,
            &java_syntax_utf16(&after_error).unwrap().unwrap()
        ));
        let at = number(&row["edit"][0]);
        let repair = replace(
            &prefix,
            at..at + row["edit"][2].as_array().unwrap().len(),
            &[],
        );
        let repaired = prefix.update(&repair, None).unwrap().state;
        assert_eq!(repaired.text(), state.text());
        assert!(!worker.available(&repaired, stop).unwrap());
        let complete = force(&mut worker, &repaired, repaired.text().len());
        assert_eq!(
            rows(java_syntax_utf16(&complete).unwrap().unwrap().tree()),
            row["repaired"]
        );
    }
}
