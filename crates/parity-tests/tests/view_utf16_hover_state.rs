use std::{collections::HashMap, sync::Arc};

use codemirror_rs::{
    Transaction,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
    view::utf16::tooltips::{
        HoverOptions, HoverUntil, SHOW_TOOLTIP, Tooltip, TooltipId, active_tooltips,
        close_hover_tooltips, get_tooltip, has_hover_tooltips, hover_tooltip,
    },
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn shape(tip: &Tooltip) -> Value {
    json!([tip.pos, tip.end, tip.above, tip.arrow])
}

fn named(tip: &Tooltip, names: &HashMap<TooltipId, String>) -> Value {
    json!([names[&tip.id()], tip.pos, tip.end, tip.above, tip.arrow])
}

fn make_tip(data: &Value, names: &mut HashMap<TooltipId, String>) -> Tooltip {
    let mut tip = Tooltip::new(number(&data[1]));
    tip.end = (!data[2].is_null()).then(|| number(&data[2]));
    tip.above = data[3].as_bool().unwrap();
    tip.arrow = data[4].as_bool().unwrap();
    names.insert(tip.id(), data[0].as_str().unwrap().into());
    tip
}

#[test]
fn replays_lossless_hover_state_and_the_shared_host() {
    let mut lines = include_str!("fixtures/view_utf16_hover_state.jsonl").lines();
    let pin: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(pin["package"], "@codemirror/view@6.44.0");
    let mut names = HashMap::new();
    let direct = Tooltip::new(0);
    names.insert(direct.id(), "direct".into());
    let direct = SHOW_TOOLTIP.of(Some(direct));
    let sources = [
        hover_tooltip(HoverOptions {
            hide_on: Some(Arc::new(|update, tip| {
                tip.end.is_none() && update.transaction().is_user_event("discard")
            })),
            ..HoverOptions::default()
        }),
        hover_tooltip(HoverOptions {
            hide_on_change: true,
            ..HoverOptions::default()
        }),
    ];
    let configuration = |order: &[usize]| {
        Extension::group(
            std::iter::once(direct.clone()).chain(order.iter().map(|&at| sources[at].extension())),
        )
    };
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text(&pin["lines"])),
        EditorSelection::single(0, 0),
        configuration(&[0, 1]),
    )
    .unwrap();
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = &row["step"];
        let name = step["name"].as_str().unwrap();
        let mut effects = Vec::new();
        if let Some(open) = step["open"].as_array() {
            let tooltips = open[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|data| make_tip(data, &mut names))
                .collect();
            let until: Option<HoverUntil> = if step["locked"] == true {
                Some(Arc::new(|update| {
                    update.state().selection().main().head() >= 5
                }))
            } else {
                None
            };
            effects.extend(sources[number(&open[0])].show(tooltips, until));
        } else if let Some(order) = step["order"].as_array() {
            effects
                .push(configuration(&order.iter().map(number).collect::<Vec<_>>()).reconfigure());
        } else if let Some(direct) = step["directEffects"].as_array() {
            for effect in direct {
                effects.push(match effect.as_str().unwrap() {
                    "closeAll" => close_hover_tooltips(),
                    "closeSource" => sources[0].close(),
                    "result" => sources[0]
                        .show(
                            vec![make_tip(
                                &json!(["result", 1, null, true, true]),
                                &mut names,
                            )],
                            None,
                        )
                        .unwrap(),
                    _ => unreachable!(),
                });
            }
        } else if !step["close"].is_null() {
            effects.push(sources[number(&step["close"])].close());
        } else if step["all"] == true {
            effects.push(close_hover_tooltips());
        }
        let changes = step["changes"].as_array().map(|edits| {
            ChangeSet::of(
                state.text().len(),
                edits.iter().map(|edit| {
                    let units: Vec<u16> = serde_json::from_value(edit[2].clone()).unwrap();
                    Change::new(
                        number(&edit[0])..number(&edit[1]),
                        state.to_text(&units).unwrap(),
                    )
                }),
            )
            .unwrap()
        });
        let selection = (!step["selection"].is_null()).then(|| {
            let at = number(&step["selection"]);
            EditorSelection::single(at, at)
        });
        let user_event = step["event"].as_str();
        if !effects.is_empty() || changes.is_some() || selection.is_some() || user_event.is_some() {
            state = state
                .prepare_transaction(&[TransactionSpec {
                    effects: &effects,
                    changes: changes.as_ref().map(TransactionChanges::Prepared),
                    selection: selection.as_ref(),
                    user_event,
                    ..TransactionSpec::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
        }
        let active = sources
            .iter()
            .map(|source| {
                source.active(&state).map(|active| json!({
            "locked": active.is_locked(),
            "tips": active.tooltips().iter().map(|tip| named(tip, &names)).collect::<Vec<_>>(),
        }))
            })
            .collect::<Vec<_>>();
        let host = get_tooltip(&state, TooltipId::HOVER_HOST);
        let sections = host
            .as_ref()
            .and_then(|host| host.sections.as_ref())
            .into_iter()
            .flat_map(|sections| sections.iter())
            .map(|tip| named(tip, &names))
            .collect::<Vec<_>>();
        let direct = active_tooltips(&state)
            .iter()
            .filter(|active| active.tooltip.id() != TooltipId::HOVER_HOST)
            .map(|active| named(&active.tooltip, &names))
            .collect::<Vec<_>>();
        assert_eq!(
            json!({
                "lines": state.text().to_lines(), "active": active, "hasHover": has_hover_tooltips(&state),
                "host": host.map(|host| shape(&host.tooltip)), "sections": sections, "direct": direct,
            }),
            row["post"],
            "{name}"
        );
    }
}

#[test]
fn activation_checks_result_bounds_and_a_source_must_be_installed() {
    let source = hover_tooltip(HoverOptions::default());
    let text = Text::from_lines(&[&[0xd800, 0xdc00]]).unwrap();
    let mut state = EditorState::new(text, EditorSelection::single(0, 0)).unwrap();
    let mut reversed = Tooltip::new(2);
    reversed.end = Some(1);
    let results = vec![Tooltip::new(1), Tooltip::new(3), reversed];
    let effect = source.show(results, None).unwrap();
    let apply = |state: &EditorState, effects: &[codemirror_rs::utf16::StateEffect]| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects,
                annotations: &[Transaction::add_to_history_annotation().of(false)],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    state = apply(&state, std::slice::from_ref(&effect));
    assert!(source.active(&state).is_none());
    state = apply(&state, &[source.extension().reconfigure(), effect]);
    let active = source.active(&state).unwrap();
    assert_eq!(active.tooltips().len(), 1);
    assert_eq!(active.tooltips()[0].pos, 1);
}
