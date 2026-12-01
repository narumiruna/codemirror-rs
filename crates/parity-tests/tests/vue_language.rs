//! Reference output from @codemirror/lang-vue 0.1.3 with the pinned dependencies.

use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings, TagModifier,
        html::{HtmlEmbeddedDocument, HtmlEmbeddedLanguage, HtmlNodeKind},
        vue::{VueDocument, VueExpressionKind},
    },
};
use serde_json::{Value, json};

fn highlights(doc: &VueDocument, range: Range<usize>) -> Vec<(&str, String)> {
    doc.highlights(range)
        .unwrap()
        .map(|span| {
            (
                doc.text().slice(span.range).unwrap(),
                span.tags
                    .iter()
                    .map(|tag| tag.name())
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        })
        .collect()
}

#[test]
fn highlights_vue_template_and_routes_expressions() {
    let source = "<template>\r\n  🦀 <Comp v-if=\"é\" /> {{ É }}\r\n</template>";
    let doc = VueDocument::parse(Text::new(source));
    assert_eq!(doc.text().as_str(), source);
    assert_eq!(
        highlights(&doc, 0..source.len()),
        [
            ("<", "angleBracket"),
            ("template", "tagName"),
            (">", "angleBracket"),
            ("\r\n  🦀 ", "content"),
            ("<", "angleBracket"),
            ("Comp", "tagName"),
            ("v-if", "keyword"),
            ("=", "definitionOperator"),
            ("\"", "attributeValue"),
            ("é", "variableName"),
            ("\"", "attributeValue"),
            ("/>", "angleBracket"),
            (" ", "content"),
            ("É", "variableName"),
            ("}}", "brace"),
            ("\r\n", "content"),
            ("</", "angleBracket"),
            ("template", "tagName"),
            (">", "angleBracket"),
        ]
        .map(|(text, tag)| (text, tag.to_owned()))
    );
    assert_eq!(
        doc.expressions()
            .iter()
            .map(|mount| (
                mount.kind(),
                mount.range(),
                mount.document().text().as_str()
            ))
            .collect::<Vec<_>>(),
        [
            (VueExpressionKind::Directive, 31..33, "é"),
            (VueExpressionKind::Interpolation, 40..44, " É "),
        ]
    );
    assert_eq!(
        highlights(&doc, 30..33),
        [
            ("\"", "attributeValue".into()),
            ("é", "variableName".into())
        ]
    );
    assert!(doc.highlights(32..33).is_none());
    assert!(doc.highlights(33..source.len() + 1).is_none());
    assert!(highlights(&doc, 31..31).is_empty());
    assert!(doc.host().nodes().any(|node| {
        node.kind() == HtmlNodeKind::SelfClosingTag
            && doc.text().slice(node.range()) == Some("<Comp v-if=\"é\" />")
    }));
}

#[test]
fn routes_blocks_to_html_native_children() {
    let source = "<template>\n  <Panel />\n</template>\n<script setup lang=\"ts\">\nconst x: number = 2\n</script>\n<style scoped>\n.p {\ncolor: red;\n}\n</style>";
    let doc = VueDocument::parse(Text::new(source));
    let mounts = doc.host().mounts();
    assert_eq!(mounts.len(), 2);
    assert_eq!(mounts[0].language(), HtmlEmbeddedLanguage::TypeScript);
    let HtmlEmbeddedDocument::Javascript(script) = mounts[0].document() else {
        panic!("expected the JavaScript child tree");
    };
    assert_eq!(script.text().as_str(), "\nconst x: number = 2\n");
    assert!(!script.is_recovered());
    assert_eq!(mounts[1].language(), HtmlEmbeddedLanguage::Css);
    let HtmlEmbeddedDocument::Css(style) = mounts[1].document() else {
        panic!("expected the CSS child tree");
    };
    assert_eq!(style.text().as_str(), "\n.p {\ncolor: red;\n}\n");
    let spans = highlights(&doc, 0..source.len());
    assert!(spans.contains(&("number", "typeName".into())));
    assert!(spans.contains(&("color", "propertyName".into())));
    for (open, close) in [
        ("<template>", "</template>"),
        ("<script setup lang=\"ts\">", "</script>"),
        ("<style scoped>", "</style>"),
    ] {
        let start = source.find(open).unwrap();
        let end = start + open.len();
        assert_eq!(
            doc.foldable(start, end),
            Some(end..source.find(close).unwrap())
        );
    }
    let css = source.find(".p {").unwrap();
    let from = css + ".p {".len();
    assert_eq!(
        doc.foldable(css, from),
        Some(from..source.find('}').unwrap())
    );
    let settings = StreamSettings::default();
    let indent = |line| {
        doc.indentation(
            source.find(line).unwrap(),
            settings,
            IndentOptions::default(),
        )
    };
    assert_eq!(indent("  <Panel />"), Some(2));
    assert_eq!(indent("const x"), Some(2));
    assert_eq!(indent(".p {"), Some(2));
    assert_eq!(indent("color: red;"), Some(2));
    assert_eq!(indent("}"), Some(0));
    assert_eq!(indent("</style>"), Some(0));
}

#[test]
fn parses_directives_as_javascript_single_expressions() {
    let source = r#"<Widget v-model.trim="model" v-bind:key='row.id' :style="{color: color}" @click="x++; y()" v-for="(x, i) in list" v-if=ok :[slot]="x" #[name]="y" v-slot="{ foo }" />"#;
    let doc = VueDocument::parse(Text::new(source));
    assert_eq!(
        doc.expressions()
            .iter()
            .map(|mount| mount.document().text().as_str())
            .collect::<Vec<_>>(),
        [
            "model",
            "row.id",
            "{color: color}",
            "x++; y()",
            "(x, i) in list",
            "x",
            "{ foo }",
        ]
    );
    let expr = &doc.expressions()[2];
    let js = expr.document();
    assert!(!js.is_recovered());
    assert_eq!(js.root().kind().name(), "SingleExpression");
    assert_eq!(
        js.root().children().next().unwrap().kind().name(),
        "ObjectExpression"
    );
    let span = doc
        .highlights(expr.range())
        .unwrap()
        .find(|span| &source[span.range.clone()] == "color")
        .unwrap();
    assert_eq!(span.tags[0].name(), "propertyName");
    assert_eq!(span.tags[0].modifiers(), &[TagModifier::Definition]);
    let spans = highlights(&doc, 0..source.len());
    for (token, tag) in [
        ("v-model", "keyword"),
        ("trim", "variableName"),
        ("@", "punctuation"),
        ("click", "variableName"),
        ("in", "operatorKeyword"),
        ("ok", "attributeName"),
        ("slot", "variableName"),
        ("#[name]", "attributeName"),
    ] {
        assert!(spans.contains(&(token, tag.to_owned())));
    }
}

#[test]
fn folds_and_indents_through_vue_expressions() {
    let source = "<template>\n<Comp\n:prop=\"fn(\na,\nb\n)\"\n/>\n<div>\n{{ foo({\nx: 1\n}) }}\n</div>\n</template>\n<script lang=\"ts\">\nfunction f(): number {\nreturn 1\n}\n</script>";
    let doc = VueDocument::parse(Text::new(source));
    let starts = std::iter::once(0).chain(source.match_indices('\n').map(|(at, _)| at + 1));
    assert_eq!(
        starts
            .map(|at| doc.indentation(at, StreamSettings::default(), IndentOptions::default()))
            .collect::<Vec<_>>(),
        [0, 2, 2, 2, 2, 0, 2, 2, 2, 2, 0, 0, 0, 0, 2, 2, 0, 0].map(Some)
    );
    let expr_start = source.find("{{ foo({").unwrap();
    let expr_end = expr_start + "{{ foo({".len();
    assert_eq!(
        doc.foldable(expr_start, expr_end),
        Some(expr_end..source.find("}) }}").unwrap())
    );
    let js_start = source.find("function f").unwrap();
    let js_end = js_start + "function f(): number {".len();
    assert_eq!(
        doc.foldable(js_start, js_end),
        Some(js_end..source.find("}\n</script>").unwrap())
    );
}

#[test]
fn preserves_html_mount_boundaries_and_recovers_incomplete_vue_fragments() {
    let source = "<template>😀 {{ x &amp; y }} - {{ a < b }} - {{}} - {{ foo\n}} {{ broken</template><br>{{ good }}";
    let doc = VueDocument::parse(Text::new(source));
    assert_eq!(
        doc.expressions()
            .iter()
            .map(|expr| expr.document().text().as_str())
            .collect::<Vec<_>>(),
        [" x ", " a ", " foo\n", " broken", " good "]
    );
    let spans = highlights(&doc, 0..source.len());
    assert!(spans.contains(&("&amp;", "character".into())));
    assert!(!spans.iter().any(|&(token, _)| token == "{{"));
    assert_eq!(
        spans
            .iter()
            .filter(|(token, tag)| *token == "}}" && tag == "brace")
            .count(),
        3
    );

    let malformed = [
        "",
        "<",
        "<<a v-未知='😀",
        "{{🔥",
        "{{ odd }",
        "{{{{{{",
        "<x :é=火>foo</",
        "<x :é=\"🔥\r\n更多",
        "<C :[bad]=\"unclosed",
        r#"<C :x='' @="" />"#,
    ];
    for source in malformed.into_iter().map(str::to_owned).chain([
        "{{x}} ".repeat(4_096) + "{{unterminated 🦀",
        "<C :[x.foo]=\"v\" />".repeat(4_096),
    ]) {
        let doc = VueDocument::parse(Text::new(&source));
        let mut end = 0;
        for span in doc.highlights(0..source.len()).unwrap() {
            assert!(span.range.start >= end && !span.range.is_empty());
            assert!(source.get(span.range.clone()).is_some());
            end = span.range.end;
        }
        for mount in doc.expressions() {
            assert_eq!(
                source.get(mount.range()),
                Some(mount.document().text().as_str())
            );
        }
    }
}

#[test]
fn recovers_directive_attributes_like_pinned_vue() {
    for line in include_str!("fixtures/vue_recovery.jsonl").lines().skip(1) {
        let case: Value = serde_json::from_str(line).unwrap();
        let doc = VueDocument::parse(Text::new(case["source"].as_str().unwrap()));
        check_recovery(&doc, &case);
        if let Some(edit) = case.get("edit") {
            let original = VueDocument::parse(Text::new(edit["before"].as_str().unwrap()));
            let from = edit["from"].as_u64().unwrap().try_into().unwrap();
            let to = edit["to"].as_u64().unwrap().try_into().unwrap();
            let insert = edit["insert"].as_str().unwrap();
            assert!(
                original
                    .expressions()
                    .iter()
                    .any(|expr| expr.range() == (from + 1..to - 1))
            );
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            check_recovery(&original.reparse(&changes).unwrap(), &case);
        }
    }
}

#[test]
fn extra_equals_edit_preserves_vue_text_and_interpolation() {
    let cases: Vec<Value> = include_str!("fixtures/vue_recovery.jsonl")
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let find = |name: &str| cases.iter().find(|row| row["name"] == name).unwrap();
    for (before, broken, removed) in [
        (
            "missing value before the tag end",
            "extra equals before tag end",
            " ",
        ),
        (
            "final quoted directive value",
            "extra equals before a quoted directive value",
            "",
        ),
    ] {
        let before = find(before);
        let source = before["source"].as_str().unwrap();
        let doc = VueDocument::parse(Text::new(source));
        let at = source.find('=').unwrap() + 1;
        let inserted = ChangeSet::single(Change::new(at..at + removed.len(), "=")).unwrap();
        let changed = doc.reparse(&inserted).unwrap();
        check_recovery(&changed, find(broken));
        let restored = ChangeSet::single(Change::new(at..at + 1, removed)).unwrap();
        check_recovery(&changed.reparse(&restored).unwrap(), before);
        check_recovery(&doc, before);
    }
}

fn check_recovery(doc: &VueDocument, case: &Value) {
    let name = case["name"].as_str().unwrap();
    let source = case["source"].as_str().unwrap();
    assert_eq!(doc.text().as_str(), source);
    let expressions: Vec<_> = doc
        .expressions()
        .iter()
        .map(|expr| {
            let range = expr.range();
            assert_eq!(
                source.get(range.clone()),
                Some(expr.document().text().as_str())
            );
            assert_eq!(expr.document().root().kind().name(), "SingleExpression");
            json!([range.start, range.end, format!("{:?}", expr.kind())])
        })
        .collect();
    assert_eq!(json!(expressions), case["expressions"], "{name}");

    if let Some(host) = case.get("host") {
        let nodes: Vec<_> = doc
            .host()
            .nodes()
            .map(|node| {
                let span = node.range();
                json!([node.kind().name(), span.start, span.end])
            })
            .collect();
        assert_eq!(&json!(nodes), host, "{name}: host");
    }
    let full = recovery_highlights(doc, 0..source.len());
    assert_eq!(json!(full), case["highlights"], "{name}");
    for expr in doc.expressions() {
        let range = expr.range();
        let clipped: Vec<_> = full
            .iter()
            .filter_map(|(start, end, tag)| {
                let start = range.start.max(*start);
                let end = range.end.min(*end);
                (start < end).then(|| (start, end, tag.clone()))
            })
            .collect();
        assert_eq!(recovery_highlights(doc, range), clipped, "{name}");
    }
    if let Some((start, _)) = source.char_indices().find(|(_, ch)| !ch.is_ascii()) {
        assert!(doc.highlights(start + 1..start + 2).is_none(), "{name}");
    }
}

fn recovery_highlights(doc: &VueDocument, range: Range<usize>) -> Vec<(usize, usize, String)> {
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for span in doc.highlights(range.clone()).unwrap() {
        assert!(range.start <= span.range.start && span.range.end <= range.end);
        assert!(!span.range.is_empty() && doc.text().slice(span.range.clone()).is_some());
        let tags = span
            .tags
            .iter()
            .map(|tag| {
                let mut name = tag.name().to_owned();
                for modifier in tag.modifiers() {
                    name.push('.');
                    name.push_str(&format!("{modifier:?}").to_ascii_lowercase());
                }
                name
            })
            .collect::<Vec<_>>()
            .join("+");
        if let Some((_, end, previous)) = runs.last_mut() {
            assert!(*end <= span.range.start);
            if *end == span.range.start && *previous == tags {
                *end = span.range.end;
                continue;
            }
        }
        runs.push((span.range.start, span.range.end, tags));
    }
    runs
}
