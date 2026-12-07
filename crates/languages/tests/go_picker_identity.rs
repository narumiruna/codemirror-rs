//! Compare identities of individual public picker options, not just labels or list identity.
use std::{collections::HashMap, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSource, PickedCompletion, completion_sources_at,
};
use codemirror_languages::{
    language::{
        go::{
            GoUnitViewport, go_syntax_utf16,
            utf16::{completion_support, local_completion_source},
        },
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser,
            markdown_utf16_with_code_languages,
        },
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{go_language, json_language},
};
use codemirror_state::utf16::{ChangeSpec, EditorSelection, EditorState, Extension, TextInput};
use serde_json::{Value, json};

fn open(doc: &str, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn extension(mode: &str) -> Extension {
    let go = go_language();
    let syntax = match mode {
        "markdown" => markdown_utf16_with_code_languages(
            MarkdownConfig::default(),
            MarkdownUnitCodeConfig {
                code_languages: Arc::new([(
                    "go".encode_utf16().collect(),
                    MarkdownUnitCodeParser::Go(go.configure(Some(true), None)),
                )]),
                default_code_language: None,
            },
        ),
        "yaml" => YamlUnitFrontmatterLanguage::with_go(go.clone()).extension(),
        "foreign" => json_language().utf16_extension(),
        "prefix" => go.timed_viewport_extension_utf16(|| 0),
        _ => go.utf16_extension(),
    };
    Extension::group([syntax, completion_support()])
}

fn finish(state: EditorState, mode: &str) -> EditorState {
    if mode != "markdown" {
        return state;
    }
    let mut view = codemirror_view::view::utf16::EditorView::new(state);
    let worker = codemirror_languages::language::markdown::markdown_code_worker_utf16();
    while let Some(ticket) = worker.pending(&view).unwrap() {
        worker.run(&mut view, &ticket, usize::MAX, ()).unwrap();
    }
    view.state().clone()
}

#[derive(Default)]
struct Ids {
    // Keep the observed items so their addresses cannot be recycled during comparison.
    items: HashMap<*const PickedCompletion, (usize, Arc<PickedCompletion>)>,
}

impl Ids {
    fn check(
        &mut self,
        state: &EditorState,
        fixed: &CompletionSource,
        expected: &Value,
        label: &str,
    ) {
        for row in expected.as_array().unwrap() {
            let at = row[0].as_u64().unwrap() as usize;
            assert_eq!(
                json!(fixed(state, at, true).unwrap().map(|r| r.from)),
                row[1],
                "fixed {label} at {at}"
            );
            let result = local_completion_source()(state, at, true).unwrap();
            assert_eq!(
                json!(result.as_ref().map(|r| r.from)),
                row[2],
                "local {label} at {at}"
            );
            let Some(result) = result else { continue };
            let mut options = result.options.iter();
            for run in row[3].as_array().unwrap() {
                let start = run[0].as_u64().unwrap() as usize;
                let count = run[1].as_u64().unwrap() as usize;
                for id in start..start + count {
                    let item = options.next().unwrap();
                    let next = self.items.len() + 1;
                    let actual = self
                        .items
                        .entry(Arc::as_ptr(item))
                        .or_insert_with(|| (next, item.clone()))
                        .0;
                    assert_eq!(actual, id, "identity {label} at {at}: {}", run[2]);
                    assert_eq!(
                        String::from_utf16(&item.label).unwrap(),
                        run[2].as_str().unwrap()
                    );
                    assert_eq!(
                        String::from_utf16(item.kind.as_ref().unwrap()).unwrap(),
                        run[3].as_str().unwrap()
                    );
                }
            }
            assert!(options.next().is_none(), "extra options {label} at {at}");
        }
    }
}

#[test]
fn picker_matches_the_pin_across_scopes_edits_mounts_and_publications() {
    let base = open("", extension("packed"));
    let fixed = &completion_sources_at(&base, 0).unwrap()[0];
    for line in include_str!("fixtures/go_picker_identity.jsonl").lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        let mode = r["mode"].as_str().unwrap();
        let doc = r["template"].as_str().unwrap().replace(
            "PAD",
            &r["repeated"]
                .as_str()
                .unwrap()
                .repeat(r["count"].as_u64().unwrap() as usize),
        );
        let ext = extension(mode);
        let before = finish(open(&doc, ext.clone()), mode);
        let mut ids = Ids::default();
        let steps = &r["steps"];
        ids.check(&before, fixed, &steps[0], mode);
        ids.check(&before, fixed, &steps[0], mode);
        if mode == "prefix" {
            let mut worker = GoUnitViewport::default();
            assert!(!go_syntax_utf16(&before).unwrap().unwrap().complete());
            assert!(
                worker
                    .ensure(&before, before.text().len(), usize::MAX)
                    .unwrap()
                    .1
                    .unwrap()
                    .complete()
            );
            ids.check(&before, fixed, &steps[0], "private work");
            let published = worker
                .publication_plan(&before)
                .unwrap()
                .unwrap()
                .apply(&before)
                .unwrap()
                .state;
            ids.check(&published, fixed, &steps[1], "adopted");
        } else {
            let noop = before.update_specs(&[], None).unwrap().state;
            ids.check(&noop, fixed, &steps[1], mode);
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(r["change"].clone()).unwrap();
            let warm = before
                .update_specs(
                    &[ChangeSpec {
                        range: from..to,
                        insert: TextInput::Units(&insert.encode_utf16().collect::<Vec<_>>()),
                    }],
                    None,
                )
                .unwrap()
                .state;
            let warm = finish(warm, mode);
            ids.check(&warm, fixed, &steps[2], &format!("{mode} warm"));
            let cold = finish(
                open(&String::from_utf16(&warm.text().to_units()).unwrap(), ext),
                mode,
            );
            ids.check(&cold, fixed, &steps[3], &format!("{mode} cold"));
        }
        ids.check(&before, fixed, &steps[0], "retained");
    }
}

#[test]
fn cached_options_live_with_their_tree_not_the_source_or_last_result() {
    // A caller-supplied parser can publish just named records, without donor objects.
    let named_only = YamlUnitFrontmatterLanguage::new(|units| {
        let mut tree = go_language().parse_utf16(units)?;
        tree.project_glr_ranges(|at| at);
        assert!(!tree.raw().has_fragment_objects());
        Ok(tree)
    });
    for ext in [extension("packed"), named_only.extension()] {
        let state = open("package p\nvar local = 0\n", ext);
        let source = local_completion_source();
        let query = || source(&state, 1, true).unwrap().unwrap();
        let list = query().options;
        assert!(!Arc::ptr_eq(&list, &query().options));
        let weak = Arc::downgrade(&list[0]);
        drop(list);
        assert!(Arc::ptr_eq(&weak.upgrade().unwrap(), &query().options[0]));
        drop(state);
        assert!(weak.upgrade().is_none());
    }
}
