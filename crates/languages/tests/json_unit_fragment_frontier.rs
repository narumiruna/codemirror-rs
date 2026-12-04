use std::num::NonZeroUsize;

use codemirror_languages::{
    language::json::{JsonUnitScheduler, JsonUnitSyntax, JsonUnitViewport, json_syntax_utf16},
    language_data::{JsonLanguage, json_language},
};
use codemirror_state::utf16::{
    CandidateFilterResult, ChangePermission, ChangeSet, ChangeSpec, Compartment, EditorSelection,
    EditorState, Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
    TransactionSpec,
};
use codemirror_syntax::{Parser, SyntaxNode, SyntaxTree, TreeFragment, session::RecoveringSession};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn seed() -> Text {
    let mut doc = format!(
        "[0,{}0,{{\"k\":\"{}\"}},0",
        " ".repeat(25),
        "a".repeat(1017)
    );
    doc.push_str(&" ".repeat(4093 - doc.len()));
    doc.push_str(",0]");
    Text::from_lines(&[&doc.encode_utf16().collect::<Vec<_>>()]).unwrap()
}

fn snapshot(state: &EditorState) -> std::sync::Arc<JsonUnitSyntax> {
    json_syntax_utf16(state).unwrap().unwrap()
}

fn object(tree: &SyntaxTree) -> SyntaxNode<'_> {
    tree.root()
        .children()
        .next()
        .unwrap()
        .children()
        .find(|n| n.name() == "Object")
        .unwrap()
}

fn sample(syntax: &JsonUnitSyntax) -> Value {
    let mut pending = vec![(0, syntax.tree().root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push([depth, usize::from(node.term()), range.start, range.end]);
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"coverage": syntax.parsed_to(), "rows": rows})
}

fn changes(text: &Text) -> [ChangeSpec<'_>; 2] {
    [
        ChangeSpec {
            range: 1..2,
            insert: TextInput::Units(&[32, 49]),
        },
        ChangeSpec {
            range: text.len() - 2..text.len() - 1,
            insert: TextInput::Units(&[49]),
        },
    ]
}

fn replay(language: &JsonLanguage, fixture: &Value, edit_unread_tail: bool) -> Value {
    let doc = seed();
    let target = fixture["target"].as_u64().unwrap() as usize;
    let seed = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        language.stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap()),
    )
    .unwrap();
    let mut view = EditorView::new(seed.clone());
    let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
    let proposals = changes(&doc);
    let tr = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(
                &proposals[..1 + usize::from(edit_unread_tail)],
            )),
            ..TransactionSpec::default()
        }])
        .unwrap();
    scheduler.update(&tr).unwrap();
    let edited = view.state().clone();
    let viewport = Viewport::new(edited.text(), 0..target, []).unwrap();
    let geometry = view.set_viewport(viewport).unwrap().unwrap();
    scheduler.update(&geometry).unwrap();
    let old = snapshot(&seed);
    let edit = snapshot(&edited);
    assert_eq!(edited.text().len(), 4097);
    assert_eq!(sample(&old), fixture["seed"]);
    assert_eq!(sample(&edit), fixture["edit"]);
    assert!(old.tree().raw().has_incremental_state());
    assert!(!edit.tree().raw().has_incremental_state());
    let ticket = scheduler.idle_work().unwrap();
    let wake = scheduler
        .run_idle(&mut view, &ticket, 128)
        .unwrap()
        .unwrap();
    assert_eq!(wake.target, target);
    assert!(wake.published);
    assert!(wake.rounds <= 128);
    assert!(
        scheduler
            .run_idle(&mut view, &ticket, 128)
            .unwrap()
            .is_none()
    );
    let stage = snapshot(view.state());
    assert!(!stage.complete());
    assert!(!stage.tree().raw().has_incremental_state());
    assert_eq!(stage.text(), edited.text());
    assert_eq!(sample(&snapshot(&seed)), fixture["seed"]);
    assert_eq!(sample(&snapshot(&edited)), fixture["edit"]);
    let actual = sample_with_identity(&stage, &old);

    let next = fixture["followUp"]["coverage"].as_u64().unwrap() as usize;
    let viewport = Viewport::new(view.state().text(), 0..next, []).unwrap();
    let geometry = view.set_viewport(viewport).unwrap().unwrap();
    scheduler.update(&geometry).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    let wake = scheduler
        .run_idle(&mut view, &ticket, 128)
        .unwrap()
        .unwrap();
    assert!(wake.published);
    assert_eq!(wake.target, next);
    assert_eq!(
        sample_with_identity(&snapshot(view.state()), &old),
        fixture["followUp"]
    );
    assert_eq!(sample_with_identity(&stage, &old), actual);
    actual
}

fn sample_with_identity(syntax: &JsonUnitSyntax, old: &JsonUnitSyntax) -> Value {
    let mut actual = sample(syntax);
    actual["sharedObject"] =
        json!(object(old.tree().raw()).shares_record(object(syntax.tree().raw())));
    actual
}

