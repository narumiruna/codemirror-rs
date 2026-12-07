//! The stock Marked 15.0.12 GFM lexer and HTML renderer. Operate on JS string
//! units, including unpaired surrogates. The native layout is a separate API.
mod block;
mod inline;
mod layout;
mod list;
pub(super) use layout::document;
mod rules;
mod units;

use super::{CellAlign, MAX_DEPTH};
use codemirror_stream_parser::utf16::{RegExp, RegExpCaptures};
use std::{collections::HashMap, fmt};
use units::*;

type Result<T> = std::result::Result<T, MarkdownError>;
type U = Vec<u16>;
type Links = HashMap<U, (U, U)>;
type Highlight<'a> = dyn FnMut(Option<&[u16]>, &[u16]) -> Option<U> + 'a;

/// The input, parser work, nesting or output exceeded a native conversion limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarkdownError;
impl fmt::Display for MarkdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Markdown conversion exceeded the parser budget")
    }
}
impl std::error::Error for MarkdownError {}

macro_rules! grammar {
    ($name:ident, $pattern:literal, $flags:literal) => {
        pub(crate) static $name: std::sync::LazyLock<codemirror_stream_parser::utf16::RegExp> =
            std::sync::LazyLock::new(|| {
                codemirror_stream_parser::utf16::RegExp::new($pattern, $flags)
                    .expect(stringify!($name))
            });
    };
}
use grammar;

fn scan<'a>(re: &RegExp, s: &'a [u16], at: usize) -> Result<Option<RegExpCaptures<'a>>> {
    let mut re = re.clone();
    re.last_index = at as isize;
    re.try_exec(s).map_err(|_| MarkdownError)
}
fn cap<'a>(re: &RegExp, s: &'a [u16]) -> Result<Option<RegExpCaptures<'a>>> {
    scan(re, s, 0)
}
fn group<'a>(m: &RegExpCaptures<'a>, n: usize) -> &'a [u16] {
    m.get(n).unwrap_or_default()
}

