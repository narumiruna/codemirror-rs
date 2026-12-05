use std::sync::Arc;

use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, PhraseMap, StateConfig, TextInput,
};

#[test]
fn cloning_a_config_reuses_registrations_not_just_the_map_values() {
    let map = Arc::new(PhraseMap::from([(vec![0xd800], vec![0xdc00])]));
    let config = StateConfig::default()
        .with_phrases(map.clone())
        .with_phrases(map.clone());
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([config.clone().into(), config.into()]),
    )
    .unwrap();
    let mut maps = state.config().phrase_maps();
    assert_eq!(maps.len(), 2);
    assert!(maps.all(|actual| Arc::ptr_eq(actual, &map)));
    assert_eq!(state.phrase(&[0xd800], &[]), [0xdc00]);
}
