use codemirror_languages::{
    language::{
        wast::{WastUnitViewport, wast_extension_utf16, wast_syntax_utf16},
        xml::{
            XmlUnitViewport,
            utf16::{XmlSchema, xml_extension},
            xml_syntax_utf16,
        },
    },
    language_data::{wast_language, xml_language},
};
use codemirror_state::utf16::{ChangeSpec, EditorSelection, EditorState, Extension, TextInput};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

fn editor(doc: &str, ext: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap()
}

#[test]
fn expiration_between_crossing_token_and_closure_keeps_the_observed_position() {
    for line in include_str!("fixtures/wast_xml_timed_cutoffs.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let ms = row["ms"].as_u64().unwrap();
        let time = AtomicU64::new(0);
        let clock = move || time.fetch_add(ms, Ordering::Relaxed);
        let wast = row["lang"] == "wast";
        let doc = (if wast { ";;" } else { "" }).to_owned() + &"x".repeat(4200);
        let ext = if wast {
            wast_language().timed_viewport_extension_utf16(clock)
        } else {
            xml_language().timed_viewport_extension_utf16(clock)
        };
        let s = editor(&doc, ext);
        let edit = s
            .update_specs(
                &[ChangeSpec {
                    range: 3999..4000,
                    insert: TextInput::Units(&[88]),
                }],
                None,
            )
            .unwrap()
            .state;
        for (phase, state) in [("initial", s), ("edited", edit)] {
            macro_rules! sample {
                ($read:ident,$v:ident) => {{
                    let tree = $read(&state).unwrap().unwrap();
                    json!([
                        tree.parsed_to(),
                        tree.tree().root().range().end,
                        $v::default().available(&state, doc.len()).unwrap()
                    ])
                }};
            }
            let actual = if wast {
                sample!(wast_syntax_utf16, WastUnitViewport)
            } else {
                sample!(xml_syntax_utf16, XmlUnitViewport)
            };
            assert_eq!(actual, row[phase], "{row}");
        }
    }
}

#[test]
fn stock_factories_stage_privately_and_publish_on_selection() {
    macro_rules! check {
        ($ext:expr,$unit:literal,$read:ident,$worker:ident) => {{
            let source = $unit.repeat(700);
            let state = editor(&source, $ext);
            let initial = $read(&state).unwrap().unwrap();
            assert!(!initial.complete());
            let stage = $worker::default()
                .ensure(&state, source.len(), usize::MAX)
                .unwrap()
                .1
                .unwrap();
            assert!(Arc::ptr_eq(&initial, &$read(&state).unwrap().unwrap()));
            assert!($worker::default().available(&state, source.len()).unwrap());
            let selected = state
                .update_specs(&[], Some(EditorSelection::single(4, 4)))
                .unwrap()
                .state;
            assert!(Arc::ptr_eq(&stage, &$read(&selected).unwrap().unwrap()));
        }};
    }
    check!(
        wast_extension_utf16(),
        "(func $item)\n",
        wast_syntax_utf16,
        WastUnitViewport
    );
    check!(
        xml_extension(XmlSchema::default(), true),
        "<item/>\n",
        xml_syntax_utf16,
        XmlUnitViewport
    );
}
