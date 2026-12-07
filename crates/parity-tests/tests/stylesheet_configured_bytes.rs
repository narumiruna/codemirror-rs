use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        css::{CssPropertySnapshot, CssTop},
        html::{HtmlBase, HtmlMountParser},
        sass::SassDialect,
    },
    language_data::{
        NativeLanguage, StylesheetCompletionSource, angular_with_html_base,
        attached_language_snapshot, html_with_base, vue_with_html_base,
    },
};
use serde_json::{Value, json};

// Convert pinned UTF-16 positions with one LF per break to stored UTF-8 bytes
// with CRLF. A query may not split a scalar or the CRLF pair.
fn byte(doc: &str, pos: &Value) -> usize {
    let mut units = pos.as_u64().unwrap() as usize;
    let mut offset = 0;
    while units != 0 {
        if doc[offset..].starts_with("\r\n") {
            units -= 1;
            offset += 2;
        } else {
            let ch = doc[offset..].chars().next().unwrap();
            units -= ch.len_utf16();
            offset += ch.len_utf8();
        }
    }
    offset
}

#[test]
fn configured_style_bodies_route_completion_and_layout_in_original_bytes() {
    for line in include_str!("../../languages/tests/fixtures/stylesheet_mount_edits.jsonl").lines()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let host = row["host"].as_str().unwrap();
        let dialect = row["dialect"].as_str().unwrap();
        if host == "markdown" || dialect == "css-alt" {
            continue;
        }
        let (parser, language) = match dialect {
            "css" => (HtmlMountParser::css(CssTop::Sheet), NativeLanguage::Css),
            "less" => (HtmlMountParser::less(), NativeLanguage::Less),
            _ => {
                let d = if dialect == "sass" {
                    SassDialect::Indented
                } else {
                    SassDialect::Scss
                };
                (HtmlMountParser::sass(d), NativeLanguage::Sass(d))
            }
        };
        let base = HtmlBase::default().with_body("style", |_| true, parser);
        let support = match host {
            "html" => html_with_base(base),
            "angular" => angular_with_html_base(base),
            "vue" => vue_with_html_base(base),
            _ => unreachable!(),
        };
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let input = lines
            .iter()
            .map(|s| String::from_utf16(s).unwrap())
            .collect::<Vec<_>>()
            .join("\r\n");
        let ext = Extension::group([
            support,
            language.stylesheet_support_extension().unwrap(),
            CssPropertySnapshot::from_style_keys(["height", "width"]).extension(),
        ]);
        let initial = EditorState::with_extensions(&input, ext).unwrap();
        let at = byte(&input, &row["at"]);
        let mut changed = initial.clone();
        changed
            .update(Transaction::new(
                ChangeSet::single(Change::new(at..at + 2, "")).unwrap(),
            ))
            .unwrap();
        let mut fixed = changed.clone();
        fixed
            .update(Transaction::new(
                ChangeSet::single(Change::new(at..at, "))")).unwrap(),
            ))
            .unwrap();
        for (state, expected) in [
            (&initial, &row["before"]),
            (&changed, &row["after"]),
            (&fixed, &row["before"]),
        ] {
            let doc = state.text().as_str();
            let snapshot = attached_language_snapshot(state).unwrap();
            use codemirror_rs::language_data::NativeSyntax;
            let html = match snapshot.syntax() {
                NativeSyntax::Html(doc) => doc,
                NativeSyntax::Angular(doc) => doc.html(),
                NativeSyntax::Vue(doc) => doc.host(),
                _ => unreachable!(),
            };
            let [mount] = html.mounts() else {
                panic!("expected one stylesheet")
            };
            let start = mount.range().start;
            macro_rules! nodes {
                ($doc:expr,$name:expr) => {
                    $doc.nodes()
                        .map(|n| {
                            let r = n.range();
                            json!([
                                std::iter::successors(n.parent(), |p| p.parent()).count(),
                                ($name)(n),
                                start + r.start,
                                start + r.end
                            ])
                        })
                        .collect::<Vec<_>>()
                };
            }
            let named = match mount.stylesheet_syntax().unwrap() {
                NativeSyntax::Css(doc) => {
                    nodes!(doc, |n: codemirror_rs::language::css::CssNode| n
                        .kind()
                        .name())
                }
                NativeSyntax::Less(doc) => {
                    nodes!(doc, |n: codemirror_rs::language::less::LessNode| n
                        .kind()
                        .name())
                }
                NativeSyntax::Sass(doc) => {
                    nodes!(doc, codemirror_rs::language::sass::SassNode::name)
                }
                _ => unreachable!(),
            };
            let pinned: Vec<_> = expected["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| json!([n[0], n[2], byte(doc, &n[3]), byte(doc, &n[4])]))
                .collect();
            assert_eq!(named, pinned, "{host} {dialect} byte tree");
            for p in expected["probes"].as_array().unwrap() {
                let at = byte(doc, &p[0]);
                assert_eq!(
                    snapshot.language_at(at, Assoc::Before),
                    Some(language),
                    "{host} {dialect}"
                );
                let sources = state.language_data_at::<StylesheetCompletionSource>(
                    "autocomplete",
                    at,
                    Assoc::Before,
                );
                assert!(!sources.is_empty(), "{host} {dialect} data at {at}");
                let expected = (!p[2].is_null()).then(|| json!([byte(doc, &p[2][0]), p[2][1]]));
                for source in sources {
                    let got = source(state, at, false).map(|r| {
                        json!([
                            r.from,
                            r.options
                                .iter()
                                .map(|o| (&o.label, &o.kind))
                                .collect::<Vec<_>>()
                        ])
                    });
                    assert_eq!(got, expected, "{host} {dialect} at {at}");
                }
            }
            for line in expected["layout"].as_array().unwrap() {
                let from = byte(doc, &line[0]);
                let to = byte(doc, &line[1]);
                assert_eq!(
                    json!(snapshot.syntax().indentation(
                        from,
                        Default::default(),
                        Default::default()
                    )),
                    line[2],
                    "{host} {dialect} indentation at {from}"
                );
                let fold =
                    (!line[3].is_null()).then(|| byte(doc, &line[3][0])..byte(doc, &line[3][1]));
                assert_eq!(
                    snapshot.syntax().foldable(from, to),
                    fold,
                    "{host} {dialect} fold at {from}"
                );
            }
        }
    }
}
