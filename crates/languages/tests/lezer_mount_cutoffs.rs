use codemirror_languages::{
    language::yaml::frontmatter_language::{FrontmatterViewport, YamlFrontmatterLanguage},
    language_data::{NativeLanguage, NativeSyntax, lezer_language},
};
use codemirror_state::{Assoc, Change, ChangeSet, EditorState, Extension, Transaction};
use codemirror_view::view::{EditorView, Viewport};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/lezer_mount_cutoffs.json")).unwrap()
}

#[test]
fn a_long_fence_finishes_its_block_but_not_its_child_before_the_wake() {
    use codemirror_languages::language::markdown::{
        MarkdownConfig, MarkdownUnitCodeParser, markdown_code_worker_utf16, markdown_syntax_utf16,
        markdown_utf16_with_code_language_resolver,
    };
    use codemirror_state::utf16::{
        self, ChangeSpec, EditorSelection, TextInput, TransactionChanges, TransactionSpec,
    };
    use codemirror_view::view::utf16::{EditorView, Viewport};
    use std::sync::Arc;
    let row = &fixture()["fence"];
    let src = format!(
        "```lezer\n{}```\n\n```lezer\nS {{ x }}\n```",
        "R { x }\n".repeat(700)
    );
    let units = src.encode_utf16().collect::<Vec<_>>();
    let extension = markdown_utf16_with_code_language_resolver(
        MarkdownConfig::default(),
        Arc::new(|word| {
            (word == [108, 101, 122, 101, 114])
                .then(|| MarkdownUnitCodeParser::Lezer(lezer_language().clone()))
        }),
        None,
    );
    let state = utf16::EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap();
    let check = |state: &utf16::EditorState, expected: &Value| {
        let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
        let at = state.text().len() - 6;
        let active = lezer_language()
            .is_active_at_utf16(state, at, Assoc::Before)
            .unwrap();
        let mounts = syntax
            .code_overlays()
            .iter()
            .map(|c| {
                json!([
                    c.host_kind().name(),
                    c.host_range().start,
                    c.host_range().end,
                    c.tree().root().range().end
                ])
            })
            .collect::<Vec<_>>();
        let resolve = |at| {
            if let Some(c) = syntax.code_overlay_at(at, Assoc::Before) {
                let mut n = c.root_in_source();
                while let Some(child) = n
                    .children()
                    .find(|child| child.range().start < at && child.range().end >= at)
                {
                    n = child;
                }
                n.name()
            } else {
                assert!(syntax.highlights(at - 1..at).unwrap().next().is_none());
                syntax.root().kind().name()
            }
        };
        let inside = state.text().len() - (src.len() - src.rfind("R { x").unwrap() - 5);
        let inside_leaf = resolve(inside);
        if inside_leaf == "Grammar" {
            assert!(
                syntax
                    .code_overlay_at(inside, Assoc::Before)
                    .unwrap()
                    .root_in_source()
                    .range()
                    .end
                    < inside
            );
        }
        let inside_active = lezer_language()
            .is_active_at_utf16(state, inside, Assoc::Before)
            .unwrap();
        let services = [inside, at].map(|pos| {
            let comments = state
                .language_data_at::<codemirror_commands::utf16::CommentTokens>(
                    "commentTokens",
                    pos,
                    Assoc::Before,
                )
                .unwrap();
            [
                comments.first().and_then(|c| c.line.as_deref()) == Some(&[47, 47]),
                syntax
                    .highlights(pos - 1..pos)
                    .unwrap()
                    .any(|span| span.tags.iter().any(|t| t.name() == "variableName")),
            ]
        });
        assert_eq!(
            json!({"coverage":syntax.parsed_to(),"outer":syntax.root().range().end,"mounts":mounts,"active":active,"leaf":resolve(at),"inside":[inside_leaf,inside_active],"services":services}),
            *expected
        );
    };
    check(&state, &row["initial"]);
    let mut view = EditorView::new(state.clone());
    view.set_viewport(Viewport::new(view.state().text(), 0..10, []).unwrap())
        .unwrap();
    let worker = markdown_code_worker_utf16();
    let partial = worker.pending(&view).unwrap().unwrap();
    let step = worker.run(&mut view, &partial, 1, ()).unwrap().unwrap();
    assert_eq!((step.rounds, step.published), (1, false));
    let stale = worker.pending(&view).unwrap().unwrap();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: 9..10,
            insert: TextInput::Units(&[78, 101, 119]),
        }])),
        ..Default::default()
    }])
    .unwrap();
    check(view.state(), &row["edited"]);
    assert_eq!(worker.run(&mut view, &stale, 4096, ()).unwrap(), None);
    let work = worker.pending(&view).unwrap().unwrap();
    let step = worker.run(&mut view, &work, 16384, ()).unwrap().unwrap();
    assert!(step.published && step.rounds > 1);
    check(view.state(), &row["wakes"][0]);
    check(&state, &row["initial"]);
}