/// Marked queues inline sources during block lexing. Even a block replaced
/// by lazy quote continuation leaves its source in this queue. Its tags can
/// affect raw-text and anchor state in subsequent sources.
#[derive(Default)]
struct Lexer {
    links: Links,
    queue: Vec<U>,
    block_units: usize,
}
impl Lexer {
    fn enqueue(&mut self, s: U) -> usize {
        let index = self.queue.len();
        self.queue.push(s);
        index
    }
}
enum Block {
    Space(bool),
    Hr,
    Code(Option<U>, U),
    Html(U),
    Heading(usize, usize),
    Paragraph(usize),
    Text(usize),
    Quote(U, Vec<Block>),
    List(list::List),
    Table(Vec<CellAlign>, Vec<Vec<usize>>),
}
struct Renderer<'a> {
    inline: Vec<U>,
    highlight: &'a mut Highlight<'a>,
    out: U,
}
impl Renderer<'_> {
    fn html(&mut self, text: &str) {
        self.out.extend(text.encode_utf16());
    }
    fn line(&mut self, index: &usize) -> Result<()> {
        let html = &self.inline[*index];
        if self.out.len() + html.len() > MAX_OUTPUT {
            return Err(MarkdownError);
        }
        self.out.extend(html);
        Ok(())
    }
    fn blocks(&mut self, blocks: &[Block], top: bool) -> Result<()> {
        for block in blocks {
            match block {
                Block::Space(_) => (),
                Block::Hr => self.html("<hr>\n"),
                Block::Html(s) => self.out.extend(s),
                Block::Code(lang, text) => {
                    let replacement = (self.highlight)(lang.as_deref(), text);
                    self.html("<pre><code");
                    if let Some(name) = lang
                        .as_deref()
                        .and_then(|s| s.split(|&u| space(u)).next())
                        .filter(|s| !s.is_empty())
                    {
                        self.html(" class=\"language-");
                        escape(&mut self.out, name, false);
                        self.html("\"");
                    }
                    self.html(">");
                    if let Some(s) = replacement {
                        let s = s.strip_suffix(&[10]).unwrap_or(&s);
                        if self.out.len() + s.len() > MAX_OUTPUT {
                            return Err(MarkdownError);
                        }
                        self.out.extend(s);
                    } else {
                        escape(
                            &mut self.out,
                            text.strip_suffix(&[10]).unwrap_or(text),
                            true,
                        );
                    }
                    self.html("\n</code></pre>\n");
                }
                Block::Heading(n, s) => {
                    self.html(&format!("<h{n}>"));
                    self.line(s)?;
                    self.html(&format!("</h{n}>\n"));
                }
                Block::Paragraph(s) | Block::Text(s) => {
                    let wrap = top || matches!(block, Block::Paragraph(_));
                    if wrap {
                        self.html("<p>");
                    }
                    self.line(s)?;
                    if wrap {
                        self.html("</p>\n");
                    }
                }
                Block::Quote(_, n) => {
                    self.html("<blockquote>\n");
                    self.blocks(n, true)?;
                    self.html("</blockquote>\n");
                }
                Block::List(list) => self.list(list)?,
                Block::Table(align, rows) => {
                    self.html("<table>\n<thead>\n");
                    for (i, row) in rows.iter().enumerate() {
                        if i == 1 {
                            self.html("<tbody>");
                        }
                        self.html("<tr>\n");
                        let tag = if i == 0 { "th" } else { "td" };
                        for (s, align) in row.iter().zip(align) {
                            let align = match align {
                                CellAlign::Auto => "",
                                CellAlign::Right => " align=\"right\"",
                                CellAlign::Left => " align=\"left\"",
                                CellAlign::Center => " align=\"center\"",
                            };
                            self.html(&format!("<{tag}{align}>"));
                            self.line(s)?;
                            self.html(&format!("</{tag}>\n"));
                        }
                        self.html("</tr>\n");
                        if i == 0 {
                            self.html("</thead>\n");
                        }
                    }
                    if rows.len() > 1 {
                        self.html("</tbody>");
                    }
                    self.html("</table>\n");
                }
            }
            if self.out.len() > MAX_OUTPUT {
                return Err(MarkdownError);
            }
        }
        Ok(())
    }
}
const MAX_OUTPUT: usize = 16 << 20;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    StockHtml,
    NativeLayout,
}

fn parse(input: &[u16], output: Output) -> Result<(Vec<Block>, Vec<U>)> {
    if input.len() > 1 << 20 {
        return Err(MarkdownError);
    }
    let mut src = Vec::with_capacity(input.len());
    for (i, &u) in input.iter().enumerate() {
        if u == 13 {
            src.push(10);
        } else if !(u == 10 && i > 0 && input[i - 1] == 13) {
            src.push(u);
        }
    }
    let mut lexer = Lexer::default();
    let mut blocks = Vec::new();
    block::lex(&src, &mut blocks, &mut lexer, true, false, 0)?;
    let mut parser = inline::Inline::new(&lexer.links, output);
    let mut total = 0;
    for text in &mut lexer.queue {
        let mut html = U::new();
        parser.render(text, &mut html, false, 0)?;
        total += html.len();
        if total > MAX_OUTPUT {
            return Err(MarkdownError);
        }
        *text = html;
    }
    Ok((blocks, lexer.queue))
}

pub(super) fn render(
    input: &[u16],
    mut highlight: impl FnMut(Option<&[u16]>, &[u16]) -> Option<U>,
) -> Result<U> {
    let (blocks, inline) = parse(input, Output::StockHtml)?;
    let mut renderer = Renderer {
        inline,
        highlight: &mut highlight,
        out: Vec::new(),
    };
    renderer.blocks(&blocks, true)?;
    Ok(renderer.out)
}
