//! Replay Go indentation after changes to closing-token metadata only.
//! `fixtures/go_closed_by_indent.mjs` uses SHA-512 verified npm archives.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, TAB_SIZE, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, get_indentation,
        lezer::{CLOSED_BY, LrStateExt},
    },
    language_data::{
        GoLanguage, NativeLanguage, NativeSyntax, attached_language_snapshot, go_language,
    },
    view::EditorView,
};
use serde_json::Value;

fn inspect(state: &EditorState, probes: &Value, phase: &str) {
    for probe in probes.as_array().unwrap() {
        let (name, at, plain, single, double, overridden): (
            String,
            usize,
            usize,
            usize,
            usize,
            usize,
        ) = serde_json::from_value(probe.clone()).unwrap();
        for (mode, options, expected) in [
            ("plain", IndentOptions::default(), plain),
            (
                "single break",
                IndentOptions {
                    simulate_break: Some(at),
                    ..Default::default()
                },
                single,
            ),
            (
                "double break",
                IndentOptions {
                    simulate_break: Some(at),
                    simulate_double_break: true,
                    ..Default::default()
                },
                double,
            ),
            (
                "override",
                IndentOptions {
                    override_indentation: Some(&|_| Some(24)),
                    ..Default::default()
                },
                overridden,
            ),
        ] {
            assert_eq!(
                get_indentation(state, at, options, None).unwrap(),
                Some(expected),
                "{phase}: {name}, {mode} at {at}"
            );
        }
    }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/go_closed_by_indent.jsonl")).unwrap()
}

fn configured_language() -> GoLanguage {
    go_language().with_node_props(&[CLOSED_BY.add(|row| match row.name() {
        "(" | "{" => Some(vec![]),
        "[" => Some(vec!["}".into()]),
        "VariableName" => Some(vec!["FieldName".into()]),
        _ => None,
    })])
}

fn replay(viewport: bool) {
    let replay = fixture();
    let stock = go_language();
    let configured = configured_language();
    let install = |language: &GoLanguage| {
        if viewport {
            language.viewport_extension()
        } else {
            language.extension()
        }
    };
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        replay["source"].as_str().unwrap(),
        Extension::group([
            slot.of(install(stock)),
            TAB_SIZE.of(NonZeroUsize::new(8).unwrap()),
            INDENT_UNIT.of(IndentStyle::parse("    ").unwrap()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let snapshot = |view: &EditorView<()>| {
        let state = view.state();
        if viewport {
            assert!(
                state
                    .lr_syntax_tree(NativeLanguage::Go, state.text().len())
                    .unwrap()
                    .complete
            );
        }
        state.clone()
    };
    let retained_stock = snapshot(&view);
    inspect(&retained_stock, &replay["before"], "stock");
    view.update(
        Transaction::default().with_effects([slot.reconfigure(install(&configured))]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    let retained_configured = snapshot(&view);
    inspect(
        &retained_configured,
        &replay["afterConfigure"],
        "configured",
    );

    let (from, to, insert): (usize, usize, String) =
        serde_json::from_value(replay["edit"].clone()).unwrap();
    let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
    assert_eq!(
        view.state().text().as_str(),
        replay["edited"].as_str().unwrap()
    );
    inspect(&snapshot(&view), &replay["afterEdit"], "edited");
    view.update(
        Transaction::default().with_effects([slot.reconfigure(install(stock))]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    inspect(&snapshot(&view), &replay["afterRestore"], "restored");
    inspect(&retained_stock, &replay["before"], "retained stock");
    inspect(
        &retained_configured,
        &replay["afterConfigure"],
        "retained configured",
    );
}

#[test]
fn configured_go_closers_control_synchronous_indentation() {
    replay(false);
}

#[test]
fn configured_go_closers_control_published_indentation() {
    replay(true);
}

#[test]
fn configured_go_closers_preserve_recovered_block_alignment() {
    let fixture = fixture();
    let recovered = &fixture["recovered"];
    for (language, phase) in [
        (go_language(), "before"),
        (&configured_language(), "afterConfigure"),
    ] {
        let state = EditorState::with_extensions(
            recovered["source"].as_str().unwrap(),
            Extension::group([
                language.extension(),
                INDENT_UNIT.of(IndentStyle::parse("    ").unwrap()),
            ]),
        )
        .unwrap();
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Go(doc) = snapshot.syntax() else {
            panic!("expected Go syntax");
        };
        assert!(doc.is_recovered());
        inspect(&state, &recovered[phase], phase);
    }
}
