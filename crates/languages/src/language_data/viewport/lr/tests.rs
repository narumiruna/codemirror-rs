use std::{ops::Range, sync::Arc};

use serde_json::Value;

use crate::{
    Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language_data::{
        JavaTop, NativeLanguage, cpp_language, go_language, java_language, json_language,
        lezer_language, rust_language, xml_language,
    },
    view::{EditorView, Viewport},
};

use super::{LrParseOutput, LrStateExt, LrViewportExt, available, ensure, worker};

#[test]
fn xml_retains_untouched_live_context_after_a_tail_edit() {
    replay_unread_tail(
        NativeLanguage::Xml,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/xml_viewport_tail_edit.jsonl"
        )),
        |strict| {
            xml_language()
                .configure(Some(strict), None)
                .viewport_extension()
        },
    );
}

#[test]
fn completed_lezer_viewport_restarts_from_a_checked_prefix() {
    let fixture = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/lezer_completed_tail_reuse.jsonl"
    ));
    let row: Value = serde_json::from_str(fixture).unwrap();
    assert_eq!(row["reused"], true);
    let count = usize::try_from(row["count"].as_u64().unwrap()).unwrap();
    let source = row["item"].as_str().unwrap().repeat(count) + row["tail"].as_str().unwrap();
    let extension = lezer_language().viewport_extension().unwrap();
    for late in [true, false] {
        let mut view = EditorView::<()>::new(
            EditorState::with_extensions(&source, extension.clone()).unwrap(),
        );
        assert!(view.force_lezer_parsing(source.len(), 96_000).unwrap());
        let old = view.state().clone();
        let old_tree = view.lezer_syntax_tree(source.len()).unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let (from, to) = if late {
            (from, to)
        } else {
            let at = source.find('猫').unwrap();
            (at, at + '猫'.len_utf8())
        };
        let edit = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
        view.update(Transaction::new(edit), (), |_| (None, ()))
            .unwrap();
        let expected = format!("{}{insert}{}", &source[..from], &source[to..]);
        assert_eq!(view.state().text().as_str(), expected);
        let len = expected.len();
        let mut cold = lezer_language().parse_job(Text::new(&expected)).unwrap().0;
        assert!(cold.advance_viewport(len, 4096).unwrap().output.is_none());
        let baseline = cold.in_flight_progress().unwrap();
        // The prefix edit invalidates the old checkpoint, not the unchanged
        // suffix fragments. A physical fast-forward can already have hit EOF.
        let updated = view
            .lezer_syntax_tree(len)
            .map(|out| out.parsed_to)
            .or_else(|| {
                worker(&view, NativeLanguage::LezerGrammar)
                    .unwrap()
                    .in_flight_progress()
            })
            .expect("edited parser progressed or published EOF");
        assert!(
            updated > baseline,
            "late={late}: warm={updated}, cold={baseline}"
        );
        assert!(view.force_lezer_parsing(len, 96_000).unwrap());
        let parsed = view.lezer_syntax_tree(len).unwrap();
        let fresh = cold.advance_viewport(len, 96_000).unwrap().output.unwrap();
        let rows = snapshot(&parsed);
        assert_eq!(rows, snapshot(&fresh));
        if late {
            let (name, start, end): (String, usize, usize) =
                serde_json::from_value(row["leaf"].clone()).unwrap();
            assert!(
                rows.iter()
                    .any(|(_, node, range)| *node == name && *range == (start..end))
            );
        }
        assert_eq!(
            old.text().as_str() == source
                && Arc::ptr_eq(&old_tree, &old.lezer_syntax_tree(source.len()).unwrap()),
            row["retained"].as_bool().unwrap()
        );
    }
}