#[test]
fn staged_json_publication_shares_the_mapped_fragment() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/json_unit_fragment_frontier.jsonl")).unwrap();
    let cold = &fixture["cold"];
    let warm = &fixture["warm"];
    assert_eq!(cold["coverage"], warm["coverage"]);
    assert_eq!(cold["rows"][0][3], 32);
    assert_eq!(warm["rows"][0][3], 1056);
    assert_eq!(warm["sharedObject"], true);
    for language in [
        json_language().clone(),
        json_language().configure(Some(true), None),
    ] {
        for edit_unread_tail in [true, false] {
            assert_eq!(
                replay(&language, &fixture, edit_unread_tail),
                *warm,
                "edit unread tail: {edit_unread_tail}"
            );
        }
        let doc = seed();
        let units = doc.to_units();
        let mut after = units;
        after.splice(1..2, [32, 49]);
        after[4095] = 49;
        let after = Text::from_units(&after).unwrap();
        for expected in [cold, &fixture["followUp"]] {
            let target = expected["coverage"].as_u64().unwrap() as usize;
            let mut view = EditorView::new(
                EditorState::new_with_extensions(
                    TextInput::Text(&after),
                    EditorSelection::single(0, 0),
                    language.viewport_extension_utf16(),
                )
                .unwrap(),
            );
            assert!(
                view.set_viewport(Viewport::new(&after, 0..target, []).unwrap())
                    .unwrap()
                    .is_some()
            );
            let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
            let ticket = scheduler.idle_work().unwrap();
            assert!(
                scheduler
                    .run_idle(&mut view, &ticket, 128)
                    .unwrap()
                    .unwrap()
                    .published
            );
            let mut actual = sample(&snapshot(view.state()));
            actual["sharedObject"] = json!(false);
            assert_eq!(actual, *expected);
        }
    }
}

#[test]
fn stale_warm_publication_does_not_cross_an_edit_or_language_replacement() {
    use std::sync::Arc;

    let doc = seed();
    let compartment = Compartment::new();
    let edit_rounds = NonZeroUsize::new(2).unwrap();
    let start = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        compartment.of(json_language().stock_viewport_extension_utf16(edit_rounds)),
    )
    .unwrap();
    let mut view = EditorView::new(start.clone());
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&changes(&doc))),
        ..Default::default()
    }])
    .unwrap();
    let edited = view.state().clone();
    let mut worker = JsonUnitViewport::default();
    let warm = worker.ensure(&edited, 31, 128).unwrap().1.unwrap();
    assert!(object(warm.tree().raw()).shares_record(object(snapshot(&start).tree().raw())));
    assert_eq!(snapshot(&edited).parsed_to(), 1);
    let plan = worker.publication_plan(&edited).unwrap().unwrap();
    // Change only the lookahead of the original proof, then try publishing
    // the old ready tree before requesting another parse.
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: 1056..1057,
            insert: TextInput::Units(&[32]),
        }])),
        ..Default::default()
    }])
    .unwrap();
    let changed = snapshot(view.state());
    assert!(Arc::ptr_eq(
        &changed,
        &snapshot(&plan.clone().apply(view.state()).unwrap().state)
    ));
    let cold = worker.ensure(view.state(), 31, 128).unwrap().1.unwrap();
    assert_eq!(cold.tree().root().range().end, 32);
    assert!(!object(cold.tree().raw()).shares_record(object(warm.tree().raw())));

    let mut view = EditorView::new(edited);
    let replacement = json_language().configure(Some(true), Some("other JSON"));
    view.dispatch(&[TransactionSpec { effects: &[compartment.reconfigure(replacement.stock_viewport_extension_utf16(edit_rounds))], ..Default::default() }]).unwrap();
    let replaced = snapshot(view.state());
    assert!(Arc::ptr_eq(
        &replaced,
        &snapshot(&plan.apply(view.state()).unwrap().state)
    ));
    assert_eq!(replaced.language().name(), "other JSON");
}

