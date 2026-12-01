use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, RangeSet, RangeValue,
    Text, Transaction,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::{
        BidiIsolateOptions,
        java::{JavaTop, viewport_bidi_isolate_marks},
        lezer::{ISOLATE, Isolation},
    },
    language_data::{
        JavaLanguage, NativeLanguage, NativeSyntax, SupportedDocument, attached_language_snapshot,
        java_language,
    },
    view::{EditorView, LrViewportExt, MarkDecoration, Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_configured_bidi.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn configured(stock: &JavaLanguage) -> JavaLanguage {
    stock.with_node_props(&[ISOLATE.add(|row| {
        Some(match row.name() {
            "LineComment" => None,
            "ClassBody" => Some(Isolation::Auto),
            "Identifier" => Some(Isolation::Ltr),
            "StringLiteral" | "TextBlock" => Some(Isolation::Rtl),
            _ => return None,
        })
    })])
}

#[test]
fn raw_java_rows_expose_the_pinned_isolate_overrides() {
    let pinned = fixture().next().unwrap();
    for (key, language) in [
        ("stock", java_language().clone()),
        ("configured", configured(java_language())),
    ] {
        let tree = language.parse("class Demo {}").unwrap();
        let rows = tree.configured_node_types().unwrap();
        let actual: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                let direction = row.prop(&ISOLATE)?.map(|isolate| match isolate {
                    Isolation::Auto => "auto",
                    Isolation::Ltr => "ltr",
                    Isolation::Rtl => "rtl",
                });
                Some((row.name(), direction))
            })
            .collect();
        assert_eq!(json!(actual), pinned[key]);
    }
}

#[test]
fn attached_java_marks_follow_configured_rows_across_edits_and_reconfiguration() {
    for case in fixture().skip(1) {
        let name = case["name"].as_str().unwrap();
        let top = match case["top"].as_str().unwrap() {
            "Program" => JavaTop::Program,
            "ClassContent" => JavaTop::ClassContent,
            other => panic!("unknown top rule {other}"),
        };
        let stock = java_language().configure(Some(top), case["strict"].as_bool(), None);
        let configured = configured(&stock);
        let slot = Compartment::new();
        let initial = &case["initial"];
        let mut state = EditorState::with_extensions(
            initial["source"].as_str().unwrap(),
            slot.of(stock.extension()),
        )
        .unwrap();
        let options = BidiIsolateOptions {
            always_isolate: case["always"].as_bool().unwrap(),
            ..Default::default()
        };
        let stock_snapshot = attached_language_snapshot(&state).unwrap();
        check(&stock_snapshot, initial, options, name);
        let mut is_configured = false;
        let mut retained = None;
        for step in case["steps"].as_array().unwrap() {
            let mut tx = Transaction::default();
            let next_configured = step["configured"].as_bool().unwrap();
            if let Some(change) = step.get("change") {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(change.clone()).unwrap();
                tx = Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap());
            }
            if next_configured != is_configured {
                let language = if next_configured { &configured } else { &stock };
                tx = tx.with_effects([slot.reconfigure(language.extension())]);
            }
            state.update(tx).unwrap();
            let current = attached_language_snapshot(&state).unwrap();
            check(&current, step, options, name);
            if next_configured && !is_configured {
                retained = Some((current, step));
            }
            is_configured = next_configured;
        }
        check(&stock_snapshot, initial, options, name);
        let (snapshot, step) = retained.unwrap();
        check(&snapshot, step, options, name);
    }
}

