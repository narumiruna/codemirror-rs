use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use codemirror_rs::{
    Assoc, ConfigurationError, Transaction as ByteTransaction,
    language::{
        json::{
            JsonUnitSyntax, JsonUnitViewport, JsonUnitViewportError, json_syntax_utf16,
            select_json_parent_syntax_utf16,
        },
        lezer::{NodeProp, ParseError},
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
    },
    language_data::{JsonLanguage, json_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateField, Text,
        TextInput, TransactionPlan, close_brackets::CloseBracketSyntax,
    },
};
use serde_json::{Value, json};

fn document(row: &Value) -> Text {
    let units: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn new_state(text: &Text, extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(3, 3),
        extensions,
    )
    .unwrap()
}

fn rows(syntax: &JsonUnitSyntax) -> Value {
    let mut output = Vec::new();
    let mut pending = vec![syntax.tree().root()];
    while let Some(node) = pending.pop() {
        let range = node.range();
        output.push(json!([node.name(), range.start, range.end]));
        pending.extend(node.children().rev());
    }
    json!(output)
}

fn snapshot(state: &EditorState, probe: &Value) -> Value {
    let syntax = json_syntax_utf16(state).unwrap().unwrap();
    let parent = select_json_parent_syntax_utf16(state).unwrap().map(|plan| {
        let range = plan.selection.as_ref().unwrap().main();
        json!([
            range.anchor(),
            range.head(),
            range.assoc().map_or(0, |assoc| match assoc {
                Assoc::Before => -1,
                Assoc::After => 1,
            }),
            range.undirectional(),
            plan.is_user_event("select"),
            plan.scroll_into_view
        ])
    });
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    let indentation = probe
        .as_array()
        .unwrap()
        .iter()
        .map(|at| {
            let at = at.as_u64().unwrap() as usize;
            (at <= state.text().len())
                .then(|| get_indentation(&cx, at).unwrap())
                .flatten()
        })
        .collect::<Vec<_>>();
    let fold =
        foldable(state, state.text().line(1).unwrap().range).map(|range| [range.start, range.end]);
    json!({"rows": rows(&syntax), "parent": parent, "indentation": indentation, "fold": fold})
}

fn force(
    worker: &mut JsonUnitViewport,
    state: &EditorState,
    upto: usize,
    rounds: usize,
) -> EditorState {
    worker.force(state, upto, rounds).unwrap().unwrap().state
}

