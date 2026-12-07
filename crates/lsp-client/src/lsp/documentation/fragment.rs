use super::{CellAlign, DocNode, DocRole, DocRun, DocStyle, MAX_DEPTH};
use html5ever::{QualName, local_name, namespace_url, ns, parse_fragment, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

// HTML's non-negative integer parser accepts leading ASCII space, an optional
// plus and a decimal prefix. Zero and missing digits both give a single column.
fn column_span(value: &str) -> u16 {
    let s = value.trim_start_matches([' ', '\t', '\n', '\r', '\x0c']);
    s.strip_prefix('+')
        .unwrap_or(s)
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0u16, |n, b| (n * 10 + u16::from(b - b'0')).min(1000))
        .max(1)
}

/// Project a host renderer's returned fragment onto the native vocabulary. The parser
/// does not create a browser, evaluate scripts or load resources. Unknown elements,
/// foreign namespaces, event attributes and CSS declarations have no host behavior.
pub fn render_fragment(html: &[u16]) -> DocNode {
    DocNode::Group(DocRole::Flow, fragment(html, DocStyle::default(), false))
}

/// Only the native inline encoder may supply markup here. Preserve its indent
/// and replace soft line breaks with a space. Host fragments retain HTML folding.
pub(super) fn markdown_inline(html: &[u16], style: DocStyle) -> Vec<DocNode> {
    if html.is_empty() {
        return Vec::new();
    }
    if !html.iter().any(|u| matches!(u, 38 | 60)) {
        return vec![DocNode::Text(DocRun {
            text: String::from_utf16_lossy(html).replace('\n', " "),
            style,
            code_language: None,
        })];
    }
    fragment(html, style, true)
}
fn fragment(html: &[u16], style: DocStyle, markdown: bool) -> Vec<DocNode> {
    let dom = parse_fragment(
        RcDom::default(),
        Default::default(),
        QualName::new(None, ns!(html), local_name!("div")),
        vec![],
    )
    .one(String::from_utf16_lossy(html));
    let mut children = Vec::new();
    project(&dom.document, style, false, markdown, 0, &mut children);
    children
}

fn project(
    node: &Handle,
    mut style: DocStyle,
    mut pre: bool,
    markdown: bool,
    depth: usize,
    out: &mut Vec<DocNode>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut colspan = 1;
    let role = match &node.data {
        NodeData::Document => None,
        NodeData::Text { contents } => {
            let text = contents.borrow();
            let text = if pre {
                text.to_string()
            } else if markdown {
                text.replace('\n', " ")
            } else {
                let mut last_space = false;
                text.chars()
                    .filter_map(|c| {
                        let space = matches!(c, ' ' | '\n' | '\r' | '\t' | '\u{c}');
                        let keep = !space || !last_space;
                        last_space = space;
                        keep.then_some(if space { ' ' } else { c })
                    })
                    .collect()
            };
            out.push(DocNode::Text(DocRun {
                text,
                style,
                code_language: None,
            }));
            return;
        }
        NodeData::Element { name, attrs, .. } if name.ns == ns!(html) => {
            let attrs = attrs.borrow();
            let attr = |key: &str| {
                attrs
                    .iter()
                    .find(|a| a.name.ns == ns!() && &*a.name.local == key)
                    .map(|a| &*a.value)
            };
            let tag = &*name.local;
            match tag {
                "html" | "thead" | "tbody" | "tfoot" => None,
                "strong" | "b" => {
                    style.strong = true;
                    None
                }
                "em" | "i" => {
                    style.emphasis = true;
                    None
                }
                "del" | "s" => {
                    style.strike = true;
                    None
                }
                "span" | "code" => {
                    style.code |= tag == "code";
                    attr("class").map(|c| DocRole::Span {
                        classes: c.split_ascii_whitespace().map(str::to_owned).collect(),
                    })
                }
                "a" => attr("href").map(|s| {
                    style.link = true;
                    DocRole::Link {
                        href: s.to_owned(),
                        title: attr("title").map(str::to_owned),
                    }
                }),
                "br" => {
                    out.push(DocNode::text("\n"));
                    return;
                }
                "img" => {
                    if let Some(alt) = attr("alt") {
                        out.push(DocNode::Text(DocRun {
                            text: alt.to_owned(),
                            style,
                            code_language: None,
                        }));
                    }
                    return;
                }
                "input" => {
                    if attr("type").is_some_and(|s| s.eq_ignore_ascii_case("checkbox")) {
                        out.push(DocNode::Checkbox(attr("checked").is_some()));
                    }
                    return;
                }
                "hr" => {
                    out.push(DocNode::Rule);
                    return;
                }
                "p" | "div" => Some(DocRole::Paragraph),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    style.strong = true;
                    Some(DocRole::Heading(tag.as_bytes()[1] - b'0'))
                }
                "pre" => {
                    pre = true;
                    style.code = true;
                    Some(DocRole::Pre {
                        language_class: None,
                    })
                }
                "blockquote" => Some(DocRole::Quote),
                "ul" => Some(DocRole::List { start: None }),
                "ol" => Some(DocRole::List {
                    start: Some(attr("start").and_then(|s| s.parse().ok()).unwrap_or(1)),
                }),
                "li" => Some(DocRole::Item),
                "table" => Some(DocRole::Table),
                "tr" => Some(DocRole::Row),
                "td" | "th" => {
                    colspan = attr("colspan").map_or(1, column_span);
                    let header = tag == "th";
                    style.strong |= header;
                    Some(DocRole::Cell {
                        header,
                        align: match attr("align") {
                            Some("left") => CellAlign::Left,
                            Some("right") => CellAlign::Right,
                            Some("center") => CellAlign::Center,
                            _ => CellAlign::Auto,
                        },
                    })
                }
                _ => return,
            }
        }
        _ => return,
    };
    let mut children = Vec::new();
    for child in node.children.borrow().iter() {
        project(child, style, pre, markdown, depth + 1, &mut children);
    }
    if matches!(
        role,
        Some(DocRole::Table | DocRole::Row | DocRole::List { .. })
    ) {
        children.retain(|c| !matches!(c,DocNode::Text(r) if r.text.trim().is_empty()));
    }
    if let Some(role) = role {
        let cell = DocNode::Group(role, children);
        out.push(if colspan > 1 {
            DocNode::Group(DocRole::ColumnSpan(colspan), vec![cell])
        } else {
            cell
        });
    } else {
        out.extend(children);
    }
}
