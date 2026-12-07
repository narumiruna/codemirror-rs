//! Borrow the original units at presentation time, including after completion ranking.
use super::{DocNode, DocRole, DocRun, DocStyle, marked, render_fragment};
use crate::lsp::{
    features::{Utf16CompletionDocumentation, Utf16Documentation},
    signature::Utf16SignatureDocumentation,
};
use codemirror_autocomplete::autocomplete::utf16::PickedCompletion;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocInput<'a> {
    PlainText(&'a [u16]),
    Markdown(&'a [u16]),
    /// A legacy hover MarkedString, not a Markdown fence.
    Code {
        language: &'a [u16],
        value: &'a [u16],
    },
}

impl DocInput<'_> {
    /// Default native presentation. No HTML sink, resource lookup or action.
    pub fn render(self) -> Vec<DocRun> {
        self.render_with_language(None, |tag| tag.map(str::to_owned))
    }

    /// Native block layout. The run-only API is its linear text projection.
    pub fn document(self) -> DocNode {
        self.document_with_language(None, |tag| tag.map(str::to_owned))
    }

    pub fn render_with_language(
        self,
        editor_language: Option<&str>,
        lookup: impl FnMut(Option<&str>) -> Option<String>,
    ) -> Vec<DocRun> {
        self.document_with_language(editor_language, lookup).runs()
    }

    /// Resolve a code tag to the name of an installed local highlighter. For each
    /// block, ask the host first, then try the current editor language. An untagged
    /// legacy hover uses the editor language; an indented Markdown block does not.
    pub fn document_with_language(
        self,
        editor_language: Option<&str>,
        mut lookup: impl FnMut(Option<&str>) -> Option<String>,
    ) -> DocNode {
        match self {
            Self::PlainText(s) => DocNode::text(String::from_utf16_lossy(s)),
            Self::Markdown(s) => marked::document(s, |tag| {
                lookup(tag).or_else(|| {
                    editor_language
                        .filter(|&l| Some(l) == tag)
                        .map(str::to_owned)
                })
            }),
            Self::Code { language, value } => {
                let tag = String::from_utf16_lossy(language);
                let language = lookup(Some(&tag)).or_else(|| {
                    editor_language
                        .filter(|&l| tag.is_empty() || l == tag)
                        .map(str::to_owned)
                });
                DocNode::Group(
                    DocRole::Pre {
                        language_class: None,
                    },
                    vec![DocNode::Text(DocRun {
                        text: String::from_utf16_lossy(value),
                        style: DocStyle {
                            code: true,
                            ..DocStyle::default()
                        },
                        code_language: language,
                    })],
                )
            }
        }
    }

    /// Return the stock plugin's HTML data. Never mount the result as trusted markup.
    pub fn to_html(self) -> Result<Vec<u16>, super::MarkdownError> {
        self.to_html_with_highlight(|_, _| None)
    }

    /// As in the plugin's code-token hook, an installed highlighter can supply
    /// escaped, styled code. None uses native Marked-compatible escaping.
    pub fn to_html_with_highlight(
        self,
        highlight: impl FnMut(Option<&[u16]>, &[u16]) -> Option<Vec<u16>>,
    ) -> Result<Vec<u16>, super::MarkdownError> {
        match self {
            Self::Markdown(s) => super::marked::render(s, highlight),
            Self::PlainText(s) | Self::Code { value: s, .. } => Ok(escape_html(s)),
        }
    }

    /// Apply the stock code-token hook, then pass the complete HTML to the
    /// sanitizer once. A legacy MarkedString with a language is not docToHTML
    /// input: it bypasses both hooks. A conversion error publishes no fragment.
    pub fn to_html_with_hooks(
        self,
        highlight: impl FnMut(Option<&[u16]>, &[u16]) -> Option<Vec<u16>>,
        sanitize: impl FnOnce(Vec<u16>) -> Vec<u16>,
    ) -> Result<Vec<u16>, super::MarkdownError> {
        let html = self.to_html_with_highlight(highlight)?;
        Ok(if matches!(self, Self::Code { .. }) {
            html
        } else {
            sanitize(html)
        })
    }

    /// Render the result of the local HTML callbacks through the inert projection.
    pub fn document_with_host(self, host: &mut impl HtmlRenderer) -> DocNode {
        render_fragment(&self.to_html_with(host))
    }

    /// Return HTML *data* to an explicitly chosen local renderer. This does not mount it.
    /// For Markdown the host supplies the parser, including any language lookup. The
    /// sanitizer receives the whole fragment once, after parsing or plaintext escaping.
    pub fn to_html_with(self, host: &mut impl HtmlRenderer) -> Vec<u16> {
        let html = match self {
            Self::PlainText(s) => escape_html(s),
            Self::Markdown(s) => host.markdown(s),
            // The pin renders legacy hover code separately from LSPPlugin.docToHTML.
            Self::Code { language, value } => return host.code(language, value),
        };
        host.sanitize_html(html)
    }
}

/// Host-owned conversion. Never install a browser, evaluate markup, follow a URL,
/// or obtain a language implementation from a peer-supplied name to render documentation.
pub trait HtmlRenderer {
    fn markdown(&mut self, text: &[u16]) -> Vec<u16>;
    fn sanitize_html(&mut self, html: Vec<u16>) -> Vec<u16> {
        html
    }
    fn code(&mut self, _language: &[u16], value: &[u16]) -> Vec<u16> {
        escape_html(value)
    }
}

// Match escHTML in the pin, including unchanged CR, '>', and lone surrogates.
fn escape_html(text: &[u16]) -> Vec<u16> {
    let mut escaped = Vec::with_capacity(text.len());
    for &unit in text {
        match unit {
            10 => escaped.extend("<br>".encode_utf16()),
            38 => escaped.extend("&amp;".encode_utf16()),
            60 => escaped.extend("&lt;".encode_utf16()),
            _ => escaped.push(unit),
        }
    }
    escaped
}

impl Utf16Documentation {
    pub fn input(&self) -> DocInput<'_> {
        match self {
            Self::PlainText(s) => DocInput::PlainText(s),
            Self::Markdown(s) => DocInput::Markdown(s),
            Self::Code { language, value } => DocInput::Code { language, value },
        }
    }
    pub fn render(&self) -> Vec<DocRun> {
        self.input().render()
    }
}
impl Utf16SignatureDocumentation {
    pub fn input(&self) -> DocInput<'_> {
        match self {
            Self::String(s) | Self::PlainText(s) => DocInput::PlainText(s),
            Self::Markdown(s) => DocInput::Markdown(s),
        }
    }
    pub fn render(&self) -> Vec<DocRun> {
        self.input().render()
    }
}
impl Utf16CompletionDocumentation {
    pub fn input(&self) -> DocInput<'_> {
        match self {
            Self::String(s) | Self::PlainText(s) => DocInput::PlainText(s),
            Self::Markdown(s) => DocInput::Markdown(s),
        }
    }
    pub fn render(&self) -> Vec<DocRun> {
        self.input().render()
    }
}

pub fn completion_info(item: &PickedCompletion) -> Option<DocInput<'_>> {
    item.info.as_deref().map(|s| {
        if item.info_markdown {
            DocInput::Markdown(s)
        } else {
            DocInput::PlainText(s)
        }
    })
}

/// Render the selected item after the stock autocomplete source has ranked and published it.
pub fn render_completion_info(item: &PickedCompletion) -> Option<Vec<DocRun>> {
    completion_info(item).map(DocInput::render)
}
