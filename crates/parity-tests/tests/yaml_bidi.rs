use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, RangeSet, RangeValue, Text, Transaction,
    language::{
        BidiIsolateOptions,
        lezer::{ISOLATE, Isolation},
        yaml::{
            YamlDocument, frontmatter_language::YamlFrontmatterLanguage,
            viewport_bidi_isolate_marks,
        },
    },
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot, yaml_language},
    view::{EditorView, MarkDecoration, Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_bidi.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn yaml_isolate_property_matches_the_pinned_grammar() {
    let pinned = fixtures().next().unwrap();
    assert_eq!(pinned["kind"], "types");
    let stock = yaml_language();
    let strict = stock.configure(Some(true), Some("strict YAML"));
    for language in [stock, &strict] {
        let tree = language.parse("key: value").unwrap();
        let rows: Vec<_> = tree
            .configured_node_types()
            .unwrap()
            .iter()
            .filter_map(|row| {
                let direction = row.prop(&ISOLATE)?;
                assert_eq!(*direction, Some(Isolation::Auto));
                Some(json!([row.term(), row.name(), "auto"]))
            })
            .collect();
        assert_eq!(json!(rows), pinned["stock"]);
    }

    for case in fixtures().skip(1).filter(|case| case["wrapped"] == false) {
        for step in case["steps"].as_array().unwrap() {
            let tree = stock.parse(step["source"].as_str().unwrap()).unwrap();
            let mut pending = vec![tree.root()];
            let mut isolates = Vec::new();
            while let Some(node) = pending.pop() {
                if let Some(&direction) = node.prop(&ISOLATE) {
                    assert_eq!(direction, Some(Isolation::Auto));
                    let range = node.range();
                    isolates.push(json!([node.term(), node.name(), range.start, range.end]));
                }
                pending.extend(node.children().rev());
            }
            assert_eq!(json!(isolates), step["raw"], "{}", case["name"]);
        }
    }
}

#[test]
fn yaml_viewport_marks_match_the_pinned_isolation_plugin() {
    for case in fixtures().skip(1) {
        let name = case["name"].as_str().unwrap();
        let options = isolate_options(&case);
        let steps = case["steps"].as_array().unwrap();
        let initial = steps[0]["source"].as_str().unwrap();
        if case["wrapped"] == true {
            assert_eq!(steps.len(), 1);
            let wrapper = YamlFrontmatterLanguage::new(NativeLanguage::Yaml)
                .parse(Text::new(initial))
                .unwrap();
            check_marks(
                wrapper.frontmatter().unwrap().yaml(),
                &steps[0],
                options,
                name,
            );
            continue;
        }
        let mut state = EditorState::with_extensions(initial, yaml_language().extension()).unwrap();
        let retained = attached_language_snapshot(&state).unwrap();
        for step in steps {
            if let Some(change) = step.get("change") {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(change.clone()).unwrap();
                state
                    .update(Transaction::new(
                        ChangeSet::single(Change::new(from..to, insert)).unwrap(),
                    ))
                    .unwrap();
            }
            let snapshot = attached_language_snapshot(&state).unwrap();
            let NativeSyntax::Yaml(doc) = snapshot.syntax() else {
                panic!("expected YAML attachment");
            };
            check_marks(doc, step, options, name);
        }
        let NativeSyntax::Yaml(original) = retained.syntax() else {
            panic!("expected retained YAML attachment");
        };
        check_marks(original, &steps[0], options, name);
    }
}

fn isolate_options(case: &Value) -> BidiIsolateOptions {
    let mode = case["mode"].as_str().unwrap();
    BidiIsolateOptions {
        always_isolate: mode == "always",
        text_direction: if mode == "rtl" {
            Direction::Rtl
        } else {
            Direction::Ltr
        },
        per_line_text_direction: mode == "perLine",
    }
}

#[test]
fn published_yaml_marks_match_pinned_ranges() {
    for case in fixtures().skip(1).filter(|case| case["wrapped"] == false) {
        let name = case["name"].as_str().unwrap();
        let options = isolate_options(&case);
        let steps = case["steps"].as_array().unwrap();
        let initial = steps[0]["source"].as_str().unwrap();
        let state =
            EditorState::with_extensions(initial, yaml_language().viewport_extension()).unwrap();
        let mut view = EditorView::<()>::new(state);
        let old = view.state().clone();
        let check = |state: &EditorState, step: &Value| {
            let viewport = step_viewport(state.text(), step);
            let marks = viewport_bidi_isolate_marks(state, &viewport, options).unwrap();
            assert_mark_ranges(state.text(), &marks, step, name);
        };
        for step in steps {
            if let Some(change) = step.get("change") {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(change.clone()).unwrap();
                let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
                view.update(Transaction::new(changes), (), |_| (None, ()))
                    .unwrap();
            }
            check(view.state(), step);
        }
        check(&old, &steps[0]);
    }
}

fn check_marks(doc: &YamlDocument, step: &Value, options: BidiIsolateOptions, name: &str) {
    let viewport = step_viewport(doc.text(), step);
    let marks = doc.bidi_isolate_marks(&viewport, options).unwrap();
    assert_mark_ranges(doc.text(), &marks, step, name);
}

fn step_viewport(text: &Text, step: &Value) -> Viewport {
    assert_eq!(text.as_str(), step["source"].as_str().unwrap());
    let ranges: Vec<[usize; 2]> = serde_json::from_value(step["visible"].clone()).unwrap();
    Viewport::around(text, ranges.into_iter().map(|[from, to]| from..to)).unwrap()
}

fn assert_mark_ranges(text: &Text, marks: &RangeSet<MarkDecoration>, step: &Value, name: &str) {
    let marks: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.class(), "cm-iso");
            assert_eq!(mark.value.bidi_direction(), None);
            assert!(mark.value.start_side() < 0 && mark.value.end_side() > 0);
            assert!(text.is_valid_range(mark.from..mark.to));
            [mark.from, mark.to]
        })
        .collect();
    assert_eq!(json!(marks), step["marks"], "{name}: {step}");
}

#[test]
fn yaml_isolation_rejects_viewports_with_invalid_byte_endpoints() {
    let doc = YamlDocument::parse(Text::new("key: 😀"));
    let len = doc.text().len();
    let split = doc.text().as_str().find('😀').unwrap() + 1;
    let unrelated = Text::new(" ".repeat(len + 1));
    for viewport in [
        Viewport::new(&unrelated, 0..len + 1, []).unwrap(),
        Viewport::new(&unrelated, 0..split, []).unwrap(),
        Viewport::new(&unrelated, 0..len, std::iter::once(split..split)).unwrap(),
    ] {
        assert_eq!(
            doc.bidi_isolate_marks(&viewport, BidiIsolateOptions::default())
                .unwrap_err(),
            EditError::InvalidRange,
        );
    }
}
