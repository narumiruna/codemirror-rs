use std::sync::{Arc, Mutex, OnceLock};

use codemirror_state::{
    Assoc, EditError, Precedence, Range, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, EditorSelection, EditorState,
        Extension, RangeSet, SelectionRange, StateConfig, StateField, StateFieldOptions, Text,
        TextInput, TransactionChanges, TransactionPlan, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{
    ATOMIC_RANGES, AtomicRange, EditorView, InputHandling, ViewUpdate, input_handler,
    update_listener,
};

type Log = Arc<Mutex<Vec<&'static str>>>;

fn record(log: &Log, entry: &'static str) {
    log.lock().unwrap().push(entry);
}

fn selection() -> EditorSelection {
    EditorSelection::new(
        vec![SelectionRange::new(5, 0), SelectionRange::new(7, 9)],
        0,
    )
    .unwrap()
}

fn doc() -> Text {
    Text::from_lines(&[&[65, 0xd83d, 0xdca9, 66, 67], &[120, 121, 122]]).unwrap()
}

fn view(doc: &Text, selection: EditorSelection, extensions: impl Into<Extension>) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(doc),
            selection,
            Extension::group([StateConfig::new(&[], true).into(), extensions.into()]),
        )
        .unwrap(),
    )
}

fn check_witness(name: &str, view: &EditorView, update: Option<&ViewUpdate>, log: &[&str]) {
    let encode = |values: Vec<String>, separator: &str| values.join(separator);
    let lines = encode(
        view.state()
            .text()
            .to_lines()
            .into_iter()
            .map(|line| encode(line.into_iter().map(|u| u.to_string()).collect(), ","))
            .collect(),
        "/",
    );
    let selection = view.state().selection();
    let ranges = encode(
        selection
            .ranges()
            .iter()
            .map(|range| {
                let assoc = match range.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                };
                format!("{}:{}:{assoc}", range.anchor(), range.head())
            })
            .collect(),
        ",",
    );
    let steps = update.map_or(&[][..], ViewUpdate::transactions);
    let tr = steps.first().map(|step| step.transaction());
    let event = tr
        .and_then(|tr| tr.annotation(Transaction::user_event_annotation()))
        .map_or("-", String::as_str);
    let explicit = u8::from(update.is_some_and(ViewUpdate::selection_set));
    let scroll = u8::from(tr.is_some_and(|tr| tr.scroll_into_view));
    let row = format!(
        "{name}\t{}\t{}\t{lines}\t{}:{ranges}\t{explicit}\t{event}\t{scroll}",
        log.join(","),
        steps.len(),
        selection.main_index()
    );
    let expected = include_str!("fixtures/utf16_view_input.tsv")
        .lines()
        .find(|line| line.split('\t').next() == Some(name))
        .unwrap();
    assert_eq!(row, expected);
}

#[test]
fn ordinary_defaults_match_stock() {
    let original = doc();
    let split = Text::from_lines(&[&[0xdc00, 13], &[113]]).unwrap();
    let lone = Text::from_lines(&[&[0xd800]]).unwrap();
    for (name, range, insert, after) in [
        ("repeat", 2..4, &lone, Some(SelectionRange::new(3, 3))),
        ("exact", 2..4, &split, Some(SelectionRange::new(4, 2))),
        ("map", 2..3, &split, None),
    ] {
        let config = if name == "exact" {
            StateConfig::new(&[124, 124], true)
        } else {
            StateConfig::default()
        };
        let mut view = view(&original, selection(), config);
        let update = view.apply_input(range, insert, after).unwrap();
        check_witness(name, &view, update.as_ref(), &[]);
    }
    let original = Text::from_lines(&[&[65, 66], &[67, 68]]).unwrap();
    let mut reparse = view(
        &original,
        EditorSelection::single(0, 5),
        StateConfig::new(&[124, 124], true),
    );
    let update = reparse
        .apply_input(
            2..4,
            &Text::from_lines(&[&[124, 124, 0xd800]]).unwrap(),
            None,
        )
        .unwrap();
    check_witness("reparse", &reparse, update.as_ref(), &[]);

    let original = Text::from_lines(&[&[97, 98, 99, 100]]).unwrap();
    let atoms = ATOMIC_RANGES.of(RangeSet::of(vec![Range::new(1, 3, AtomicRange)], false).unwrap());
    let mut atomic = view(&original, EditorSelection::single(2, 2), atoms);
    let update = atomic
        .apply_input(
            3..4,
            &Text::from_lines(&[&[33]]).unwrap(),
            Some(SelectionRange::new(4, 2)),
        )
        .unwrap();
    check_witness("atomic", &atomic, update.as_ref(), &[]);
}

