use codemirror_languages::language::markdown::{
    MarkdownUnitCodeConfig, MarkdownUnitCodeParser, markdown_syntax_utf16,
    markdown_utf16_with_code_languages,
};
use codemirror_languages::{
    language::{
        lezer_grammar::LezerDocument,
        yaml::frontmatter_language::{
            FrontmatterViewport, YamlFrontmatterDocument, YamlFrontmatterLanguage,
        },
    },
    language_data::{NativeSyntax, lezer_language},
};
use codemirror_state::{
    Change, ChangeSet, EditError, EditorState, Extension, Transaction, transaction_filter, utf16,
};
use codemirror_view::view::{EditorView, Viewport};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn body(wrapper: &YamlFrontmatterDocument) -> &LezerDocument {
    let NativeSyntax::LezerGrammar(body) = wrapper.body() else {
        panic!("Lezer body")
    };
    body
}

// Include the mount shift in every endpoint, not just in the root range.
fn summary(wrapper: &YamlFrontmatterDocument) -> Value {
    let span = wrapper.body_range();
    let mut count = 0usize;
    let mut hash = 2166136261u32;
    let mut nodes = vec![(0, body(wrapper).root())];
    while let Some((depth, node)) = nodes.pop() {
        count += 1;
        let range = node.range();
        for word in [
            depth,
            usize::from(node.node_type().unwrap().term()),
            span.start + range.start,
            span.start + range.end,
        ] {
            hash = (hash ^ word as u32).wrapping_mul(16777619);
        }
        nodes.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    json!([span.start, span.end, count, hash])
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/lezer_warm_mount.json")).unwrap()
}

fn source(row: &Value) -> String {
    row["template"]
        .as_str()
        .unwrap()
        .replace("PAD", &" ".repeat(1100))
        .replace(
            "PAYLOAD",
            &row["part"]
                .as_str()
                .unwrap()
                .repeat(row["repeat"].as_u64().unwrap() as usize),
        )
}

#[test]
fn idle_rejection_retains_the_mount_until_the_ready_stage_is_accepted() {
    let row = fixture();
    let source = source(&row);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let hook = calls.clone();
    let field = YamlFrontmatterLanguage::with_lezer(lezer_language().clone()).state_field(
        transaction_filter(move |_, tr| {
            if !tr.effects().is_empty() {
                let mut calls = hook.lock().unwrap();
                calls.push(json!([!tr.changes().is_empty(), tr.effects().len()]));
                if calls.len() == 1 {
                    return Err(EditError::InvalidRange);
                }
            }
            Ok(tr)
        }),
    );
    let state = EditorState::with_extensions(&source, field.extension()).unwrap();
    let snapshot = |s: &EditorState| s.context().field(&field).unwrap().unwrap();
    let initial = snapshot(&state);
    let mut view = EditorView::<()>::new(state);
    report_viewport(&mut view);
    let ticket = view.viewport_idle_work::<FrontmatterViewport>().unwrap();
    let pending = view
        .run_viewport_idle::<FrontmatterViewport>(&ticket, 1)
        .unwrap()
        .unwrap();
    assert!(!pending.published);
    assert!(std::sync::Arc::ptr_eq(&initial, &snapshot(view.state())));
    // A real idle callback dispatches one syntax effect. A rejecting filter
    // cannot expose the ready EOF stage. Retry it without more parser work.
    assert_eq!(
        view.run_viewport_idle::<FrontmatterViewport>(&ticket, 4096),
        Err(codemirror_view::view::ParseViewportError::Commit(
            EditError::InvalidRange
        ))
    );
    assert_eq!(json!(*calls.lock().unwrap()), row["filterCalls"]);
    assert_eq!(
        summary(wrapper(&snapshot(view.state()))),
        row["rejectedTree"]
    );
    let retry = view
        .run_viewport_idle::<FrontmatterViewport>(&ticket, 0)
        .unwrap()
        .unwrap();
    assert!(retry.published);
    assert_eq!(summary(wrapper(&snapshot(view.state()))), row["before"]);
    assert_eq!(summary(wrapper(&initial)), row["initialTree"]);
}

fn report_viewport(view: &mut EditorView<()>) {
    let viewport = Viewport::new(view.state().text(), 0..10, std::iter::once(0..10)).unwrap();
    view.set_viewport_geometry(viewport).unwrap();
}

fn wrapper(s: &Option<YamlFrontmatterDocument>) -> &YamlFrontmatterDocument {
    s.as_ref().unwrap()
}

#[test]
fn shifted_frontmatter_mount_then_an_edit_on_each_side_of_a_large_body() {
    let row = fixture();
    let source = source(&row);
    let field = YamlFrontmatterLanguage::with_lezer(lezer_language().clone())
        .state_field(Extension::default());
    let state = EditorState::with_extensions(&source, field.extension()).unwrap();
    let snapshot = |s: &EditorState| s.context().field(&field).unwrap().unwrap();
    let initial = snapshot(&state);
    let units_at = |byte| source[..byte].encode_utf16().count();
    assert_eq!(
        units_at(wrapper(&initial).parsed_to()),
        row["initialCoverage"]
    );
    assert_eq!(
        units_at(wrapper(&initial).body_range().end),
        row["initialEnd"]
    );
    assert_eq!(summary(wrapper(&initial)), row["initialTree"]);
    assert_eq!(
        units_at(wrapper(&initial).wrapper_tree().unwrap().root().range().end),
        row["initialOuterEnd"]
    );
    let mut view = EditorView::<()>::new(state);
    report_viewport(&mut view);
    let mut wakes = Vec::new();
    while let Some(ticket) = view.viewport_idle_work::<FrontmatterViewport>() {
        let step = view
            .run_viewport_idle::<FrontmatterViewport>(&ticket, 4096)
            .unwrap()
            .unwrap();
        assert!(step.published);
        assert!(step.rounds > 0);
        wakes.push(units_at(wrapper(&snapshot(view.state())).parsed_to()));
    }
    assert_eq!(json!(wakes), row["wakes"]);
    let before = snapshot(view.state());
    assert_eq!(summary(wrapper(&before)), row["before"]);
    assert_eq!(summary(wrapper(&initial)), row["initialTree"]);
    for step in row["steps"].as_array().unwrap() {
        let old = snapshot(view.state());
        let edits: Vec<(usize, usize, String)> =
            serde_json::from_value(step["edits"].clone()).unwrap();
        let changes = ChangeSet::new(
            edits
                .into_iter()
                .map(|(a, b, s)| Change::new(a..b, s))
                .collect(),
        )
        .unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        let current = snapshot(view.state());
        assert_eq!(wrapper(&current).parsed_to(), view.state().text().len());
        assert_eq!(summary(wrapper(&current)), step["tree"]);
        check_mount_identity(
            wrapper(&old),
            wrapper(&current),
            step["sameMount"] == true,
            step["sharedBody"] == true,
        );
        assert_eq!(summary(wrapper(&before)), row["before"]);
    }
}

fn check_mount_identity(
    old: &YamlFrontmatterDocument,
    next: &YamlFrontmatterDocument,
    root: bool,
    shared: bool,
) {
    let old = body(old);
    let next = body(next);
    assert_eq!(std::ptr::eq(old, next), root);
    let large = |tree: &codemirror_syntax::SyntaxTree| {
        tree.wast_objects()
            .position(|o| o.term() == Some(19) && o.range().len() > 1024)
            .unwrap()
    };
    let a = old.fragment_tree_utf16().unwrap();
    let b = next.fragment_tree_utf16().unwrap();
    let left = a.wast_objects().nth(large(a)).unwrap();
    let right = b.wast_objects().nth(large(b)).unwrap();
    assert_eq!(left.same_object(&right), shared);
}

#[test]
fn unchanged_body_mount_depends_on_the_open_fragment_cut() {
    let source_body = format!(
        "@top Main {{ One }}\nOne {{ {}Item }}\nItem {{ 'i' }}\n",
        "Item | ".repeat(680)
    );
    for line in include_str!("fixtures/lezer_header_identity.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let pad = "x".repeat(row["pad"].as_u64().unwrap() as usize);
        let separator = if row["multiline"] == true {
            "\nb: "
        } else {
            " "
        };
        let source = format!("---\na: old{separator}{pad}\n---\n{source_body}");
        let lang = YamlFrontmatterLanguage::with_lezer(lezer_language().clone());
        let field = lang.state_field(Extension::default());
        let state = EditorState::with_extensions(&source, field.extension()).unwrap();
        let mut view = EditorView::<()>::new(state);
        report_viewport(&mut view);
        while let Some(ticket) = view.viewport_idle_work::<FrontmatterViewport>() {
            view.run_viewport_idle::<FrontmatterViewport>(&ticket, 4096)
                .unwrap()
                .unwrap();
        }
        let old = view.state().context().field(&field).unwrap().unwrap();
        let pos = source.find("old").unwrap();
        let edit =
            ChangeSet::single(Change::new(pos..pos + 3, row["insert"].as_str().unwrap())).unwrap();
        view.update(Transaction::new(edit), (), |_| (None, ()))
            .unwrap();
        let next = view.state().context().field(&field).unwrap().unwrap();
        check_mount_identity(
            wrapper(&old),
            wrapper(&next),
            row["same"] == true,
            row["shared"] == true,
        );
    }
}

#[test]
fn a_cross_line_token_cannot_outgrow_its_outer_stage_or_survive_a_revision() {
    let row = fixture();
    let source = row["edgeTemplate"]
        .as_str()
        .unwrap()
        .replace("PAD", &"a".repeat(3100));
    let field = YamlFrontmatterLanguage::with_lezer(lezer_language().clone())
        .state_field(Extension::default());
    let state = EditorState::with_extensions(&source, field.extension()).unwrap();
    let snapshot = |view: &EditorView<()>| view.state().context().field(&field).unwrap().unwrap();
    let mut view = EditorView::new(state.clone());
    view.set_viewport_geometry(Viewport::complete(view.state().text()))
        .unwrap();
    let ticket = view.viewport_idle_work::<FrontmatterViewport>().unwrap();
    let before = snapshot(&view);
    assert_eq!(summary(wrapper(&before)), row["edgeInitial"]);
    let ready = view
        .ensure_viewport::<FrontmatterViewport>(source.len(), 4096)
        .unwrap()
        .unwrap();
    assert_eq!(summary(wrapper(&snapshot(&view))), row["edgeInitial"]);
    let mut other = EditorView::<()>::new(state);
    other
        .set_viewport_geometry(Viewport::complete(other.state().text()))
        .unwrap();
    assert_eq!(
        other.run_viewport_idle::<FrontmatterViewport>(&ticket, 4096),
        Ok(None)
    );
    view.update(
        Transaction::new(ChangeSet::single(Change::new(0..0, "// ")).unwrap()),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(!view.publish_viewport::<FrontmatterViewport>(ready).unwrap());
    assert_eq!(
        view.run_viewport_idle::<FrontmatterViewport>(&ticket, 4096),
        Ok(None)
    );
    let other_ticket = other.viewport_idle_work::<FrontmatterViewport>().unwrap();
    assert!(
        other
            .run_viewport_idle::<FrontmatterViewport>(&other_ticket, 4096)
            .unwrap()
            .unwrap()
            .published
    );
    assert_eq!(summary(wrapper(&snapshot(&other))), row["edgeFull"]);
    assert_eq!(summary(wrapper(&before)), row["edgeInitial"]);
}

#[test]
fn markdown_shift_and_inner_edit_preserve_the_pinned_disjoint_rows() {
    let row = fixture();
    let extension = |language| {
        markdown_utf16_with_code_languages(
            Default::default(),
            MarkdownUnitCodeConfig {
                code_languages: vec![(
                    "lezer".encode_utf16().collect(),
                    MarkdownUnitCodeParser::Lezer(language),
                )]
                .into(),
                default_code_language: None,
            },
        )
    };
    let slot = utf16::Compartment::new();
    let units: Vec<_> = row["fences"].as_str().unwrap().encode_utf16().collect();
    let mut state = utf16::EditorState::new_with_extensions(
        utf16::TextInput::Units(&units),
        utf16::EditorSelection::single(0, 0),
        slot.of(extension(lezer_language().clone())),
    )
    .unwrap();
    let edits: Vec<(usize, usize, String)> =
        serde_json::from_value(row["fenceEdits"].clone()).unwrap();
    for (step, expected) in row["fenceSteps"].as_array().unwrap().iter().enumerate() {
        let before = markdown_syntax_utf16(&state).unwrap().unwrap();
        if step > edits.len() {
            let next = extension(lezer_language().configure(None, Some("replacement")));
            state = state
                .prepare_transaction(&[utf16::TransactionSpec {
                    effects: &[slot.reconfigure(next)],
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
        } else if step > 0 {
            let (from, to, insert) = &edits[step - 1];
            let change = utf16::Change::new(
                *from..*to,
                state
                    .to_text(&insert.encode_utf16().collect::<Vec<_>>())
                    .unwrap(),
            );
            let changes = utf16::ChangeSet::of(state.text().len(), [change]).unwrap();
            state = state.update(&changes, None).unwrap().state;
        }
        let current = markdown_syntax_utf16(&state).unwrap().unwrap();
        let mounts = current.code_overlays();
        assert_eq!(mounts.len(), expected.as_array().unwrap().len());
        for (i, mount) in mounts.iter().enumerate() {
            if step > 0 {
                let shared = std::ptr::eq(before.code_overlays()[i].tree(), mount.tree());
                assert_eq!(shared, expected[i]["shared"], "step {step}, fence {i}");
            }
            let ranges: Vec<_> = mount
                .included_ranges()
                .iter()
                .map(|r| [r.start, r.end])
                .collect();
            let mut rows = Vec::new();
            let mut nodes = vec![(0, mount.root_in_source())];
            while let Some((d, n)) = nodes.pop() {
                rows.push(json!([d, n.term(), n.range().start, n.range().end]));
                nodes.extend(n.children().rev().map(|c| (d + 1, c)));
            }
            assert_eq!(json!(ranges), expected[i]["ranges"]);
            assert_eq!(json!(rows), expected[i]["nodes"]);
        }
    }
}
