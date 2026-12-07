use std::sync::{Arc, Mutex};

use codemirror_languages::{
    language::{
        javascript::JavascriptOptions,
        markdown::{
            MarkdownConfig, MarkdownUnitCodeParser as P, MarkdownUnitSyntax, markdown_syntax_utf16,
            markdown_utf16_with_code_language_resolver,
        },
        sass::{SassDialect, sass_language},
    },
    language_data::{
        cpp_language, css_language, go_language, java_language, javascript_language, json_language,
        less_language, lezer_language, python_language, rust_language, wast_language, xml_language,
        yaml_language,
    },
};
use codemirror_state::utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput};
use serde_json::{Value, json};

fn parser(id: &str) -> P {
    match id {
        "cpp" => P::Cpp(cpp_language().clone()),
        "css" => P::Css(css_language().clone()),
        "go" => P::Go(go_language().clone()),
        "java" => P::Java(java_language().clone()),
        "javascript" | "tsx" => P::Javascript(
            javascript_language(JavascriptOptions {
                typescript: id == "tsx",
                jsx: id == "tsx",
            })
            .clone(),
        ),
        "json" => P::Json(json_language().clone()),
        "lezer" => P::Lezer(lezer_language().clone()),
        "less" => P::Less(less_language().clone()),
        "python" => P::Python(python_language().clone()),
        "rust" => P::Rust(rust_language().clone()),
        "sass" | "scss" => P::Sass(
            sass_language(if id == "sass" {
                SassDialect::Indented
            } else {
                SassDialect::Scss
            })
            .clone(),
        ),
        "wast" => P::Wast(wast_language().clone()),
        "xml" => P::Xml(xml_language().clone()),
        "yaml" => P::Yaml(yaml_language().clone()),
        _ => panic!("unknown fixture parser {id}"),
    }
}

fn mounts(current: &MarkdownUnitSyntax, old: Option<&MarkdownUnitSyntax>) -> Vec<Value> {
    current.code_overlays().iter().map(|code| {
        let mut count=0;
        let mut hash=2166136261_u32;
        let mut stack=vec![(0,code.root_in_source())];
        while let Some((depth,node))=stack.pop(){
            count+=1;
            for word in [depth, usize::from(node.term()),node.range().start,node.range().end]{
                hash=(hash ^ u32::try_from(word).unwrap()).wrapping_mul(16777619);
            }
            stack.extend(node.children().rev().map(|c|(depth+1,c)));
        }
        let host=code.host_range();
        let ranges:Vec<_>=code.included_ranges().iter().map(|r|[r.start,r.end]).collect();
        let shared=old.and_then(|s|s.code_overlays().iter().position(|prev| std::ptr::eq(code.tree(),prev.tree()))).map_or(-1,|i| i as isize);
        json!({"host":[host.start,host.end],"ranges":ranges,"count":count,"hash":hash,"shared":shared})
    }).collect()
}

#[test]
fn mapped_fences_keep_the_configured_tree_without_selecting_the_parser_again() {
    for line in include_str!("fixtures/markdown_fence_reuse.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let handle = parser(id);
        let word: Vec<_> = id.encode_utf16().collect();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let trace = calls.clone();
        let source: Vec<_> = row["doc"].as_str().unwrap().encode_utf16().collect();
        let mut state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            markdown_utf16_with_code_language_resolver(
                MarkdownConfig::default(),
                Arc::new(move |info| {
                    trace
                        .lock()
                        .unwrap()
                        .push(String::from_utf16(info).unwrap());
                    (info == word).then(|| handle.clone())
                }),
                None,
            ),
        )
        .unwrap();
        let mut previous = None;
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            if i != 0 {
                let (start, end, insert): (usize, usize, String) =
                    serde_json::from_value(row["edits"][i - 1].clone()).unwrap();
                let change = ChangeSet::of(
                    state.text().len(),
                    [Change::new(
                        start..end,
                        Text::from_units(&insert.encode_utf16().collect::<Vec<_>>()).unwrap(),
                    )],
                )
                .unwrap();
                state = state.update(&change, None).unwrap().state;
            }
            let current = markdown_syntax_utf16(&state).unwrap().unwrap();
            assert_eq!(
                json!(mounts(&current, previous.as_deref())),
                step["mounts"],
                "{id} step {i}"
            );
            assert_eq!(
                json!(std::mem::take(&mut *calls.lock().unwrap())),
                step["calls"],
                "{id} step {i} parser selection"
            );
            previous = Some(current);
        }
    }
}
