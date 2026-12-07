use std::ptr;

#[path = "../../parity-tests/tests/fixtures/cold_buffer_hash.rs"]
mod cold_buffer_hash;

use codemirror_languages::{
    language::{
        java::{
            JavaTop, JavaUnitViewport, java_syntax_utf16, parse_raw_utf16, parse_raw_utf16_ranges,
        },
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxNode, SyntaxTree},
    },
    language_data::java_language,
};
use codemirror_state::utf16::{EditorSelection, EditorState, StateConfig, TextInput};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_raw_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn top(row: &Value) -> JavaTop {
    match row["top"].as_str().unwrap() {
        "Program" => JavaTop::Program,
        "ClassContent" => JavaTop::ClassContent,
        name => panic!("unexpected Java top: {name}"),
    }
}

fn units(row: &Value) -> Vec<u16> {
    serde_json::from_value(row.clone()).unwrap()
}

#[test]
fn raw_and_configured_trees_match_exact_unit_oracle() {
    for props in fixtures().filter(|row| row["props"].is_array()) {
        let top = top(&props);
        let stock = java_language().configure(Some(top), None, None);
        let marker = NodeProp::new();
        let unrelated = NodeProp::<i32>::new();
        let alternate = LanguageFacet::new(None);
        let marked = stock.with_node_props(&[
            marker.add(move |row| match row.name() {
                "Identifier" => Some(8),
                _ if row.term() == top.term() => Some(7),
                _ => None,
            }),
            LANGUAGE_DATA.add({
                let alternate = alternate.clone();
                move |row| (row.term() == top.term()).then(|| Some(alternate.clone()))
            }),
        ]);
        let changed: Vec<_> = stock
            .node_types()
            .zip(marked.node_types())
            .filter_map(|(old, new)| {
                assert_eq!(old.term(), new.term());
                assert_eq!(old.prop(&marker), None);
                assert_eq!(new.prop(&unrelated), None);
                (!ptr::eq(old, new)).then(|| json!([new.term(), new.prop(&marker)]))
            })
            .collect();
        assert_eq!(json!(changed), props["props"]);
        assert!(ptr::eq(stock.data_facet(), marked.data_facet()));
        let stock_tree = stock.parse_utf16(&[]).unwrap();
        assert_eq!(stock_tree.root().prop(&marker), None);
        assert_eq!(
            stock_tree
                .root()
                .node_type()
                .unwrap()
                .data_facet()
                .unwrap()
                .id(),
            stock.data_facet().id()
        );
        let strict = marked.configure(None, Some(true), Some("strict units"));
        let relaxed = strict.configure(None, Some(false), None);
        let byte_seed = strict.parse("").unwrap();
        for row in fixtures().filter(|row| row["top"] == props["top"] && row["name"].is_string()) {
            let mut source = units(&row["units"]);
            if let Some(line) = row["line"].as_object() {
                let mut config = StateConfig::default();
                if let Some(separator) = line["separator"].as_str() {
                    let separator: Vec<_> = separator.encode_utf16().collect();
                    config = config.with_line_separator(&separator);
                }
                let state = EditorState::new_with_config(
                    TextInput::Units(&source),
                    EditorSelection::single(0, 0),
                    config,
                )
                .unwrap();
                assert_eq!(json!(state.text().line_count()), line["count"]);
                source = state.text().to_units();
                assert_eq!(source, units(&line["units"]));
            }
            for (is_strict, key, handle) in
                [(true, "strict", &strict), (false, "recovering", &relaxed)]
            {
                let label = format!("{top:?}: {}, {key}", row["name"]);
                let bare = parse_raw_utf16(top, &source, is_strict);
                if let Ok(tree) = &bare {
                    assert!(tree.configured_node_types().is_none());
                    assert!(tree.highlight_context().is_none());
                }
                assert_eq!(snapshot(bare), row[key], "{label}: raw");

                let configured = handle.parse_utf16(&source);
                if let Ok(tree) = &configured {
                    let rows = tree.configured_node_types().unwrap();
                    assert!(rows.same_set(byte_seed.configured_node_types().unwrap()));
                    assert_eq!(tree.root().prop(&marker), Some(&7));
                    assert_eq!(
                        tree.root().node_type().unwrap().data_facet().unwrap().id(),
                        alternate.id()
                    );
                    assert_eq!(tree.highlight_context(), byte_seed.highlight_context());
                }
                assert_eq!(snapshot(configured), row[key], "{label}: configured");
            }
        }
    }
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            assert!(!tree.has_incremental_state());
            json!({"nodes": node_rows(&tree)})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected native parser error: {error}"),
    }
}

