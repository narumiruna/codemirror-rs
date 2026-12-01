use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        BidiIsolateOptions, IndentOptions,
        fold::foldable_in_state,
        get_indentation,
        lezer::{LrStateExt, SyntaxTree},
        xml::viewport_bidi_isolate_marks,
    },
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot, xml_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_explicit_separator.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn lr_rows(tree: &SyntaxTree) -> Value {
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

fn check(state: &EditorState, expected: &Value, viewport: bool, label: &str) {
    let nodes = if viewport {
        let output = state
            .lr_syntax_tree(NativeLanguage::Xml, state.text().len())
            .unwrap();
        assert!(output.complete);
        lr_rows(&output.tree)
    } else {
        let snapshot = attached_language_snapshot(state).unwrap();
        let NativeSyntax::Xml(doc) = snapshot.syntax() else {
            unreachable!()
        };
        json!(
            doc.nodes()
                .map(|node| {
                    let range = node.range();
                    let depth =
                        std::iter::successors(node.parent(), |parent| parent.parent()).count();
                    let ty = node.node_type().unwrap();
                    json!([depth, ty.term(), ty.name(), range.start, range.end])
                })
                .collect::<Vec<_>>()
        )
    };
    assert_eq!(nodes, expected["nodes"], "nodes: {label}");
    let view = Viewport::complete(state.text());
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let marks = if viewport {
        viewport_bidi_isolate_marks(state, &view, options).unwrap()
    } else {
        let snapshot = attached_language_snapshot(state).unwrap();
        let NativeSyntax::Xml(doc) = snapshot.syntax() else {
            unreachable!()
        };
        doc.bidi_isolate_marks(&view, options).unwrap()
    };
    let ranges: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.class(), "cm-iso");
            assert_eq!(mark.value.bidi_direction(), None);
            [mark.from, mark.to]
        })
        .collect();
    assert_eq!(json!(ranges), expected["marks"], "bidi marks: {label}");
    for line in expected["lines"].as_array().unwrap() {
        let (from, to, indent, fold): (usize, usize, Option<usize>, Option<[usize; 2]>) =
            serde_json::from_value(line.clone()).unwrap();
        assert_eq!(
            get_indentation(state, from, IndentOptions::default(), None).unwrap(),
            indent,
            "indent at {from}: {label}"
        );
        assert_eq!(
            foldable_in_state(state, from, to).map(|r| [r.start, r.end]),
            fold,
            "fold at {from}..{to}: {label}"
        );
    }
}

fn cases(viewport: bool) {
    for row in fixtures() {
        let separator = row["separator"].as_str();
        let policy =
            separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let source = row["source"].as_str().unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        for strict in [false, true] {
            let language = xml_language().configure(Some(strict), None);
            let label = format!("{} {separator:?}, strict={strict}", row["name"]);
            if !viewport && separator.is_none() && strict {
                assert_eq!(
                    lr_rows(&language.parse(source).unwrap()),
                    row["raw"],
                    "{label} raw"
                );
            }
            let parser = if viewport {
                language.viewport_extension()
            } else {
                language.extension()
            };
            let state =
                EditorState::with_extensions(source, Extension::group([policy.clone(), parser]))
                    .unwrap();
            let mut view = EditorView::<()>::new(state);
            let retained = view.state().clone();
            check(&retained, &row["before"], viewport, &label);
            let change = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            view.update(Transaction::new(change), (), |_| (None, ()))
                .unwrap();
            assert_eq!(view.state().text().as_str(), row["edited"]);
            check(view.state(), &row["after"], viewport, &label);
            check(&retained, &row["before"], viewport, &label);
        }
    }
}

#[test]
fn synchronous_xml_respects_editor_line_policy() {
    cases(false);
}

#[test]
fn viewport_xml_respects_editor_line_policy() {
    cases(true);
}

#[test]
fn xml_reconfigures_synchronous_syntax_only_when_the_policy_changes() {
    let row = |separator| {
        fixtures()
            .find(|row| {
                row["name"] == "nested start after lone CR"
                    && row["separator"].as_str() == separator
            })
            .unwrap()
    };
    let default = row(None);
    let explicit = row(Some("||"));
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        default["source"].as_str().unwrap(),
        Extension::group([
            slot.of(Extension::default()),
            xml_language().configure(Some(true), None).extension(),
        ]),
    )
    .unwrap();
    let retained = state.clone();
    let reconfigure = |value: &str| {
        Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of(value.into()))])
    };
    state.update(reconfigure("||")).unwrap();
    check(&state, &explicit["before"], false, "explicit projection");
    let current = attached_language_snapshot(&state).unwrap();
    state.update(reconfigure("\n")).unwrap();
    assert!(Arc::ptr_eq(
        &current,
        &attached_language_snapshot(&state).unwrap()
    ));
    state.update(reconfigure("")).unwrap();
    check(
        &state,
        &default["before"],
        false,
        "default projection restored",
    );
    check(
        &retained,
        &default["before"],
        false,
        "retained default projection",
    );
    assert_eq!(state.text(), retained.text());
}

#[test]
fn xml_viewport_drops_incompatible_stages_and_keeps_equivalent_work() {
    const XML: NativeLanguage = NativeLanguage::Xml;
    let source = format!(
        "<root>\r  <body>\r\n{}  </body>\r\n</root>",
        "    <item note=\"é😀\"/>\r\n".repeat(600)
    );
    let len = source.len();
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(Extension::default()),
            xml_language().viewport_extension(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(0..20)).unwrap(),
    )
    .unwrap();
    let retained = view.state().clone();
    let first = retained.lr_syntax_tree(XML, 0).unwrap();
    let ticket = view.lr_idle_work(XML).unwrap();
    let stage = view
        .ensure_lr_syntax_tree(XML, len, 40_000)
        .unwrap()
        .unwrap();
    assert!(stage.complete && !first.complete);
    let reconfigure = |view: &mut EditorView<()>, separator: &str| {
        view.update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of(separator.into()))]),
            (),
            |_| (None, ()),
        )
        .unwrap()
    };
    reconfigure(&mut view, "||");
    assert!(view.run_lr_idle(XML, &ticket, 40_000).unwrap().is_none());
    assert!(!view.lr_syntax_tree_available(XML, len));
    let replaced = view.state().lr_syntax_tree(XML, 0).unwrap();
    assert!(!Arc::ptr_eq(&replaced, &first));
    let explicit = view
        .ensure_lr_syntax_tree(XML, len, 40_000)
        .unwrap()
        .unwrap();
    reconfigure(&mut view, "\r\n");
    assert!(Arc::ptr_eq(
        &replaced,
        &view.state().lr_syntax_tree(XML, 0).unwrap()
    ));
    assert!(view.lr_syntax_tree_available(XML, len));
    assert!(view.force_lr_parsing(XML, len, 0).unwrap());
    assert!(Arc::ptr_eq(
        &explicit,
        &view.state().lr_syntax_tree(XML, len).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &first,
        &retained.lr_syntax_tree(XML, 0).unwrap()
    ));
    assert_eq!(view.state().text(), retained.text());
}
