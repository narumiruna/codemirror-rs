use std::sync::{Arc, Mutex};

use codemirror_state::{
    Assoc, EditError, Precedence, Transaction,
    utf16::{
        CandidateFilterResult, ChangePermission, ChangeSet, EditorSelection, EditorState,
        Extension, SelectionRange, StateConfig, Text, TextInput, TransactionExtension,
        TransactionPlan,
    },
};
use codemirror_view::view::utf16::{
    ClipboardLinewiseMemory, EditorView, ViewUpdate, clipboard_input_filter,
    clipboard_output_filter, clipboard_paste_handler, input_handler, plan_clipboard_copy,
    plan_clipboard_paste,
};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn encode(xs: impl IntoIterator<Item = impl ToString>, separator: &str) -> String {
    xs.into_iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(separator)
}

fn view(
    lines: &[&[u16]],
    ranges: impl Into<Vec<SelectionRange>>,
    main: usize,
    extensions: impl IntoIterator<Item = Extension>,
) -> EditorView {
    let doc = Text::from_lines(lines).unwrap();
    let selection = EditorSelection::new(ranges.into(), main).unwrap();
    let extensions = Extension::group([
        StateConfig::new(&[], true).into(),
        Extension::group(extensions),
    ]);
    EditorView::new(
        EditorState::new_with_extensions(TextInput::Text(&doc), selection, extensions).unwrap(),
    )
}

fn cursor(pos: usize, assoc: Option<Assoc>) -> SelectionRange {
    EditorSelection::cursor(pos, assoc, None, None)
}

fn custom() -> Extension {
    StateConfig::new(&units("||"), true).into()
}

fn readonly() -> Extension {
    StateConfig::default().with_read_only(true).into()
}

fn witness(name: &str, result: &str) {
    let expected = include_str!("fixtures/utf16_clipboard.tsv")
        .lines()
        .filter_map(|row| row.split_once('\t'))
        .find_map(|(key, value)| (key == name).then_some(value))
        .unwrap();
    assert_eq!(result, expected, "{name}");
}

fn transaction_witness(name: &str, update: Option<ViewUpdate>) {
    let Some(update) = update else {
        witness(name, "-");
        return;
    };
    let state = update.state();
    let [step] = update.transactions() else {
        panic!("expected one transaction")
    };
    let tr = step.transaction();
    let ranges = state.selection().ranges().iter().map(|r| {
        let assoc = match r.assoc() {
            Some(Assoc::After) => 1,
            Some(Assoc::Before) => -1,
            None => 0,
        };
        format!("{}:{}:{assoc}", r.anchor(), r.head())
    });
    witness(
        name,
        &format!(
            "{}\t{}:{}\t{}\t{}\t{}",
            encode(
                state
                    .text()
                    .to_lines()
                    .into_iter()
                    .map(|xs| encode(xs, ",")),
                "/"
            ),
            state.selection().main_index(),
            encode(ranges, ","),
            u8::from(step.selection_set()),
            tr.annotation(Transaction::user_event_annotation()).unwrap(),
            u8::from(tr.scroll_into_view)
        ),
    );
}

fn copy(name: &str, mut view: EditorView, memory: &mut ClipboardLinewiseMemory, cut: bool) {
    let plan = plan_clipboard_copy(view.state()).unwrap();
    if let Some(copy) = &plan {
        witness(
            name,
            &format!(
                "{}\t{}\t{}",
                encode(copy.text(), ","),
                encode(
                    copy.ranges()
                        .iter()
                        .map(|r| format!("{}:{}", r.start, r.end)),
                    ","
                ),
                u8::from(copy.is_linewise())
            ),
        );
        memory.record_copy(copy);
    } else {
        witness(name, "-");
    }
    if cut {
        let result = plan
            .and_then(|copy| copy.cut_plan(view.state()).unwrap())
            .map(|plan| view.dispatch(&[plan.as_spec()]).unwrap());
        transaction_witness(&format!("{name}-cut"), result);
    }
}

fn paste(name: &str, mut view: EditorView, memory: &ClipboardLinewiseMemory, text: &[u16]) {
    let plan = plan_clipboard_paste(view.state(), text, memory).unwrap();
    let result = plan.map(|plan| view.dispatch(&[plan.as_spec()]).unwrap());
    transaction_witness(name, result);
}