fn node_rows(tree: &SyntaxTree) -> Vec<Value> {
    let mut pending = vec![(0, tree.root())];
    let mut nodes = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        if let Some(rows) = tree.configured_node_types() {
            assert!(ptr::eq(
                node.node_type().unwrap(),
                rows.get(node.term()).unwrap()
            ));
        }
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error()
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    nodes
}

#[test]
fn deep_generics_complete_within_the_native_work_limit() {
    for row in fixtures().filter(|row| row["budget"].is_object()) {
        let top = top(&row);
        let depth = row["budget"]["depth"].as_u64().unwrap() as usize;
        let content = format!(
            "void m() {{ {}B{} x; }}",
            "A<".repeat(depth),
            " >".repeat(depth)
        );
        let source = match top {
            JavaTop::Program => format!("class A {{ {content} }}"),
            JavaTop::ClassContent => content,
        };
        let source: Vec<_> = source.encode_utf16().collect();
        assert_eq!(json!(source.len()), row["budget"]["end"]);
        assert_eq!(
            json!(3 * depth + if top == JavaTop::Program { 21 } else { 15 }),
            row["budget"]["count"]
        );
        for strict in [true, false] {
            let handle = java_language().configure(Some(top), Some(strict), None);
            let bare = snapshot(parse_raw_utf16(top, &source, strict));
            let configured = snapshot(handle.parse_utf16(&source));
            assert_eq!(bare, configured, "{top:?}, strict={strict}");
            let nodes = bare["nodes"].as_array().unwrap();
            assert_eq!(json!(nodes.len()), row["budget"]["count"]);
            assert_eq!(nodes[0][4], row["budget"]["end"]);
            assert!(nodes.iter().all(|row| row[5] == false));
        }
    }
}

#[test]
fn deep_spaced_generics_unwind_before_the_next_closer() {
    fn child<'a>(node: SyntaxNode<'a>, name: &str) -> SyntaxNode<'a> {
        node.children().find(|child| child.name() == name).unwrap()
    }

    // @lezer/lr 1.4.13 with @lezer/java 1.2.1 closes the method here,
    // before the real '>' token, after repeated large reductions in repair.
    for (prefix, width, suffix, program_end, members_end) in [
        ("", 1, "", 5065, 5057),
        ("/* 🌎 */ ", 1025, "", 6098, 6090),
        ("{ { /* 🌎 */ ", 1025, " } }", 6100, 6092),
    ] {
        let method = format!(
            "void f() {{ {prefix}{}{}{} x; }}{suffix}",
            "A<".repeat(1500),
            "B".repeat(width),
            " >".repeat(1500),
        );
        for (top, source, range) in [
            (
                JavaTop::Program,
                format!("class C {{\n{method}\n}}"),
                10..program_end,
            ),
            (JavaTop::ClassContent, method, 0..members_end),
        ] {
            let units: Vec<_> = source.encode_utf16().collect();
            let check = |tree: &SyntaxTree| {
                let root = tree.root();
                let body = if top == JavaTop::Program {
                    child(child(root, "ClassDeclaration"), "ClassBody")
                } else {
                    root
                };
                assert_eq!(
                    child(body, "MethodDeclaration").range(),
                    range,
                    "{top:?}, {prefix:?}"
                );
            };
            check(&parse_raw_utf16(top, &units, false).unwrap());
            let handle = java_language().configure(Some(top), Some(false), None);
            let end = units.len();
            let mut job = handle.parse_job_utf16(units);
            assert!(job.advance(end, 4096).unwrap().output.is_none());
            let output = job.advance(end, 4096).unwrap().output.unwrap();
            assert!(output.complete);
            check(&output.tree);
        }
    }
}

