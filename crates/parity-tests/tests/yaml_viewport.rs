use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, Text, Transaction,
    language::{
        BidiIsolateOptions, IndentOptions, LanguageData,
        fold::foldable_in_state,
        get_indentation,
        lezer::{ISOLATE, Isolation, LrParseOutput, LrStateExt, NodeProp, ParseError, SyntaxTree},
        yaml::{YamlParseJob, viewport_bidi_isolate_marks},
    },
    language_data::{NativeLanguage, attached_language_snapshot, yaml_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

fn number(row: &Value, key: &str) -> usize {
    row[key].as_u64().unwrap().try_into().unwrap()
}

fn row(step: &str) -> Value {
    include_str!("fixtures/yaml_viewport_browser.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .find(|row| row["step"] == step)
        .unwrap()
}

fn signature(tree: &SyntaxTree, marker: &NodeProp<&'static str>) -> Value {
    let mut pending = vec![tree.root()];
    let mut quote = None;
    while let Some(node) = pending.pop() {
        if node.name() == "QuotedLiteral" {
            let range = node.range();
            quote = Some(json!([range.start, range.end, node.prop(marker)]));
            break;
        }
        pending.extend(node.children().rev());
    }
    json!({"root": tree.root().range().end, "quote": quote})
}

fn inspect(
    view: &EditorView<()>,
    step: &str,
    marker: &NodeProp<&'static str>,
) -> Arc<LrParseOutput> {
    let expected = row(step);
    let output = view.yaml_syntax_tree(0).unwrap();
    let tree = signature(&output.tree, marker);
    assert_eq!(output.language(), NativeLanguage::Yaml);
    assert_eq!(
        view.state().text().len(),
        number(&expected, "length"),
        "{step}"
    );
    assert_eq!(output.parsed_to, number(&expected, "coverage"), "{step}");
    assert_eq!(json!(output.complete), expected["complete"], "{step}");
    assert_eq!(tree["root"], expected["root"], "{step}");
    assert_eq!(tree["quote"], expected["quote"], "{step}");
    assert_eq!(
        json!(
            view.state()
                .language_data_at::<&str>("probe", 1, Assoc::After)
        ),
        expected["data"],
        "{step}"
    );
    output
}

#[test]
fn yaml_editor_queries_require_publication_and_use_its_configured_rows() {
    let source = format!("root: [\r\n{}  \"אב😀\"\r\n]\r\n", "  one,\r\n".repeat(650));
    let len = source.len();
    let tail = source.find("  \"אב").unwrap();
    let quote = tail + 2..source[tail..].find("\r\n").unwrap() + tail;
    let slot = Compartment::new();
    let yaml = yaml_language();
    let configured = yaml.with_node_props(&[
        ISOLATE.add(|row| row.is("QuotedLiteral").then_some(Some(Isolation::Rtl)))
    ]);
    let state =
        EditorState::with_extensions(&source, slot.of(configured.viewport_extension())).unwrap();
    let mut view = EditorView::<()>::new(state);
    let viewport = Viewport::around(view.state().text(), std::iter::once(tail..len)).unwrap();
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let marks =
        |state: &EditorState| viewport_bidi_isolate_marks(state, &viewport, options).unwrap();
    let fold = |state: &EditorState| foldable_in_state(state, 0, "root: [".len());
    let ind =
        |state: &EditorState| get_indentation(state, tail, IndentOptions::default(), None).unwrap();
    assert!(view.yaml_syntax_tree(tail).is_none());
    assert!(
        view.ensure_yaml_syntax_tree(len, 40_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert!(view.yaml_syntax_tree(tail).is_none());
    assert!(marks(view.state()).iter(0).next().is_none());
    assert_eq!(fold(view.state()), None);
    assert_eq!(ind(view.state()), None);
    assert!(view.force_yaml_parsing(len, 0).unwrap());
    let check_direction = |state: &EditorState, expected| {
        let marks = marks(state);
        let mark = marks
            .iter(0)
            .find(|mark| (mark.from..mark.to) == quote)
            .unwrap();
        assert_eq!(mark.value.bidi_direction(), expected);
    };
    let retained = view.state().clone();
    check_direction(&retained, Some(codemirror_rs::view::bidi::Direction::Rtl));
    assert_eq!(ind(&retained), Some(2));
    assert_eq!(
        fold(&retained),
        Some("root: [".len()..source.rfind(']').unwrap() + 1)
    );
    view.update(
        Transaction::default().with_effects([slot.reconfigure(yaml.viewport_extension())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(view.force_yaml_parsing(len, 40_000).unwrap());
    check_direction(view.state(), None);
    check_direction(&retained, Some(codemirror_rs::view::bidi::Direction::Rtl));
}

#[test]
fn yaml_viewport_replays_staging_publication_edits_and_parser_swap() {
    let marker = NodeProp::new();
    let parser = |label| {
        let property = marker.clone();
        yaml_language()
            .with_node_props(&[property.add(move |row| row.is("QuotedLiteral").then_some(label))])
            .configure(None, Some(label))
    };
    let source = format!(
        "root:\r\n{}",
        "  - value: \"😀外\"\r\n    count: 1\r\n".repeat(520)
    );
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(parser("first").viewport_extension()),
            yaml_language().data(LanguageData::default().with("probe", "yaml")),
        ]),
    )
    .unwrap();
    assert!(state.yaml_syntax_tree(0).is_none());
    assert!(attached_language_snapshot(&state).is_none());
    let mut view = EditorView::<()>::new(state);
    let visible = 0..number(&row("install"), "viewport");
    view.set_viewport_geometry(
        Viewport::new(
            view.state().text(),
            visible.clone(),
            std::iter::once(visible),
        )
        .unwrap(),
    )
    .unwrap();
    let initial = inspect(&view, "install", &marker);
    let retained = view.state().clone();
    let stage = row("stage");
    let request = number(&stage, "request");
    let staged = view
        .ensure_yaml_syntax_tree(request, 10_000)
        .unwrap()
        .unwrap();
    assert_eq!(signature(&staged.tree, &marker), stage["stage"]);
    assert!(view.yaml_syntax_tree_available(request));
    assert!(view.yaml_syntax_tree(request).is_none());
    assert!(Arc::ptr_eq(&initial, &inspect(&view, "install", &marker)));
    assert!(view.force_yaml_parsing(request, 0).unwrap());
    assert!(Arc::ptr_eq(&staged, &inspect(&view, "publish", &marker)));
    let ticket = view.yaml_idle_work().unwrap();
    let from = source.find('😀').unwrap();
    view.update(
        Transaction::new(
            ChangeSet::single(Change::new(from..from + '😀'.len_utf8(), "○")).unwrap(),
        ),
        (),
        |_| (None, ()),
    )
    .unwrap();
    inspect(&view, "edit", &marker);
    assert_eq!(
        signature(&retained.yaml_syntax_tree(0).unwrap().tree, &marker),
        row("edit")["retained"]
    );
    assert!(view.run_yaml_idle(&ticket, 10).unwrap().is_none());
    let idle = view.yaml_idle_work().unwrap();
    assert!(
        view.run_yaml_idle(&idle, 20_000)
            .unwrap()
            .unwrap()
            .published
    );
    let full = inspect(&view, "idle", &marker);
    assert!(view.yaml_idle_work().is_none());
    assert!(
        view.yaml_viewport_highlights(18..26)
            .unwrap()
            .next()
            .is_some()
    );
    let saved = view.state().clone();
    view.update(
        Transaction::default()
            .with_effects([slot.reconfigure(parser("next").viewport_extension())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    inspect(&view, "swap", &marker);
    assert!(Arc::ptr_eq(
        &saved.yaml_syntax_tree(saved.text().len()).unwrap(),
        &full
    ));
    view.update(
        Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(view.yaml_syntax_tree(0).is_none());
    assert!(view.yaml_idle_work().is_none());
}

#[test]
fn yaml_jobs_keep_input_limits_and_strict_errors_do_not_recover() {
    let mut large = YamlParseJob::new(Text::new("a".repeat((1 << 20) + 1)));
    assert!(matches!(
        large.advance(0, 1),
        Err(ParseError::LimitExceeded { offset: 0 })
    ));
    assert!(large.advance(0, 1).unwrap().output.is_none());
    let source = "good: '😀'\r\nbad: [";
    let mut job = yaml_language()
        .configure(Some(true), None)
        .parse_job(Text::new(source));
    let prefix = job.advance(6, 100).unwrap().output.unwrap();
    assert!(!prefix.complete);
    assert!(
        matches!(job.advance(source.len(), 100), Err(ParseError::UnexpectedToken { offset, .. }) if offset == source.len())
    );
    assert!(job.advance(source.len(), 1).unwrap().output.is_none());
}
