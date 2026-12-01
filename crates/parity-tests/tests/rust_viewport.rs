use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, Text, Transaction,
    language::{
        HighlightTag, LanguageData,
        lezer::{LrParseOutput, LrStateExt, NodeProp, ParseError, SyntaxTree, style_tags},
        rust::RustParseJob,
    },
    language_data::{NativeLanguage, attached_language_snapshot, rust_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

const RUST: NativeLanguage = NativeLanguage::Rust;

fn row(step: &str) -> Value {
    include_str!("fixtures/rust_viewport_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["step"] == step)
        .unwrap()
}

fn number(row: &Value, key: &str) -> usize {
    row[key].as_u64().unwrap().try_into().unwrap()
}

fn signature(tree: &SyntaxTree, marker: &NodeProp<&'static str>) -> Value {
    let mut pending = vec![tree.root()];
    let mut quoted = None;
    while let Some(node) = pending.pop() {
        if node.name() == "RawString" {
            let range = node.range();
            quoted = Some(json!([range.start, range.end, node.prop(marker)]));
            break;
        }
        pending.extend(node.children().rev());
    }
    json!({"root": tree.root().range().end, "quoted": quoted})
}

fn inspect(
    view: &EditorView<()>,
    step: &str,
    marker: &NodeProp<&'static str>,
) -> Arc<LrParseOutput> {
    let expected = row(step);
    let output = view.lr_syntax_tree(RUST, 0).unwrap();
    assert_eq!(output.language(), RUST);
    assert_eq!(
        view.state().text().len(),
        number(&expected, "length"),
        "{step}"
    );
    assert_eq!(output.parsed_to, number(&expected, "coverage"), "{step}");
    assert_eq!(json!(output.complete), expected["complete"], "{step}");
    let tree = signature(&output.tree, marker);
    assert_eq!(tree["root"], expected["root"], "{step}");
    assert_eq!(tree["quoted"], expected["quoted"], "{step}");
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
fn rust_viewport_matches_pinned_partial_publications_and_edits() {
    let marker = NodeProp::new();
    let parser = |label| {
        rust_language()
            .with_node_props(&[
                marker.add(move |row| row.is("RawString").then_some(label)),
                style_tags([("RawString!", vec![HighlightTag::new("keyword")])]).unwrap(),
            ])
            .configure(None, Some(label))
    };
    let source = "fn α() { let s = r##\"😀外\"##;\r\n    use_text(s);\r}\r\n".repeat(420);
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(parser("first").viewport_extension()),
            rust_language().data(LanguageData::default().with("probe", "rust")),
        ]),
    )
    .unwrap();
    assert!(attached_language_snapshot(&state).is_none());
    assert!(state.lr_syntax_tree(RUST, 0).is_none());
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
        .ensure_lr_syntax_tree(RUST, request, 12_000)
        .unwrap()
        .unwrap();
    assert_eq!(signature(&staged.tree, &marker), stage["stage"]);
    assert!(view.lr_syntax_tree(RUST, request).is_none());
    assert!(view.lr_syntax_tree_available(RUST, request));
    assert!(!view.lr_syntax_tree_available(NativeLanguage::Yaml, request));
    assert!(Arc::ptr_eq(&initial, &inspect(&view, "install", &marker)));
    assert!(view.force_lr_parsing(RUST, request, 0).unwrap());
    assert!(Arc::ptr_eq(&staged, &inspect(&view, "publish", &marker)));
    let old_work = view.lr_idle_work(RUST).unwrap();
    let at = source.find('😀').unwrap();
    let edit = ChangeSet::single(Change::new(at..at + '😀'.len_utf8(), "•")).unwrap();
    view.update(Transaction::new(edit), (), |_| (None, ()))
        .unwrap();
    inspect(&view, "edit", &marker);
    assert_eq!(
        signature(&retained.lr_syntax_tree(RUST, 0).unwrap().tree, &marker),
        row("edit")["retained"]
    );
    assert!(view.run_lr_idle(RUST, &old_work, 1).unwrap().is_none());
    let work = view.lr_idle_work(RUST).unwrap();
    assert!(
        view.run_lr_idle(RUST, &work, 20_000)
            .unwrap()
            .unwrap()
            .published
    );
    let full = inspect(&view, "idle", &marker);
    assert!(view.lr_idle_work(RUST).is_none());
    let raw = 18..31;
    let tags: Vec<_> = view
        .lr_viewport_highlights(RUST, raw.clone())
        .unwrap()
        .collect();
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].range, raw);
    assert_eq!(tags[0].tags, &[HighlightTag::new("keyword")]);
    assert!(
        view.state()
            .lr_viewport_highlight_context(RUST, &raw)
            .is_some()
    );
    let split = view.state().text().as_str().find("\r\n").unwrap() + 1;
    assert!(
        view.lr_viewport_highlights(RUST, raw.start..split)
            .is_none()
    );
    assert!(
        view.state()
            .lr_viewport_highlight_context(RUST, &(raw.start..split))
            .is_none()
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
        &saved.lr_syntax_tree(RUST, saved.text().len()).unwrap(),
        &full
    ));
    view.update(
        Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(view.lr_syntax_tree(RUST, 0).is_none());
    assert!(view.lr_idle_work(RUST).is_none());
}

#[test]
fn rust_parse_jobs_keep_raw_string_ranges_and_strict_policy() {
    let input = "fn a() {\r\n let s = r##\"😀舟\"##;\r\n}\r\n";
    let mut job = RustParseJob::new(Text::new(input));
    let at = input.find('😀').unwrap();
    let stage = job.advance(at + 1, 1000).unwrap().output.unwrap();
    assert_eq!(stage.parsed_to, at + 4);
    assert!(!stage.complete);
    assert!(stage.tree.root().range().end >= stage.parsed_to);
    let complete = job.advance(input.len(), 1000).unwrap().output.unwrap();
    assert!(complete.complete);
    assert_eq!(complete.tree.root().range(), 0..input.len());

    let source = "fn a() { let s = [3\r\n";
    let mut strict = rust_language()
        .configure(Some(true), None)
        .parse_job(Text::new(source));
    assert!(!strict.advance(4, 100).unwrap().output.unwrap().complete);
    assert!(
        matches!(strict.advance(source.len(), 100), Err(ParseError::UnexpectedToken { offset, .. }) if offset == source.len())
    );
    assert!(strict.advance(source.len(), 1).unwrap().output.is_none());
}
