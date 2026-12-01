use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, Extension, RangeSet, RangeValue, Text, Transaction,
    language::{
        BidiIsolateOptions, bidi_isolates, configured_bidi_isolates,
        xml::{XmlDocument, XmlSchema, viewport_bidi_isolate_marks},
    },
    language_data::{NativeSyntax, attached_language_snapshot, xml_extension, xml_language},
    view::{EditorView, MarkDecoration, Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn byte_range(row: &Value) -> Range<usize> {
    let offset = |index: usize| usize::try_from(row[index].as_u64().unwrap()).unwrap();
    offset(0)..offset(1)
}

fn marks(doc: &XmlDocument, viewport: &Viewport, options: BidiIsolateOptions) -> Value {
    let marks = doc.bidi_isolate_marks(viewport, options).unwrap();
    mark_rows(doc.text(), &marks)
}

fn mark_rows(text: &Text, marks: &RangeSet<MarkDecoration>) -> Value {
    json!(
        marks
            .iter(0)
            .map(|mark| {
                assert_eq!(mark.value.class(), "cm-iso");
                assert_eq!(mark.value.bidi_direction(), None);
                assert!(mark.value.start_side() < 0);
                assert!(mark.value.end_side() > 0);
                assert!(text.is_valid_range(mark.from..mark.to));
                json!([mark.from, mark.to, "auto"])
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn xml_annotations_and_marks_match_the_pinned_plugin() {
    for row in include_str!("fixtures/xml_bidi.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let input = row["input"].as_str().unwrap();
        let flag = |name| row[name].as_bool().unwrap();
        let enabled = flag("enabled");
        let always = flag("always");
        let mut state = EditorState::with_extensions(
            input,
            Extension::group([
                xml_extension(XmlSchema::default(), true),
                if enabled {
                    bidi_isolates(always)
                } else {
                    Extension::default()
                },
            ]),
        )
        .unwrap();
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Xml(old) = snapshot.syntax() else {
            panic!("expected XML");
        };
        let before_edit = (!row["change"].is_null()).then(|| {
            let change = &row["change"];
            let edit = Change::new(byte_range(change), change[2].as_str().unwrap());
            let viewport = Viewport::complete(old.text());
            let options = BidiIsolateOptions {
                always_isolate: true,
                ..Default::default()
            };
            let before = marks(old, &viewport, options);
            state
                .update(Transaction::new(ChangeSet::single(edit).unwrap()))
                .unwrap();
            (viewport, options, before)
        });
        let current = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Xml(doc) = current.syntax() else {
            panic!("expected XML");
        };
        let name = row["name"].as_str().unwrap();
        assert_eq!(
            doc.text().as_str(),
            row["source"].as_str().unwrap(),
            "{name}"
        );
        let annotated: Vec<_> = doc
            .nodes()
            .filter(|node| node.kind().isolates_direction())
            .map(|node| {
                let range = node.range();
                json!([node.kind().name(), range.start, range.end, "auto"])
            })
            .collect();
        assert_eq!(json!(annotated), row["annotated"], "{name}");
        let visible = row["visible"].as_array().unwrap().iter().map(byte_range);
        let viewport = Viewport::around(doc.text(), visible).unwrap();
        let configured = configured_bidi_isolates(&state);
        assert_eq!(configured, enabled.then_some(always));
        let actual = configured.map_or_else(
            || json!([]),
            |always_isolate| {
                marks(
                    doc,
                    &viewport,
                    BidiIsolateOptions {
                        always_isolate,
                        text_direction: if flag("rtl") {
                            Direction::Rtl
                        } else {
                            Direction::Ltr
                        },
                        per_line_text_direction: flag("perLine"),
                    },
                )
            },
        );
        assert_eq!(actual, row["marks"], "{name}");
        if let Some((viewport, options, before)) = before_edit {
            assert_ne!(before, actual);
            assert_eq!(old.text().as_str(), input);
            assert_eq!(marks(old, &viewport, options), before);
        }
    }
}

#[test]
fn published_xml_marks_match_pinned_ranges() {
    for line in include_str!("fixtures/xml_bidi.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let flag = |name| row[name].as_bool().unwrap();
        let input = row["input"].as_str().unwrap();
        let state =
            EditorState::with_extensions(input, xml_language().viewport_extension()).unwrap();
        let mut view = EditorView::<()>::new(state);
        let retained = view.state().clone();
        if !row["change"].is_null() {
            let change = &row["change"];
            let edit =
                ChangeSet::single(Change::new(byte_range(change), change[2].as_str().unwrap()))
                    .unwrap();
            view.update(Transaction::new(edit), (), |_| (None, ()))
                .unwrap();
        }
        let state = view.state();
        assert_eq!(state.text().as_str(), row["source"]);
        let visible = row["visible"].as_array().unwrap().iter().map(byte_range);
        let viewport = Viewport::around(state.text(), visible).unwrap();
        if flag("enabled") {
            let options = BidiIsolateOptions {
                always_isolate: flag("always"),
                text_direction: if flag("rtl") {
                    Direction::Rtl
                } else {
                    Direction::Ltr
                },
                per_line_text_direction: flag("perLine"),
            };
            let marks = viewport_bidi_isolate_marks(state, &viewport, options).unwrap();
            assert_eq!(
                mark_rows(state.text(), &marks),
                row["marks"],
                "{}",
                row["name"]
            );
        }
        assert_eq!(retained.text().as_str(), input);
    }
}

#[test]
fn xml_rejects_out_of_bounds_or_split_scalar_viewports() {
    let doc = XmlDocument::parse(Text::new("<r a=\"😀\"/>"));
    let other = Text::new("ABCDEFGHIJKLMNOPQ");
    for viewport in [
        Viewport::complete(&other),
        Viewport::new(&other, 0..doc.text().len(), std::iter::once(7..8)).unwrap(),
    ] {
        assert!(matches!(
            doc.bidi_isolate_marks(&viewport, BidiIsolateOptions::default()),
            Err(EditError::InvalidRange)
        ));
    }
}
