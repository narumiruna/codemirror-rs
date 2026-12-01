use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Text, Transaction,
    language_data::json_extension,
    setup::{basic_setup, minimal_setup},
    view::{
        gutters::{GutterConfig, GutterMarker, gutter, gutter_with_spacer_update},
        keymap::KeyPlatform,
    },
};

#[test]
fn setup_gutters_use_the_view_spacer_samples_with_or_without_syntax() {
    for basic in [false, true] {
        let samples = Arc::new(AtomicUsize::new(0));
        let initial = gutter(GutterConfig {
            class: "initial-sample".into(),
            spacer: Some(Arc::new({
                let samples = samples.clone();
                move |state| {
                    samples.fetch_add(1, Ordering::Relaxed);
                    GutterMarker::text(state.text().line_count().to_string())
                }
            })),
            ..Default::default()
        });
        let updated = gutter_with_spacer_update(
            GutterConfig {
                class: "updated-sample".into(),
                spacer: Some(Arc::new(|_| GutterMarker::text("before"))),
                ..Default::default()
            },
            |_, update| GutterMarker::text(format!("count={}", update.state.text().line_count())),
        );
        let state = EditorState::create_from_text(
            Text::new("{\n  \"é\": true\n}"),
            None,
            Extension::group([json_extension(), initial, updated]),
        )
        .unwrap();
        let mut setup = if basic {
            basic_setup::<()>(state, KeyPlatform::Linux).unwrap()
        } else {
            minimal_setup::<()>(state, KeyPlatform::Linux)
        };
        assert_eq!(samples.load(Ordering::Relaxed), 1);
        let project = |setup: &codemirror_rs::setup::SetupEditor<()>, expected| {
            let slots = setup.gutters(1..=1, None).unwrap();
            let markers = ["initial-sample", "updated-sample"].map(|class| {
                slots
                    .iter()
                    .find(|slot| slot.class == class)
                    .unwrap()
                    .spacer
                    .clone()
                    .unwrap()
            });
            assert_eq!(
                markers,
                [GutterMarker::text("3"), GutterMarker::text(expected)]
            );
        };
        project(&setup, "before");
        project(&setup, "before");
        let len = setup.view().state().text().len();
        setup
            .view_mut()
            .update(
                Transaction::new(ChangeSet::single(Change::new(len..len, "\n")).unwrap()),
                (),
                |_| (None, ()),
            )
            .unwrap();
        project(&setup, "count=4");
        assert_eq!(samples.load(Ordering::Relaxed), 1);
    }
}
