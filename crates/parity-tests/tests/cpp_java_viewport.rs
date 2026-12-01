use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, Text, Transaction,
    language::{
        HighlightTag, LanguageData,
        cpp::CppParseJob,
        java::{JavaParseJob, JavaTop},
        lezer::{
            LANGUAGE_DATA, LanguageFacet, LrParseOutput, LrStateExt, NodeProp, ParseError,
            SyntaxTree, style_tags,
        },
    },
    language_data::{NativeLanguage, attached_language_snapshot, cpp_language, java_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

fn row(mode: &str, step: &str) -> Value {
    include_str!("fixtures/cpp_java_viewport_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["mode"] == mode && row["step"] == step)
        .unwrap()
}

fn byte(row: &Value, name: &str) -> usize {
    row[name].as_u64().unwrap().try_into().unwrap()
}

fn describe(tree: &SyntaxTree, token: &str, marker: &NodeProp<&'static str>) -> Value {
    let mut pending = vec![tree.root()];
    let mut first = None;
    let mut last = None;
    let mut count = 0;
    while let Some(node) = pending.pop() {
        if node.name() == token {
            let range = node.range();
            let record = json!([range.start, range.end, node.prop(marker)]);
            first.get_or_insert_with(|| record.clone());
            last = Some(record);
            count += 1;
        }
        pending.extend(node.children().rev());
    }
    json!({"top": tree.root().name(), "root": tree.root().range().end, "first": first, "last": last, "count": count})
}

#[test]
fn cpp_and_both_java_roots_replay_pinned_viewport_publications() {
    for mode in ["cpp", "program", "class"] {
        let is_cpp = mode == "cpp";
        let language = if is_cpp {
            NativeLanguage::Cpp
        } else {
            NativeLanguage::Java
        };
        let top = if mode == "class" {
            JavaTop::ClassContent
        } else {
            JavaTop::Program
        };
        let token = if is_cpp { "RawString" } else { "StringLiteral" };
        let member = "  String label = \"😀舟\";\r\n  void run() { render(label); }\r\n";
        let source = match mode {
            "cpp" => "int f() { auto a = R\"tag(😀舟)tag\";\r    return a[0]; }\r\n".repeat(380),
            "program" => format!("class Demo {{\r\n{member}}}\r\n").repeat(350),
            _ => member.repeat(390),
        };
        let marker = NodeProp::new();
        let config = |label| {
            let program =
                LanguageFacet::new(Some(LanguageData::default().with("probe", "program")));
            let class = LanguageFacet::new(Some(LanguageData::default().with("probe", "class")));
            let rows = [
                marker.add(move |row| row.is(token).then_some(label)),
                LANGUAGE_DATA.add(move |row| {
                    row.is_top().then(|| {
                        Some(if row.is("ClassContent") {
                            class.clone()
                        } else {
                            program.clone()
                        })
                    })
                }),
                style_tags([(token, vec![HighlightTag::new("keyword")])]).unwrap(),
            ];
            if is_cpp {
                cpp_language()
                    .with_node_props(&rows)
                    .configure(None, Some(label))
                    .viewport_extension()
            } else {
                java_language()
                    .with_node_props(&rows)
                    .configure(Some(top), None, Some(label))
                    .viewport_extension()
            }
        };
        let slot = Compartment::new();
        let state = EditorState::with_extensions(&source, slot.of(config("current"))).unwrap();
        assert!(attached_language_snapshot(&state).is_none());
        assert!(state.lr_syntax_tree(language, 0).is_none());
        assert_eq!(
            json!(state.language_data_at::<&str>("probe", 1, Assoc::After)),
            row(mode, "install")["data"]
        );
        let mut view = EditorView::<()>::new(state);
        let visible = 0..byte(&row(mode, "install"), "visible");
        view.set_viewport_geometry(
            Viewport::new(
                view.state().text(),
                visible.clone(),
                std::iter::once(visible),
            )
            .unwrap(),
        )
        .unwrap();
        let inspect = |view: &EditorView<()>, step| -> Arc<LrParseOutput> {
            let record = row(mode, step);
            let output = view.lr_syntax_tree(language, 0).unwrap();
            assert_eq!(output.language(), language);
            assert_eq!(
                view.state().text().len(),
                byte(&record, "length"),
                "{mode} {step}"
            );
            assert_eq!(output.parsed_to, byte(&record, "coverage"), "{mode} {step}");
            assert_eq!(
                json!(
                    view.state()
                        .language_data_at::<&str>("probe", 1, Assoc::After)
                ),
                record["data"],
                "{mode} {step}"
            );
            let summary = describe(&output.tree, token, &marker);
            for key in ["top", "root", "first", "last", "count"] {
                assert_eq!(summary[key], record[key], "{mode} {step} {key}");
            }
            output
        };
        let installed = inspect(&view, "install");
        let retained = view.state().clone();
        let record = row(mode, "stage");
        let target = byte(&record, "target");
        let staged = view
            .ensure_lr_syntax_tree(language, target, 20_000)
            .unwrap()
            .unwrap();
        assert_eq!(
            describe(&staged.tree, token, &marker),
            record["staged"],
            "{mode}"
        );
        assert!(view.lr_syntax_tree(language, target).is_none());
        assert!(view.lr_syntax_tree_available(language, target));
        assert!(Arc::ptr_eq(
            &installed,
            &view.lr_syntax_tree(language, 0).unwrap()
        ));
        assert!(view.force_lr_parsing(language, target, 0).unwrap());
        assert!(Arc::ptr_eq(&staged, &inspect(&view, "published")));
        let at = source.find('😀').unwrap();
        let edit = ChangeSet::single(Change::new(at..at + '😀'.len_utf8(), "〇")).unwrap();
        view.update(Transaction::new(edit), (), |_| (None, ()))
            .unwrap();
        let expected_edit = row(mode, "edit");
        let edit_target = byte(&expected_edit, "coverage");
        let partial = view.lr_syntax_tree(language, 0).unwrap();
        assert_eq!(
            describe(&partial.tree, token, &marker)["first"],
            expected_edit["first"]
        );
        if partial.parsed_to < edit_target {
            // A deep Java update can exhaust the native cold-start quota.
            // A host can continue the new job without publishing stale ranges.
            assert!(!is_cpp);
            assert!(!partial.complete);
            assert!(view.lr_idle_work(language).is_some());
            assert!(
                view.force_lr_parsing(language, edit_target, 20_000)
                    .unwrap()
            );
        }
        inspect(&view, "edit");
        assert_eq!(
            describe(
                &retained.lr_syntax_tree(language, 0).unwrap().tree,
                token,
                &marker
            ),
            row(mode, "edit")["retained"]
        );
        assert!(
            view.force_lr_parsing(language, view.state().text().len(), 35_000)
                .unwrap()
        );
        let full = inspect(&view, "full");
        assert!(full.complete);
        assert!(view.lr_idle_work(language).is_none());
        assert!(
            view.lr_viewport_highlights(language, at..at + '〇'.len_utf8())
                .unwrap()
                .any(|span| span.tags == [HighlightTag::new("keyword")])
        );
        let saved = view.state().clone();
        view.update(
            Transaction::default().with_effects([slot.reconfigure(config("next"))]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        inspect(&view, "swap");
        assert!(Arc::ptr_eq(
            &saved.lr_syntax_tree(language, saved.text().len()).unwrap(),
            &full
        ));
        view.update(
            Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        assert!(view.lr_syntax_tree(language, 0).is_none());
    }
}

#[test]
fn bounded_cpp_and_java_jobs_keep_editor_byte_offsets_and_strict_policy() {
    let cpp = "void f() {\r\n auto a = R\"tag(😀)tag\";\r\n}\r\n";
    let mut support = CppParseJob::new(Text::new(cpp));
    let at = cpp.find('😀').unwrap();
    let stage = support.advance(at + 1, 1000).unwrap().output.unwrap();
    assert_eq!(stage.parsed_to, at + '😀'.len_utf8());
    assert!(!stage.complete);
    let full = support.advance(cpp.len(), 1000).unwrap().output.unwrap();
    assert_eq!(full.tree.root().range(), 0..cpp.len());
    assert!(full.complete);

    for (top, input) in [
        (JavaTop::Program, "class A { String s = \"😀\"; }\r\n"),
        (JavaTop::ClassContent, "String s = \"😀\";\r\n"),
    ] {
        let mut job = JavaParseJob::new(Text::new(input), top);
        let out = job.advance(input.len(), 1000).unwrap().output.unwrap();
        assert!(out.complete);
        assert_eq!(out.tree.root().term(), top.term());
    }
    let bad = "class A { String s = ;\r\n}";
    let mut strict = java_language()
        .configure(None, Some(true), None)
        .parse_job(Text::new(bad));
    assert!(
        matches!(strict.advance(bad.len(), 1000), Err(ParseError::UnexpectedToken { offset, .. }) if offset == bad.find(';').unwrap())
    );
}