#[test]
fn long_header_has_no_lezer_services_until_the_current_body_is_published() {
    let row = &fixture()["header"];
    let src = format!("---\ntitle: {}\n---\nA {{ a }}\n", "a".repeat(3600));
    let language = YamlFrontmatterLanguage::new(NativeLanguage::LezerGrammar);
    let field = language.state_field(Extension::default());
    let mut view =
        EditorView::<()>::new(EditorState::with_extensions(&src, field.extension()).unwrap());
    let check = |state: &EditorState, expected: &Value| {
        let snapshot = state.context().field(&field).unwrap().unwrap();
        let wrapper = snapshot.as_ref().as_ref().unwrap();
        let outer = wrapper.wrapper_tree().unwrap().root();
        let front = wrapper.frontmatter().unwrap();
        let mut mounts = Vec::new();
        let header = outer
            .children()
            .find(|n| n.name() == "Frontmatter")
            .unwrap()
            .children()
            .find(|n| n.name() == "FrontmatterContent")
            .unwrap();
        mounts.push(json!([
            header.name(),
            header.range().start,
            header.range().end,
            front.yaml().root().range().len()
        ]));
        if let Some(n) = outer.children().find(|n| n.name() == "Body") {
            mounts.push(json!([
                n.name(),
                n.range().start,
                n.range().end,
                wrapper.body_range().len()
            ]));
        }
        let at = state.text().as_str().find("A { a").unwrap() + 5;
        let active = lezer_language().is_active_at(state, at, Assoc::Before);
        let leaf = if active {
            let NativeSyntax::LezerGrammar(body) = wrapper.body() else {
                panic!("Lezer body")
            };
            body.nodes()
                .filter(|n| {
                    n.range().start < at - wrapper.body_range().start
                        && n.range().end >= at - wrapper.body_range().start
                })
                .last()
                .unwrap()
                .kind()
                .name()
        } else {
            assert!(wrapper.body_range().is_empty());
            assert!(wrapper.highlights(at - 1..at).unwrap().next().is_none());
            outer.name()
        };
        let comments = state.language_data_at::<codemirror_commands::CommentTokens>(
            "commentTokens",
            at,
            Assoc::Before,
        );
        let services = [[
            comments.first().and_then(|c| c.line) == Some("//"),
            wrapper
                .highlights(at - 1..at)
                .unwrap()
                .any(|span| span.tags.iter().any(|t| t.name() == "variableName")),
        ]];
        assert_eq!(
            json!({"coverage":wrapper.parsed_to(),"outer":outer.range().end,"mounts":mounts,"leaf":leaf,"active":active,"services":services}),
            *expected
        );
    };
    let old = view.state().clone();
    check(&old, &row["initial"]);
    view.set_viewport_geometry(Viewport::new(view.state().text(), 0..10, []).unwrap())
        .unwrap();
    let stale = view.viewport_idle_work::<FrontmatterViewport>().unwrap();
    let private = view
        .ensure_viewport::<FrontmatterViewport>(src.len(), 4096)
        .unwrap()
        .unwrap();
    view.update(
        Transaction::new(ChangeSet::single(Change::new(12..13, "xy")).unwrap()),
        (),
        |_| (None, ()),
    )
    .unwrap();
    check(view.state(), &row["edited"]);
    assert!(
        !view
            .publish_viewport::<FrontmatterViewport>(private)
            .unwrap()
    );
    assert_eq!(
        view.run_viewport_idle::<FrontmatterViewport>(&stale, 4096),
        Ok(None)
    );
    let work = view.viewport_idle_work::<FrontmatterViewport>().unwrap();
    assert!(
        view.run_viewport_idle::<FrontmatterViewport>(&work, 4096)
            .unwrap()
            .unwrap()
            .published
    );
    check(view.state(), &row["wakes"][0]);
    check(&old, &row["initial"]);
    assert_eq!(
        language.parse(old.text().clone()).unwrap().parsed_to(),
        src.len()
    );
}
