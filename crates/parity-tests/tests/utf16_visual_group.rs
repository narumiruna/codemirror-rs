//! Replay character, group, and subword motion captured by `fixtures/utf16_visual_group.mjs`.

use std::{
    slice::Iter,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc, EditError, LanguageData, Transaction,
    utf16::{
        EditorSelection, EditorState, Extension, PhraseMap, RangeSet, SelectionRange, StateConfig,
        Text, TextInput, TransactionPlan, UnitRange,
        commands::{self, GroupGeometry, SubwordGeometry},
        language_data_provider,
        view::{ANNOUNCE, ATOMIC_RANGES, AtomicRange},
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};

type RangeSnapshot = (usize, usize, i8, Option<u8>, Option<f64>, bool);

fn side(assoc: Assoc) -> i8 {
    match assoc {
        Assoc::Before => -1,
        Assoc::After => 1,
    }
}

fn range(value: &Value) -> SelectionRange {
    let (anchor, head, assoc, bidi, goal, undirectional): RangeSnapshot =
        serde_json::from_value(value.clone()).unwrap();
    if undirectional {
        EditorSelection::undirectional_range(anchor, head)
    } else {
        let assoc = match assoc {
            -1 => Some(Assoc::Before),
            0 => None,
            1 => Some(Assoc::After),
            _ => panic!("invalid association"),
        };
        EditorSelection::range(anchor, head, goal, bidi, assoc)
    }
}

fn show_range(r: &SelectionRange) -> RangeSnapshot {
    (
        r.anchor(),
        r.head(),
        r.assoc().map_or(0, side),
        r.bidi_level(),
        r.goal_column(),
        r.undirectional(),
    )
}

fn show(selection: &EditorSelection) -> Value {
    json!({"main": selection.main_index(), "ranges": selection.ranges().iter().map(show_range).collect::<Vec<_>>()})
}

struct Walk<'a> {
    context: &'a str,
    calls: Iter<'a, Value>,
    dictionary: Iter<'a, Value>,
}

impl GroupGeometry for Walk<'_> {
    fn move_by_char(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        accept: &mut dyn FnMut(&[u16]) -> bool,
    ) -> Option<SelectionRange> {
        let context = self.context;
        let call = self
            .calls
            .next()
            .unwrap_or_else(|| panic!("{context}: unexpected walk"));
        assert_eq!(
            json!(show_range(&start)),
            call["start"],
            "{context}: walk start"
        );
        assert_eq!(
            json!(direction == Assoc::After),
            call["forward"],
            "{context}: walk direction"
        );
        let clusters: Vec<(Vec<u16>, bool)> =
            serde_json::from_value(call["clusters"].clone()).unwrap();
        for (units, expected) in clusters {
            assert_eq!(accept(&units), expected, "{context}: classify {units:04x?}");
        }
        Some(range(&call["target"]))
    }
}

impl SubwordGeometry for Walk<'_> {
    fn word_boundary(&mut self, units: &[u16], direction: Assoc) -> Option<usize> {
        let context = self.context;
        let call = self
            .dictionary
            .next()
            .unwrap_or_else(|| panic!("{context}: unexpected segmentation"));
        assert_eq!(json!(units), call["text"], "{context}: segmentation text");
        assert_eq!(
            json!(direction == Assoc::After),
            call["forward"],
            "{context}: segmentation direction"
        );
        serde_json::from_value(call["boundary"].clone()).unwrap()
    }
}

fn character_or_group(
    command: &str,
    state: &EditorState,
    walk: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    match command {
        "cursorCharForward" => commands::cursor_char(state, Assoc::After, walk),
        "cursorCharBackward" => commands::cursor_char(state, Assoc::Before, walk),
        "selectCharForward" => commands::select_char(state, Assoc::After, walk),
        "selectCharBackward" => commands::select_char(state, Assoc::Before, walk),
        "cursorGroupForward" => commands::cursor_group(state, Assoc::After, walk),
        "cursorGroupBackward" => commands::cursor_group(state, Assoc::Before, walk),
        "selectGroupForward" => commands::select_group(state, Assoc::After, walk),
        "selectGroupBackward" => commands::select_group(state, Assoc::Before, walk),
        "cursorGroupForwardWin" => commands::cursor_group_forward_win(state, walk),
        "selectGroupForwardWin" => commands::select_group_forward_win(state, walk),
        "deleteGroupForwardWin" => commands::delete_group_forward_win(state, walk),
        _ => panic!("unknown command: {command}"),
    }
}