#[test]
fn filtered_edit_and_publication_do_not_authorize_the_warm_tree() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    };

    let doc = seed();
    let extension = json_language().stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap());
    let reject_edit = StateConfig::default().with_change_filter(|_, _| ChangePermission::Reject);
    let mut blocked = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([extension.clone(), reject_edit.into()]),
        )
        .unwrap(),
    );
    let original = snapshot(blocked.state());
    let rejected = blocked
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&changes(&doc))),
            ..Default::default()
        }])
        .unwrap();
    assert!(!rejected.doc_changed());
    assert_eq!(blocked.state().text(), &doc);
    assert!(Arc::ptr_eq(&original, &snapshot(blocked.state())));

    let reject_publish = AtomicBool::new(true);
    let hooks = StateConfig::default().with_candidate_filter(move |candidate| {
        let plan = candidate.plan();
        if !plan.effects.is_empty() && !plan.doc_changed() && reject_publish.swap(false, Relaxed) {
            let empty = TransactionPlan::new(ChangeSet::of(plan.changes.desc().length(), [])?);
            Ok(CandidateFilterResult::Replace(empty))
        } else {
            Ok(CandidateFilterResult::Keep)
        }
    });
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([extension, hooks.into()]),
        )
        .unwrap(),
    );
    let old = snapshot(view.state());
    let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
    let accepted = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&changes(&doc))),
            ..Default::default()
        }])
        .unwrap();
    scheduler.update(&accepted).unwrap();
    let edited = snapshot(view.state());
    let viewport = Viewport::new(view.state().text(), 0..31, []).unwrap();
    let geometry = view.set_viewport(viewport).unwrap().unwrap();
    scheduler.update(&geometry).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    assert!(
        !scheduler
            .run_idle(&mut view, &ticket, 128)
            .unwrap()
            .unwrap()
            .published
    );
    assert!(Arc::ptr_eq(&edited, &snapshot(view.state())));
    let selection = EditorSelection::single(1, 1);
    let updated = view
        .dispatch(&[TransactionSpec {
            selection: Some(&selection),
            ..Default::default()
        }])
        .unwrap();
    scheduler.update(&updated).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    let retry = scheduler.run_idle(&mut view, &ticket, 0).unwrap().unwrap();
    assert!(retry.published);
    assert_eq!(retry.rounds, 0);
    let warm = snapshot(view.state());
    assert_eq!(warm.parsed_to(), 31);
    assert!(object(warm.tree().raw()).shares_record(object(old.tree().raw())));
}

#[test]
fn staged_object_proof_does_not_activate_synchronous_reuse() {
    static PARSER: std::sync::LazyLock<Parser> = std::sync::LazyLock::new(Parser::stock_json);
    let before = seed().to_units();
    let mut after = before.clone();
    after.splice(1..2, [32, 49]);
    after[4095] = 49;
    for strict in [false, true] {
        let mut session = RecoveringSession::new_json_units(&PARSER, before.clone(), strict);
        let (staged, done) = session.advance(3000, 8192).unwrap().output.unwrap();
        assert!(!done);
        assert_eq!(staged.root().range(), 0..3001);
        let frontier = session.frontier();
        assert!(!session.rebind_unread_unit_tail(after.clone(), 1));
        assert_eq!(session.frontier(), frontier);

        let complete = PARSER
            .parse_incremental_json_units(before.clone(), strict, &[])
            .unwrap();
        let candidate = object(&staged);
        assert_eq!(candidate.range(), 30..1055);
        assert_eq!(object(&complete).range(), 30..1055);
        assert!(staged.has_incremental_state());
        assert!(complete.has_incremental_state());
        assert!(candidate.matches_staged_json_closure(&PARSER, strict, &before, 30));
        assert!(candidate.matches_staged_json_closure(&PARSER, strict, &after, 31));
        assert!(
            !staged
                .root()
                .matches_staged_json_closure(&PARSER, strict, &after, 31)
        );
        assert!(!object(&complete).matches_staged_json_closure(&PARSER, strict, &after, 31));
        assert!(!candidate.matches_staged_json_closure(&PARSER, strict, &after, 30));
        assert!(!candidate.matches_staged_json_closure(&PARSER, !strict, &after, 31));
        assert!(!candidate.matches_staged_json_closure(&Parser::stock_json(), strict, &after, 31));
        static CONFIGURED: std::sync::LazyLock<Parser> =
            std::sync::LazyLock::new(|| Parser::stock_json().with_dynamic_precedence(&[]).unwrap());
        assert!(!candidate.matches_staged_json_closure(&CONFIGURED, strict, &after, 31));
        let (configured, false) =
            RecoveringSession::new_json_units(&CONFIGURED, before.clone(), strict)
                .advance(3000, 8192)
                .unwrap()
                .output
                .unwrap()
        else {
            panic!("staged output")
        };
        assert_eq!(object(&configured).range(), 30..1055);
        assert!(!configured.has_incremental_state());
        let mut stale = after.clone();
        stale[40] = 0xd800;
        assert!(!candidate.matches_staged_json_closure(&PARSER, strict, &stale, 31));
        let mut stale = after.clone();
        stale[1056] = 32; // Change only the unit read just after the Object.
        assert!(!candidate.matches_staged_json_closure(&PARSER, strict, &stale, 31));
        stale[1056] = after[1056];
        stale[1057] = 32; // This unit is outside the saved dependency.
        assert!(candidate.matches_staged_json_closure(&PARSER, strict, &stale, 31));

        // The stage has no structural checkpoint or synchronous recovery
        // packing. It must not activate the existing parser's reuse routes.
        for (old, count) in [(&staged, 0), (&complete, 1)] {
            let fragment = TreeFragment {
                tree: old,
                old_range: 2..3001,
                new_range: 3..3002,
            };
            let next = PARSER
                .parse_incremental_json_units(after.clone(), strict, &[fragment])
                .unwrap();
            assert_eq!(next.reused_subtrees(), count);
            assert_eq!(object(&next).range(), 31..1056);
            assert_eq!(object(old).shares_record(object(&next)), count != 0);
        }
    }
}