#[test]
fn published_java_marks_follow_configured_rows_across_edits_and_reconfiguration() {
    for case in fixture().skip(1) {
        let name = case["name"].as_str().unwrap();
        let top = match case["top"].as_str().unwrap() {
            "Program" => JavaTop::Program,
            "ClassContent" => JavaTop::ClassContent,
            other => panic!("unknown top rule {other}"),
        };
        let stock = java_language().configure(Some(top), case["strict"].as_bool(), None);
        let configured = configured(&stock);
        let slot = Compartment::new();
        let initial = &case["initial"];
        let state = EditorState::with_extensions(
            initial["source"].as_str().unwrap(),
            slot.of(stock.viewport_extension()),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        let options = BidiIsolateOptions {
            always_isolate: case["always"].as_bool().unwrap(),
            ..Default::default()
        };
        let check = |state: &EditorState, step: &Value| {
            assert_eq!(state.text().as_str(), step["source"]);
            let visible: Vec<[usize; 2]> = serde_json::from_value(step["visible"].clone()).unwrap();
            let viewport =
                Viewport::around(state.text(), visible.into_iter().map(|[from, to]| from..to))
                    .unwrap();
            let marks = viewport_bidi_isolate_marks(state, &viewport, options).unwrap();
            check_marks(&marks, step, name);
        };
        let original = view.state().clone();
        check(&original, initial);
        let mut is_configured = false;
        for step in case["steps"].as_array().unwrap() {
            let mut tx = Transaction::default();
            let next_configured = step["configured"].as_bool().unwrap();
            if let Some(change) = step.get("change") {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(change.clone()).unwrap();
                tx = Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap());
            }
            if next_configured != is_configured {
                let language = if next_configured { &configured } else { &stock };
                tx = tx.with_effects([slot.reconfigure(language.viewport_extension())]);
            }
            view.update(tx, (), |_| (None, ())).unwrap();
            check(view.state(), step);
            is_configured = next_configured;
        }
        check(&original, initial);
    }
}

#[test]
fn java_quote_input_and_isolation_ignore_a_private_parse_stage() {
    let tail = r#"class Tail { String value = "😀 tail"; }"#;
    let source = format!("{}{tail}", "class Live {}\r\n".repeat(450));
    let at = source.rfind('😀').unwrap() + '😀'.len_utf8();
    let state = EditorState::create_from_text(
        Text::new(&source),
        Some(EditorSelection::single(at, at)),
        Extension::group([java_language().viewport_extension(), close_brackets()]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let language = NativeLanguage::Java;
    let len = source.len();
    let visible = len - tail.len()..len;
    let viewport = Viewport::around(view.state().text(), std::iter::once(visible)).unwrap();
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let marks = |view: &EditorView<()>| {
        viewport_bidi_isolate_marks(view.state(), &viewport, options).unwrap()
    };
    let quote = |view: &EditorView<()>| insert_bracket(view.state(), "\"").unwrap();
    assert!(view.lr_syntax_tree(language, len).is_none());
    assert!(
        view.ensure_lr_syntax_tree(language, len, 30_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert!(view.lr_syntax_tree(language, len).is_none());
    assert!(marks(&view).iter(0).next().is_none());
    assert!(quote(&view).is_some());
    assert!(view.force_lr_parsing(language, len, 0).unwrap());
    let marks = marks(&view);
    let mark = marks.iter(0).next().unwrap();
    assert_eq!(
        view.state().text().slice(mark.from..mark.to),
        Some("\"😀 tail\"")
    );
    assert!(quote(&view).is_none());
}

fn check(snapshot: &SupportedDocument, step: &Value, options: BidiIsolateOptions, name: &str) {
    let NativeSyntax::Java(doc) = snapshot.syntax() else {
        panic!("expected attached Java syntax");
    };
    assert_eq!(
        doc.text().as_str(),
        step["source"].as_str().unwrap(),
        "{name}"
    );
    let visible: Vec<[usize; 2]> = serde_json::from_value(step["visible"].clone()).unwrap();
    let viewport =
        Viewport::around(doc.text(), visible.into_iter().map(|[from, to]| from..to)).unwrap();
    let marks = doc.bidi_isolate_marks(&viewport, options).unwrap();
    check_marks(&marks, step, name);
}

fn check_marks(marks: &RangeSet<MarkDecoration>, step: &Value, name: &str) {
    let marks: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.class(), "cm-iso");
            assert!(mark.value.start_side() < 0 && mark.value.end_side() > 0);
            let direction = match mark.value.bidi_direction() {
                None => "auto",
                Some(Direction::Ltr) => "ltr",
                Some(Direction::Rtl) => "rtl",
            };
            (mark.from, mark.to, direction)
        })
        .collect();
    assert_eq!(json!(marks), step["marks"], "{name}: {step}");
}
