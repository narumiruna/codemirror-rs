use codemirror_languages::language::{
    ParseService, TemplateLayer, TemplateMixedError, TemplateMixedParser, TemplateMixedUnitWorker,
    UnitMountParser,
    angular::{angular_utf16_extension, angular_utf16_with_html_base},
    html::{HtmlRawBody, html_language},
    javascript::{JavascriptOptions, JavascriptTop, javascript_language},
    jinja::{jinja_language, jinja_utf16_extension},
    lezer::ParseError,
    liquid::{liquid_language, liquid_utf16_extension},
    php::{PhpTop, php_language},
    vue::{vue_utf16_extension, vue_utf16_with_html_base},
};
use codemirror_state::{
    self as byte,
    utf16::{self, EditorSelection, EditorState, Extension, TextInput},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn extension(kind: &str, mode: &str) -> Extension {
    let script = UnitMountParser::javascript(
        javascript_language(JavascriptOptions {
            typescript: true,
            jsx: false,
        }),
        JavascriptTop::Script,
    );
    let probe: Vec<_> = "probe".encode_utf16().collect();
    let ts: Vec<_> = "ts".encode_utf16().collect();
    let base = html_language()
        .with_stock_mounts()
        .with_raw_body_mount(
            HtmlRawBody::Script,
            move |attrs| attrs.get(probe.as_slice()) == Some(&ts.as_slice()),
            script.clone(),
        )
        .with_tag_mount("code".encode_utf16().collect(), |_| true, script.clone());
    let base = ["data-ts", "(click)", "@click"]
        .into_iter()
        .fold(base, |html, name| {
            html.with_attribute_mount(name.encode_utf16().collect(), None, script.clone())
        });
    let base = if mode == "strict" {
        let ts = javascript_language(JavascriptOptions {
            typescript: true,
            jsx: false,
        })
        .configure(Some(true), None);
        html_language().with_stock_mounts().with_raw_body_mount(
            HtmlRawBody::Script,
            |_| true,
            UnitMountParser::javascript(&ts, JavascriptTop::Script),
        )
    } else {
        base
    };
    match (kind, if mode == "strict" { "html" } else { mode }) {
        ("jinja", "stock") => jinja_utf16_extension(),
        ("liquid", "stock") => liquid_utf16_extension(),
        ("jinja", "html") => jinja_language().with_html_base(&base).utf16_extension(),
        ("liquid", "html") => liquid_language().with_html_base(&base).utf16_extension(),
        ("jinja", "js") => jinja_language().with_base_parser(script).utf16_extension(),
        ("liquid", "js") => liquid_language().with_base_parser(script).utf16_extension(),
        ("angular", "stock") => angular_utf16_extension(),
        ("vue", "stock") => vue_utf16_extension(),
        ("angular", "html") => angular_utf16_with_html_base(&base, Extension::default()),
        ("vue", "html") => vue_utf16_with_html_base(&base, Extension::default()),
        ("php" | "php-program", _) => {
            let php =
                php_language().configure((kind == "php-program").then_some(PhpTop::Program), None);
            match mode {
                "html" | "strict" => php.with_html_base(&base),
                "js" => php.with_base_parser(script),
                _ => php.with_stock_html_overlay(),
            }
            .utf16_extension()
        }
        _ => unreachable!(),
    }
}

// Compare the parent chain as well as the nodes. The HTML pass can finish
// script bodies before Angular/Vue visit earlier replacement anchors.
fn by_path(rows: &[Value]) -> BTreeMap<String, Value> {
    let mut paths: Vec<String> = Vec::new();
    let mut map = BTreeMap::new();
    for row in rows {
        let parent = row["parent"]
            .as_u64()
            .map_or("", |i| paths[i as usize].as_str());
        let path = format!("{parent}/{}:{}", row["at"], row["rows"][0][0]);
        paths.push(path.clone());
        assert!(
            map.insert(
                path,
                json!([row["rows"], row["anchor"], row["overlay"], row["included"]])
            )
            .is_none()
        );
    }
    map
}

fn check(layers: &[TemplateLayer], expected: &Value, unit: impl Fn(usize) -> usize, case: &str) {
    let bounds = |r: &std::ops::Range<usize>| [unit(r.start), unit(r.end)];
    let mut rows = Vec::new();
    for layer in layers {
        let at = layer
            .overlay
            .as_ref()
            .map_or(layer.anchor.start, |r| r[0].start);
        let base = layer.included[0].start;
        let local = |u| unit(base + u) - unit(base);
        let mut nodes = vec![];
        let mut stack = vec![layer.tree.root()];
        while let Some(n) = stack.pop() {
            nodes.push(json!([
                n.name(),
                local(n.range().start),
                local(n.range().end)
            ]));
            stack.extend(n.children().rev());
        }
        rows.push(json!({
            "parent": layer.parent, "at": unit(at), "rows": nodes, "anchor": bounds(&layer.anchor),
            "included": layer.included.iter().map(bounds).collect::<Vec<_>>(),
            "overlay": layer.overlay.as_ref().map(|rs| rs.iter().map(bounds).collect::<Vec<_>>())
        }));
    }
    let actual = by_path(&rows);
    let expected = by_path(expected.as_array().unwrap());
    assert_eq!(
        actual.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>(),
        "{case}"
    );
    for (path, value) in actual {
        assert_eq!(value, expected[&path], "{case} {path}");
    }
}

fn records() -> impl Iterator<Item = (Value, String)> {
    include_str!("fixtures/template_mixed_workers.jsonl")
        .lines()
        .map(|line| {
            let r: Value = serde_json::from_str(line).unwrap();
            let doc = format!(
                "{}{}{}",
                r["head"].as_str().unwrap(),
                ".".repeat(r["pad"].as_u64().unwrap() as usize),
                r["tail"].as_str().unwrap()
            );
            (r, doc)
        })
}

fn installed(source: &[u16], kind: &str, mode: &str) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(source),
        EditorSelection::single(0, 0),
        extension(kind, mode),
    )
    .unwrap()
}