#[test]
fn paste_handlers_use_precedence_and_stop_before_filters() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let input = [0xd800, 13, 10, 0xdc00];
    let decline = clipboard_paste_handler({
        let calls = calls.clone();
        move |_, text| {
            assert_eq!(text, input);
            calls.lock().unwrap().push("first");
            Ok(None)
        }
    })
    .with_precedence(Precedence::High);
    let chosen = clipboard_paste_handler({
        let calls = calls.clone();
        move |state, text| {
            assert_eq!(text, input);
            calls.lock().unwrap().push("second");
            Ok(Some(TransactionPlan::new(ChangeSet::of(
                state.text().len(),
                [],
            )?)))
        }
    });
    let handlers = [
        chosen,
        decline,
        clipboard_paste_handler(|_, _| panic!("after accepted paste")),
        clipboard_input_filter(|_, _| panic!("filter after accepted paste")),
    ];
    let memory = ClipboardLinewiseMemory::default();
    let writable = view(&[&[]], [cursor(0, None)], 0, handlers.clone());
    assert!(
        plan_clipboard_paste(writable.state(), &input, &memory)
            .unwrap()
            .is_some()
    );
    let readable = view(
        &[&[]],
        [cursor(0, None)],
        0,
        handlers.into_iter().chain([readonly()]),
    );
    assert!(
        plan_clipboard_paste(readable.state(), &input, &memory)
            .unwrap()
            .is_none()
    );
    assert_eq!(*calls.lock().unwrap(), ["first", "second"]);
}

#[test]
fn copy_and_cut_match_stock_ranges_and_logical_lines() {
    let mut memory = ClipboardLinewiseMemory::default();
    copy(
        "mixed",
        view(
            &[&[65, 0xd83d, 0xdca9, 66, 67, 13, 10], &[77, 0xdc00, 78]],
            [
                SelectionRange::new(2, 1),
                cursor(4, Some(Assoc::After)),
                SelectionRange::new(10, 5),
            ],
            2,
            [
                custom(),
                clipboard_output_filter(|mut s, _| {
                    s.push(76);
                    s
                }),
                clipboard_output_filter(|mut s, _| {
                    s.push(72);
                    s
                })
                .with_precedence(Precedence::High),
            ],
        ),
        &mut memory,
        true,
    );
    copy(
        "line-cut",
        view(
            &[&units("ab\r\n"), &[], &units("skip"), &units("z"), &[]],
            [
                cursor(0, Some(Assoc::Before)),
                cursor(2, Some(Assoc::After)),
                cursor(5, None),
                cursor(13, None),
            ],
            1,
            [custom()],
        ),
        &mut memory,
        true,
    );
}

#[test]
fn paste_matches_stock_branching_and_caret_associations() {
    let mut memory = ClipboardLinewiseMemory::default();
    copy(
        "three-lines",
        view(
            &[&[0xd800], &[98], &[99]],
            [0, 2, 4].map(|p| cursor(p, None)),
            0,
            [],
        ),
        &mut memory,
        false,
    );
    paste(
        "duplicate-target",
        view(
            &[&units("abcd"), &units("ef")],
            [1, 3, 6].map(|p| cursor(p, Some(Assoc::After))),
            1,
            [clipboard_input_filter(|mut s, _| {
                assert_eq!(s.pop(), Some(33));
                s
            })],
        ),
        &memory,
        &[0xd800, 13, 10, 98, 13, 99, 33],
    );
    paste(
        "default",
        view(
            &[&units("ab"), &units("cd")],
            [SelectionRange::new(1, 0), SelectionRange::new(4, 5)],
            0,
            [],
        ),
        &memory,
        &[0xd800, 13, 10, 98, 13, 99],
    );
    paste(
        "by-line",
        view(
            &[&units("abcdef")],
            [cursor(0, None), SelectionRange::new(4, 2)],
            1,
            [
                custom(),
                clipboard_input_filter(|mut s, _| {
                    s.extend([10, 0xdfff]);
                    s
                }),
                clipboard_input_filter(|mut s, _| {
                    s.extend(units("||"));
                    s
                })
                .with_precedence(Precedence::High),
            ],
        ),
        &memory,
        &[0xd800, 13],
    );

    copy(
        "configured-lines",
        view(
            &[&[97], &[98]],
            [cursor(0, None), cursor(2, None)],
            0,
            [custom()],
        ),
        &mut memory,
        false,
    );
    paste(
        "configured-miss",
        view(
            &[&units("xx"), &units("yy")],
            [cursor(1, None), cursor(4, None)],
            0,
            [custom()],
        ),
        &memory,
        &units("a||b"),
    );
    copy(
        "configured-one",
        view(
            &[&units("a")],
            [cursor(0, None)],
            0,
            [
                custom(),
                clipboard_output_filter(|mut s, _| {
                    s.push(124);
                    s
                }),
            ],
        ),
        &mut memory,
        false,
    );
    paste(
        "configured-hit",
        view(
            &[&units("X\r\nYZ"), &units("ab")],
            [3, 4].map(|p| cursor(p, Some(Assoc::After))),
            1,
            [custom()],
        ),
        &memory,
        &units("a|"),
    );
}