#[test]
fn completed_json_viewport_restarts_from_a_checked_prefix() {
    let fixture = include_str!("../../../../tests/fixtures/json_completed_tail_reuse.jsonl");
    for row in fixture
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
    {
        let strict = row["strict"].as_bool().unwrap();
        assert_eq!(row["reused"], true);
        let count = row["count"].as_u64().unwrap() as usize;
        let source = format!(
            "{}{}{}",
            row["prefix"].as_str().unwrap(),
            row["item"].as_str().unwrap().repeat(count),
            row["tail"].as_str().unwrap(),
        )
        .replace('\n', "\r\n");
        let language = json_language().configure(Some(strict), None);
        for late in [true, false] {
            let mut view = EditorView::<()>::new(
                EditorState::with_extensions(&source, language.viewport_extension().unwrap())
                    .unwrap(),
            );
            assert!(view.force_json_parsing(source.len(), 96_000).unwrap());
            let old = view.state().clone();
            let old_tree = view.json_syntax_tree(source.len()).unwrap();
            let (mut from, mut to, insert): (usize, usize, String) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            if !late {
                from = source.find('猫').unwrap();
                to = from + '猫'.len_utf8();
            }
            let edit = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            view.update(Transaction::new(edit), (), |_| (None, ()))
                .unwrap();
            let expected = format!("{}{insert}{}", &source[..from], &source[to..]);
            let len = expected.len();
            let mut cold = language.parse_job(Text::new(&expected)).unwrap().0;
            assert!(cold.advance_viewport(len, 4096).unwrap().output.is_none());
            let baseline = cold.in_flight_progress().unwrap();
            let updated = worker(&view, NativeLanguage::Json)
                .unwrap()
                .in_flight_progress()
                .unwrap();
            if late {
                assert!(
                    updated > baseline,
                    "strict={strict}, resumed={updated}, cold={baseline}"
                );
            } else {
                assert_eq!(updated, baseline, "an edit inside the prefix must restart");
            }
            assert!(view.force_json_parsing(len, 96_000).unwrap());
            let result = view.json_syntax_tree(len).unwrap();
            let fresh = cold.advance_viewport(len, 96_000).unwrap().output.unwrap();
            let rows = snapshot(&result);
            assert_eq!(rows, snapshot(&fresh));
            assert_eq!(view.state().text().as_str(), expected);
            if late {
                assert_eq!(rows.len(), row["rows"].as_u64().unwrap() as usize);
                let (name, start, end): (String, usize, usize) =
                    serde_json::from_value(row["leaf"].clone()).unwrap();
                assert!(
                    rows.iter()
                        .any(|(_, n, range)| *n == name && *range == (start..end))
                );
            }
            assert_eq!(old.text().as_str(), source);
            assert!(Arc::ptr_eq(
                &old.json_syntax_tree(source.len()).unwrap(),
                &old_tree
            ));
        }
    }
}

#[test]
fn completed_prefix_is_optional_and_bounded() {
    let source = Text::new("Padding { \"猫\" }\r\n".repeat(1600));
    for (cutoff, enabled, expected) in [
        (3000, true, Some(3000)),
        (12_000, true, None),
        (3000, false, None),
    ] {
        let job = lezer_language().parse_job(source.clone()).unwrap().0;
        let mut job = if enabled {
            job.with_completed_prefix()
        } else {
            job
        };
        let output = job
            .advance_viewport(cutoff, 96_000)
            .unwrap()
            .output
            .unwrap();
        assert!(!output.complete);
        assert!(job.completed_prefix().is_none());
        let result = job
            .advance_viewport(source.len(), 96_000)
            .unwrap()
            .output
            .unwrap();
        assert!(result.complete);
        assert_eq!(job.completed_prefix(), expected);
    }
}

#[test]
fn go_retains_untouched_semicolon_context_after_a_tail_edit() {
    replay_unread_tail(
        NativeLanguage::Go,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/go_viewport_tail_edit.jsonl"
        )),
        |strict| {
            go_language()
                .configure(Some(strict), None)
                .viewport_extension()
        },
    );
}

fn replay_compiled_tail(
    name: &str,
    language: NativeLanguage,
    extension: impl Fn(bool) -> Extension,
) {
    let fixture = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/lr_compiled_viewport_tail_edit.jsonl"
    ));
    let line = fixture
        .lines()
        .find(|line| serde_json::from_str::<Value>(line).unwrap()["grammar"] == name)
        .unwrap();
    replay_unread_tail(language, line, extension);
}

