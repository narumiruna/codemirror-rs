//! Replay a stock Alt-Up result that cannot use the checked coordinate API.
use codemirror_rs::{
    Assoc, Transaction,
    commands::bindings::{CommandId, default_keymap},
    utf16::{
        Extension, SelectionRange, StateConfig,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        commands::{PageViewport, VerticalGeometry, history},
        history::history_field_json,
        numeric,
        view::{
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
            numeric::EditorView,
        },
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};
use std::time::Duration;
#[path = "command_number_dispatch/heads.rs"]
mod heads;
#[cfg(target_os = "linux")]
#[path = "command_number_dispatch/x11.rs"]
mod x11;

#[test]
fn installed_presets_replay_the_signed_proposal_and_later_keys() {
    use codemirror_rs::utf16::setup::{basic_setup, minimal_setup};
    for row in include_str!("../../commands/tests/fixtures/projected_motion/number_setup.jsonl")
        .lines()
        .map(data)
    {
        let ext = Extension::group([
            if row["name"] == "basic" {
                basic_setup()
            } else {
                minimal_setup()
            },
            StateConfig::new(&[], true).into(),
        ]);
        let fields = [history_field_json("history")];
        let mut view = EditorView::new(
            numeric::EditorState::from_json_with_extensions(
                &row["start"].to_string(),
                ext,
                &fields,
            )
            .unwrap(),
        );
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
        for (i, s) in row["steps"].as_array().unwrap().iter().enumerate() {
            let e = &s["event"];
            let key = KeyEvent::new(
                e["key"].as_str().unwrap(),
                KeyModifiers {
                    alt: e["altKey"] == true,
                    control: e["ctrlKey"] == true,
                    ..Default::default()
                },
            );
            let result = keys.dispatch_number(
                &mut view,
                "editor",
                key,
                Duration::from_secs(1 + i as u64),
                Default::default(),
            );
            if s["handled"] == "RangeError" {
                assert!(result.is_err(), "{} {s}", row["name"]);
            } else {
                assert_eq!(
                    result
                        .unwrap_or_else(|err| panic!("{} {e}: {err}", row["name"]))
                        .key
                        .handled,
                    s["handled"],
                    "{s}"
                );
            }
            assert_eq!(
                data(&view.state().to_json_with_fields(&fields).unwrap()),
                s["state"],
                "{} {s}",
                row["name"]
            );
        }
    }
}

fn data(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}
struct Window;
impl VerticalGeometry for Window {
    fn move_vertically(
        &mut self,
        _: SelectionRange,
        _: Assoc,
        _: Option<f64>,
    ) -> Option<SelectionRange> {
        panic!("a nonempty selection collapses before measurement")
    }
    fn page_viewport(&mut self) -> Option<PageViewport> {
        Some(PageViewport {
            client_height: 100.,
            scroll_height: 100.,
            window_height: 800.,
            default_line_height: 16.,
            margin_top: 0.,
            margin_bottom: 0.,
        })
    }
}
#[test]
fn signed_selection_is_published_recorded_saved_and_replayed_by_the_installed_keys() {
    let mut rows =
        include_str!("../../commands/tests/fixtures/projected_motion/number_dispatch.jsonl")
            .lines()
            .map(data);
    let table = rows.next().unwrap();
    for row in rows {
        let steps = row["steps"].as_array().unwrap();
        let commands = steps
            .iter()
            .skip(1)
            .filter(|s| s["op"] != "save" && s["op"] != "map")
            .enumerate()
            .map(|(i, s)| {
                let id = *CommandId::ALL
                    .iter()
                    .find(|id| id.upstream_name() == s["op"].as_str().unwrap())
                    .unwrap();
                KeyBinding::new(format!("F{}", i + 1), id)
            });
        let ext = Extension::group([
            history(Default::default()),
            StateConfig::new(&[], true).into(),
            keymap_input(default_keymap().into_iter().chain(commands).collect()),
        ]);
        let fields = [history_field_json("history")];
        let mount = |wire: &str, readonly: bool| {
            EditorView::new(
                numeric::EditorState::from_json_with_extensions(
                    wire,
                    Extension::group([ext.clone(), codemirror_rs::utf16::READ_ONLY.of(readonly)]),
                    &fields,
                )
                .unwrap(),
            )
        };
        let mut view = mount(&row["start"].to_string(), false);
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
        let mut i = 0;
        for (index, s) in steps.iter().enumerate() {
            if index == 1 && row["readonly"] == true {
                view = mount(&view.state().to_json_with_fields(&fields).unwrap(), true);
                keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
            }
            let traces = &table["transactions"][s["transactions"].as_u64().unwrap() as usize];
            if s["op"] == "save" {
                let wire = view.state().to_json_with_fields(&fields).unwrap();
                view = mount(&wire, false);
                keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
            } else if s["op"] == "map" {
                let start = view.state().clone();
                let changes = numeric::ChangeSet::replace(
                    start.snapshot().text().length(),
                    0.,
                    0.,
                    numeric::Text::from_json(r#"["!"]"#).unwrap(),
                )
                .unwrap();
                let mut plan = numeric::TransactionPlan::new(changes);
                plan.annotations = vec![
                    Transaction::add_to_history_annotation().of(false),
                    Transaction::user_event_annotation().of("input.external".into()),
                ];
                let tr = start
                    .prepare_transaction(
                        [(codemirror_rs::TransactionCoordinates::Original, plan)],
                        true,
                    )
                    .unwrap();
                let update = view.dispatch_prepared(tr).unwrap();
                assert_eq!(
                    traces[0]["changes"],
                    data(&update.transaction.changes.to_json().unwrap())
                );
                assert!(update.transaction.selection.is_none());
            } else {
                let move_line = index == 0;
                let key = if move_line {
                    "ArrowUp".into()
                } else {
                    i += 1;
                    format!("F{i}")
                };
                let start = view.state().clone();
                let mut hor = heads::horizontal(&start);
                let mut sub = heads::horizontal(&start);
                let mut edge = heads::Edges(start.snapshot().text());
                let result = keys.dispatch_number(
                    &mut view,
                    "editor",
                    KeyEvent::new(
                        &key,
                        KeyModifiers {
                            alt: move_line,
                            ..Default::default()
                        },
                    ),
                    Duration::from_millis(1000 + index as u64 * 10),
                    CommandGeometry {
                        main_direction: Some(Direction::Ltr),
                        vertical: Some(&mut Window),
                        horizontal: Some(&mut hor),
                        subword: Some(&mut sub),
                        line_boundary: Some(&mut edge),
                        ..Default::default()
                    },
                );
                if s["handled"] == "RangeError" {
                    assert!(result.is_err(), "{s}");
                    assert_eq!(*traces, json!([]));
                } else {
                    let result = result.unwrap_or_else(|e| panic!("{}: {e}", s["op"]));
                    assert_eq!(result.key.handled, s["handled"], "{s}");
                    let transactions:Vec<_>=result.update.iter().map(|u| {
                        let tr=&u.transaction;
                        assert_eq!(u.reveal.map(|r| r.head()),tr.scroll_into_view.then(||u.state.snapshot().selection().main().unwrap().head()));
                        let mut tx=json!({"changes":data(&tr.changes.to_json().unwrap()),"scroll":tr.scroll_into_view,"event":tr.annotation(Transaction::user_event_annotation())});
                        if let Some(sel)=&tr.selection {tx["selection"]=data(&sel.to_json().unwrap());}
                        tx
                    }).collect();
                    assert_eq!(json!(transactions), *traces, "{s}");
                }
            }
            assert_eq!(
                data(&view.state().to_json_with_fields(&fields).unwrap()),
                table["states"][s["state"].as_u64().unwrap() as usize],
                "{s}"
            );
        }
    }
}