fn layers_at(
    worker: &mut TemplateMixedUnitWorker,
    state: &EditorState,
    cut: usize,
) -> Vec<TemplateLayer> {
    assert!(worker.advance(state, cut, 0).unwrap().is_none());
    (0..500)
        .find_map(|_| worker.advance(state, cut, 1).unwrap())
        .expect("mixed job must reach cutoff")
}

#[test]
fn mount_scan_does_not_enter_an_anchor_at_the_stop() {
    for (r, mut doc) in records().filter(|(r, _)| r.get("edge").is_some()) {
        doc.insert_str(
            r["head"].as_str().unwrap().len(),
            &".".repeat(r["edge"]["extra"].as_u64().unwrap() as usize),
        );
        let state = installed(
            &doc.encode_utf16().collect::<Vec<_>>(),
            r["kind"].as_str().unwrap(),
            r["mode"].as_str().unwrap(),
        );
        let mut actual: Vec<_> = layers_at(&mut TemplateMixedUnitWorker::default(), &state, 3000)
            .iter()
            .map(|l| {
                (
                    l.tree.root().name().to_owned(),
                    l.anchor.start,
                    l.anchor.end,
                )
            })
            .collect();
        let mut expected: Vec<(String, usize, usize)> =
            serde_json::from_value(r["edge"]["layers"].clone()).unwrap();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected, "{} {}", r["kind"], r["mode"]);
    }
}

