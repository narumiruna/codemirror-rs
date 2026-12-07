use codemirror_lsp_client::{
    Position, RawPosition,
    documentation::{DocInput, DocNode, DocRole, HtmlRenderer, render_fragment},
    features::{Utf16Documentation, Utf16ServerHover},
};
use codemirror_state::utf16::{Text, read_json_string};
use serde_json::{Value, json, value::RawValue};
use std::collections::BTreeMap;

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn pin(name: &str) -> BTreeMap<&'static str, &'static RawValue> {
    include_str!("fixtures/public_plugin.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<BTreeMap<&str, &RawValue>>(s).unwrap())
        .find(|r| serde_json::from_str::<String>(r["name"].get()).unwrap() == name)
        .unwrap()
}

#[test]
fn stock_html_matches_every_code_unit_returned_by_the_mounted_plugin() {
    let mut count = 0;
    for line in include_str!("fixtures/public_plugin.jsonl").lines() {
        let row: BTreeMap<&str, &RawValue> = serde_json::from_str(line).unwrap();
        let Some(input) = row.get("input") else {
            continue;
        };
        let input = read_json_string(input.get()).unwrap();
        let doc = if row["kind"].get() == r#""plaintext""# {
            DocInput::PlainText(&input)
        } else {
            DocInput::Markdown(&input)
        };
        assert_eq!(
            doc.to_html().unwrap(),
            read_json_string(row["html"].get()).unwrap(),
            "{}",
            row["name"]
        );
        count += 1;
    }
    assert_eq!(count, 24);
    assert_eq!(
        DocInput::Markdown(&units("[x](memory:local)"))
            .to_html()
            .unwrap(),
        read_json_string(pin("no-callback")["html"].get()).unwrap()
    );
}

