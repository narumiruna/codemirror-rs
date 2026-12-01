use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text,
    Transaction,
    language::{
        BidiIsolateOptions, IndentOptions, LanguageData,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        lezer::{LrParseOutput, LrStateExt, NodeProp, SyntaxNode, SyntaxTree},
        xml::{XmlParseJob, viewport_bidi_isolate_marks},
    },
    language_data::{NativeLanguage, attached_language_snapshot, xml_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

fn num(row: &Value, key: &str) -> usize {
    row[key].as_u64().unwrap().try_into().unwrap()
}

fn record(step: &str) -> Value {
    include_str!("fixtures/xml_viewport_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["step"] == step)
        .unwrap()
}

fn describe(tree: &SyntaxTree, marker: &NodeProp<&'static str>) -> Value {
    fn child<'a>(node: SyntaxNode<'a>, name: &str) -> Option<SyntaxNode<'a>> {
        node.children().find(|n| n.name() == name)
    }
    let anchor = child(tree.root(), "Element")
        .and_then(|n| child(n, "Element"))
        .and_then(|n| child(n, "OpenTag"))
        .and_then(|n| child(n, "Attribute"))
        .and_then(|n| child(n, "AttributeValue"))
        .map(|node| {
            json!([
                node.range().start,
                node.range().end,
                node.node_type().unwrap().prop(marker)
            ])
        });
    json!({"root": tree.root().range().end, "anchor": anchor})
}

fn inspect(
    view: &EditorView<()>,
    row: &Value,
    marker: &NodeProp<&'static str>,
) -> Arc<LrParseOutput> {
    let state = view.state();
    let step = row["step"].as_str().unwrap();
    assert_eq!(state.text().len(), num(row, "length"));
    assert_eq!(
        json!(state.language_data_at::<&str>("probe", state.text().len(), Assoc::Before)),
        row["data"],
        "{step}"
    );
    let output = view.xml_syntax_tree(0).unwrap();
    assert_eq!(output.language(), NativeLanguage::Xml);
    assert_eq!(output.parsed_to, num(row, "coverage"), "{step}");
    assert_eq!(json!(output.complete), row["complete"], "{step}");
    let tree = describe(&output.tree, marker);
    assert_eq!(tree["root"], row["root"], "{step}");
    assert_eq!(tree["anchor"], row["anchor"], "{step}");
    assert!(view.lezer_syntax_tree(0).is_none());
    output
}