#[test]
fn strict_child_errors_keep_the_prefix_and_report_document_offsets() {
    for (r, doc) in records().filter(|(r, _)| r["strictError"].is_number()) {
        let source: Vec<_> = doc.encode_utf16().collect();
        let state = installed(&source, r["kind"].as_str().unwrap(), "strict");
        let parser = TemplateMixedParser::from_state_utf16(&state)
            .unwrap()
            .unwrap();
        let mut raw = doc.replace('\n', "\r\n");
        let pos = raw.find("2; call").unwrap();
        raw.remove(pos);
        let unit: Vec<_> = raw.replace("\r\n", "\n").encode_utf16().collect();
        let expected = r["strictError"].as_u64().unwrap() as usize;
        let mut job = parser.start_utf16(unit.clone(), unit.len());
        let mut result = Ok(None);
        for _ in 0..500 {
            result = job.advance(1);
            if !matches!(result, Ok(None)) {
                break;
            }
        }
        assert!(
            matches!(result,Err(TemplateMixedError::Parse(ParseError::UnexpectedToken {offset,..})) if offset==expected),
            "{result:?}"
        );
        assert!(job.advance(1).unwrap().is_none());
        let offsets = codemirror_languages::language::line_projection::EditorOffsets::new(&raw);
        let state = byte::EditorState::new(&raw);
        let mut bytes = ParseService::new(state.text().clone(), parser.byte_job(&state).unwrap());
        let prefix = offsets.source(3000);
        assert!(bytes.ensure(prefix, 500).unwrap().is_some());
        let error = bytes.ensure(raw.len(), 500).unwrap_err();
        assert!(
            matches!(error,TemplateMixedError::Parse(ParseError::UnexpectedToken {offset,..}) if offset==offsets.source(expected)),
            "{error:?}"
        );
        assert!(bytes.available(prefix));
        assert!(!bytes.available(raw.len()));
    }
}

#[test]
fn selection_keeps_live_child_work_but_reconfiguration_drops_it() {
    let doc: Vec<_> = "{{x}}let x = 1;".encode_utf16().collect();
    let slot = utf16::Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        slot.of(jinja_language()
            .with_base_parser(UnitMountParser::javascript(
                javascript_language(Default::default()),
                JavascriptTop::Script,
            ))
            .utf16_extension()),
    )
    .unwrap();
    let mut worker = TemplateMixedUnitWorker::default();
    assert!(
        worker
            .advance(&state, doc.len(), usize::MAX)
            .unwrap()
            .is_none()
    );
    let unchanged = utf16::ChangeSet::of(doc.len(), []).unwrap();
    let moved = state
        .update(&unchanged, Some(EditorSelection::single(2, 2)))
        .unwrap()
        .state;
    let ready = worker
        .advance(&moved, doc.len(), usize::MAX)
        .unwrap()
        .unwrap();
    assert_eq!(ready.len(), 2);
    assert_eq!(ready[1].tree.root().name(), "Script");
    // Leave another child pending, then switch to the unmounted grammar.
    assert!(
        worker
            .advance(&moved, doc.len() - 1, usize::MAX)
            .unwrap()
            .is_none()
    );
    let mut plan = utf16::TransactionPlan::new(unchanged);
    plan.effects
        .push(slot.reconfigure(jinja_language().utf16_extension()));
    let bare = plan.apply(&moved).unwrap().state;
    let ready = worker
        .advance(&bare, doc.len() - 1, usize::MAX)
        .unwrap()
        .unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].parent, None);
}

#[test]
fn byte_line_policy_selects_the_configured_html_route() {
    let html = html_language().with_raw_body_mount(
        HtmlRawBody::Script,
        |attrs| attrs.values().any(|&v| v == [120, 13, 121]),
        UnitMountParser::javascript(
            javascript_language(Default::default()),
            JavascriptTop::Script,
        ),
    );
    let parser = jinja_language().with_html_base(&html).mixed_parser();
    let doc = "{{x}}<script probe='x\ry'>f()</script>\r\nend";
    for (extension, expected) in [
        (byte::Extension::default(), false),
        (byte::LINE_SEPARATOR.of("\n".into()), true),
    ] {
        let state = byte::EditorState::with_extensions(doc, extension).unwrap();
        let mut service = ParseService::new(state.text().clone(), parser.byte_job(&state).unwrap());
        let lf = doc.find('\n').unwrap();
        assert_eq!(
            service.ensure(lf, 500).unwrap().unwrap().parsed_to(),
            lf + usize::from(!expected)
        );
        let tree = service.ensure(doc.len(), 500).unwrap().unwrap();
        assert_eq!(
            tree.tree().iter().any(|l| l.tree.root().name() == "Script"),
            expected
        );
    }
}

#[test]
fn synchronous_callback_has_no_implicit_eof_fallback() {
    let parser = liquid_language()
        .with_base_parser(UnitMountParser::new(|_, _| {
            panic!("an opaque callback cannot honor a round budget")
        }))
        .mixed_parser();
    let mut job = parser.start_utf16("{{x}}let value = 2;".encode_utf16().collect(), 10);
    assert!(job.advance(usize::MAX).unwrap().is_none());
    assert!(matches!(
        job.advance(1),
        Err(TemplateMixedError::SynchronousMount { at: 5 })
    ));
}

