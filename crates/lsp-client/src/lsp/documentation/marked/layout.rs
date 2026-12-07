//! Project the same admitted blocks as the HTML renderer, without parsing peer
//! HTML or accepting image resources. Only locally generated inline tags become
//! roles. The host resolves code languages, not the lexer.
use super::{
    super::{DocNode, DocRole, DocRun, DocStyle, fragment::markdown_inline},
    *,
};

pub(in super::super) fn document(
    input: &[u16],
    mut lookup: impl FnMut(Option<&str>) -> Option<String>,
) -> DocNode {
    let Ok((blocks, inline)) = parse(input, Output::NativeLayout) else {
        return DocNode::text(String::from_utf16_lossy(input));
    };
    DocNode::Group(DocRole::Flow, nodes(&blocks, &inline, true, &mut lookup))
}
fn nodes(
    blocks: &[Block],
    inline: &[U],
    top: bool,
    lookup: &mut impl FnMut(Option<&str>) -> Option<String>,
) -> Vec<DocNode> {
    let mut out = Vec::new();
    let line = |index: usize, strong: bool| {
        markdown_inline(
            &inline[index],
            DocStyle {
                strong,
                ..Default::default()
            },
        )
    };
    for block in blocks {
        out.push(match block {
            Block::Space(_) => continue,
            Block::Hr => DocNode::Rule,
            Block::Html(raw) => DocNode::text(String::from_utf16_lossy(raw)),
            Block::Code(info, text) => {
                let name = info.as_deref().map(String::from_utf16_lossy);
                let language = lookup(name.as_deref());
                let class = info
                    .as_ref()
                    .and_then(|s| s.split(|&u| space(u)).next())
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("language-{}", String::from_utf16_lossy(s)));
                let mut text = String::from_utf16_lossy(text.strip_suffix(&[10]).unwrap_or(text));
                text.push('\n');
                DocNode::Group(
                    DocRole::Pre {
                        language_class: class,
                    },
                    vec![DocNode::Text(DocRun {
                        text,
                        style: DocStyle {
                            code: true,
                            ..Default::default()
                        },
                        code_language: language,
                    })],
                )
            }
            Block::Heading(level, id) => {
                DocNode::Group(DocRole::Heading(*level as u8), line(*id, true))
            }
            Block::Paragraph(id) | Block::Text(id) => {
                let children = line(*id, false);
                if !top && matches!(block, Block::Text(_)) {
                    out.extend(children);
                    continue;
                }
                DocNode::Group(DocRole::Paragraph, children)
            }
            Block::Quote(_, children) => {
                DocNode::Group(DocRole::Quote, nodes(children, inline, true, lookup))
            }
            Block::List(list) => {
                let mut items = Vec::new();
                for (checked, blocks) in &list.items {
                    let mut body = nodes(blocks, inline, list.loose, lookup);
                    if let Some(checked) = checked {
                        let check = DocNode::Checkbox(*checked);
                        if list.loose {
                            if matches!(blocks.first(), Some(Block::Text(_)))
                                && let Some(DocNode::Group(DocRole::Paragraph, p)) =
                                    body.first_mut()
                            {
                                p.insert(0, check);
                            } else {
                                body.insert(0, DocNode::Group(DocRole::Paragraph, vec![check]));
                            }
                        } else {
                            body.insert(0, check);
                        }
                    }
                    items.push(DocNode::Group(DocRole::Item, body));
                }
                DocNode::Group(
                    DocRole::List {
                        start: list.start.map(i64::from),
                    },
                    items,
                )
            }
            Block::Table(align, rows) => DocNode::Group(
                DocRole::Table,
                rows.iter()
                    .enumerate()
                    .map(|(i, row)| {
                        let header = i == 0;
                        DocNode::Group(
                            DocRole::Row,
                            row.iter()
                                .zip(align)
                                .map(|(&id, &align)| {
                                    DocNode::Group(
                                        DocRole::Cell { header, align },
                                        line(id, header),
                                    )
                                })
                                .collect(),
                        )
                    })
                    .collect(),
            ),
        });
    }
    out
}