#[test]
fn deep_adjacent_generics_keep_named_skips_in_fork_counts() {
    let method = format!(
        "void f() {{ {}B{} x; }}",
        "A/*😀*/<".repeat(1500),
        ">".repeat(1500),
    );
    // With @lezer/lr 1.4.13 and @lezer/java 1.2.1, the named comments
    // count toward pruning. The TypeName branch wins, not the Identifier.
    for (top, source, method_range, type_start, reject) in [
        (
            JavaTop::Program,
            format!("class C {{\n{method}\n}}"),
            10..11502,
            21,
            11204,
        ),
        (JavaTop::ClassContent, method, 0..11507, 11, 11203),
    ] {
        let units: Vec<_> = source.encode_utf16().collect();
        assert_eq!(
            snapshot(parse_raw_utf16(top, &units, true)),
            json!({"offset": reject}),
            "{top:?}"
        );
        let check = |tree: &SyntaxTree| {
            let rows = node_rows(tree);
            let method = rows
                .iter()
                .find(|row| row[2] == "MethodDeclaration")
                .unwrap();
            assert_eq!(method[3], method_range.start, "{top:?}");
            assert_eq!(method[4], method_range.end, "{top:?}");
            let leaf = rows
                .iter()
                .find(|row| row[3] == type_start && row[4] == type_start + 1);
            assert_eq!(leaf.unwrap()[2], "TypeName", "{top:?}");
        };
        check(&parse_raw_utf16(top, &units, false).unwrap());
        let handle = java_language().configure(Some(top), Some(false), None);
        let end = units.len();
        let mut job = handle.parse_job_utf16(units);
        assert!(job.advance(end, 512).unwrap().output.is_none());
        let output = job.advance(end, 10_000).unwrap().output.unwrap();
        assert!(output.complete);
        check(&output.tree);
    }
}

#[test]
fn nested_expressions_match_pinned_cold_layouts() {
    for line in include_str!("fixtures/java_cold_packing.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let n = |name| row[name].as_u64().unwrap() as usize;
        let body = format!(
            "{}Object f(){{ return {}\"{}{}\"{}; }}",
            row["fork"].as_str().unwrap_or_default(),
            "(".repeat(n("depth")),
            "x".repeat(n("fill")),
            row["tail"].as_str().unwrap(),
            ")".repeat(n("depth")),
        );
        let top = top(&row);
        let source = if top == JavaTop::Program {
            format!("class C {{{body}}}")
        } else {
            body
        };
        let units: Vec<_> = source.encode_utf16().collect();
        let check = |tree: &SyntaxTree, path: &str, expected: &Value| {
            let rows = node_rows(tree);
            let depth = rows
                .iter()
                .map(|node| node[0].as_u64().unwrap() as usize)
                .max()
                .unwrap();
            assert_eq!(
                (depth, rows.len()),
                (
                    expected["maxDepth"].as_u64().unwrap() as usize,
                    expected["nodes"].as_u64().unwrap() as usize
                ),
                "{path}: {row}"
            );
            let hash = serde_json::to_vec(&rows)
                .unwrap()
                .into_iter()
                .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
                });
            assert_eq!(
                format!("{hash:016x}"),
                expected["hash"].as_str().unwrap(),
                "{path}: {row}"
            );
        };
        for strict in [false, true] {
            let raw = parse_raw_utf16(top, &units, strict).unwrap();
            let buffers = &row["staged"]["buffers"];
            assert_eq!(cold_buffer_hash::packed(&raw), buffers["whole"]);
            check(&raw, "raw units", &row);
            let language = java_language().configure(Some(top), Some(strict), None);
            let bytes = language.parse(&source).unwrap();
            assert_eq!(cold_buffer_hash::packed(&bytes), buffers["whole"]);
            check(&bytes, "raw bytes", &row["byte"]);
            let mut whole: Vec<_> = "x😀 ".encode_utf16().collect();
            let from = whole.len();
            let split = 1001;
            whole.extend_from_slice(&units[..split]);
            let first_end = whole.len();
            whole.extend("} 😀 !".encode_utf16());
            let second_start = whole.len();
            whole.extend_from_slice(&units[split..]);
            let end = whole.len();
            whole.extend(" trailing".encode_utf16());
            let ranged =
                parse_raw_utf16_ranges(top, &whole, &[from..first_end, second_start..end], strict)
                    .unwrap();
            assert_eq!(
                cold_buffer_hash::packed(&ranged),
                row["staged"]["buffers"]["ranged"]
            );
            assert_eq!(ranged.root().range(), 0..end - from);
            check(&ranged, "ranged units", &row["ranged"]);
            let state = EditorState::new_with_extensions(
                TextInput::Units(&units),
                EditorSelection::single(0, 0),
                language.utf16_extension(),
            )
            .unwrap();
            let syntax = java_syntax_utf16(&state).unwrap().unwrap();
            assert_eq!(cold_buffer_hash::packed(syntax.tree()), buffers["whole"]);
            check(syntax.tree(), "attached", &row);
            let len = units.len();
            let mut job = language.parse_job_utf16(units.clone());
            let cut = row["staged"]["cut"].as_u64().unwrap() as usize;
            let mut byte_job = language.parse_job(codemirror_state::Text::new(source.as_str()));
            for (stop, expected) in [(cut, &row["staged"]["byte"]), (source.len(), &row["byte"])] {
                let result = byte_job
                    .advance(stop, source.len())
                    .unwrap()
                    .output
                    .unwrap();
                assert_eq!(result.complete, stop == source.len());
                assert_eq!(
                    cold_buffer_hash::packed(&result.tree),
                    buffers[if result.complete { "whole" } else { "stage" }]
                );
                check(&result.tree, "byte job", expected);
            }
            let stage = job.advance(cut, len).unwrap().output.unwrap();
            assert!(!stage.complete);
            assert_eq!(
                cold_buffer_hash::packed(&stage.tree),
                row["staged"]["buffers"]["stage"]
            );
            check(&stage.tree, "staged job", &row["staged"]["layout"]);
            let output = loop {
                let step = job.advance(len, 131).unwrap();
                assert!(step.rounds <= 131);
                if let Some(output) = step.output {
                    break output;
                }
                assert!(step.rounds > 0);
            };
            assert!(output.complete);
            assert_eq!(output.parsed_to, len);
            assert_eq!(
                cold_buffer_hash::packed(&output.tree),
                row["staged"]["buffers"]["whole"]
            );
            check(&output.tree, "owned job", &row);
        }
    }
}