#[test]
fn mounted_disjoint_input_preserves_surrogate_units() {
    for (r, doc) in records().filter(|(r, _)| !r["lone"].as_array().unwrap().is_empty()) {
        let mut source: Vec<_> = doc.encode_utf16().collect();
        for (at, u) in r["lone"].as_array().unwrap().iter().zip([0xd800, 0xdfff]) {
            source[at.as_u64().unwrap() as usize] = u;
        }
        let kind = r["kind"].as_str().unwrap();
        let state = installed(&source, kind, r["mode"].as_str().unwrap());
        let layers = layers_at(&mut TemplateMixedUnitWorker::default(), &state, 3000);
        check(
            &layers,
            r.get("loneTree").unwrap_or(&r["initial"]),
            |u| u,
            kind,
        );
    }
}

#[test]
fn installed_mixed_workers_match_viewport_edit_and_eof() {
    for (r, doc) in records() {
        let kind = r["kind"].as_str().unwrap();
        let mode = r["mode"].as_str().unwrap();
        let source: Vec<_> = doc.encode_utf16().collect();
        let s = installed(&source, kind, mode);
        let edits = r["changes"].as_array().unwrap().iter().map(|c| {
            (
                c["from"].as_u64().unwrap() as usize..c["to"].as_u64().unwrap() as usize,
                c["insert"].as_str().unwrap(),
            )
        });
        let changes = utf16::ChangeSet::of(
            source.len(),
            edits.clone().map(|(r, s)| {
                utf16::Change::new(
                    r,
                    utf16::Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap(),
                )
            }),
        )
        .unwrap();
        let edited = s.update(&changes, None).unwrap().state;
        let parser = TemplateMixedParser::from_state_utf16(&s).unwrap().unwrap();
        let raw = doc.replace('\n', "\r\n");
        let offsets = codemirror_languages::language::line_projection::EditorOffsets::new(&raw);
        let mut native = byte::EditorState::new(&raw);
        let mut bytes = ParseService::new(native.text().clone(), parser.byte_job(&native).unwrap());
        let stop = r["stop"].as_u64().unwrap() as usize;
        let mut worker = TemplateMixedUnitWorker::default();
        for (state, cut, key) in [
            (&s, 3000, "initial"),
            (&edited, stop, "changed"),
            (&edited, source.len(), "full"),
        ] {
            let case = format!("{kind} {mode} {key}");
            if key == "changed" {
                // Same target, different revision. Interrupt the first child of
                // the OLD document, then continue with the accepted edit.
                assert!(worker.advance(&s, cut, usize::MAX).unwrap().is_none());
                assert!(worker.advance(&s, cut, 1).unwrap().is_none());
            }
            let layers = layers_at(&mut worker, state, cut);
            check(&layers, &r[key], |u| u, &case);
            if key == "changed" {
                // Interrupt an EOF job before accepting the edit. It must not
                // publish children from the previous revision.
                assert!(bytes.ensure(raw.len(), 1).unwrap().is_none());
                let transaction = byte::Transaction::new(
                    byte::ChangeSet::new(
                        edits
                            .clone()
                            .map(|(r, s)| {
                                byte::Change::new(offsets.source(r.start)..offsets.source(r.end), s)
                            })
                            .collect(),
                    )
                    .unwrap(),
                );
                native.update(transaction.clone()).unwrap();
                bytes.apply_changes(transaction.changes()).unwrap();
                assert_eq!(native.text(), bytes.text());
                assert!(bytes.syntax_tree().is_none());
            }
            let at = offsets.source(cut);
            bytes.set_viewport(0..at).unwrap();
            bytes.work(1).unwrap();
            assert!(!bytes.available(at));
            let snapshot = bytes.ensure(at, 500).unwrap().unwrap();
            assert_eq!(snapshot.parsed_to(), at);
            check(snapshot.tree(), &r[key], |b| offsets.editor(b), &case);
        }
    }
}
