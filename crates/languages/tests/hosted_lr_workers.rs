use std::num::NonZeroUsize;

use codemirror_languages::{language, language_data};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn snapshot(coverage: usize, tree: &language::lezer::SyntaxTree) -> Value {
    let (mut hash, mut count) = (2166136261u32, 0);
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let r = node.range();
        for word in [depth, usize::from(node.term()), r.start, r.end] {
            hash = (hash ^ word as u32).wrapping_mul(16777619);
        }
        count += 1;
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!([coverage, count, hash])
}

macro_rules! replay {
    ($name:ident, $language:expr, $worker:ident, $clock:ident, $syntax:ident) => {
        #[test]
        fn $name() {
            let pin = include_str!("fixtures/hosted_lr_workers.jsonl")
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|v| v["name"] == stringify!($name))
                .unwrap();
            let doc = pin["head"].as_str().unwrap().to_owned()
                + &pin["part"]
                    .as_str()
                    .unwrap()
                    .repeat(pin["repeats"].as_u64().unwrap() as usize)
                + pin["tail"].as_str().unwrap();
            let units = doc.encode_utf16().collect::<Vec<_>>();
            let state = EditorState::new_with_extensions(
                TextInput::Units(&units),
                EditorSelection::single(0, 0),
                $language.stock_viewport_extension_utf16(NonZeroUsize::new(20_000).unwrap()),
            )
            .unwrap();
            let mut view = EditorView::new(state);
            let worker = <$worker>::view_worker();
            let wake = |view: &mut EditorView| {
                let ticket = worker.pending(view).unwrap().unwrap();
                worker
                    .run(
                        view,
                        &ticket,
                        usize::MAX,
                        $clock {
                            now_ms: &mut || 1000,
                            time_remaining_ms: None,
                            input_pending: None,
                        },
                    )
                    .unwrap()
                    .unwrap()
            };
            view.set_viewport(Viewport::new(view.state().text(), 0..3400, []).unwrap())
                .unwrap();
            let check = |view: &EditorView, key: &str| {
                let syntax = $syntax(view.state()).unwrap().unwrap();
                assert_eq!(
                    snapshot(syntax.parsed_to(), syntax.tree()),
                    pin[key],
                    "{key}"
                );
            };
            let end = units.len();
            let branch = view
                .state()
                .update_specs(
                    &[ChangeSpec {
                        range: end..end,
                        insert: TextInput::Units(&[32]),
                    }],
                    None,
                )
                .unwrap()
                .state;
            let edited = $syntax(&branch).unwrap().unwrap();
            assert_eq!(snapshot(edited.parsed_to(), edited.tree()), pin["unserved"]);
            for key in ["visible", "full"] {
                let step = wake(&mut view);
                assert!(step.published);
                check(&view, key);
            }
            assert!(worker.pending(&view).unwrap().is_none());
            let len = units.len();
            view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: len..len,
                    insert: TextInput::Units(&[32]),
                }])),
                ..TransactionSpec::default()
            }])
            .unwrap();
            // If the edit used the whole quota, let the worker finish at EOF.
            for _ in 0..2 {
                if worker.pending(&view).unwrap().is_none() {
                    break;
                }
                wake(&mut view);
            }
            check(&view, "edited");
        }
    };
}

use language::{
    cpp::*, css::*, go::*, java::*, json::*, less::*, lezer_grammar::*, rust::*, sass::*, wast::*,
    xml::*, yaml::*,
};

replay!(
    cpp,
    language_data::cpp_language(),
    CppUnitClockScheduler,
    CppUnitIdleClock,
    cpp_syntax_utf16
);
replay!(
    css,
    css_language(),
    CssUnitClockScheduler,
    CssUnitIdleClock,
    css_syntax_utf16
);
replay!(
    go,
    language_data::go_language(),
    GoUnitClockScheduler,
    GoUnitIdleClock,
    go_syntax_utf16
);
replay!(
    java,
    language_data::java_language(),
    JavaUnitClockScheduler,
    JavaUnitIdleClock,
    java_syntax_utf16
);
replay!(
    json,
    language_data::json_language(),
    JsonUnitClockScheduler,
    JsonUnitIdleClock,
    json_syntax_utf16
);
replay!(
    less,
    less_language(),
    LessUnitClockScheduler,
    LessUnitIdleClock,
    less_syntax_utf16
);
replay!(
    lezer,
    language_data::lezer_language(),
    LezerUnitClockScheduler,
    LezerUnitIdleClock,
    lezer_syntax_utf16
);
replay!(
    rust,
    language_data::rust_language(),
    RustUnitClockScheduler,
    RustUnitIdleClock,
    rust_syntax_utf16
);
replay!(
    sass,
    sass_language(SassDialect::Scss),
    SassUnitClockScheduler,
    SassUnitIdleClock,
    sass_syntax_utf16
);
replay!(
    wast,
    language_data::wast_language(),
    WastUnitClockScheduler,
    WastUnitIdleClock,
    wast_syntax_utf16
);
replay!(
    xml,
    language_data::xml_language(),
    XmlUnitClockScheduler,
    XmlUnitIdleClock,
    xml_syntax_utf16
);
replay!(
    yaml,
    language_data::yaml_language(),
    YamlUnitClockScheduler,
    YamlUnitIdleClock,
    yaml_syntax_utf16
);
