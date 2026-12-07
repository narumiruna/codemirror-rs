//! Public Go completion operations, also run from the extracted package.
use std::sync::Arc;

use codemirror_rs::{
    autocomplete::utf16::{apply_shared_completion, completion_sources_at, picked_completion},
    language::{
        go::utf16::{go_extension, local_completion_source, snippets},
        lezer::published_tree_extension_utf16,
    },
    language_data::{go_language, json_language},
    utf16::{ChangeSpec, EditorSelection, EditorState, Extension, StateField, TextInput},
};

fn open(doc: &str, extension: Extension) -> EditorState {
    let text = doc.encode_utf16().collect::<Vec<_>>();
    EditorState::new_with_extensions(
        TextInput::Units(&text),
        EditorSelection::single(text.len(), text.len()),
        extension,
    )
    .unwrap()
}

#[test]
fn source_items_keep_identity_in_string_and_snippet_transactions() {
    let state = open("package p\nvar global = 1\nfunc f(){\n", go_extension());
    let at = state.text().len();
    let sources = completion_sources_at(&state, at).unwrap();
    let fixed = sources[0](&state, at, true).unwrap().unwrap();
    assert_eq!(snippets().len(), 15);
    assert!(
        snippets()
            .iter()
            .zip(fixed.options.iter())
            .all(|(a, b)| Arc::ptr_eq(a, b))
    );
    for (index, label) in [(0, "func"), (0, "return"), (1, "global")] {
        let result = sources[index](&state, at, true).unwrap().unwrap();
        let item = result
            .options
            .iter()
            .find(|o| o.label == label.encode_utf16().collect::<Vec<_>>())
            .unwrap();
        let tr = apply_shared_completion(&state, result.from..at, item)
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert!(std::ptr::eq(
            tr.annotation(picked_completion()).unwrap(),
            item.as_ref()
        ));
    }
}

#[test]
fn direct_go_sources_use_only_the_winning_foreign_publication() {
    let field = StateField::new(
        |s| {
            Ok(Some(Arc::new(
                json_language().parse_utf16(s.text()).unwrap(),
            )))
        },
        |old, tr| {
            Ok(if tr.changes().is_empty() {
                old.clone()
            } else {
                None
            })
        },
    );
    let foreign = published_tree_extension_utf16(&field);
    let go = go_language().utf16_extension();
    let original = open(
        "[1234,\"string\",true]",
        Extension::group([foreign.clone(), go.clone()]),
    );
    let source_state = open("", go_extension());
    let fixed = &completion_sources_at(&source_state, 0).unwrap()[0];
    let local = local_completion_source();
    // The pinned JSON case in go_picker_identity.jsonl resolves the full number
    // and suppresses both sources inside String, without Go language data.
    assert_eq!(local(&original, 2, false).unwrap().unwrap().from, 1);
    for source in [local, fixed] {
        assert!(source(&original, 8, true).unwrap().is_none());
    }
    let edited = original
        .update_specs(
            &[ChangeSpec {
                range: 1..1,
                insert: TextInput::Units(&[49]),
            }],
            None,
        )
        .unwrap()
        .state;
    assert!(local(&edited, 2, false).unwrap().is_none());
    assert_eq!(local(&edited, 8, true).unwrap().unwrap().from, 8);
    assert!(fixed(&edited, 8, true).unwrap().is_some());
    assert!(fixed(&original, 8, true).unwrap().is_none());
    let native = open(
        "package p\nvar global = 1\n",
        Extension::group([go, foreign]),
    );
    let result = local(&native, 1, true).unwrap().unwrap();
    assert!(
        result
            .options
            .iter()
            .any(|o| o.label == "global".encode_utf16().collect::<Vec<_>>())
    );
}