#[test]
fn read_only_and_empty_output_leave_the_correct_memory() {
    let mut memory = ClipboardLinewiseMemory::default();
    copy(
        "empty-line",
        view(
            &[&[]],
            [cursor(0, None)],
            0,
            [
                readonly(),
                clipboard_output_filter(|s, start| {
                    assert!(start.read_only());
                    s
                }),
            ],
        ),
        &mut memory,
        true,
    );
    paste(
        "read-only-paste",
        view(
            &[&[113]],
            [cursor(0, None)],
            0,
            [
                readonly(),
                clipboard_input_filter(|_, _| panic!("input filter must not run")),
            ],
        ),
        &memory,
        &[122],
    );
    copy(
        "declined",
        view(
            &[&[113]],
            [SelectionRange::new(0, 1)],
            0,
            [clipboard_output_filter(|_, _| Vec::new())],
        ),
        &mut memory,
        true,
    );
    paste(
        "empty-linewise",
        view(&[&units("ab")], [cursor(1, None)], 0, []),
        &memory,
        &[],
    );
    paste(
        "empty-ordinary",
        view(&[&units("ab")], [cursor(1, None)], 0, []),
        &ClipboardLinewiseMemory::default(),
        &[],
    );
    copy(
        "ordinary",
        view(&[&[113]], [SelectionRange::new(0, 1)], 0, []),
        &mut memory,
        false,
    );
    paste(
        "empty-ordinary",
        view(&[&units("ab")], [cursor(1, None)], 0, []),
        &memory,
        &[],
    );
    copy(
        "empty-writable",
        view(&[&[]], [cursor(0, None)], 0, []),
        &mut memory,
        true,
    );
}

#[test]
fn plans_defer_hooks_to_dispatch_and_a_rejected_cut_keeps_its_copy() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let record = |event| {
        let log = Arc::clone(&log);
        move || log.lock().unwrap().push(event)
    };
    let output = record("output");
    let input = record("input");
    let changes = record("changes");
    let filter = record("filter");
    let extend = record("extend");
    let assert_proposal = |plan: &TransactionPlan| {
        assert!(plan.scroll_into_view);
        if plan.is_user_event("delete.cut") {
            assert!(plan.selection.is_none());
        } else {
            assert!(plan.is_user_event("input.paste"));
            assert!(plan.selection.is_some());
        }
    };
    let config = StateConfig::default()
        .with_change_filter(move |_, plan| {
            changes();
            assert_proposal(plan);
            assert!(plan.doc_changed());
            if plan.is_user_event("delete.cut") {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        })
        .with_candidate_filter(move |candidate| {
            filter();
            assert_proposal(candidate.plan());
            assert_eq!(
                candidate.plan().doc_changed(),
                candidate.plan().is_user_event("input.paste")
            );
            Ok(CandidateFilterResult::Keep)
        })
        .with_candidate_extender(move |candidate| {
            extend();
            assert_proposal(candidate.plan());
            Ok(TransactionExtension::default())
        });
    let mut view = view(
        &[&units("ab")],
        [cursor(1, None)],
        0,
        [
            config.into(),
            clipboard_output_filter(move |s, start| {
                output();
                assert_eq!(start.text().to_units(), units("ab"));
                s
            }),
            clipboard_input_filter(move |s, start| {
                input();
                assert_eq!(start.selection().main().head(), 1);
                s
            }),
            input_handler(|_| panic!("paste is not ordinary input")),
        ],
    );
    let mut memory = ClipboardLinewiseMemory::default();
    let copy = plan_clipboard_copy(view.state()).unwrap().unwrap();
    memory.record_copy(&copy);
    let cut = copy.cut_plan(view.state()).unwrap().unwrap();
    assert_eq!(*log.lock().unwrap(), ["output"]);
    let result = view.dispatch(&[cut.as_spec()]).unwrap();
    assert!(!result.doc_changed());
    assert_eq!(
        copy.cut_plan(view.state()).unwrap_err(),
        EditError::MismatchedSnapshot
    );
    assert_eq!(
        *log.lock().unwrap(),
        ["output", "changes", "filter", "extend"]
    );

    let paste = plan_clipboard_paste(view.state(), copy.text(), &memory)
        .unwrap()
        .unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        ["output", "changes", "filter", "extend", "input"]
    );
    let result = view.dispatch(&[paste.as_spec()]).unwrap();
    assert_eq!(result.state().text().to_lines(), [units("ab"), units("ab")]);
    assert_eq!(
        *log.lock().unwrap(),
        [
            "output", "changes", "filter", "extend", "input", "changes", "filter", "extend"
        ]
    );
}