#[test]
fn stock_marked_corpus_matches_html_and_code_token_visits() {
    let mut failures = Vec::new();
    let mut count = 0;
    for line in include_str!("fixtures/marked_matrix.jsonl").lines() {
        let row: BTreeMap<&str, &RawValue> = serde_json::from_str(line).unwrap();
        let input = read_json_string(row["input"].get()).unwrap();
        let mut visits = Vec::new();
        let result = DocInput::Markdown(&input).to_html_with_highlight(|lang, code| {
            visits.push((lang.map(<[_]>::to_vec), code.to_vec()));
            None
        });
        let calls: Vec<(Option<&RawValue>, &RawValue)> =
            serde_json::from_str(row["calls"].get()).unwrap();
        let calls: Vec<_> = calls
            .into_iter()
            .map(|(tag, text)| {
                (
                    tag.map(|s| read_json_string(s.get()).unwrap()),
                    read_json_string(text.get()).unwrap(),
                )
            })
            .collect();
        let html = read_json_string(row["html"].get()).unwrap();
        if result.as_ref().ok() != Some(&html) || calls != visits {
            failures.push(format!(
                "{}: {:?}\nwant {:?}\n got {:?}\nvisits match: {}",
                row["name"],
                String::from_utf16_lossy(&input),
                String::from_utf16_lossy(&html),
                result.map(|s| String::from_utf16_lossy(&s)),
                calls == visits
            ));
        }
        count += 1;
    }
    assert_eq!(count, 844);
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn stock_highlighter_receives_code_tokens_not_a_request_to_convert_markdown() {
    let md = units(
        "```alias\nreturn 1\n```\n\n```python\nreturn 2\n```\n\n```unknown\n<a>\n```\n\n    plain",
    );
    let calls: Value = serde_json::from_str(pin("fences")["calls"].get()).unwrap();
    let mut tags = Vec::new();
    let html = DocInput::Markdown(&md)
        .to_html_with_highlight(|tag, code| {
            let tag = tag.map(|s| String::from_utf16(s).unwrap());
            tags.push(json!(["language", tag]));
            matches!(tag.as_deref(), Some("alias" | "python")).then(|| {
                units(
                    &String::from_utf16(code)
                        .unwrap()
                        .replace("return", "<span class=\"local-keyword\">return</span>"),
                )
            })
        })
        .unwrap();
    assert_eq!(tags, calls.as_array().unwrap()[..4]);
    assert_eq!(html, units(calls[4][1].as_str().unwrap()));
}

#[test]
fn stock_hooks_highlight_nested_code_before_the_single_sanitizer_call() {
    let row = pin("nested-hook");
    let calls: Value = serde_json::from_str(row["calls"].get()).unwrap();
    let mut observed = Vec::new();
    let md = units("> x\n>   y\n>\n> - ```alias\n>   return 1\n>   return 2\n>   ```\n\n    <&>\n");
    let result = DocInput::Markdown(&md)
        .to_html_with_hooks(
            |tag, body| {
                let tag = tag.map(|s| String::from_utf16(s).unwrap());
                observed.push(json!(["language", tag]));
                if tag.is_none() {
                    assert_eq!(body, units("<&>"));
                    return None;
                }
                assert_eq!(body, units("return 1\nreturn 2"));
                Some(units(
                    &String::from_utf16(body)
                        .unwrap()
                        .replace("return", "<span class=\"local-keyword\">return</span>")
                        .replace('\n', "<br>"),
                ))
            },
            |html| {
                assert_eq!(html, units(calls[2][1].as_str().unwrap()));
                units("host-result")
            },
        )
        .unwrap();
    assert_eq!(observed, calls.as_array().unwrap()[..2]);
    assert_eq!(result, read_json_string(row["result"].get()).unwrap());
    let raw = [60, 13, 10, 0xd800];
    assert_eq!(
        DocInput::PlainText(&raw)
            .to_html_with_hooks(
                |_, _| unreachable!(),
                |html| {
                    assert_eq!(html, [units("&lt;\r<br>"), vec![0xd800]].concat());
                    vec![0xdfff]
                }
            )
            .unwrap(),
        [0xdfff]
    );
    DocInput::Code {
        language: &[],
        value: &raw,
    }
    .to_html_with_hooks(|_, _| unreachable!(), |_| unreachable!())
    .unwrap();
}

#[test]
fn stock_highlight_keeps_units_in_info_token_and_replacement() {
    let row = pin("stock-fence-units");
    let md = read_json_string(row["input"].get()).unwrap();
    let mut calls = 0;
    let actual = DocInput::Markdown(&md)
        .to_html_with_highlight(|info, text| {
            calls += 1;
            assert_eq!(
                info.unwrap(),
                [units("lang"), vec![0xdfff], units(" extra")].concat()
            );
            assert_eq!(text, [vec![0xd800], units(" &copy; <\n")].concat());
            Some([units("<i>"), vec![0xdfff], units(" &amp;</i>\n")].concat())
        })
        .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(
        actual,
        [
            units("<blockquote>\n<pre><code class=\"language-lang"),
            vec![0xdfff],
            units("\"><i>"),
            vec![0xdfff],
            units(" &amp;</i>\n</code></pre>\n</blockquote>\n")
        ]
        .concat()
    );
}

#[test]
fn stock_renderer_rejects_oversized_input_and_deep_nesting() {
    let marks = "*".repeat(200);
    let table = format!(
        "{}\n{}\n{}",
        "|h".repeat(512),
        "|-".repeat(512),
        "v\n".repeat(4096)
    );
    for md in [
        vec![97; (1 << 20) + 1],
        units(&("> ".repeat(100) + "deep")),
        units(&format!("{marks}deep{marks}")),
        units(&table),
    ] {
        assert!(DocInput::Markdown(&md).to_html().is_err());
    }
}

#[test]
fn fragment_projects_html_column_spans_without_changing_ordinary_cells() {
    for (attr, want) in [
        ("2", 2),
        (" +3x", 3),
        ("999999", 1000),
        ("-2", 1),
        ("0", 1),
        ("x", 1),
    ] {
        let doc = render_fragment(&units(&format!(
            "<table><tr><th colspan='{attr}'>cell</th></tr></table>"
        )));
        let DocNode::Group(_, blocks) = doc else {
            panic!()
        };
        let DocNode::Group(DocRole::Table, rows) = &blocks[0] else {
            panic!()
        };
        let DocNode::Group(DocRole::Row, cells) = &rows[0] else {
            panic!()
        };
        let cell = if want == 1 {
            &cells[0]
        } else {
            let DocNode::Group(DocRole::ColumnSpan(width), inner) = &cells[0] else {
                panic!()
            };
            assert_eq!(*width, want);
            &inner[0]
        };
        assert!(matches!(
            cell,
            DocNode::Group(DocRole::Cell { header: true, .. }, _)
        ));
    }
}

#[test]
fn host_renderer_receives_the_original_units_then_the_complete_html_fragment() {
    struct Inspect {
        input: Option<Vec<u16>>,
        html: Vec<u16>,
        calls: usize,
    }
    impl HtmlRenderer for Inspect {
        fn markdown(&mut self, input: &[u16]) -> Vec<u16> {
            assert_eq!(self.input.take().as_deref(), Some(input));
            assert_eq!(self.calls, 0);
            // The host owns this conversion. It may return a fragment without mounting it.
            units("<p><strong>bold</strong></p>\n")
        }
        fn sanitize_html(&mut self, html: Vec<u16>) -> Vec<u16> {
            assert!(self.input.is_none());
            assert_eq!(html, self.html);
            self.calls += 1;
            units("host-result")
        }
    }
    for (name, doc) in [
        (
            "default",
            Utf16Documentation::PlainText([units("<x>&\n"), vec![0xd800]].concat()),
        ),
        (
            "explicit",
            Utf16Documentation::PlainText(units("**literal**")),
        ),
        ("legacy", Utf16Documentation::Markdown(units("**bold**"))),
        (
            "nonstandard-kind",
            Utf16ServerHover::from_json(r#"{"contents":{"kind":"extension","value":"**bold**"}}"#)
                .unwrap()
                .unwrap()
                .contents
                .remove(0),
        ),
    ] {
        let row = pin(name);
        let calls: Vec<(&str, &RawValue)> = serde_json::from_str(row["calls"].get()).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "html");
        let mut host = Inspect {
            input: match doc.input() {
                DocInput::Markdown(u) => Some(u.to_vec()),
                _ => None,
            },
            html: read_json_string(calls[0].1.get()).unwrap(),
            calls: 0,
        };
        assert_eq!(
            doc.input().to_html_with(&mut host),
            read_json_string(row["result"].get()).unwrap()
        );
        assert_eq!(host.calls, 1);
    }
}

#[test]
fn local_language_lookup_runs_before_editor_fallback_for_each_code_block() {
    let md = units(
        "```alias\nreturn 1\n```\n\n```python\nreturn 2\n```\n\n```unknown\n<a>\n```\n\n    plain",
    );
    let pin: Value = serde_json::from_str(pin("fences")["calls"].get()).unwrap();
    let mut calls = Vec::new();
    let runs = DocInput::Markdown(&md).render_with_language(Some("python"), |tag| {
        calls.push(json!(["language", tag]));
        (tag == Some("alias")).then(|| "python".into())
    });
    assert_eq!(calls, pin.as_array().unwrap()[..4]);
    let highlighted: String = runs
        .iter()
        .filter(|r| r.code_language.as_deref() == Some("python"))
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(highlighted, "return 1\nreturn 2\n");
    assert_eq!(
        pin[4][1]
            .as_str()
            .unwrap()
            .matches("class=\"local-keyword\"")
            .count(),
        2
    );
    let legacy = DocInput::Code {
        language: &[],
        value: &[120],
    };
    assert_eq!(
        legacy.render_with_language(Some("python"), |name| {
            assert_eq!(name, Some(""));
            None
        })[0]
            .code_language
            .as_deref(),
        Some("python")
    );
}

#[test]
fn default_runs_do_not_embed_html_or_load_a_link_or_image_target() {
    let source = "[local](memory:x) https://example.invalid/ ![alt](image.invalid)\n\n<a title=\"raw\">literal</a>";
    let runs = DocInput::Markdown(&units(source)).render();
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    assert!(runs.iter().any(|r| r.style.link && r.text == "local"));
    assert!(!text.contains("memory:x") && !text.contains("image.invalid"));
    assert!(text.contains("alt") && text.contains("<a title=\"raw\">literal</a>"));
    let html: Vec<(&str, String)> = serde_json::from_str(pin("links")["calls"].get()).unwrap();
    assert!(html[0].1.contains("href=\"memory:x\"") && html[0].1.contains("src=\"image.invalid\""));
    assert!(html[0].1.contains("href=\"https://example.invalid/\""));
    assert!(
        runs.iter()
            .any(|r| r.style.link && r.text == "https://example.invalid/")
    );
}

#[test]
fn markdown_blocks_have_a_linear_text_fallback() {
    let source = "# Title\n\n> quote\n\n- [x] **one**\n- ~two~\n\n| left | right |\n| --- | --- |\n| a | b |\n\n---";
    let runs = DocInput::Markdown(&units(source)).render();
    let html: Vec<(&str, String)> = serde_json::from_str(pin("blocks")["calls"].get()).unwrap();
    for (tag, label) in [
        ("h1", "Title"),
        ("strong", "one"),
        ("del", "two"),
        ("th", "left"),
        ("th", "right"),
    ] {
        assert!(html[0].1.contains(&format!("<{tag}>{label}</{tag}>")));
        assert!(runs.iter().any(|r| r.text.contains(label)
            && (if tag == "del" {
                r.style.strike
            } else {
                r.style.strong
            })));
    }
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    assert!(text.contains("│ quote") && text.contains("☑ ") && text.contains("a  b"));
    fn structure(n: &DocNode, out: &mut Vec<String>) {
        match n {
            DocNode::Group(role, children) => {
                out.push(format!("{role:?}"));
                for c in children {
                    structure(c, out)
                }
                out.push("/".into());
            }
            DocNode::Text(_) => (),
            other => out.push(format!("{other:?}")),
        }
    }
    let mut native = Vec::new();
    let mut browser = Vec::new();
    structure(&DocInput::Markdown(&units(source)).document(), &mut native);
    structure(&render_fragment(&units(&html[0].1)), &mut browser);
    assert_eq!(native, browser);
}

fn links(doc: &DocNode) -> Vec<(String, Option<String>, String)> {
    let mut result = Vec::new();
    if let DocNode::Group(role, children) = doc {
        if let DocRole::Link { href, title } = role {
            result.push((
                href.clone(),
                title.clone(),
                doc.runs().into_iter().map(|r| r.text).collect(),
            ));
        }
        result.extend(children.iter().flat_map(links));
    }
    result
}

#[test]
fn stock_layout_uses_the_same_quote_and_reference_tokens_without_promoting_raw_html() {
    let text = |doc: &DocNode| doc.runs().into_iter().map(|r| r.text).collect::<String>();
    let quote = DocInput::Markdown(&units("> x\n>   y")).document();
    // The text projection uses one space for a soft break, then the two source spaces.
    assert_eq!(text(&quote), "│ x   y");
    let source = "[go][ß] [go][ss]\n\n[ß]: memory:first\n[ß]: memory:second\n\n![\" <a href='raw'>alt</a>](unused) and <kbd><input type=checkbox></kbd>";
    let doc = DocInput::Markdown(&units(source)).document();
    assert_eq!(links(&doc), [("memory:first".into(), None, "go".into())]);
    let literal = text(&doc);
    assert!(literal.contains("[go][ss]"));
    assert!(literal.contains("\" <a href='raw'>alt</a>"));
    assert!(literal.contains("<kbd><input type=checkbox></kbd>"));
}

#[test]
fn link_regions_match_marked_outside_escaped_inline_and_fenced_code() {
    for (name, md) in [
        (
            "inline-boundaries",
            r"www.example.invalid, https://e.invalid/a(b)). mail+x@e.invalid ftp://e.invalid/a

\*literal\* https\://escaped.invalid/ [www.label.invalid](memory:label) <me@e.invalid>",
        ),
        (
            "literal-code",
            "`https://inline.invalid`\n\n```sample\nwww.fence.invalid\n```",
        ),
        ("entities", "Read https://e.invalid/a&amp;b."),
        (
            "path-delimiters",
            r#"https://e.invalid/a*b*c [manual](memory:doc "Manual title")"#,
        ),
    ] {
        let row: Value = serde_json::from_str(pin(name)["calls"].get()).unwrap();
        let html = row.as_array().unwrap().last().unwrap()[1].as_str().unwrap();
        assert_eq!(
            links(&DocInput::Markdown(&units(md)).document()),
            links(&render_fragment(&units(html))),
            "{name}"
        );
    }
}

#[test]
fn classed_host_fragments_are_data_and_do_not_grant_resource_or_control_actions() {
    let fragment = r#"<pre><code class="language-alias"><span class="local-keyword">return</span> &lt;x&gt;</code></pre><p><input type="checkbox" checked> <img alt="diagram" src="memory:asset"></p>"#;
    let doc = render_fragment(&units(fragment));
    let DocNode::Group(_, blocks) = doc else {
        panic!()
    };
    assert!(
        matches!(&blocks[1],DocNode::Group(DocRole::Paragraph,n) if matches!(n.first(),Some(DocNode::Checkbox(true))))
    );
    let DocNode::Group(DocRole::Pre { .. }, code) = &blocks[0] else {
        panic!()
    };
    let DocNode::Group(DocRole::Span { classes }, spans) = &code[0] else {
        panic!()
    };
    assert_eq!(classes.as_slice(), ["language-alias"]);
    assert!(
        matches!(&spans[0],DocNode::Group(DocRole::Span{classes},_) if classes.as_slice()==["local-keyword"])
    );
    assert_eq!(
        blocks[0]
            .runs()
            .into_iter()
            .map(|r| r.text)
            .collect::<String>(),
        "return <x>"
    );
}

#[test]
fn public_position_conversion_uses_the_selected_snapshot_not_a_validated_edit_range() {
    let old = Text::from_units(&units("🦀a\nb")).unwrap();
    let now = Text::from_units(&units("x\n🦀a\nb")).unwrap();
    let embedded = Text::from_lines(&[&units("a\rb"), &units("c")]).unwrap();
    let pos = |doc, at| {
        let p = Position::at_utf16(doc, at).unwrap().unwrap();
        json!({"line":p.line,"character":p.character})
    };
    let offset = |doc, line, character| Position { line, character }.offset_utf16(doc);
    let values: Value = serde_json::from_str(pin("positions")["values"].get()).unwrap();
    assert_eq!(pos(&now, 2), values[0]);
    assert_eq!(pos(&old, 1), values[1]); // inside a surrogate pair
    assert_eq!(json!(offset(&now, 1, 1).unwrap()), values[2]);
    assert_eq!(json!(offset(&old, 0, 4).unwrap()), values[3]); // crosses the stored break
    assert!(Position::at_utf16(&old, 6).unwrap().is_none());
    assert!(offset(&old, 3, 0).is_err());
    assert_eq!(pos(&embedded, 2), values[7]);
}

#[test]
fn raw_plugin_coordinates_do_not_grant_wire_edit_positions() {
    use codemirror_state::utf16::numeric::LineQueryError;
    let doc = Text::from_units(&units("🦀a\nb")).unwrap();
    let raw = |line, character| RawPosition { line, character }.offset_utf16(&doc);
    let p = RawPosition::at_utf16(&doc, 3.5).unwrap();
    let values: Value = serde_json::from_str(pin("raw-positions")["values"].get()).unwrap();
    assert_eq!(Some(p.line), values[0]["line"].as_f64());
    assert_eq!(Some(p.character), values[0]["character"].as_f64());
    assert_eq!(raw(0.5, -5.25).ok(), values[1].as_f64());
    assert_eq!(raw(0., 4294967296.).ok(), values[2].as_f64());
    assert_eq!(
        RawPosition::at_utf16(&doc, -1.),
        Err(LineQueryError::RangeError)
    );
    assert_eq!(raw(-1., 0.), Err(LineQueryError::RangeError));
    let positions: Value = serde_json::from_str(pin("positions")["values"].get()).unwrap();
    assert_eq!(raw(0., -1.).ok(), positions[4].as_f64());
    for character in [json!(-1), json!(1.5), json!(2147483648_u64)] {
        assert!(Position::try_from(&json!({"line":0,"character":character})).is_err());
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires NODE set to a local Node executable"]
fn framed_cancellation_matches_identity_not_equality_and_does_not_settle() {
    use codemirror_lsp_client::transport::{Program, StdioTransport, TransportEvent};
    use std::{path::Path, sync::Arc, time::Duration};
    let node = std::fs::canonicalize(std::env::var_os("NODE").unwrap()).unwrap();
    let peer = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/public_plugin_peer.mjs");
    let mut t = StdioTransport::spawn(&Program::new(node).arg(peer)).unwrap();
    let wait = Duration::from_secs(5);
    let shared = Arc::new(json!({"v":1}));
    let equal = Arc::new((*shared).clone());
    t.initialize(Default::default(), wait).unwrap();
    t.cancel_request(&shared).unwrap(); // no admitted request
    assert!(matches!(
        t.next_event(wait).unwrap(),
        Some(TransportEvent::Initialized)
    ));
    let ids = [&shared, &shared, &equal].map(|params| {
        t.request_with_params("test/local", params.clone(), wait)
            .unwrap()
    });
    t.cancel_request(&Arc::new((*shared).clone())).unwrap();
    t.cancel_request(&shared).unwrap();
    t.cancel_request(&shared).unwrap();
    t.cancel_request(&equal).unwrap();
    let results: Vec<Value> = serde_json::from_str(pin("cancel")["results"].get()).unwrap();
    for i in [0, 2, 1] {
        let Some(TransportEvent::Resolution(reply)) = t.next_event(wait).unwrap() else {
            panic!("missing reply {i}");
        };
        assert!(reply.cancel_requested);
        assert_eq!(reply.id, ids[i]);
        assert_eq!(reply.outcome.unwrap(), results[i]);
        if i == 0 {
            t.cancel_request(&shared).unwrap();
        }
    }
    t.cancel_request(&shared).unwrap();
    t.cancel_request(&equal).unwrap();
    assert!(t.shutdown(wait).unwrap().success());
}
