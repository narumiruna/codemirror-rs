use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    Assoc, EditError, Range, Transaction,
    utf16::{
        ChangePermission, EditorSelection, EditorState, Extension, RangeSet, SelectionRange,
        StateConfig, Text, TextInput,
    },
};
use codemirror_view::view::utf16::{
    ATOMIC_RANGES, AtomicRange, CompositionInput, CompositionPhase, EditorView, input_handler,
    plan_composition_input, plan_composition_start,
};

fn number(s: &str) -> usize {
    s.parse().unwrap()
}

fn units(s: &str) -> Vec<u16> {
    s.split(',')
        .filter(|unit| !unit.is_empty())
        .map(|unit| unit.parse().unwrap())
        .collect()
}

fn text(s: &str) -> Text {
    let lines = s.split('/').map(units).collect::<Vec<_>>();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn encode_text(doc: &Text) -> String {
    doc.to_lines()
        .iter()
        .map(|line| {
            line.iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn selection(s: &str) -> EditorSelection {
    let (main, ranges) = s.split_once(':').unwrap();
    let ranges = ranges
        .split(',')
        .map(|range| {
            let [anchor, head, assoc] = range.split(':').collect::<Vec<_>>().try_into().unwrap();
            let assoc = match assoc {
                "-1" => Some(Assoc::Before),
                "1" => Some(Assoc::After),
                "0" => None,
                _ => panic!("invalid association"),
            };
            EditorSelection::range(number(anchor), number(head), None, None, assoc)
        })
        .collect();
    EditorSelection::new(ranges, number(main)).unwrap()
}

fn encode_selection(selection: &EditorSelection) -> String {
    let ranges = selection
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
        .collect::<Vec<_>>()
        .join(",");
    format!("{}:{ranges}", selection.main_index())
}

fn replay(prefix: &str) {
    let mut cases = 0;
    for row in include_str!("fixtures/utf16_composition.tsv").lines() {
        let [
            name,
            doc,
            sel,
            separator,
            policy,
            offer,
            edits,
            after,
            after_sel,
            explicit,
            event,
            scroll,
        ] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        if !offer.starts_with(prefix) {
            continue;
        }
        cases += 1;
        let config = StateConfig::new(&units(if separator == "-" { "" } else { separator }), true);
        let mut extensions = vec![input_handler(|_| {
            panic!("composition ran an ordinary handler")
        })];
        let filter_calls = Arc::new(AtomicUsize::new(0));
        let config = match policy {
            "readonly" => config.with_read_only(true),
            "reject" => config.with_change_filter({
                let filter_calls = Arc::clone(&filter_calls);
                move |_, plan| {
                    filter_calls.fetch_add(1, Ordering::Relaxed);
                    assert!(plan.is_user_event("input.type.compose.start"));
                    assert_eq!(plan.changes.iter_changes(true).count(), 2);
                    assert_eq!(
                        plan.changes.iter_changes(true).next().unwrap().2.to_units(),
                        [0xd800]
                    );
                    ChangePermission::Reject
                }
            }),
            "atomic" => {
                extensions.push(
                    ATOMIC_RANGES
                        .of(RangeSet::of(vec![Range::new(1, 3, AtomicRange)], false).unwrap()),
                );
                config
            }
            "-" => config,
            _ => panic!("unknown policy"),
        };
        extensions.push(config.into());
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text(doc)),
            selection(sel),
            Extension::group(extensions),
        )
        .unwrap();
        let pair = |s: &str| {
            let (a, b) = s.split_once(',').unwrap_or((s, s));
            (number(a), number(b))
        };
        let mut view = EditorView::new(state.clone());
        let plan = match offer.split(':').collect::<Vec<_>>().as_slice() {
            ["start", first, last] => plan_composition_start(&state, |pos| {
                let main = state.selection().main();
                assert!(pos == main.from() || pos == main.to());
                Some(number(if pos == main.from() { first } else { last }))
            }),
            ["edit", from, to, phase, node, next, insert] => plan_composition_input(
                &state,
                CompositionInput {
                    range: number(from)..number(to),
                    text: &text(insert),
                    selection: (*next != "-").then(|| {
                        let (a, b) = pair(next);
                        SelectionRange::new(a, b)
                    }),
                    node: (*node != "-").then(|| {
                        let (a, b) = pair(node);
                        a..b
                    }),
                    phase: if *phase == "1" {
                        CompositionPhase::Start
                    } else {
                        CompositionPhase::Continue
                    },
                },
            ),
            _ => panic!("unknown offer"),
        }
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(plan.is_some(), event != "-", "{name}");
        assert_eq!(
            filter_calls.load(Ordering::Relaxed),
            0,
            "{name}: before dispatch"
        );
        let update = plan
            .as_ref()
            .map(|plan| view.dispatch(&[plan.as_spec()]).unwrap());
        assert_eq!(
            filter_calls.load(Ordering::Relaxed),
            usize::from(policy == "reject"),
            "{name}: after dispatch"
        );
        let step = update.as_ref().map(|update| {
            assert!(update.start_state().same_snapshot(&state), "{name}");
            assert_eq!(update.transactions().len(), 1, "{name}");
            &update.transactions()[0]
        });
        let actual_edits = step.map_or_else(String::new, |step| {
            step.changes()
                .iter_changes(true)
                .map(|(old, _, insert)| {
                    format!("{}:{}:{}", old.start, old.end, encode_text(&insert))
                })
                .collect::<Vec<_>>()
                .join(";")
        });
        let actual_event = step
            .and_then(|step| {
                step.transaction()
                    .annotation(Transaction::user_event_annotation())
            })
            .map_or("-", String::as_str);
        assert_eq!(actual_edits, edits, "{name}: accepted replacement sections");
        assert_eq!(
            encode_text(view.state().text()),
            after,
            "{name}: exact lines"
        );
        assert_eq!(
            encode_selection(view.state().selection()),
            after_sel,
            "{name}: selection"
        );
        assert_eq!(
            step.is_some_and(|step| step.selection_set()),
            explicit == "1",
            "{name}"
        );
        assert_eq!(actual_event, event, "{name}");
        assert_eq!(
            step.is_some_and(|step| step.transaction().scroll_into_view),
            scroll == "1",
            "{name}"
        );
    }
    assert!(cases > 0);
}

#[test]
fn composition_edits_match_pinned_view() {
    replay("edit:");
}

#[test]
fn initial_block_deletion_matches_pinned_view() {
    replay("start:");
}

#[test]
fn missing_geometry_and_invalid_offers_do_not_produce_plans() {
    let state = EditorState::new(text("55296/56320"), EditorSelection::single(0, 3)).unwrap();
    assert!(
        plan_composition_start(&state, |pos| (pos == 0).then_some(0))
            .unwrap()
            .is_none()
    );
    let insert = text("55296");
    let input = CompositionInput {
        range: 0..1,
        text: &insert,
        selection: None,
        node: None,
        phase: CompositionPhase::Start,
    };
    for offer in [
        CompositionInput {
            range: 0..4,
            ..input.clone()
        },
        CompositionInput {
            node: Some(1..4),
            ..input.clone()
        },
    ] {
        assert_eq!(
            plan_composition_input(&state, offer).unwrap_err(),
            EditError::InvalidRange
        );
    }
    let invalid_selection = CompositionInput {
        selection: Some(SelectionRange::new(4, 3)),
        ..input.clone()
    };
    assert_eq!(
        plan_composition_input(&state, invalid_selection).unwrap_err(),
        EditError::InvalidSelection
    );
    let read_only = EditorState::new_with_config(
        TextInput::Text(state.text()),
        state.selection().clone(),
        StateConfig::default().with_read_only(true),
    )
    .unwrap();
    assert!(plan_composition_input(&read_only, input).unwrap().is_none());
}
