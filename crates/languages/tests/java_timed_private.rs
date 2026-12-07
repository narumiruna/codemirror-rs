use codemirror_languages::{
    language::{
        java::{
            JavaTop, JavaUnitSyntax, JavaUnitViewport, JavaUnitViewportError, java_syntax_utf16,
        },
        lezer::ParseError,
    },
    language_data::java_language,
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{ChangeSpec, EditorSelection, EditorState, TextInput},
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Relaxed},
};

fn signature(s: &JavaUnitSyntax) -> Value {
    let mut count = 0;
    let mut hash = 2166136261u32;
    let mut stack = vec![s.tree().root()];
    while let Some(n) = stack.pop() {
        count += 1;
        for w in [
            u32::from(n.term()),
            n.range().start as u32,
            n.range().end as u32,
            u32::from(n.is_packed()),
        ] {
            hash = (hash ^ w).wrapping_mul(16777619);
        }
        stack.extend(n.children().rev());
    }
    json!([s.parsed_to(), s.tree().root().range().end, count, hash])
}
fn syntax(s: &EditorState) -> Arc<JavaUnitSyntax> {
    java_syntax_utf16(s).unwrap().unwrap()
}
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn replay(row: &Value) {
    let program = row["top"] == "Program";
    let top = if program {
        JavaTop::Program
    } else {
        JavaTop::ClassContent
    };
    let strict = row["mode"] == "strict";
    let ms = row["ms"].as_u64().unwrap_or(0);
    let clock = Arc::new(AtomicU64::new(ms));
    let tick = clock.clone();
    let now = AtomicU64::new(0);
    let ext = java_language()
        .configure(Some(top), Some(strict), None)
        .timed_viewport_extension_utf16(move || {
            let k = tick.load(Relaxed);
            now.fetch_add(k, Relaxed) + k
        });
    let doc = if strict {
        units(&format!("class A {{}} {}class !", " ".repeat(3600)))
    } else {
        let mut line = units(if program {
            "class A<T> { /*?😀*/ T a; }\n"
        } else {
            "A<T> f(A<T> n) { /*?😀*/ return n; }\n"
        });
        let pos = line.iter().position(|&u| u == 63).unwrap();
        line[pos] = 0xd800;
        let mut doc = line.repeat(280);
        doc.extend(units("class Tail {}"));
        doc
    };
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap();
    let old = syntax(&state);
    if strict {
        for label in ["first", "retry"] {
            match JavaUnitViewport::default().ensure(&state, doc.len(), usize::MAX) {
                Err(JavaUnitViewportError::Parse(ParseError::UnexpectedToken {
                    offset, ..
                })) => assert_eq!(json!(offset), row[label]),
                _ => panic!("{row}"),
            }
        }
        let repair = state.update_specs(
            &[ChangeSpec {
                range: doc.len() - 1..doc.len(),
                insert: TextInput::Units(&units("B {}")),
            }],
            None,
        );
        let offset = match repair {
            Ok(_) => Value::Null,
            Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                ParseError::UnexpectedToken { offset, .. },
            ))) => json!(offset),
            Err(e) => panic!("{e:?}"),
        };
        assert_eq!(offset, row["repair"]);
        assert!(Arc::ptr_eq(&old, &syntax(&state)));
        return;
    }
    assert_eq!(signature(&old), row["initial"], "initial {row}");
    clock.store(0, Relaxed);
    let target = row["target"].as_u64().unwrap() as usize;
    assert!(
        JavaUnitViewport::default()
            .ensure(&state, target, 70)
            .unwrap()
            .1
            .is_none()
    );
    let rounds = if row["mode"] == "pending" {
        row["rounds"].as_u64().unwrap() as usize
    } else {
        usize::MAX
    };
    let (_, ready) = JavaUnitViewport::default()
        .ensure(&state, target, rounds)
        .unwrap();
    assert_eq!(
        ready.map_or(Value::Null, |s| signature(&s)),
        row["ready"],
        "ready {row}"
    );
    let select = |pos| {
        state
            .update_specs(&[], Some(EditorSelection::single(pos, pos)))
            .unwrap()
            .state
    };
    let early = syntax(&select(2));
    assert_eq!(signature(&early), row["early"]);
    assert_eq!(json!(Arc::ptr_eq(&old, &early)), row["earlySame"]);
    clock.store(ms, Relaxed);
    let edit = doc.len() - 7;
    let changed = state
        .update_specs(
            &[ChangeSpec {
                range: edit..edit + 4,
                insert: TextInput::Units(&[90]),
            }],
            None,
        )
        .unwrap()
        .state;
    assert_eq!(
        signature(&syntax(&changed)),
        row["changed"],
        "changed {row}"
    );
    assert_eq!(
        signature(&syntax(&select(3))),
        row["selected"],
        "selected {row}"
    );
    assert!(Arc::ptr_eq(&old, &syntax(&state)));
}
#[test]
fn private_jobs_edits_and_strict_errors_match_the_pin() {
    for row in include_str!("fixtures/java_timed_private.jsonl").lines() {
        replay(&serde_json::from_str(row).unwrap());
    }
}
