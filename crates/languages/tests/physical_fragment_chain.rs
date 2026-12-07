use codemirror_languages::{
    language::{
        wast::{WastUnitViewport, wast_syntax_utf16},
        xml::{XmlUnitViewport, xml_syntax_utf16},
    },
    language_data::{wast_language, xml_language},
};
use codemirror_state::utf16::{
    ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
};

#[path = "support/physical_chain.rs"]
pub mod physical_chain;

fn edit(
    previous: Option<&EditorState>,
    input: &Text,
    changes: &ChangeSet,
    extension: Extension,
) -> EditorState {
    match previous {
        Some(state) if !changes.desc().is_empty() => state.update(changes, None).unwrap().state,
        Some(state) => state.clone(),
        None => EditorState::new_with_extensions(
            TextInput::Units(&input.to_units()),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap(),
    }
}

#[test]
fn wast_stock_publications_compose_across_edits_and_idle() {
    let ext = wast_language().stock_viewport_extension_utf16(1.try_into().unwrap());
    let mut worker = WastUnitViewport::default();
    let mut state = None;
    physical_chain::replay(
        "wast",
        true,
        |input, changes, _, target| {
            let edited = edit(state.as_ref(), input, changes, ext.clone());
            let published = worker
                .force(&edited, target, usize::MAX)
                .unwrap()
                .unwrap()
                .state;
            let syntax = wast_syntax_utf16(&published).unwrap().unwrap();
            state = Some(published);
            syntax
        },
        |s| s.tree().raw(),
    );
}

#[test]
fn xml_stock_publications_compose_across_edits_and_idle() {
    let ext = xml_language().stock_viewport_extension_utf16(1.try_into().unwrap());
    let mut worker = XmlUnitViewport::default();
    let mut state = None;
    physical_chain::replay(
        "xml",
        true,
        |input, changes, _, target| {
            let edited = edit(state.as_ref(), input, changes, ext.clone());
            let published = worker
                .force(&edited, target, usize::MAX)
                .unwrap()
                .unwrap()
                .state;
            let syntax = xml_syntax_utf16(&published).unwrap().unwrap();
            state = Some(published);
            syntax
        },
        |s| s.tree().raw(),
    );
}