#[test]
fn cpp_retains_unread_tail_work() {
    replay_compiled_tail("cpp", NativeLanguage::Cpp, |strict| {
        cpp_language()
            .configure(Some(strict), None)
            .viewport_extension()
    });
}

#[test]
fn java_retains_unread_tail_work() {
    replay_compiled_tail("java", NativeLanguage::Java, |strict| {
        java_language()
            .configure(Some(JavaTop::Program), Some(strict), None)
            .viewport_extension()
    });
}

#[test]
fn java_members_retain_unread_tail_work() {
    replay_compiled_tail("java-members", NativeLanguage::Java, |strict| {
        java_language()
            .configure(Some(JavaTop::ClassContent), Some(strict), None)
            .viewport_extension()
    });
}

#[test]
fn rust_retains_unread_tail_work() {
    replay_compiled_tail("rust", NativeLanguage::Rust, |strict| {
        rust_language()
            .configure(Some(strict), None)
            .viewport_extension()
    });
}

pub(super) fn replay_unread_tail(
    language: NativeLanguage,
    fixture: &str,
    extension: impl Fn(bool) -> Extension,
) {
    for line in fixture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let number = |key: &str| usize::try_from(row[key].as_u64().unwrap()).unwrap();
        let raw = |key: &str| row[key].as_str().unwrap();
        let strict = row["strict"].as_bool().unwrap();
        let extension = extension(strict);
        let source = format!(
            "{}{}{}",
            raw("prefix"),
            raw("item").repeat(number("count")),
            raw("tail")
        );
        let open = |source| {
            EditorView::<()>::new(EditorState::with_extensions(source, extension.clone()).unwrap())
        };
        let mut view = open(&source);
        let initial = view.state().lr_syntax_tree(language, 0).unwrap();
        let retained = view.state().clone();
        assert_eq!(initial.tree.root().range().end, number("initial"));
        let target = number("requested");
        let end = number("pending");
        let progress = |view: &EditorView<()>| {
            worker(view, language)
                .unwrap()
                .in_flight_progress()
                .unwrap_or(0)
        };
        for _ in 0..target * 2 {
            assert!(ensure(&mut view, language, target, 1).unwrap().is_none());
            if progress(&view) >= end {
                break;
            }
        }
        assert_eq!(progress(&view), end);
        assert!(!available(&view, language, end));
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let edit = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
        view.update(Transaction::new(edit), (), |_| (None, ()))
            .unwrap();
        let output = view.state().lr_syntax_tree(language, 0).unwrap();
        assert_eq!(
            output.parsed_to,
            number("through"),
            "{language:?} strict={strict}: retained coverage"
        );
        assert_eq!(output.tree.root().range().end, number("published"));
        assert!(!output.complete);
        let expected = format!("{}{insert}{}", &source[..from], &source[to..]);
        let mut cold = open(&expected);
        assert_eq!(view.state().text().as_str(), expected);
        for editor in [&mut view, &mut cold] {
            assert!(
                editor
                    .force_lr_parsing(language, expected.len(), 96_000)
                    .unwrap()
            );
        }
        let tree_at_eof = |view: &EditorView<()>| {
            view.state()
                .lr_syntax_tree(language, expected.len())
                .unwrap()
        };
        let current = tree_at_eof(&view);
        let rows = snapshot(&current);
        assert_eq!(rows, snapshot(&tree_at_eof(&cold)));
        if let Some(tail) = row["rootTail"].as_str() {
            assert_eq!(
                current
                    .tree
                    .root()
                    .children()
                    .last()
                    .unwrap()
                    .children()
                    .last()
                    .unwrap()
                    .name(),
                tail
            );
        } else {
            let (name, start, end): (String, usize, usize) =
                serde_json::from_value(row["leaf"].clone()).unwrap();
            assert!(
                rows.iter()
                    .any(|(_, node, range)| *node == name && *range == (start..end))
            );
            assert!(start <= from && from + insert.len() <= end);
            assert_eq!(&expected[from..from + insert.len()], insert);
        }
        assert_eq!(
            retained.text().as_str() == source
                && Arc::ptr_eq(&initial, &retained.lr_syntax_tree(language, 0).unwrap()),
            row["retained"].as_bool().unwrap()
        );
    }
}