#[test]
fn deep_adjacent_generics_finish_eof_recovery() {
    for row in fixtures().filter(|row| row["eofRecovery"].is_object()) {
        let top = top(&row);
        let expected = &row["eofRecovery"];
        let depth = expected["depth"].as_u64().unwrap() as usize;
        let method = format!(
            "void f() {{ {}B{} x; }}",
            "A<".repeat(depth),
            ">".repeat(depth)
        );
        let source = match top {
            JavaTop::Program => format!("class C {{\n{method}\n}}"),
            JavaTop::ClassContent => method,
        };
        let prefix = expected["prefix"].as_str().unwrap_or_default();
        let source: Vec<_> = prefix.encode_utf16().chain(source.encode_utf16()).collect();
        assert_eq!(
            snapshot(parse_raw_utf16(top, &source, true)),
            expected["strict"],
            "{top:?}, depth={depth}"
        );
        let bare = snapshot(parse_raw_utf16(top, &source, false));
        let nodes = bare["nodes"].as_array().unwrap();
        let errors: Vec<_> = nodes.iter().filter(|node| node[5] == true).collect();
        assert_eq!(
            nodes[1 + usize::from(!prefix.is_empty())],
            expected["firstChild"],
            "{top:?}, depth={depth}"
        );
        assert_eq!(json!(nodes.len()), expected["count"], "{top:?}");
        assert_eq!(json!(errors.len()), expected["errorCount"], "{top:?}");
        assert_eq!(errors[0], &expected["firstError"], "{top:?}");
        assert_eq!(*errors.last().unwrap(), &expected["lastError"], "{top:?}");

        let stock = java_language().configure(Some(top), None, None);
        for strict in [true, false] {
            let handle = stock.configure(None, Some(strict), None);
            let pinned = if strict { &expected["strict"] } else { &bare };
            assert_eq!(&snapshot(handle.parse_utf16(&source)), pinned);

            let mut job = handle.parse_job_utf16(source.clone());
            let pending = job.advance(source.len(), 512).unwrap();
            assert_eq!(pending.rounds, 512);
            assert!(pending.output.is_none());
            let resumed = job.advance(source.len(), 10_000).map(|step| {
                let output = step.output.unwrap();
                assert!(output.complete);
                assert_eq!(output.parsed_to, source.len());
                output.tree
            });
            assert_eq!(
                &snapshot(resumed),
                pinned,
                "{top:?}, depth={depth}, strict={strict}"
            );
        }
        for (viewport, extension) in [
            (false, stock.utf16_extension()),
            (true, stock.viewport_extension_utf16()),
        ] {
            let mut state = EditorState::new_with_extensions(
                TextInput::Units(&source),
                EditorSelection::single(0, 0),
                extension,
            )
            .unwrap();
            if viewport {
                let mut worker = JavaUnitViewport::default();
                state = worker
                    .force(&state, source.len(), 10_000)
                    .unwrap()
                    .unwrap()
                    .state;
            }
            let syntax = java_syntax_utf16(&state).unwrap().unwrap();
            assert!(syntax.complete());
            assert_eq!(
                &node_rows(syntax.tree()),
                nodes,
                "{top:?}, viewport={viewport}"
            );
        }
    }
}
