//! Public package gate for the pinned `yaml`, `yamlLanguage`, and
//! `yamlFrontmatter` routes. The EOF extents come from yaml_mixed_worker.mjs.
use codemirror_rs::{
    language::yaml::{
        YamlUnitClockScheduler, YamlUnitIdleClock,
        frontmatter_language::utf16::{FrontmatterWorkerLanguage, yaml_frontmatter_syntax_utf16},
        yaml_extension_utf16, yaml_syntax_utf16,
    },
    language_data::yaml_language,
    utf16::{
        Compartment, EditorSelection, EditorState, TextInput, TransactionSpec, view::EditorView,
    },
};
use std::sync::Arc;

#[test]
fn packaged_recovered_wrapper_routes_each_body() {
    let source: Vec<_> = vec!["--- [?, value]"; 680]
        .join("\n")
        .encode_utf16()
        .map(|u| if u == 63 { 0xd801 } else { u })
        .collect();
    let mixed = FrontmatterWorkerLanguage::with_yaml(yaml_language().clone());
    let initial = EditorState::new_with_extensions(
        TextInput::Units(&source),
        EditorSelection::single(0, 0),
        mixed.timed_extension(|| 0),
    )
    .unwrap();
    let mut view = EditorView::new(initial.clone());
    let worker = YamlUnitClockScheduler::view_worker();
    let ticket = worker.pending(&view).unwrap().unwrap();
    worker
        .run(
            &mut view,
            &ticket,
            usize::MAX,
            YamlUnitIdleClock {
                now_ms: &mut || 0,
                input_pending: None,
                time_remaining_ms: None,
            },
        )
        .unwrap();
    assert_eq!(
        yaml_language().find_regions_utf16(view.state()).unwrap(),
        [6..2761, 2766..5521, 5526..8281, 8286..10199]
    );
    assert_eq!(
        yaml_language().find_regions_utf16(&initial).unwrap(),
        [6..2761, 2766..3001]
    );
}

#[test]
fn packaged_yaml_and_mounted_services_follow_the_published_tree() {
    let doc = "---\nx: [1, 2]\n---\n".to_owned() + &vec!["--- [😀, value]"; 680].join("\n");
    let input: Vec<_> = doc.encode_utf16().collect();
    let slot = Compartment::new();
    let mixed = FrontmatterWorkerLanguage::with_yaml(yaml_language().clone());
    let first = EditorState::new_with_extensions(
        TextInput::Units(&input),
        EditorSelection::single(0, 0),
        slot.of(mixed.extension()),
    )
    .unwrap();
    let before = yaml_frontmatter_syntax_utf16(&first).unwrap().unwrap();
    assert!(before.wrapper.root().range().end < input.len());
    let mut view = EditorView::new(first.clone());
    let worker = YamlUnitClockScheduler::view_worker();
    let ticket = worker.pending(&view).unwrap().unwrap();
    assert!(
        FrontmatterWorkerLanguage::ensure(view.state(), input.len(), usize::MAX)
            .unwrap()
            .is_some()
    );
    worker
        .run(
            &mut view,
            &ticket,
            usize::MAX,
            YamlUnitIdleClock {
                now_ms: &mut || 1000,
                input_pending: None,
                time_remaining_ms: None,
            },
        )
        .unwrap();
    let published = yaml_frontmatter_syntax_utf16(view.state())
        .unwrap()
        .unwrap();
    assert_eq!(published.wrapper.root().range(), 0..10897);
    let header = published.header.as_ref().unwrap();
    let body = published.body.as_ref().unwrap();
    assert_eq!(header.range, 4..14);
    assert_eq!(body.range, 18..10897);
    assert_eq!(body.tree.root().range(), 0..10879);
    assert!(body.data_facet() == Some(yaml_language().data_facet()));
    assert!(Arc::ptr_eq(
        &before,
        &yaml_frontmatter_syntax_utf16(&first).unwrap().unwrap()
    ));
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(yaml_extension_utf16())],
        ..Default::default()
    }])
    .unwrap();
    assert!(
        yaml_frontmatter_syntax_utf16(view.state())
            .unwrap()
            .is_none()
    );
    assert!(yaml_syntax_utf16(view.state()).unwrap().is_some());
    assert!(
        worker
            .run(
                &mut view,
                &ticket,
                1,
                YamlUnitIdleClock {
                    now_ms: &mut || panic!("consumed ticket"),
                    input_pending: None,
                    time_remaining_ms: None
                }
            )
            .unwrap()
            .is_none()
    );
}