#[test]
fn visual_movement_matches_pinned_walks_and_transactions() {
    for line in include_str!("fixtures/utf16_visual_group.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let mut config = StateConfig::new(separator.as_deref().unwrap_or_default(), true)
            .with_read_only(row["readOnly"] == true);
        if let Some(phrase) =
            serde_json::from_value::<Option<Vec<u16>>>(row["phrase"].clone()).unwrap()
        {
            config = config.with_phrases(Arc::new(PhraseMap::from([(
                "Selection deleted".encode_utf16().collect(),
                phrase,
            )])));
        }
        let word_before: Option<(usize, Vec<u16>)> =
            serde_json::from_value(row["wordBefore"].clone()).unwrap();
        let word_queries = Arc::new(Mutex::new(Vec::new()));
        let provider = language_data_provider({
            let word_queries = word_queries.clone();
            move |_, pos, assoc| {
                word_queries.lock().unwrap().push((pos, side(assoc)));
                word_before
                    .as_ref()
                    .filter(|(end, _)| pos < *end)
                    .map(|(_, units)| {
                        Arc::new(LanguageData::default().with("wordChars", units.clone()))
                    })
                    .into_iter()
                    .collect()
            }
        });
        let atoms: Vec<Vec<[usize; 2]>> = serde_json::from_value(row["atoms"].clone()).unwrap();
        let atoms = atoms.into_iter().map(|set| {
            let ranges = set
                .into_iter()
                .map(|[from, to]| UnitRange::new(from, to, AtomicRange))
                .collect();
            ATOMIC_RANGES.of(RangeSet::of(ranges, false).unwrap())
        });
        let initial = &row["initial"];
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::new(
                initial["ranges"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(range)
                    .collect(),
                serde_json::from_value(initial["main"].clone()).unwrap(),
            )
            .unwrap(),
            Extension::group([config.into(), provider].into_iter().chain(atoms)),
        )
        .unwrap();
        assert_eq!(show(state.selection()), *initial, "{name}");
        for step in row["steps"].as_array().unwrap() {
            let command = step["command"].as_str().unwrap();
            let context = format!("{name}: {command}");
            let mut walk = Walk {
                context: &context,
                calls: step["calls"].as_array().unwrap().iter(),
                dictionary: step["dictionary"].as_array().unwrap().iter(),
            };
            let plan = match command {
                "cursorSubwordForward" => commands::cursor_subword(&state, Assoc::After, &mut walk),
                "cursorSubwordBackward" => {
                    commands::cursor_subword(&state, Assoc::Before, &mut walk)
                }
                "selectSubwordForward" => commands::select_subword(&state, Assoc::After, &mut walk),
                "selectSubwordBackward" => {
                    commands::select_subword(&state, Assoc::Before, &mut walk)
                }
                _ => character_or_group(command, &state, &mut walk),
            }
            .unwrap_or_else(|error| panic!("{context}: {error:?}"));
            assert!(walk.calls.as_slice().is_empty(), "{context}: missing walks");
            assert!(
                walk.dictionary.as_slice().is_empty(),
                "{context}: missing segmentation"
            );
            assert_eq!(
                json!(std::mem::take(&mut *word_queries.lock().unwrap())),
                step["wordQueries"],
                "{context}: word queries"
            );
            let plan = if command.contains("Subword") {
                plan
            } else {
                let base = if row["rtl"] == true {
                    Direction::Rtl
                } else {
                    Direction::Ltr
                };
                let mut geometry = commands::bidi_group_geometry(&state, |_| base);
                let computed = character_or_group(command, &state, &mut geometry)
                    .unwrap_or_else(|error| panic!("{context}: native walk: {error:?}"));
                assert_eq!(
                    json!(std::mem::take(&mut *word_queries.lock().unwrap())),
                    step["wordQueries"],
                    "{context}: native walk word queries"
                );
                computed
            };
            let expected = &step["dispatch"];
            assert_eq!(plan.is_none(), expected.is_null(), "{context}: handled");
            let Some(plan) = plan else { continue };
            assert_eq!(
                serde_json::from_str::<Value>(&plan.changes.to_json()).unwrap(),
                expected["changes"],
                "{context}: changes"
            );
            assert_eq!(
                show(plan.selection.as_ref().unwrap()),
                expected["selection"],
                "{context}: planned selection"
            );
            assert_eq!(
                json!(plan.scroll_into_view),
                expected["scroll"],
                "{context}: reveal"
            );
            assert_eq!(plan.annotations.len(), 1, "{context}: extra annotations");
            let applied = state
                .resolve_transaction(&[plan.as_spec()])
                .unwrap()
                .apply(&state)
                .unwrap();
            let announcement: Vec<_> = applied
                .effects
                .iter()
                .map(|effect| {
                    effect
                        .get(&ANNOUNCE)
                        .unwrap_or_else(|| panic!("{context}: unexpected effect"))
                })
                .collect();
            assert_eq!(
                json!(announcement),
                expected["announce"],
                "{context}: effects"
            );
            assert_eq!(
                json!(applied.annotation(Transaction::user_event_annotation())),
                expected["event"],
                "{context}: event"
            );
            assert_eq!(
                json!(applied.state.text().to_lines()),
                expected["lines"],
                "{context}: applied text"
            );
            assert_eq!(
                show(applied.state.selection()),
                expected["selection"],
                "{context}: applied selection"
            );
            let restored = applied
                .state
                .update(&applied.inverse, Some(state.selection().clone()))
                .unwrap();
            assert_eq!(restored.state, state, "{context}: inverse");
            assert!(
                word_queries.lock().unwrap().is_empty(),
                "{context}: apply queried language data"
            );
        }
    }
}

#[test]
fn invalid_visual_group_geometry_cannot_publish_a_plan() {
    struct Reply(Option<SelectionRange>);
    impl GroupGeometry for Reply {
        fn move_by_char(
            &mut self,
            _: SelectionRange,
            _: Assoc,
            _: &mut dyn FnMut(&[u16]) -> bool,
        ) -> Option<SelectionRange> {
            self.0
        }
    }
    let state = EditorState::new_with_config(
        TextInput::Units(&[0xd83d, 0xde00, 0x61]),
        EditorSelection::single(1, 1),
        StateConfig::default(),
    )
    .unwrap();
    for invalid in [
        None,
        Some(SelectionRange::new(0, 4)),
        Some(SelectionRange::new(0, 1)),
        Some(SelectionRange::new(4, 4)),
        Some(EditorSelection::cursor(2, None, None, Some(f64::NAN))),
    ] {
        assert!(matches!(
            commands::select_group(&state, Assoc::After, &mut Reply(invalid)),
            Err(EditError::InvalidSelection)
        ));
        assert!(matches!(
            commands::delete_group_forward_win(&state, &mut Reply(invalid)),
            Err(EditError::InvalidSelection)
        ));
    }
}
