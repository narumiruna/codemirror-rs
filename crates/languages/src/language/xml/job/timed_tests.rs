use crate::{language::lezer::SyntaxTree, language_data::xml_language};
use serde_json::{Value, json};

#[path = "../../../../tests/fixtures/xml_worker_tree.rs"]
mod helper;

#[test]
fn expired_application_slices_force_the_reached_position() {
    let pin: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/xml_package_worker.json"
    ))
    .unwrap();
    for row in pin["cutoffs"].as_array().unwrap() {
        let rounds = row[0].as_u64().unwrap();
        use crate::{
            language::xml::{XmlUnitViewport, xml_syntax_utf16},
            utf16::{EditorSelection, EditorState, TextInput},
        };
        use std::sync::atomic::{AtomicU64, Ordering};
        let reads = AtomicU64::new(0);
        let source = helper::units();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            xml_language().timed_viewport_extension_utf16(move || {
                if reads.fetch_add(1, Ordering::Relaxed) >= rounds {
                    21
                } else {
                    0
                }
            }),
        )
        .unwrap();
        let out = xml_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(json!(out.parsed_to()), row[1], "{rounds} rounds");
        assert_eq!(
            json!(helper::signature(out.tree())),
            json!([row[2], row[3]]),
            "{rounds} rounds"
        );
        let full = XmlUnitViewport::default()
            .ensure(&state, source.len(), usize::MAX)
            .unwrap()
            .1
            .unwrap();
        assert!(full.complete());
        assert_eq!(
            json!(helper::signature(full.tree())),
            json!([row[4], row[5]]),
            "EOF after {rounds} rounds"
        );
    }
}
