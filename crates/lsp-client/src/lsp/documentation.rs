//! Native documentation is layout data. A link target identifies text that was hit;
//! it is not a navigation, file, or edit grant. Images have only alternative text.
mod fragment;
mod input;
mod marked;

pub use marked::MarkdownError;

pub use fragment::render_fragment;
pub use input::{DocInput, HtmlRenderer, completion_info, render_completion_info};

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub struct DocStyle {
    pub strong: bool,
    pub emphasis: bool,
    pub code: bool,
    pub link: bool,
    pub strike: bool,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DocRun {
    pub text: String,
    pub style: DocStyle,
    /// An inert name for a local highlighter. Do not load a resource by this name.
    pub code_language: Option<String>,
}

/// Class context for local documentation styles (not CSS execution).
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum DocSurface {
    Hover,
    Signature,
    Completion,
}
impl DocSurface {
    pub fn classes(self) -> [&'static str; 2] {
        [
            "cm-lsp-documentation",
            match self {
                Self::Hover => "cm-lsp-hover-tooltip",
                Self::Signature => "cm-lsp-signature-documentation",
                Self::Completion => "cm-lsp-completion-documentation",
            },
        ]
    }
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub enum CellAlign {
    #[default]
    Auto,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DocRole {
    Flow,
    Paragraph,
    Heading(u8),
    Quote,
    List {
        start: Option<i64>,
    },
    Item,
    Table,
    Row,
    Cell {
        header: bool,
        align: CellAlign,
    },
    /// Width of the enclosed table cell in logical columns (2 to 1000).
    ColumnSpan(u16),
    Pre {
        language_class: Option<String>,
    },
    Link {
        href: String,
        title: Option<String>,
    },
    /// Inert names. Only a host's installed styles can give these meaning.
    Span {
        classes: Vec<String>,
    },
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DocNode {
    Group(DocRole, Vec<DocNode>),
    Text(DocRun),
    /// A disabled control, not a mutable field.
    Checkbox(bool),
    Rule,
}

impl DocNode {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(DocRun {
            text: text.into(),
            style: DocStyle::default(),
            code_language: None,
        })
    }

    /// Linear text fallback for hosts without block layout. Drops link targets.
    pub fn runs(&self) -> Vec<DocRun> {
        fn literal(out: &mut Vec<DocRun>, s: &str) {
            out.push(DocRun {
                text: s.to_owned(),
                style: DocStyle::default(),
                code_language: None,
            });
        }
        fn newline(out: &mut Vec<DocRun>) {
            if out.last().is_some_and(|r| !r.text.ends_with('\n')) {
                literal(out, "\n");
            }
        }
        fn write(n: &DocNode, out: &mut Vec<DocRun>) {
            match n {
                DocNode::Text(run) => out.push(run.clone()),
                DocNode::Checkbox(checked) => literal(out, if *checked { "☑ " } else { "☐ " }),
                DocNode::Rule => literal(out, "────"),
                DocNode::Group(role, children) => {
                    if *role == DocRole::Quote {
                        literal(out, "│ ");
                    }
                    for (i, c) in children.iter().enumerate() {
                        if i > 0 {
                            match role {
                                DocRole::Row => literal(out, "  "),
                                DocRole::List { .. } | DocRole::Table | DocRole::Quote => {
                                    newline(out)
                                }
                                _ if matches!(
                                    c,
                                    DocNode::Group(
                                        DocRole::Paragraph
                                            | DocRole::List { .. }
                                            | DocRole::Pre { .. }
                                            | DocRole::Heading(_)
                                            | DocRole::Table
                                            | DocRole::Quote,
                                        _
                                    ) | DocNode::Rule
                                ) =>
                                {
                                    newline(out)
                                }
                                _ => (),
                            }
                        }
                        if let DocRole::List { start } = role {
                            literal(
                                out,
                                &start.map_or_else(
                                    || "• ".into(),
                                    |n| format!("{}. ", n.saturating_add(i as i64)),
                                ),
                            );
                        }
                        write(c, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        write(self, &mut out);
        out
    }
}

pub fn render_markdown(units: &[u16]) -> Vec<DocRun> {
    DocInput::Markdown(units).render()
}

// Bound both native layout recursion and destruction of a peer-supplied tree.
const MAX_DEPTH: usize = 96;
