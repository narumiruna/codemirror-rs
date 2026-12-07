use codemirror_languages::{
    language::{
        go::{GoUnitClockScheduler, GoUnitIdleClock, go_syntax_utf16},
        json::{JsonUnitClockScheduler, JsonUnitIdleClock, json_syntax_utf16},
        lezer_grammar::{LezerUnitClockScheduler, LezerUnitIdleClock, lezer_syntax_utf16},
        rust::{RustUnitClockScheduler, RustUnitIdleClock, rust_syntax_utf16},
        wast::{WastUnitClockScheduler, WastUnitIdleClock, wast_syntax_utf16},
        xml::{XmlUnitClockScheduler, XmlUnitIdleClock, xml_syntax_utf16},
        yaml::{YamlUnitClockScheduler, YamlUnitIdleClock, yaml_syntax_utf16},
    },
    language_data::{
        go_language, json_language, lezer_language, rust_language, wast_language, xml_language,
        yaml_language,
    },
};
use codemirror_state::utf16::{
    CandidateFilterResult, ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState,
    Extension, StateConfig, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

fn hooks(calls: Arc<AtomicUsize>) -> Extension {
    StateConfig::default()
        .with_change_filter(|state, plan| {
            if plan.changes.desc().new_length() > state.text().len() {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        })
        .with_candidate_filter(move |tr| {
            let mut plan = tr.plan().clone();
            if !plan.effects.is_empty() {
                calls.fetch_add(1, Ordering::Relaxed);
            }
            if plan.selection.as_ref() == Some(&EditorSelection::single(2, 2)) {
                plan.selection = None;
                Ok(CandidateFilterResult::Replace(plan))
            } else {
                Ok(CandidateFilterResult::Keep)
            }
        })
        .into()
}
macro_rules! replay {
    ($test:ident,$handle:ident,$worker:ident,$clock:ident,$syntax:ident,$fixture:literal,$doc:expr,$tail:literal,$edit:expr,$a:literal,$b:literal) => {
        #[test]
        fn $test() {
            let source: Vec<_> = ($doc)
                .encode_utf16()
                .chain([0xd800, 0xd83d, 0xde00])
                .chain($tail.encode_utf16())
                .collect();
            let slot = Compartment::new();
            let calls = Arc::new(AtomicUsize::new(0));
            let timed = |replacement| {
                let time = AtomicU64::new(0);
                $handle()
                    .configure(None, replacement)
                    .timed_viewport_extension_utf16(move || time.fetch_add(21, Ordering::Relaxed))
            };
            let create = || {
                EditorView::new(
                    EditorState::new_with_extensions(
                        TextInput::Units(&source),
                        EditorSelection::single(0, 0),
                        Extension::group([slot.of(timed(None)), hooks(calls.clone())]),
                    )
                    .unwrap(),
                )
            };
            let mut view = create();
            let worker = $worker::view_worker();
            for line in include_str!($fixture).lines() {
                let row: Value = serde_json::from_str(line).unwrap();
                let name = row["name"].as_str().unwrap();
                if name == "input-interrupt" {
                    view = create();
                }
                view.set_focus(row["focused"].as_bool().unwrap()).unwrap();
                let select = match name {
                    "blurred-selection" => Some(1),
                    "filtered-selection" => Some(2),
                    "focused-selection" => Some(3),
                    "focused-edit-and-selection" => Some(4),
                    _ => None,
                }
                .map(|p| EditorSelection::single(p, p));
                let change = match name {
                    "filtered-edit" => Some((0..0, 32)),
                    "focused-edit-and-selection" => Some(($edit..$edit + 1, $a)),
                    "focused-edit-only" => Some(($edit + 1..$edit + 2, $b)),
                    _ => None,
                };
                if select.is_some() || change.is_some() {
                    let insert = [change.as_ref().map_or(0, |c| c.1)];
                    let specs = change.map(|(range, _)| {
                        [ChangeSpec {
                            range,
                            insert: TextInput::Units(&insert),
                        }]
                    });
                    view.dispatch(&[TransactionSpec {
                        selection: select.as_ref(),
                        changes: specs.as_ref().map(|s| TransactionChanges::Specs(s)),
                        ..Default::default()
                    }])
                    .unwrap();
                }
                let replace = match name {
                    "detached" => Some(Extension::default()),
                    "replacement-blocked" => Some(timed(Some("replacement"))),
                    "reattached-blurred" => Some(timed(None)),
                    _ => None,
                };
                if let Some(ext) = replace {
                    view.dispatch(&[TransactionSpec {
                        effects: &[slot.reconfigure(ext)],
                        ..Default::default()
                    }])
                    .unwrap();
                }
                if let Some(start) = row["now"].as_u64() {
                    let ticket = worker.pending(&view).unwrap().unwrap();
                    let has_input = row["mode"] == "input";
                    let costs = row["costs"].as_array().unwrap();
                    let cost = |i| costs.get(i).and_then(Value::as_u64).unwrap_or(0);
                    let elapsed = Cell::new(0);
                    let mut reads = 0_usize;
                    let mut checks = 0;
                    let mut deadlines = 0;
                    calls.store(0, Ordering::Relaxed);
                    let mut input = || {
                        elapsed.set(elapsed.get() + cost(checks));
                        checks += 1;
                        Some(checks as u64) == row["pendingAt"].as_u64()
                    };
                    let mut remaining = || {
                        deadlines += 1;
                        row["deadline"].as_u64().unwrap()
                    };
                    let step = worker
                        .run(
                            &mut view,
                            &ticket,
                            costs.len().max(32),
                            $clock {
                                now_ms: &mut || {
                                    if !has_input && let Some(i) = reads.checked_sub(2) {
                                        elapsed.set(elapsed.get() + cost(i));
                                    }
                                    reads += 1;
                                    start + elapsed.get()
                                },
                                input_pending: has_input
                                    .then_some(&mut input as &mut dyn FnMut() -> bool),
                                time_remaining_ms: row["deadline"]
                                    .as_u64()
                                    .map(|_| &mut remaining as &mut dyn FnMut() -> u64),
                            },
                        )
                        .unwrap();
                    assert_eq!(
                        json!([
                            step.map(|s| s.target),
                            step.map_or(0, |s| s.rounds),
                            deadlines,
                            checks,
                            calls.load(Ordering::Relaxed)
                        ]),
                        json!([
                            row["target"],
                            row["rounds"],
                            row["deadlineReads"],
                            row["inputChecks"],
                            row["publications"]
                        ]),
                        "{name}"
                    );
                }
                assert_eq!(
                    worker.pending(&view).unwrap().is_some(),
                    row["queued"],
                    "{name}"
                );
                let syntax = $syntax(view.state()).unwrap();
                assert_eq!(
                    json!([
                        syntax.as_ref().map(|s| s.parsed_to()),
                        syntax.as_ref().map_or(0, |s| s.tree().root().range().end)
                    ]),
                    json!([row["coverage"], row["treeEnd"]]),
                    "{name}"
                );
            }
        }
    };
}
replay!(
    json,
    json_language,
    JsonUnitClockScheduler,
    JsonUnitIdleClock,
    json_syntax_utf16,
    "fixtures/json_timed_host.jsonl",
    "[\"some value abcdefgh\",".to_string() + &"\"item\",".repeat(80) + "\"",
    "\"]",
    13,
    120,
    121
);
replay!(
    go,
    go_language,
    GoUnitClockScheduler,
    GoUnitIdleClock,
    go_syntax_utf16,
    "fixtures/go_idle_clock.jsonl",
    "package p\nvar raw = \"abc line\"\n".to_owned() + &"var n = 1\n".repeat(80) + "// ",
    "",
    14,
    120,
    121
);
replay!(
    lezer,
    lezer_language,
    LezerUnitClockScheduler,
    LezerUnitIdleClock,
    lezer_syntax_utf16,
    "fixtures/lezer_idle_clock.jsonl",
    "@top Main { ".to_owned() + &"Item ".repeat(80) + "}\nItem { 'x' } // ",
    "",
    13,
    120,
    121
);
replay!(
    rust,
    rust_language,
    RustUnitClockScheduler,
    RustUnitIdleClock,
    rust_syntax_utf16,
    "fixtures/rust_idle_clock.jsonl",
    "mod x { ".to_string() + &"fn f() {} ".repeat(80) + "} // ",
    "",
    13,
    120,
    121
);
replay!(
    wast,
    wast_language,
    WastUnitClockScheduler,
    WastUnitIdleClock,
    wast_syntax_utf16,
    "fixtures/wast_xml_timed_wast_idle.jsonl",
    "(module ".to_string() + &"(func $item) ".repeat(80) + ") ;; ",
    "",
    13,
    120,
    121
);
replay!(
    yaml,
    yaml_language,
    YamlUnitClockScheduler,
    YamlUnitIdleClock,
    yaml_syntax_utf16,
    "fixtures/yaml_idle_clock.jsonl",
    "root:\n  # lead\n  child:\n    - &a [\"",
    "\", two]\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n    - *a\n",
    1,
    120,
    121
);
replay!(
    xml,
    xml_language,
    XmlUnitClockScheduler,
    XmlUnitIdleClock,
    xml_syntax_utf16,
    "fixtures/xml_idle_clock.jsonl",
    "<r>".to_string() + &"<a>xyz</a>".repeat(80) + "</r><!-- ",
    " -->",
    6,
    119,
    118
);