fn snapshot(output: &LrParseOutput) -> Vec<(usize, &str, Range<usize>)> {
    let mut rows = Vec::new();
    let mut pending = vec![(0, output.tree.root())];
    while let Some((depth, node)) = pending.pop() {
        rows.push((depth, node.name(), node.range()));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

#[test]
fn lezer_explicit_lf_retains_live_work_for_unread_tail_edits() {
    let source = "//x\r\nR {}\r\n//tail\r\nT {}";
    let state = EditorState::with_extensions(
        source,
        Extension::group([
            lezer_language().viewport_extension().unwrap(),
            LINE_SEPARATOR.of("\n".into()),
        ]),
    )
    .unwrap();
    let config = crate::language_data::active_lr_viewport(&state.context()).unwrap();
    let mut job = config.viewport_job(state.text().clone());

    let first = job.advance_viewport(4, 100).unwrap().output.unwrap();
    assert_eq!(first.parsed_to, 5); // A native cutoff still rounds past CRLF.
    assert_eq!(first.tree.root().children().next().unwrap().range(), 0..4);

    let start = source.find("tail").unwrap();
    let changes = ChangeSet::single(Change::new(start..start + 4, "unread")).unwrap();
    let desc = changes.desc(source.len()).unwrap();
    let mut next = state.text().clone();
    changes.apply_to(&mut next).unwrap();
    assert!(config.rebind_viewport_job(&mut job, &next, &desc));
    let reused = job
        .advance_viewport(next.len(), 100)
        .unwrap()
        .output
        .unwrap();
    let fresh = config
        .viewport_job(next.clone())
        .advance_viewport(next.len(), 100)
        .unwrap()
        .output
        .unwrap();
    assert!(reused.complete);
    assert_eq!(snapshot(&reused), snapshot(&fresh));
}

#[test]
fn xml_live_rebind_rejects_edits_to_a_name_read_by_the_context_tracker() {
    let source = Text::new("<longName>before</longName>");
    let mut job = xml_language().parse_job(source.clone()).0;
    let first = job.advance_viewport(source.len(), 1).unwrap();
    assert!(first.output.is_none());
    assert_eq!(job.in_flight_progress(), Some(1));
    let replace = |old: &str, new: &str| {
        let mut text = source.clone();
        let from = text.as_str().find(old).unwrap();
        let edits = ChangeSet::single(Change::new(from..from + old.len(), new)).unwrap();
        let desc = edits.desc(source.len()).unwrap();
        edits.apply_to(&mut text).unwrap();
        (text, desc)
    };
    let (name, edit) = replace("Name", "Node");
    assert!(!job.rebind_unread_editor_tail(&name, &edit));
    assert_eq!(job.in_flight_progress(), Some(1));
    let (tail, edit) = replace("before", "after");
    assert!(job.rebind_unread_editor_tail(&tail, &edit));
    let completed = job
        .advance_viewport(tail.len(), 100)
        .unwrap()
        .output
        .unwrap();
    assert!(completed.complete);
    assert_eq!(completed.tree.root().range().end, tail.len());
}

#[test]
fn go_live_rebind_rejects_edits_to_semicolon_lookahead() {
    let source = Text::new("package p      // note\r\nvar after = 2\r\n");
    let code = source.as_str();
    let after_name = code.find("p ").unwrap() + 1;
    let slash = code.find("//").unwrap();
    let mut job = go_language().parse_job(source.clone()).0;
    for _ in 0..source.len() {
        assert!(
            job.advance_viewport(source.len(), 1)
                .unwrap()
                .output
                .is_none()
        );
        if job.in_flight_progress() == Some(after_name) {
            break;
        }
    }
    assert_eq!(job.in_flight_progress(), Some(after_name));
    assert!(
        job.advance_viewport(source.len(), 1)
            .unwrap()
            .output
            .is_none()
    );
    let frontier = job.in_flight_progress().unwrap();
    assert!(frontier <= slash);
    let change = |range, insert: &str| {
        let changes = ChangeSet::single(Change::new(range, insert)).unwrap();
        let desc = changes.desc(source.len()).unwrap();
        let mut text = source.clone();
        changes.apply_to(&mut text).unwrap();
        (text, desc)
    };
    let (seen, desc) = change(slash + 1..slash + 2, "*");
    assert!(!job.rebind_unread_editor_tail(&seen, &desc));
    assert_eq!(job.in_flight_progress(), Some(frontier));
    let after = code.find("after").unwrap();
    let (unseen, desc) = change(after..after + 5, "later");
    assert!(job.rebind_unread_editor_tail(&unseen, &desc));
}

#[test]
fn edits_publish_mapped_in_flight_lr_prefixes() {
    let records = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/lr_edit_in_flight_browser.jsonl"
    ))
    .lines()
    .map(|row| serde_json::from_str::<Value>(row).unwrap())
    .collect::<Vec<_>>();
    let number = |row: &Value, key| usize::try_from(row[key].as_u64().unwrap()).unwrap();
    for (name, language, source, extension) in [
        (
            "json",
            NativeLanguage::Json,
            format!("[\n{}0\n]", "1,2,3,4,5,6,7,8,9,\n".repeat(800)),
            json_language().viewport_extension().unwrap(),
        ),
        (
            "lezer",
            NativeLanguage::LezerGrammar,
            format!("@top Main {{\n{}}}", "  \"hi\"\n".repeat(1500)),
            lezer_language().viewport_extension().unwrap(),
        ),
    ] {
        let row = |event| {
            records
                .iter()
                .find(|row| row["grammar"] == name && row["event"] == event)
                .unwrap()
        };
        let state = EditorState::with_extensions(source, extension).unwrap();
        let mut view = EditorView::new(state);
        let visible = 0..number(row("install"), "viewport");
        let viewport = Viewport::new(
            view.state().text(),
            visible.clone(),
            std::iter::once(visible),
        )
        .unwrap();
        view.set_viewport_geometry(viewport).unwrap();
        let retained = view.state().clone();
        let initial = retained.lr_syntax_tree(language, 0).unwrap();
        assert_eq!(initial.parsed_to, number(row("install"), "through"));
        assert_eq!(
            initial.tree.root().range().end,
            number(row("install"), "pub")
        );
        let requested = number(row("pending"), "requested");
        let frontier = number(row("pending"), "inFlight");
        // Match the pinned frontier, not the browser's wall-clock budget.
        let private_progress = |view: &EditorView<()>| {
            worker(view, language)
                .unwrap()
                .in_flight_progress()
                .unwrap_or(0)
        };
        for _ in 0..requested * 2 {
            assert!(ensure(&mut view, language, requested, 1).unwrap().is_none());
            if private_progress(&view) >= frontier {
                break;
            }
        }
        assert_eq!(private_progress(&view), frontier, "{name}");
        assert_eq!(
            available(&view, language, frontier),
            row("pending")["available"]
        );
        assert!(std::sync::Arc::ptr_eq(
            &initial,
            &view.state().lr_syntax_tree(language, 0).unwrap()
        ));
        let insert = row("edit")["insert"].as_str().unwrap();
        view.update(
            Transaction::new(ChangeSet::single(Change::new(0..0, insert)).unwrap()),
            (),
            |_| (None, ()),
        )
        .unwrap();
        let through = number(row("edit"), "through");
        assert_eq!(
            available(&view, language, through),
            row("edit")["available"],
            "{name}"
        );
        let output = view.state().lr_syntax_tree(language, through).unwrap();
        assert_eq!(output.parsed_to, through, "{name}");
        assert_eq!(
            output.tree.root().range().end,
            number(row("edit"), "pub"),
            "{name}"
        );
        assert!(std::sync::Arc::ptr_eq(
            &initial,
            &retained.lr_syntax_tree(language, 0).unwrap()
        ));
    }
}