#[test]
fn pinned_cutoffs_publication_queries_and_edits() {
    for row in include_str!("fixtures/json_utf16_viewport.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let probe = &row["probe"];
        let language = json_language().configure(
            Some(row["strict"] == true || row["kind"] == "strict edit"),
            None,
        );
        let text = document(&row);
        let mut worker = JsonUnitViewport::default();
        let start = new_state(&text, language.viewport_extension_utf16());
        assert!(json_syntax_utf16(&start).unwrap().is_none());
        let triggers = |state: &EditorState| {
            state
                .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", 3, Assoc::After)
                .unwrap()
        };
        assert!(triggers(&start).is_empty());
        let initial = force(&mut worker, &start, 0, 50);
        assert_eq!(triggers(&initial).len(), 1);
        match row["kind"].as_str().unwrap() {
            "publish" => {
                assert_eq!(snapshot(&initial, probe), row["original"]);
                let (_, ready) = worker.ensure(&initial, 3, 50).unwrap();
                let ready = ready.unwrap();
                assert_eq!(rows(&ready), row["stage"]["rows"]);
                assert_eq!(ready.parsed_to(), 3);
                let available = [3, 4].map(|at| worker.available(&initial, at).unwrap());
                assert_eq!(json!(available), row["stage"]["available"]);
                let unchanged = snapshot(&initial, probe) == row["original"];
                assert_eq!(json!(unchanged), row["stage"]["unchanged"]);
                let mut publish = worker.publication_plan(&initial).unwrap().unwrap();
                publish.selection = Some(EditorSelection::single(3, 3));
                let selection = publish.apply(&initial).unwrap().state;
                assert!(Arc::ptr_eq(
                    &ready,
                    &json_syntax_utf16(&selection).unwrap().unwrap()
                ));
                let prefix = force(&mut worker, &initial, 3, 0);
                assert!(Arc::ptr_eq(
                    &ready,
                    &json_syntax_utf16(&prefix).unwrap().unwrap()
                ));
                assert_eq!(snapshot(&prefix, probe), row["prefix"]);
                let near_end = force(&mut worker, &prefix, text.len() - 1, 50);
                let syntax = json_syntax_utf16(&near_end).unwrap().unwrap();
                assert_eq!(syntax.parsed_to(), text.len() - 1);
                assert_eq!(
                    json!({"state":snapshot(&near_end, probe), "complete":syntax.complete()}),
                    row["beforeEof"]
                );
                let end = force(&mut worker, &near_end, text.len(), 50);
                let syntax = json_syntax_utf16(&end).unwrap().unwrap();
                assert_eq!(
                    json!({"state":snapshot(&end, probe), "complete":syntax.complete()}),
                    row["end"]
                );
                assert!(worker.force(&end, text.len(), 0).unwrap().is_none());
                assert_eq!(snapshot(&initial, probe), row["original"]);
            }
            "edit" => {
                let prefix = force(&mut worker, &initial, 3, 50);
                assert_eq!(snapshot(&prefix, probe), row["old"]);
                let change = &row["change"];
                let units: Vec<u16> = serde_json::from_value(change[2].clone()).unwrap();
                let from = change[0].as_u64().unwrap() as usize;
                let to = change[1].as_u64().unwrap() as usize;
                let change = Change::new(from..to, Text::from_lines(&[&units]).unwrap());
                let edited = prefix
                    .update(&ChangeSet::of(text.len(), [change]).unwrap(), None)
                    .unwrap()
                    .state;
                assert!(json_syntax_utf16(&edited).unwrap().is_none());
                let target = edited.text().len();
                let (resumed, stage) = worker.ensure(&edited, target, 100).unwrap();
                let (cold, _) = JsonUnitViewport::default()
                    .ensure(&edited, target, 100)
                    .unwrap();
                if row["name"] == "unread tail" {
                    assert!(resumed < cold, "reused live work: {resumed} < {cold}");
                } else {
                    assert_eq!(resumed, cold, "an observed input was edited");
                }
                assert!(stage.unwrap().complete());
                let end = force(&mut worker, &edited, target, 0);
                assert_eq!(snapshot(&end, probe), row["after"]);
                assert_eq!(snapshot(&prefix, probe), row["old"]);
            }
            "strict edit" => {
                let original = force(&mut worker, &initial, text.len(), 50);
                let offset = row["offset"].as_u64().unwrap() as usize;
                let changes = ChangeSet::of(
                    text.len(),
                    [Change::new(offset..text.len(), Text::default())],
                )
                .unwrap();
                let edited = original.update(&changes, None).unwrap().state;
                let target = edited.text().len();
                // First retain a publication for this edited document.
                let partial = force(&mut worker, &edited, 3, 50);
                let error = worker.force(&partial, target, 100).unwrap_err();
                assert!(
                    matches!(error, JsonUnitViewportError::Parse(ParseError::UnexpectedToken { offset: at, .. }) if at == offset)
                );
                let retained = json_syntax_utf16(&partial).unwrap().unwrap();
                assert!(Arc::ptr_eq(
                    &retained,
                    &worker.ensure(&partial, 3, 0).unwrap().1.unwrap()
                ));
                assert!(worker.publication_plan(&partial).unwrap().is_none());
                let fix = ChangeSet::of(
                    target,
                    [Change::new(
                        target..target,
                        Text::from_lines(&[&[0x5d]]).unwrap(),
                    )],
                )
                .unwrap();
                let repaired = partial.update(&fix, None).unwrap().state;
                assert!(!worker.available(&repaired, 3).unwrap());
                let reparsed = force(&mut worker, &repaired, repaired.text().len(), 50);
                let end = json_syntax_utf16(&original).unwrap().unwrap();
                assert!(end.complete());
                assert_eq!(
                    rows(&json_syntax_utf16(&reparsed).unwrap().unwrap()),
                    rows(&end)
                );
                assert!(
                    new_state(&text, language.utf16_extension())
                        .update(&changes, None)
                        .is_err()
                );
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn packed_prefix_stays_private_until_published_and_coverage_increases() {
    let depth = 2503;
    let mut source = vec![u16::from(b'['); depth];
    source.extend(format!("\"{}xx\"", "é😀".repeat(339)).encode_utf16());
    source.extend(std::iter::repeat_n(u16::from(b']'), depth));
    let end = source.len();
    let cut = end - 1;
    source.extend([32, 32]);
    let text = Text::from_lines(&[&source]).unwrap();
    let language = json_language().configure(Some(true), None);
    let mut worker = JsonUnitViewport::default();
    let start = new_state(&text, language.viewport_extension_utf16());
    let prior = force(&mut worker, &start, cut - 1, 7000);
    let old = json_syntax_utf16(&prior).unwrap().unwrap();
    assert_eq!(old.parsed_to(), cut - 1);
    assert!(!worker.available(&prior, cut).unwrap());

    let (rounds, ready) = worker.ensure(&prior, cut, 1).unwrap();
    assert_eq!(rounds, 1);
    let ready = ready.unwrap();
    assert_eq!(ready.parsed_to(), cut);
    assert!(!ready.complete());
    assert_eq!(ready.tree().root().range(), 0..end);
    // Lezer drops the innermost Array at the packed-depth boundary.
    let string = ready.resolve(2504, None).unwrap();
    assert_eq!(ready.range(string), 2503..3524);
    assert_eq!(ready.range(ready.parent(string).unwrap()), 2501..3526);
    assert!(Arc::ptr_eq(
        &old,
        &json_syntax_utf16(&prior).unwrap().unwrap()
    ));
    assert!(worker.available(&prior, cut).unwrap());
    assert!(!worker.available(&prior, cut + 1).unwrap());

    let published = force(&mut worker, &prior, cut, 0);
    assert!(Arc::ptr_eq(
        &ready,
        &json_syntax_utf16(&published).unwrap().unwrap()
    ));
    assert!(worker.force(&published, cut - 1, 0).unwrap().is_none());
    let complete = force(&mut worker, &published, text.len(), 10);
    let complete = json_syntax_utf16(&complete).unwrap().unwrap();
    assert_eq!(complete.parsed_to(), text.len());
    assert!(complete.complete());
    // The pinned whole parse drops the same innermost Array at EOF.
    let string = complete.resolve(2504, None).unwrap();
    assert_eq!(complete.range(string), 2503..3524);
    assert_eq!(complete.range(complete.parent(string).unwrap()), 2501..3526);
    assert!(Arc::ptr_eq(
        &old,
        &json_syntax_utf16(&prior).unwrap().unwrap()
    ));
    assert!(Arc::ptr_eq(
        &ready,
        &json_syntax_utf16(&published).unwrap().unwrap()
    ));
}

#[test]
fn a_stage_does_not_cross_a_document_or_parser_revision() {
    let text = Text::from_lines(&[&"[\"abc\",0]".encode_utf16().collect::<Vec<_>>()]).unwrap();
    let key = NodeProp::new();
    let configured = |value| {
        let source = key.add(move |row| (row.name() == "String").then_some(value));
        json_language().with_node_props(&[source])
    };
    let first = configured(1);
    let second = configured(2);
    let compartment = Compartment::new();
    let current = new_state(&text, compartment.of(first.viewport_extension_utf16()));
    let mut worker = JsonUnitViewport::default();
    assert!(worker.ensure(&current, text.len(), 1).unwrap().1.is_none());
    // A lower request does not wait for EOF or repeat a live round.
    assert_eq!(
        worker
            .ensure(&current, 0, 0)
            .unwrap()
            .1
            .unwrap()
            .parsed_to(),
        0
    );
    let (_, ready) = worker.ensure(&current, 3, 50).unwrap();
    let ready = ready.unwrap();
    let plan = worker.publication_plan(&current).unwrap().unwrap();
    let same_text_edit =
        ChangeSet::of(text.len(), [Change::new(3..4, text.slice(3..4).unwrap())]).unwrap();
    let edited = current.update(&same_text_edit, None).unwrap().state;
    let disconnected = new_state(&text, first.viewport_extension_utf16());
    let mut replace = TransactionPlan::new(ChangeSet::of(text.len(), []).unwrap());
    replace
        .effects
        .push(compartment.reconfigure(second.viewport_extension_utf16()));
    let replaced = replace.apply(&current).unwrap().state;
    for state in [&edited, &disconnected, &replaced] {
        assert!(worker.publication_plan(state).unwrap().is_none());
        assert!(
            json_syntax_utf16(&plan.clone().apply(state).unwrap().state)
                .unwrap()
                .is_none()
        );
    }
    let marker = |language: &JsonLanguage| {
        *language
            .node_types()
            .find(|row| row.name() == "String")
            .unwrap()
            .prop(&key)
            .unwrap()
    };
    assert_eq!(marker(ready.language()), 1);
    let changed = force(&mut worker, &replaced, 3, 50);
    assert_eq!(
        marker(json_syntax_utf16(&changed).unwrap().unwrap().language()),
        2
    );
    assert_eq!(marker(ready.language()), 1);
    let mut remove = TransactionPlan::new(ChangeSet::of(text.len(), []).unwrap());
    remove
        .effects
        .push(compartment.reconfigure(Extension::default()));
    let removed = remove.apply(&changed).unwrap().state;
    assert!(worker.ensure(&removed, 0, 50).unwrap().1.is_none());
}

#[test]
fn failed_publication_can_retry_without_live_work() {
    let text = Text::from_lines(&[&"[\"abc\"]".encode_utf16().collect::<Vec<_>>()]).unwrap();
    let reject = Arc::new(AtomicBool::new(true));
    let check = StateField::new(|_| Ok(()), {
        let reject = reject.clone();
        move |_, update| {
            if update
                .transaction()
                .annotation(ByteTransaction::add_to_history_annotation())
                == Some(&false)
                && reject.load(Ordering::Relaxed)
            {
                Err(ConfigurationError::InvalidFieldData)
            } else {
                Ok(())
            }
        }
    });
    let state = new_state(
        &text,
        Extension::group([json_language().viewport_extension_utf16(), (&check).into()]),
    );
    let mut worker = JsonUnitViewport::default();
    assert!(matches!(
        worker.force(&state, 3, 50),
        Err(JsonUnitViewportError::State(_))
    ));
    assert!(json_syntax_utf16(&state).unwrap().is_none());
    let (rounds, ready) = worker.ensure(&state, 3, 0).unwrap();
    assert_eq!(rounds, 0);
    reject.store(false, Ordering::Relaxed);
    let accepted = force(&mut worker, &state, 3, 0);
    assert!(Arc::ptr_eq(
        &ready.unwrap(),
        &json_syntax_utf16(&accepted).unwrap().unwrap()
    ));
}
