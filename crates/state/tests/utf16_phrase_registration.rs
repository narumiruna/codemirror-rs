use std::sync::Arc;

use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        EditorSelection, EditorState, Extension, FacetDependencies, PHRASES, PhraseMap, Precedence,
        StateConfig, TextInput,
    },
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

#[test]
fn fixed_config_maps_keep_their_type_order_and_identity_with_computed_maps() {
    let fixed = Arc::new(PhraseMap::from([(vec![0xd800], vec![0xdc00])]));
    let config = || StateConfig::default().with_phrases(fixed.clone());
    assert_eq!(config(), config());
    assert_ne!(
        config(),
        StateConfig::default().with_phrases(Arc::new((*fixed).clone()))
    );

    let high = Arc::new(PhraseMap::from([(vec![0xd801], vec![0xdc01])]));
    let computed = Arc::new(PhraseMap::from([(vec![0xd800], vec![b'$' as u16, 0xdc02])]));
    let dynamic = PHRASES.compute_many(FacetDependencies::document, {
        let computed = computed.clone();
        move |state| {
            Ok(if state.text().len() == 1 {
                vec![computed.clone()]
            } else {
                Vec::new()
            })
        }
    });
    let create = |text, extensions| {
        EditorState::new_with_extensions(
            TextInput::Units(text),
            EditorSelection::single(0, 0),
            extensions,
        )
        .unwrap()
    };
    let state = create(
        &[0xd802],
        Extension::group([
            config().into(),
            dynamic.with_precedence(Precedence::High),
            PHRASES
                .of(high.clone())
                .with_precedence(Precedence::Highest),
        ]),
    );
    let registered = state
        .config()
        .phrase_maps()
        .collect::<Vec<&Arc<PhraseMap>>>();
    assert_eq!(registered.len(), 2);
    assert!(Arc::ptr_eq(registered[0], &high));
    assert!(Arc::ptr_eq(registered[1], &fixed));
    let effective = state.facet(&PHRASES).unwrap();
    assert_eq!(effective.len(), 3);
    for (actual, expected) in effective.iter().zip([&high, &computed, &fixed]) {
        assert!(Arc::ptr_eq(actual, expected));
    }
    assert_eq!(state.phrase(&[0xd800], &[&[0xdfff]]), [0xdfff, 0xdc02]);
    assert_eq!(state.phrase(&[0xd801], &[]), [0xdc01]);

    let restored = create(&[], state.config().clone().into());
    assert_eq!(restored.config(), state.config());
    assert_eq!(restored.facet(&PHRASES).unwrap().len(), 2);
    assert_eq!(restored.phrase(&[0xd800], &[]), [0xdc00]);
}

#[test]
fn try_phrase_reports_a_computed_phrase_cycle() {
    let cycle = PHRASES.compute(
        |_| {},
        |state| {
            let translated = state.try_phrase(&[0xd800], &[])?;
            Ok(Arc::new(PhraseMap::from([(vec![0xd800], translated)])))
        },
    );
    assert!(matches!(
        EditorState::new_with_extensions(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            cycle
        ),
        Err(EditError::Configuration(
            ConfigurationError::DependencyCycle
        ))
    ));
}
