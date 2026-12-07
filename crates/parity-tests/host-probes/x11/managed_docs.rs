use codemirror_rs::lsp::{
    documentation::{DocInput, DocNode, DocRole, DocRun, HtmlRenderer, completion_info},
    signature::Utf16SignatureEffect,
    utf16_session::SessionOverlay,
};
use codemirror_rs::{autocomplete::utf16::ViewCompletions, utf16::view::EditorView};
use gpui::{TextRun, rgb};

fn text(units: &[u16]) -> DocNode {
    DocNode::text(String::from_utf16_lossy(units))
}
struct Review;
impl HtmlRenderer for Review {
    fn markdown(&mut self, _: &[u16]) -> Vec<u16> {
        unreachable!("Markdown uses the default layout")
    }
    fn sanitize_html(&mut self, html: Vec<u16>) -> Vec<u16> {
        assert!(html.into_iter().eq("preview &lt;&amp;>".encode_utf16()));
        "<p><span class=\"local-review\">Host</span> <strong><a href=\"memory:review\">preview</a></strong></p>"
            .encode_utf16()
            .collect()
    }
}
fn render(doc: DocInput<'_>) -> DocNode {
    doc.document_with_language(Some("text"), |tag| {
        (tag == Some("local-python")).then(|| "python".to_owned())
    })
}
pub fn rows(overlay: Option<&SessionOverlay>, view: &EditorView) -> Vec<DocNode> {
    match overlay {
        Some(SessionOverlay::Hover(Some(h))) => {
            h.contents.iter().map(|d| render(d.input())).collect()
        }
        Some(SessionOverlay::Signature(Utf16SignatureEffect::Show(s))) => {
            let label = &s.signature().label;
            let line = if let Some(span) = s.parameter_span() {
                let mut active = text(&label[span.clone()]);
                if let DocNode::Text(r) = &mut active {
                    r.style.strong = true;
                }
                DocNode::Group(
                    DocRole::Flow,
                    vec![text(&label[..span.start]), active, text(&label[span.end..])],
                )
            } else {
                text(label)
            };
            std::iter::once(line)
                .chain(s.documentation().map(|d| render(d.input())))
                .collect()
        }
        None => {
            let driver = ViewCompletions::get(view).unwrap();
            let rows = driver.session.displayed_rows();
            let info = driver
                .session
                .ready()
                .and_then(|s| s.selected_index())
                .and_then(|i| rows.get(i))
                .and_then(|r| completion_info(&r.item))
                .map(|doc| match doc {
                    DocInput::PlainText(_) => doc.document_with_host(&mut Review),
                    other => render(other),
                });
            rows.iter()
                .map(|r| text(r.item.display_label.as_deref().unwrap_or(&r.item.label)))
                .chain(info)
                .collect()
        }
        _ => vec![],
    }
}

pub fn styles(r: &DocRun, classes: &[String]) -> Vec<TextRun> {
    let mut base = codemirror_native_lsp_docs::text_style(r);
    if classes
        .iter()
        .any(|s| s == "cm-lsp-completion-documentation")
        && classes.iter().any(|s| s == "local-review")
    {
        base.color = rgb(0x783571).into();
    }
    if r.code_language.as_deref() != Some("python") {
        return vec![base];
    }
    let doc =
        codemirror_rs::language::python::PythonDocument::parse(codemirror_rs::Text::new(&r.text));
    let mut styles = Vec::new();
    let mut at = 0;
    for span in doc
        .highlights(0..r.text.len())
        .unwrap()
        .filter(|s| s.tags.iter().any(|t| t.name() == "controlKeyword"))
    {
        if at < span.range.start {
            styles.push(TextRun {
                len: span.range.start - at,
                ..base.clone()
            });
        }
        styles.push(TextRun {
            len: span.range.len(),
            color: rgb(0x256c31).into(),
            ..base.clone()
        });
        at = span.range.end;
    }
    if at < r.text.len() {
        styles.push(TextRun {
            len: r.text.len() - at,
            ..base
        });
    }
    styles
}
pub fn tasks(n: &DocNode, checks: &mut Vec<String>) {
    match n {
        DocNode::Checkbox(b) => checks.push(b.to_string()),
        DocNode::Group(_, children) => {
            for c in children {
                tasks(c, checks);
            }
        }
        _ => (),
    }
}