#[test]
fn ordered_handlers_accept_only_one_cached_or_proposed_candidate() {
    for decision in ["consume", "default", "pass", "propose"] {
        let log = Log::default();
        let lifetime = Log::default();
        let inspected = Arc::new(Mutex::new(None::<EditorState>));
        let config = StateConfig::default()
            .with_change_filter({
                let log = log.clone();
                move |_, _| {
                    record(&log, "changes");
                    ChangePermission::Allow
                }
            })
            .with_candidate_filter({
                let log = log.clone();
                move |_| {
                    record(&log, "filter");
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_optional_candidate_extender({
                let log = log.clone();
                move |_| {
                    record(&log, "extend");
                    Ok(None)
                }
            });
        let field = StateField::define(
            |_| Ok(()),
            {
                let lifetime = lifetime.clone();
                move |_, _| {
                    record(&lifetime, "evaluate");
                    Ok(())
                }
            },
            StateFieldOptions::default().after_update({
                let lifetime = lifetime.clone();
                move |_, _, _, _| {
                    record(&lifetime, "accept");
                    Ok(())
                }
            }),
        );
        let middle = input_handler({
            let log = log.clone();
            let inspected = inspected.clone();
            let lifetime = lifetime.clone();
            move |input| {
                record(&log, "middle");
                assert_eq!(*lifetime.lock().unwrap(), ["evaluate"]);
                assert!(
                    input
                        .default_transaction()?
                        .state()?
                        .same_snapshot(inspected.lock().unwrap().as_ref().unwrap())
                );
                Ok(match decision {
                    "default" => InputHandling::UseDefault,
                    "propose" => {
                        let state = input.state();
                        let changes = ChangeSet::of(
                            state.text().len(),
                            [Change::new(0..0, Text::from_lines(&[&[33]])?)],
                        )?;
                        let candidate = state.prepare_transaction(&[TransactionSpec {
                            changes: Some(TransactionChanges::Prepared(&changes)),
                            user_event: Some("custom"),
                            ..TransactionSpec::default()
                        }])?;
                        *inspected.lock().unwrap() = Some(candidate.state()?.clone());
                        InputHandling::Propose(Box::new(candidate))
                    }
                    _ => InputHandling::Pass,
                })
            }
        });
        let high = input_handler({
            let log = log.clone();
            let inspected = inspected.clone();
            move |input| {
                record(&log, "high");
                assert_eq!(input.range(), 2..3);
                assert_eq!(input.text().to_units(), [0xd800]);
                if decision == "consume" {
                    return Ok(InputHandling::Consume);
                }
                let first = input.default_transaction()?;
                assert!(std::ptr::eq(first, input.default_transaction()?));
                assert!(first.start().same_snapshot(input.state()));
                *inspected.lock().unwrap() = Some(first.state()?.clone());
                Ok(InputHandling::Pass)
            }
        })
        .with_precedence(Precedence::High);
        let last = input_handler({
            let log = log.clone();
            move |_| {
                record(&log, "last");
                Ok(InputHandling::Pass)
            }
        });
        let listener = update_listener({
            let lifetime = lifetime.clone();
            move |update: &ViewUpdate| {
                assert_eq!(update.transactions().len(), 1);
                record(&lifetime, "publish");
                Ok(())
            }
        });
        let mut view = view(
            &doc(),
            selection(),
            Extension::group([
                middle,
                high,
                last,
                config.with_field(&field).into(),
                listener,
            ]),
        );
        let update = view
            .apply_input(2..3, &Text::from_lines(&[&[0xd800]]).unwrap(), None)
            .unwrap();
        check_witness(decision, &view, update.as_ref(), &log.lock().unwrap());
        if let Some(state) = inspected.lock().unwrap().as_ref() {
            assert!(view.state().same_snapshot(state));
        }
        let expected: &[_] = match decision {
            "consume" => &[],
            "propose" => &["evaluate", "evaluate", "accept", "publish"],
            _ => &["evaluate", "accept", "publish"],
        };
        assert_eq!(*lifetime.lock().unwrap(), expected);
    }
}

#[test]
fn rejects_invalid_input_before_handlers_and_invalid_proposals_before_publish() {
    let mut invalid_input = view(
        &doc(),
        selection(),
        input_handler(|_| panic!("invalid input reached a handler")),
    );
    let identity = invalid_input.state().snapshot_identity();
    for range in [std::ops::Range { start: 3, end: 2 }, 0..10] {
        assert_eq!(
            invalid_input
                .apply_input(range, &Text::default(), None)
                .unwrap_err(),
            EditError::InvalidRange
        );
    }
    assert_eq!(
        invalid_input
            .apply_input(0..1, &Text::default(), Some(SelectionRange::new(9, 9)))
            .unwrap_err(),
        EditError::InvalidSelection
    );
    assert!(identity.matches(invalid_input.state()));

    for expected in [
        EditError::MismatchedSnapshot,
        EditError::MismatchedLength,
        EditError::InvalidSelection,
    ] {
        static FOREIGN: OnceLock<EditorState> = OnceLock::new();
        let handler = input_handler(move |input| {
            let state = if expected == EditError::MismatchedSnapshot {
                FOREIGN.get_or_init(|| {
                    view(&doc(), selection(), Extension::default())
                        .state()
                        .clone()
                })
            } else {
                input.state()
            };
            assert_eq!(state.text(), input.state().text());
            let length = state.text().len();
            let mut plan = TransactionPlan::new(ChangeSet::of(
                length + usize::from(expected == EditError::MismatchedLength),
                [],
            )?);
            plan.selection = Some(EditorSelection::single(length + 1, length + 1));
            Ok(InputHandling::Propose(Box::new(plan.prepare(state))))
        });
        let listener = update_listener(|_| panic!("invalid proposal was published"));
        let mut view = view(&doc(), selection(), Extension::group([handler, listener]));
        let identity = view.state().snapshot_identity();
        assert_eq!(
            view.apply_input(2..3, &Text::default(), None).unwrap_err(),
            expected
        );
        assert!(identity.matches(view.state()));
    }
}

#[test]
fn a_default_error_is_cached_and_a_handler_can_still_consume() {
    let log = Log::default();
    let config = StateConfig::default().with_candidate_filter({
        let log = log.clone();
        move |_| {
            record(&log, "filter");
            Err(EditError::InvalidSelection)
        }
    });
    let handler = input_handler(|input| {
        for _ in 0..2 {
            assert_eq!(
                input.default_transaction().unwrap_err(),
                EditError::InvalidSelection
            );
        }
        Ok(InputHandling::Consume)
    });
    let mut view = view(
        &doc(),
        selection(),
        Extension::group([config.into(), handler]),
    );
    assert!(
        view.apply_input(2..3, &Text::default(), None)
            .unwrap()
            .is_none()
    );
    assert_eq!(*log.lock().unwrap(), ["filter"]);
}
