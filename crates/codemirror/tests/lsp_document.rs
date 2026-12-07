//! Exercise the installed package API as a renderer would, without a workspace peer.
use codemirror_rs::lsp::documentation::{CellAlign, DocInput, DocNode, DocRole, HtmlRenderer};

#[test]
fn package_exposes_nested_layout_and_inert_host_links() {
    let source="> - [x] done\n>   - [ ] later\n\n| name | link |\n| :--- | ---: |\n| a | https://cm.invalid/r |".encode_utf16().collect::<Vec<_>>();
    let doc = DocInput::Markdown(&source).document();
    let DocNode::Group(DocRole::Flow, blocks) = doc else {
        panic!("no document")
    };
    let [
        DocNode::Group(DocRole::Quote, quote),
        DocNode::Group(DocRole::Table, rows),
    ] = &blocks[..]
    else {
        panic!("lost block layout")
    };
    let [DocNode::Group(DocRole::List { start: None }, items)] = &quote[..] else {
        panic!("no list")
    };
    let [DocNode::Group(DocRole::Item, body)] = &items[..] else {
        panic!("no parent item")
    };
    assert!(matches!(
        body.as_slice(),
        [
            DocNode::Checkbox(true),
            _,
            DocNode::Group(DocRole::List { .. }, _)
        ]
    ));
    let [_, DocNode::Group(DocRole::Row, cells)] = &rows[..] else {
        panic!("no table body")
    };
    let DocNode::Group(
        DocRole::Cell {
            header: false,
            align: CellAlign::Right,
        },
        content,
    ) = &cells[1]
    else {
        panic!("lost column")
    };
    assert!(
        matches!(&content[..],[DocNode::Group(DocRole::Link{href,..},_)] if href=="https://cm.invalid/r")
    );

    struct Local;
    impl HtmlRenderer for Local {
        fn markdown(&mut self, _: &[u16]) -> Vec<u16> {
            unreachable!()
        }
        fn sanitize_html(&mut self, fragment: Vec<u16>) -> Vec<u16> {
            assert_eq!(String::from_utf16_lossy(&fragment), "&lt;preview>");
            "<p><strong><a href='memory:review'>A &amp; B</a></strong></p>"
                .encode_utf16()
                .collect()
        }
    }
    let preview = DocInput::PlainText(&"<preview>".encode_utf16().collect::<Vec<_>>())
        .document_with_host(&mut Local);
    let runs = preview.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text, "A & B");
    assert!(runs[0].style.strong && runs[0].style.link);
}
