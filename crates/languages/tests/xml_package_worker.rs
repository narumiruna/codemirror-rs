use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::language::{
    lezer::SyntaxTree,
    xml::{
        XmlUnitClockScheduler, XmlUnitIdleClock, XmlUnitViewport,
        utf16::{XmlAttribute, XmlElementSpec, XmlSchema, xml_extension},
        xml_syntax_utf16,
    },
};
use codemirror_state::utf16::{EditorSelection, EditorState, TextInput};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::sync::Arc;
#[path = "fixtures/xml_worker_tree.rs"]
mod helper;

#[test]
fn stock_xml_schema_observes_only_the_published_stage() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/xml_package_worker.json")).unwrap();
    assert_eq!(
        pin["exports"],
        json!(["autoCloseTags", "completeFromSchema", "xml", "xmlLanguage"])
    );
    let units = helper::units();
    let pos = String::from_utf16(&units).unwrap().find(" ro>").unwrap() + 3;
    let schema = XmlSchema {
        elements: &[
            XmlElementSpec {
                name: &"root".encode_utf16().collect::<Vec<_>>(),
                top: true,
                ..Default::default()
            },
            XmlElementSpec {
                name: &"kid".encode_utf16().collect::<Vec<_>>(),
                attributes: &[XmlAttribute::Named(
                    &"role".encode_utf16().collect::<Vec<_>>(),
                )],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let initial = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        xml_extension(schema, true),
    )
    .unwrap();
    let start = xml_syntax_utf16(&initial).unwrap().unwrap();
    assert!(!start.complete()); // A crossing token may report a frontier beyond 3000.
    let labels = |state: &EditorState, phase: &str| {
        let sources = completion_sources_at(state, pos).unwrap();
        assert_eq!(sources.len(), 1);
        let r = sources[0](state, pos, true).unwrap().unwrap();
        assert_eq!(json!(r.from), pin[phase]["from"]);
        assert_eq!(
            json!(
                r.options
                    .iter()
                    .map(|c| String::from_utf16(&c.label).unwrap())
                    .collect::<Vec<_>>()
            ),
            pin[phase]["labels"]
        );
    };
    labels(&initial, "partial");
    let bootstrap = pin["cutoffs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r[1] == start.parsed_to()
                && json!(helper::signature(start.tree())) == json!([r[2], r[3]])
        })
        .expect("pinned result for the elapsed bootstrap rounds");
    let mut manual = XmlUnitViewport::default();
    assert!(
        manual
            .ensure(&initial, units.len(), usize::MAX)
            .unwrap()
            .1
            .unwrap()
            .complete()
    );
    assert!(Arc::ptr_eq(
        &start,
        &xml_syntax_utf16(&initial).unwrap().unwrap()
    ));
    labels(&initial, "partial");
    let mut view = EditorView::new(initial.clone());
    let worker = XmlUnitClockScheduler::view_worker();
    let ticket = worker.pending(&view).unwrap().unwrap();
    let step = worker
        .run(
            &mut view,
            &ticket,
            usize::MAX,
            XmlUnitIdleClock {
                now_ms: &mut || 1000,
                time_remaining_ms: None,
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap();
    assert!(step.published && worker.pending(&view).unwrap().is_none());
    let final_tree = xml_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(final_tree.parsed_to(), units.len());
    assert_eq!(
        json!(helper::signature(final_tree.tree())),
        json!([bootstrap[4], bootstrap[5]])
    );
    labels(view.state(), "full");
    labels(&initial, "partial");
}