#[test]
fn xml_editor_services_use_published_coverage_not_staged_endpoints() {
    let source = format!(
        "<root>\r\n{}  <tail value=\"אב😀\"/>\r\n</root>",
        "  <item/>\r\n".repeat(470)
    );
    let len = source.len();
    let tail = source.find("  <tail").unwrap();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            xml_language().viewport_extension(),
            bracket_matching(BracketMatchingOptions::default()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_selection(EditorSelection::single(2, 2)).unwrap();
    let prefix = view.xml_syntax_tree(0).unwrap();
    assert!(prefix.parsed_to < tail);
    let viewport = Viewport::around(view.state().text(), std::iter::once(tail..len)).unwrap();
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let marks = |view: &EditorView<()>| {
        viewport_bidi_isolate_marks(view.state(), &viewport, options).unwrap()
    };
    let indent = |view: &EditorView<()>| {
        get_indentation(view.state(), tail, IndentOptions::default(), None).unwrap()
    };
    let fold = |view: &EditorView<()>| foldable_in_state(view.state(), 0, "<root>".len());
    assert!(
        view.ensure_xml_syntax_tree(len, 30_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert!(view.xml_syntax_tree(len).is_none());
    assert!(marks(&view).iter(0).next().is_none());
    assert_eq!(indent(&view), None);
    assert_eq!(fold(&view), None);
    let incomplete = state_bracket_matches(view.state()).unwrap();
    assert!(incomplete.iter().all(|hit| {
        hit.end
            .as_ref()
            .is_none_or(|end| end.end <= prefix.parsed_to)
    }));
    assert!(view.force_xml_parsing(len, 0).unwrap());
    assert!(
        marks(&view)
            .iter(0)
            .any(|mark| view.state().text().slice(mark.from..mark.to) == Some("\"אב😀\""))
    );
    assert_eq!(indent(&view), Some(2));
    assert_eq!(fold(&view), Some("<root>".len()..len - "</root>".len()));
    let complete = state_bracket_matches(view.state()).unwrap();
    assert_eq!(complete[0].start, 1..5);
    assert_eq!(complete[0].end, Some(len - "root>".len()..len - 1));
}

#[test]
fn xml_viewport_stages_publishes_and_retains_contextual_trees() {
    let marker = NodeProp::new();
    let configure = |label| {
        let marker = marker.clone();
        xml_language()
            .with_node_props(&[marker.add(move |node| node.is("AttributeValue").then_some(label))])
            .configure(None, Some(label))
    };
    let slot = Compartment::new();
    let source = format!(
        "<?xml version=\"1.0\"?>\r\n<root>\r\n{}</root>",
        "  <child tag=\"אב😀\">z</child>\r\n".repeat(600)
    );
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(configure("first").viewport_extension()),
            xml_language().data(LanguageData::default().with("probe", "xml")),
        ]),
    )
    .unwrap();
    assert!(state.xml_syntax_tree(0).is_none());
    assert!(attached_language_snapshot(&state).is_none());
    let mut view = EditorView::<()>::new(state);
    let install = record("install");
    let visible = 0..num(&install, "viewport");
    let viewport = Viewport::new(
        view.state().text(),
        visible.clone(),
        std::iter::once(visible),
    )
    .unwrap();
    view.set_viewport_geometry(viewport).unwrap();
    let initial = inspect(&view, &install, &marker);
    let retained = view.state().clone();
    assert!(
        view.xml_viewport_highlights(44..54)
            .unwrap()
            .next()
            .is_some()
    );
    assert!(view.xml_viewport_highlights(4229..4233).is_none());
    let stage = record("stage");
    let request = num(&stage, "request");
    let staged = view
        .ensure_xml_syntax_tree(request, 10000)
        .unwrap()
        .unwrap();
    assert_eq!(staged.parsed_to, num(&stage, "coverage"));
    assert_eq!(describe(&staged.tree, &marker), stage["stage"]);
    assert_eq!(
        json!(view.xml_syntax_tree_available(request)),
        stage["available"]
    );
    assert!(Arc::ptr_eq(&initial, &inspect(&view, &install, &marker)));
    assert_eq!(
        json!(view.force_xml_parsing(request, 0).unwrap()),
        record("publish")["forced"]
    );
    assert!(Arc::ptr_eq(
        &staged,
        &inspect(&view, &record("publish"), &marker)
    ));
    let idle = view.xml_idle_work().unwrap();
    let from = source.find('😀').unwrap();
    view.update(
        Transaction::new(ChangeSet::single(Change::new(from..from + 4, "鳥")).unwrap()),
        (),
        |_| (None, ()),
    )
    .unwrap();
    let edit = record("edit");
    inspect(&view, &edit, &marker);
    assert_eq!(
        describe(&retained.xml_syntax_tree(0).unwrap().tree, &marker),
        edit["retained"]
    );
    assert!(view.run_xml_idle(&idle, 1).unwrap().is_none());
    let idle = view.xml_idle_work().unwrap();
    assert!(view.run_xml_idle(&idle, 16_000).unwrap().unwrap().published);
    let full = inspect(&view, &record("idle"), &marker);
    assert!(view.xml_idle_work().is_none());
    assert!(
        view.state()
            .xml_viewport_highlight_context(&(44..53))
            .is_some()
    );
    let complete = view.state().clone();
    view.update(
        Transaction::default()
            .with_effects([slot.reconfigure(configure("next").viewport_extension())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    inspect(&view, &record("swap"), &marker);
    assert!(Arc::ptr_eq(
        &complete.xml_syntax_tree(complete.text().len()).unwrap(),
        &full
    ));
    view.update(
        Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(view.xml_syntax_tree(0).is_none());
    assert!(view.xml_idle_work().is_none());
    assert!(
        view.state()
            .language_data_at::<&str>("probe", 0, Assoc::After)
            .is_empty()
    );
}

fn nodes(tree: &SyntaxTree) -> Vec<(u16, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut stack = vec![tree.root()];
    while let Some(node) = stack.pop() {
        out.push((node.term(), node.range()));
        stack.extend(node.children().rev());
    }
    out
}

#[test]
fn short_budget_jobs_keep_the_live_tag_stack_after_staging() {
    let source = "<root>\r\n<a x='\u{1f600}'><b>\r\ntext</root>";
    let expected = xml_language().parse(source).unwrap();
    let mut job = XmlParseJob::new_raw(Text::new(source));
    let first = source.find("<b>").unwrap();
    let stage = (0..100)
        .find_map(|_| {
            let step = job.advance(first, 1).unwrap();
            assert!(step.rounds <= 1);
            step.output
        })
        .expect("prefix reached within the test quota");
    assert_eq!(stage.parsed_to, first);
    assert!(!stage.complete);
    assert!(stage.tree.root().range().end > first);
    let finish = job.advance(source.len(), 1000).unwrap().output.unwrap();
    assert!(finish.complete);
    assert_eq!(nodes(&finish.tree), nodes(&expected));
}

#[test]
fn strict_job_does_not_recover_after_a_staged_prefix() {
    let source = "<a/>\r\n<b x=>";
    let strict = xml_language().configure(Some(true), None);
    let mut job = strict.parse_job(Text::new(source));
    let stage = job.advance(2, 100).unwrap().output.unwrap();
    assert!(!stage.complete);
    assert!(job.advance(source.len(), 100).is_err());
    assert!(job.advance(source.len(), 100).unwrap().output.is_none());
}
