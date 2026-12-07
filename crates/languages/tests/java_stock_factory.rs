use codemirror_languages::language::java::{
    JavaTop, JavaUnitViewport, java_extension_utf16, java_syntax_utf16,
};
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, TextInput, TransactionSpec,
};
use std::sync::Arc;

#[test]
fn repeated_factory_calls_preserve_the_stock_context_and_private_work() {
    let units = "class Demo { String value = \"😀\"; }\n"
        .repeat(300)
        .encode_utf16()
        .collect::<Vec<_>>();
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        slot.of(java_extension_utf16()),
    )
    .unwrap();
    let original = java_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(original.language().top(), JavaTop::Program);
    assert!(!original.complete());
    let same = state
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(java_extension_utf16())],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &original,
        &java_syntax_utf16(&same).unwrap().unwrap()
    ));
    let (_, complete) = JavaUnitViewport::default()
        .ensure(&state, units.len(), usize::MAX)
        .unwrap();
    assert!(
        JavaUnitViewport::default()
            .available(&same, units.len())
            .unwrap()
    );
    let adopted = same
        .update_specs(&[], Some(EditorSelection::single(1, 1)))
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &complete.unwrap(),
        &java_syntax_utf16(&adopted).unwrap().unwrap()
    ));
    assert!(Arc::ptr_eq(
        &original,
        &java_syntax_utf16(&state).unwrap().unwrap()
    ));
}
